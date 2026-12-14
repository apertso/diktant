#include "common.h"
#include <onnxruntime_cxx_api.h>
#include <webrtc/common_audio/vad/include/webrtc_vad.h>
#include <fstream>
#include <array>

namespace {
Ort::SessionOptions options(int threads) {
    Ort::SessionOptions o;
    o.SetIntraOpNumThreads(threads);
    o.AddConfigEntry("session.intra_op.allow_spinning", "0");
    o.SetGraphOptimizationLevel(GraphOptimizationLevel::ORT_ENABLE_ALL);
    return o;
}

struct GigaAM {
    Ort::Env env{ORT_LOGGING_LEVEL_ERROR, "Diktant"};
    Ort::MemoryInfo mem = Ort::MemoryInfo::CreateCpu(OrtArenaAllocator, OrtMemTypeDefault);
    Ort::Session frontend, encoder, decoder, joint;
    std::vector<std::string> vocab;
    static constexpr int blank = 1024;

    GigaAM(const std::string& dir, int threads):
        frontend(env, (dir + "/gigaam_v4.onnx").c_str(), options(1)),
        encoder(env, (dir + "/v4_rnnt_encoder.int8.onnx").c_str(), options(threads)),
        decoder(env, (dir + "/v4_rnnt_e2e_decoder.int8.onnx").c_str(), options(1)),
        joint(env, (dir + "/v4_rnnt_e2e_joint.int8.onnx").c_str(), options(1)) {
        std::ifstream file(dir + "/v4_rnnt_e2e_vocab.txt");
        std::string word;
        int idx;
        while (file >> word >> idx) {
            if (idx != vocab.size()) throw std::runtime_error("Token ID mismatch");
            for (auto pos = word.find("▁"); pos != std::string::npos; pos = word.find("▁"))
                word.replace(pos, 3, " ");
            vocab.push_back(word);
        }
        if (vocab.size() != blank + 1 || vocab.back() != "<blk>") throw std::runtime_error("Invalid vocabulary");
    }

    template<typename T>
    Ort::Value tensor(T* data, std::initializer_list<int64_t> shape) {
        size_t n = 1;
        for (auto d : shape) n *= d;
        return Ort::Value::CreateTensor<T>(mem, data, n, shape.begin(), shape.size());
    }

    std::string recognize(const std::vector<int16_t>& pcm) {
        int64_t n = std::max<size_t>(16000, pcm.size());
        std::vector<float> signal(n);
        std::transform(pcm.begin(), pcm.end(), signal.begin(), [](int16_t s) { return s / 32768.f; });
        const char* audio[] = {"waveforms", "waveforms_lens"};
        const char* features[] = {"features", "features_lens"};
        const char* encIn[] = {"audio_signal", "length"};
        const char* encOut[] = {"encoded", "encoded_len"};
        Ort::Value input[] = {tensor(signal.data(), {1,n}), tensor(&n, {1})};
        auto f = frontend.Run(Ort::RunOptions{nullptr}, audio, input, 2, features, 2);
        auto out = encoder.Run(Ort::RunOptions{nullptr}, encIn, f.data(), 2, encOut, 2);
        auto shape = out[0].GetTensorTypeAndShapeInfo().GetShape();
        int len = out[1].GetTensorData<int32_t>()[0];
        if (shape.size() != 3 || shape[1] != 768 || len > shape[2])
            throw std::runtime_error("Unexpected encoder shape");
        return decode(out[0].GetTensorData<float>(), shape[2], len);
    }

    std::string decode(const float* encoded, int stride, int len) {
        // The predictor state advances only on a nonblank. Reuse its last
        // output across blank frames. Both singleton axes are views.
        const char* predIn[] = {"x", "h.1", "c.1"};
        const char* predOut[] = {"dec", "h", "c"};
        const char* jointIn[] = {"enc", "dec"};
        const char* jointOut[] = {"joint"};
        int64_t token = blank;
        float h[320]{}, c[320]{}, pred[320], frame[768], logits[1025];
        Ort::Value p[] = {tensor(&token, {1,1}), tensor(h,{1,1,320}), tensor(c,{1,1,320})};
        Ort::Value j[] = {tensor(frame,{1,768,1}), tensor(pred,{1,320,1})};
        auto scores = tensor(logits, {1,1,1,1025});
        bool update = true;
        std::string text;
        for (int t = 0; t < len; ++t) {
            for (int i = 0; i < 768; ++i) frame[i] = encoded[i*stride + t];
            for (int k = 0; k < 10; ++k) {
                if (update) {
                    auto state = decoder.Run(Ort::RunOptions{nullptr}, predIn, p, 3, predOut, 3);
                    std::copy_n(state[0].GetTensorData<float>(),320,pred);
                    std::copy_n(state[1].GetTensorData<float>(),320,h);
                    std::copy_n(state[2].GetTensorData<float>(),320,c);
                }
                joint.Run(Ort::RunOptions{nullptr}, jointIn, j, 2, jointOut, &scores, 1);
                token = std::max_element(logits, logits + 1025) - logits;
                update = token != blank;
                if (!update) break;
                text += vocab.at(token);
            }
        }
        return text;
    }
};

// Owned by the serial recognition worker for the lifetime of the process.
std::unique_ptr<GigaAM> speech;
}

extern "C" JNIEXPORT void JNICALL
Java_app_diktant_Native_load(JNIEnv* env, jobject, jbyteArray path, jint threads) {
    try {
        performanceCores();
        speech.reset();
        speech = std::make_unique<GigaAM>(bytes(env, path), threads);
    } catch (const std::exception& e) { error(env, e); }
}

extern "C" JNIEXPORT jbyteArray JNICALL
Java_app_diktant_Native_recognize(JNIEnv* env, jobject, jshortArray input) {
    try {
        if (!speech) throw std::runtime_error("Speech model unavailable");
        std::vector<int16_t> pcm(env->GetArrayLength(input));
        env->GetShortArrayRegion(input, 0, pcm.size(), pcm.data());
        return result(env, speech->recognize(pcm));
    } catch (const std::exception& e) { error(env, e); return nullptr; }
}

extern "C" JNIEXPORT jlong JNICALL
Java_app_diktant_Native_newVad(JNIEnv*, jobject) {
    VadInst* vad = nullptr;
    if (WebRtcVad_Create(&vad)) return 0;
    if (WebRtcVad_Init(vad) || WebRtcVad_set_mode(vad, 1)) {
        WebRtcVad_Free(vad);
        return 0;
    }
    return reinterpret_cast<jlong>(vad);
}

extern "C" JNIEXPORT jint JNICALL
Java_app_diktant_Native_voiced(JNIEnv* env, jobject, jlong vad, jshortArray input) {
    int16_t pcm[320];
    env->GetShortArrayRegion(input, 0, 320, pcm);
    return WebRtcVad_Process(reinterpret_cast<VadInst*>(vad), 16000, pcm, 320);
}

extern "C" JNIEXPORT void JNICALL
Java_app_diktant_Native_freeVad(JNIEnv*, jobject, jlong vad) {
    WebRtcVad_Free(reinterpret_cast<VadInst*>(vad));
}

#include "common.h"
#include <llama.h>
#include <atomic>
#include <asm/hwcap.h>
#include <sys/auxv.h>

namespace {
// Access the model only from the editor executor. The UI can invalidate
// a running or queued request without waiting for the next token.
std::atomic<int> generation{0};
using Model = std::unique_ptr<llama_model, decltype(&llama_model_free)>;
using Context = std::unique_ptr<llama_context, decltype(&llama_free)>;
using Batch = std::unique_ptr<llama_batch_ext, decltype(&llama_batch_ext_free)>;
Model model(nullptr, llama_model_free);
Context ctx(nullptr, llama_free);

void prepare(const std::string& path) {
    if (ctx) return;
    performanceCores();
    if (!model) {
        llama_log_set([](ggml_log_level, const char*, void*){}, nullptr);
        llama_backend_init();
        auto mp = llama_model_default_params();
        mp.n_gpu_layers = 0;
        model.reset(llama_model_load_from_file(path.c_str(), mp));
        if (!model) throw std::runtime_error("Editor unavailable");
    }
    auto p = llama_context_default_params();
    p.n_ctx = 4096;
    p.n_batch = 512;
    p.n_threads = p.n_threads_batch = 4;
    ctx.reset(llama_init_from_model(model.get(), p));
    if (!ctx) throw std::runtime_error("Cannot initialize editor");
}

std::string edit(const std::string& prompt, int request) {
    auto vocab = llama_model_get_vocab(model.get());
    // The pinned template already includes startoftext.
    std::vector<llama_token> ids(4096);
    int n = llama_tokenize(vocab, prompt.data(), prompt.size(), ids.data(), ids.size(), false, true);
    if (n <= 0 || n > 2200) throw std::runtime_error("Too long for Polish");
    auto c = ctx.get();
    llama_memory_clear(llama_get_memory(c), true);
    Batch batch(llama_batch_ext_init(c), llama_batch_ext_free);
    int pos = 0;
    std::string output;
    int limit = std::min(4096, n + std::max(128, n * 2));
    while (pos < limit) {
        if (generation.load() != request) return {};
        llama_batch_ext_clear(batch.get());
        int count = std::min(512, n - pos);
        for (int i = 0; i < count; ++i, ++pos) {
            int index = llama_batch_ext_add_token(batch.get(), 0, ids[pos]);
            if (index < 0 || !llama_batch_ext_set_pos(batch.get(), index, &pos))
                throw std::runtime_error("Invalid token position");
        }
        llama_batch_ext_set_output_logits(batch.get(), count - 1, true);
        if (llama_process(c, LLAMA_PROCESS_TYPE_DECODE, batch.get()))
            throw std::runtime_error("Editor inference failed");
        if (pos < n) continue;
        const float* logits = llama_get_logits_ith(c, -1);
        if (!logits) throw std::runtime_error("Editor logits unavailable");
        auto token = llama_token(std::max_element(logits, logits + llama_vocab_n_tokens(vocab)) - logits);
        if (llama_vocab_is_eog(vocab, token)) return output;
        char buf[1024];
        int size = llama_token_to_piece(vocab, token, buf, sizeof(buf), 0, true);
        if (size < 0) throw std::runtime_error("Editor decoding failed");
        std::string piece(buf, size);
        if (piece == "<|im_end|>") return output;
        output += piece;
        if (n == 4096) break;
        ids[n++] = token;
    }
    throw std::runtime_error("Incomplete edit");
}
}

extern "C" JNIEXPORT jint JNICALL
Java_app_diktant_Native_nextEdit(JNIEnv*, jobject) { return ++generation; }

// The model code is built for these instructions (GGML_CPU_ARM_ARCH). Older phones would crash.
extern "C" JNIEXPORT jboolean JNICALL
Java_app_diktant_Native_supported(JNIEnv*, jobject) {
    constexpr unsigned long base = HWCAP_ASIMDDP | HWCAP_ASIMDHP | HWCAP_FPHP;
    return (getauxval(AT_HWCAP) & base) == base && (getauxval(AT_HWCAP2) & HWCAP2_I8MM);
}

// Load the model while the user is still speaking.
extern "C" JNIEXPORT void JNICALL
Java_app_diktant_Native_warm(JNIEnv* env, jobject, jbyteArray path) {
    try { prepare(bytes(env, path)); } catch (const std::exception&) {} // polish() reports the failure
}

extern "C" JNIEXPORT jbyteArray JNICALL
Java_app_diktant_Native_polish(JNIEnv* env, jobject, jbyteArray path, jbyteArray prompt, jint request) {
    try {
        if (generation.load() != request) return nullptr;
        prepare(bytes(env, path));
        return result(env, edit(bytes(env, prompt), request));
    } catch (const std::exception& e) { error(env, e); return nullptr; }
}

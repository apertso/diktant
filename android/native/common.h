#pragma once
#include <jni.h>
#include <sched.h>
#include <string>
#include <vector>
#include <memory>
#include <stdexcept>
#include <algorithm>

inline std::string bytes(JNIEnv* env, jbyteArray arr) {
    std::string s(env->GetArrayLength(arr), '\0');
    env->GetByteArrayRegion(arr, 0, s.size(), reinterpret_cast<jbyte*>(s.data()));
    return s;
}

inline jbyteArray result(JNIEnv* env, const std::string& text) {
    auto arr = env->NewByteArray(text.size());
    if (arr) env->SetByteArrayRegion(arr, 0, text.size(), reinterpret_cast<const jbyte*>(text.data()));
    return arr;
}

inline void error(JNIEnv* env, const std::exception& e) {
    env->ThrowNew(env->FindClass("java/lang/IllegalStateException"), e.what());
}

// Only called on private worker threads. Let Android choose if these cores are unavailable.
inline void performanceCores() {
    cpu_set_t cores;
    CPU_ZERO(&cores);
    for (int i = 4; i < 8; ++i) CPU_SET(i, &cores);
    sched_setaffinity(0, sizeof(cores), &cores);
}

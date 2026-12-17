// Kotlin: com.parkjeongseop.wipi.LocalMtNative
#include <jni.h>

#include <atomic>
#include <string>

#include "mt_core.h"

static volatile bool g_cancel = false;

static std::string to_std(JNIEnv *env, jstring s) {
    if (!s) return "";
    const char *c = env->GetStringUTFChars(s, nullptr);
    std::string r(c ? c : "");
    if (c) env->ReleaseStringUTFChars(s, c);
    return r;
}

extern "C" {

// 返回句柄（>0）；失败返回 0，错误说明写进 errOut[0]
JNIEXPORT jlong JNICALL Java_com_parkjeongseop_wipi_LocalMtNative_load(JNIEnv *env, jclass, jstring path, jint threads,
                                                                       jint nCtx, jboolean lowMem, jobjectArray errOut) {
    std::string err;
    MtHandle *h = mt_load(to_std(env, path).c_str(), threads, nCtx, lowMem == JNI_TRUE, err);
    if (!h && errOut) env->SetObjectArrayElement(errOut, 0, env->NewStringUTF(err.c_str()));
    return (jlong)(intptr_t)h;
}

// 成功返回译文的 UTF-8 字节（NewStringUTF 遇到表情符号或被截断的半个汉字会让整个进程崩溃）；失败返回 null，错误说明写进 errOut[0]
JNIEXPORT jbyteArray JNICALL Java_com_parkjeongseop_wipi_LocalMtNative_generate(JNIEnv *env, jclass, jlong handle,
                                                                             jstring prompt, jint maxNew,
                                                                             jobjectArray errOut) {
    std::string out, err;
    g_cancel = false;
    bool ok = mt_generate((MtHandle *)(intptr_t)handle, to_std(env, prompt), maxNew, out, err, &g_cancel);
    if (!ok) {
        if (errOut) env->SetObjectArrayElement(errOut, 0, env->NewStringUTF(err.c_str()));
        return nullptr;
    }
    jbyteArray bytes = env->NewByteArray((jsize)out.size());
    if (bytes) env->SetByteArrayRegion(bytes, 0, (jsize)out.size(), (const jbyte *)out.data());
    return bytes;
}

JNIEXPORT void JNICALL Java_com_parkjeongseop_wipi_LocalMtNative_cancel(JNIEnv *, jclass) { g_cancel = true; }

JNIEXPORT void JNICALL Java_com_parkjeongseop_wipi_LocalMtNative_free(JNIEnv *, jclass, jlong handle) {
    mt_free((MtHandle *)(intptr_t)handle);
}

}  // extern "C"

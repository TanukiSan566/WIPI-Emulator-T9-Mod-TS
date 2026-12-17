// 本地翻译模型的原生接口（cpp/mt_jni.cpp）。原生库缺失（没编进来）时 available=false，不会崩溃。
package com.parkjeongseop.wipi

object LocalMtNative {
    val available: Boolean = try {
        System.loadLibrary("wipi_mt")
        true
    } catch (_: Throwable) {
        false
    }

    @JvmStatic external fun load(path: String, threads: Int, nCtx: Int, lowMem: Boolean, errOut: Array<String?>): Long
    @JvmStatic external fun generate(handle: Long, prompt: String, maxNew: Int, errOut: Array<String?>): ByteArray?
    @JvmStatic external fun cancel()
    @JvmStatic external fun free(handle: Long)
}

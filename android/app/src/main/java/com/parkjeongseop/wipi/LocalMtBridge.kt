// 本地轻量翻译模型（腾讯 Hy-MT 1.8B，Q4_K_M，llama.cpp 纯 CPU 推理）。
// Rust 翻译线程通过 JNI 调用 LocalMtBridge.translate；模型没下载/没加载好时返回 null，由 Rust 侧换备用引擎。
// 默认不启用：只有「机器翻译 → 翻译引擎」选了“本地模型”才会加载。

package com.parkjeongseop.wipi

import android.app.ActivityManager
import android.content.Context
import java.io.File
import java.io.FileOutputStream
import java.net.HttpURLConnection
import java.net.URL

data class LocalModel(val id: String, val file: String, val label: String, val approxBytes: Long, val lowMem: Boolean, val urls: List<String>)

object LocalMtBridge {
    private const val HF = "https://huggingface.co/tencent"
    private const val MS = "https://www.modelscope.cn/models/Tencent-Hunyuan"

    /** 4GB 级机器（系统可见内存 < 5GB）用 Hy-MT2-1.8B（1.13GB），其余用 Hy-MT3-1.8B（1.35GB）。下载地址按顺序尝试。 */
    val LITE = LocalModel(
        "mt2-q4", "Hy-MT2-1.8B-Q4_K_M.gguf", "Hy-MT2-1.8B Q4_K_M", 1_130_000_000L, true,
        listOf("$MS/Hy-MT2-1.8B-GGUF/resolve/master/Hy-MT2-1.8B-Q4_K_M.gguf", "$HF/Hy-MT2-1.8B-GGUF/resolve/main/Hy-MT2-1.8B-Q4_K_M.gguf"),
    )
    val STANDARD = LocalModel(
        "mt3-q4", "Hy-MT3-1.8B-Q4_K_M.gguf", "Hy-MT3-1.8B Q4_K_M", 1_350_000_000L, false,
        listOf("$MS/Hy-MT3-1.8B-GGUF/resolve/master/Hy-MT3-1.8B-Q4_K_M.gguf", "$HF/Hy-MT3-1.8B-GGUF/resolve/main/Hy-MT3-1.8B-Q4_K_M.gguf"),
    )

    @Volatile private var appCtx: Context? = null
    private val lock = Any()
    private var handle = 0L
    private var loadedId = ""
    private var loadedThreads = 0
    /** 每次 release() 加一：正在进行中的一批翻译看到它变了就立刻停 */
    @Volatile private var generation = 0
    @Volatile private var lastUse = 0L
    @Volatile private var threads = 3
    @Volatile var lastError: String = ""
        private set

    fun init(context: Context) {
        appCtx = context.applicationContext
    }

    fun pickModel(ctx: Context): LocalModel {
        val mi = ActivityManager.MemoryInfo()
        (ctx.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager).getMemoryInfo(mi)
        return if (mi.totalMem < 5_000_000_000L) LITE else STANDARD
    }

    fun modelFile(ctx: Context, m: LocalModel = pickModel(ctx)): File =
        File(File(ctx.getExternalFilesDir(null) ?: ctx.filesDir, "models").apply { mkdirs() }, m.file)

    fun isInstalled(ctx: Context): Boolean = modelFile(ctx).let { it.isFile && it.length() > 500_000_000L }

    /** 游戏里留 1 个大核给模拟器（3 线程）；游戏外的批量预翻译用 4 线程。线程数变了会重新加载模型。 */
    fun setBatchMode(on: Boolean) {
        threads = if (on) 4 else 3
    }

    /** 释放模型内存（游戏结束、预翻译结束、应用退出时调用）。 */
    fun release() {
        generation++
        if (LocalMtNative.available) LocalMtNative.cancel()
        synchronized(lock) { unloadLocked() }
    }

    /** 界面线程用这个：release() 要等当前这句生成完，直接调用会让界面卡住 */
    fun releaseAsync() {
        generation++
        if (LocalMtNative.available) LocalMtNative.cancel()
        val mine = generation
        Thread { synchronized(lock) { if (generation == mine) unloadLocked() } }.start()
    }

    private fun unloadLocked() {
        if (handle != 0L) {
            LocalMtNative.free(handle)
            handle = 0L
            loadedId = ""
        }
    }

    private fun ensureLoadedLocked(ctx: Context): Boolean {
        val m = pickModel(ctx)
        if (handle != 0L && loadedId == m.id && loadedThreads == threads) return true
        unloadLocked()
        val f = modelFile(ctx, m)
        if (!f.isFile) {
            lastError = "model file missing"
            return false
        }
        val err = arrayOfNulls<String>(1)
        val h = LocalMtNative.load(f.absolutePath, threads, 1024, m.lowMem, err)
        if (h == 0L) {
            lastError = err[0] ?: "load failed"
            AppLog.e("local model load failed: $lastError")
            return false
        }
        handle = h
        loadedId = m.id
        loadedThreads = threads
        startIdleWatcher()
        return true
    }

    private var watcher: Thread? = null

    /** 90 秒没人用就自动卸载，别让 1GB+ 内存一直占着。 */
    private fun startIdleWatcher() {
        if (watcher?.isAlive == true) return
        watcher = Thread {
            while (true) {
                try { Thread.sleep(15_000) } catch (_: InterruptedException) { return@Thread }
                synchronized(lock) {
                    if (handle == 0L) return@Thread
                    if (System.currentTimeMillis() - lastUse > 90_000) {
                        unloadLocked()
                        return@Thread
                    }
                }
            }
        }.apply { isDaemon = true; start() }
    }

    private fun langName(code: String): String? = when (code) {
        "zh-CN" -> "Chinese"
        "zh-TW" -> "Traditional Chinese"
        "en" -> "English"
        "ja" -> "Japanese"
        "ko" -> "Korean"
        "ru" -> "Russian"
        "es" -> "Spanish"
        "fr" -> "French"
        "de" -> "German"
        "pt" -> "Portuguese"
        "it" -> "Italian"
        "vi" -> "Vietnamese"
        "th" -> "Thai"
        "id" -> "Indonesian"
        "ar" -> "Arabic"
        "tr" -> "Turkish"
        else -> null
    }

    /** 由 Rust 翻译线程调用（JNI）。返回与 texts 等长的译文；模型没准备好、语言不支持、生成失败时返回 null。 */
    @JvmStatic
    fun translate(texts: Array<String>, target: String): Array<String>? {
        val ctx = appCtx ?: return null
        val lang = langName(target) ?: return null
        if (!LocalMtNative.available) {
            lastError = "native library missing"
            return null
        }
        val started = generation
        synchronized(lock) {
            if (generation != started || !ensureLoadedLocked(ctx)) return null
            val out = Array(texts.size) { "" }
            for ((i, text) in texts.withIndex()) {
                if (generation != started) return null
                if (text.isBlank()) {
                    out[i] = text
                    continue
                }
                val prompt = "Translate the following text into $lang. Note that you should only output the translated result without any additional explanation:\n$text"
                val err = arrayOfNulls<String>(1)
                val maxNew = (text.length * 3 + 32).coerceAtMost(256)
                val r = LocalMtNative.generate(handle, prompt, maxNew, err)
                if (r == null) {
                    lastError = err[0] ?: "generate failed"
                    return null
                }
                out[i] = String(r, Charsets.UTF_8).trim()
            }
            lastUse = System.currentTimeMillis()
            return out
        }
    }

    /**
     * 阻塞地下载模型（支持断点续传），必须在后台线程调用。成功返回 null，失败返回错误说明。
     * onProgress(已下载, 总大小；未知为 -1)。
     */
    fun downloadBlocking(ctx: Context, onProgress: (Long, Long) -> Unit): String? {
        val m = pickModel(ctx)
        val dest = modelFile(ctx, m)
        if (dest.isFile && dest.length() > 500_000_000L) return null
        val part = File(dest.parentFile, m.file + ".part")
        var lastErr = "no url"
        for (u in m.urls) {
            try {
                download(u, part, onProgress)
                if (!isGguf(part)) {
                    part.delete()
                    lastErr = "not a GGUF file: $u"
                    continue
                }
                if (!part.renameTo(dest)) return "cannot save model file"
                return null
            } catch (e: Exception) {
                lastErr = "${e.javaClass.simpleName}: ${e.message} ($u)"
                AppLog.e("model download failed: $lastErr")
            }
        }
        return lastErr
    }

    fun delete(ctx: Context) {
        release()
        modelFile(ctx).delete()
        File(modelFile(ctx).parentFile, pickModel(ctx).file + ".part").delete()
    }

    private fun isGguf(f: File): Boolean = f.isFile && f.length() > 500_000_000L &&
        f.inputStream().use { s -> ByteArray(4).also { s.read(it) }.contentEquals("GGUF".toByteArray()) }

    private fun download(url: String, part: File, onProgress: (Long, Long) -> Unit) {
        var cur = url
        var conn: HttpURLConnection? = null
        val have = if (part.isFile) part.length() else 0L
        for (hop in 0..5) {
            conn = (URL(cur).openConnection() as HttpURLConnection).apply {
                instanceFollowRedirects = false
                connectTimeout = 15_000
                readTimeout = 30_000
                setRequestProperty("User-Agent", "wipi-translate")
                if (have > 0) setRequestProperty("Range", "bytes=$have-")
            }
            val code = conn.responseCode
            if (code in 300..399) {
                cur = URL(URL(cur), conn.getHeaderField("Location") ?: error("redirect without Location")).toString()
                conn.disconnect()
                continue
            }
            break
        }
        val c = conn ?: error("no connection")
        val code = c.responseCode
        if (code == 416 && have > 0) return // 上次其实已经下完，交给调用方校验文件头
        if (code != 200 && code != 206) error("HTTP $code")
        // 服务器忽略 Range 返回整个文件（200）时，跳过已有部分接着写，而不是清空重来
        val skip = if (code == 200) have else 0L
        val start = have
        val total = c.contentLengthLong.let { if (it <= 0) -1L else if (code == 206) it + have else it }
        FileOutputStream(part, have > 0).use { os ->
            c.inputStream.use { ins ->
                var left = skip
                val drop = ByteArray(256 * 1024)
                while (left > 0) {
                    val n = ins.read(drop, 0, minOf(left, drop.size.toLong()).toInt())
                    if (n < 0) error("server file is shorter than the partial download")
                    left -= n
                    onProgress(skip - left, total)
                }
                val buf = ByteArray(256 * 1024)
                var done = start
                var lastReport = 0L
                while (true) {
                    val n = ins.read(buf)
                    if (n < 0) break
                    os.write(buf, 0, n)
                    done += n
                    val now = System.currentTimeMillis()
                    if (now - lastReport > 500) {
                        onProgress(done, total)
                        lastReport = now
                    }
                }
                onProgress(done, total)
                if (total > 0 && done != total) error("incomplete download ($done/$total)")
            }
        }
    }
}

// 日志：每次玩游戏在 SD 卡 WIPI Emulator/log/ 写一份文件（设备信息、设置、关键事件、本次运行的 logcat）。
// 崩溃（Java 异常）单独写 *-crash.log；系统杀进程（原生崩溃、内存不足、无响应）下次启动时写 *-lastexit.log（Android 11+），
// 同时把崩溃信息（系统给的 tombstone 文字、崩溃前最后的 logcat）补写进那一局没写完的游戏日志里。
// 保存日志可以在设置里关掉；没有存储权限时什么也不写。

package com.parkjeongseop.wipi

import android.app.ActivityManager
import android.app.ApplicationExitInfo
import android.content.Context
import android.os.Build
import android.util.Log
import java.io.File
import java.io.PrintWriter
import java.io.StringWriter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.concurrent.TimeUnit

object AppLog {
    private const val TAG = "WipiHost"
    private const val MAX_FILES = 40
    private const val MAX_TOTAL_BYTES = 10L * 1024 * 1024 // 日志总容量上限：超过就从最旧的文件开始删
    private const val MAX_LOGCAT_LINES = 4000

    private var appContext: Context? = null
    private var sessionFile: File? = null
    private var sessionStartMs = 0L

    fun init(context: Context) {
        val app = context.applicationContext
        appContext = app
        val previous = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, error ->
            try {
                writeCrash(thread, error)
            } catch (e: Throwable) {
                // 崩溃处理里不能再出错
            }
            previous?.uncaughtException(thread, error)
        }
        try {
            logPreviousExit(app)
        } catch (e: Throwable) {
            Log.w(TAG, "previous exit check failed", e)
        }
    }

    private fun stamp(): String = SimpleDateFormat("yyyyMMdd-HHmmss", Locale.US).format(Date())

    private fun clock(): String = SimpleDateFormat("HH:mm:ss.SSS", Locale.US).format(Date())

    private fun enabled(context: Context): Boolean =
        context.getSharedPreferences("settings", Context.MODE_PRIVATE).getBoolean("saveLog", true)

    private fun diagEnabled(context: Context): Boolean =
        context.getSharedPreferences("settings", Context.MODE_PRIVATE).getBoolean("translateDiag", true)

    /**
     * 游戏之外的事件（导入/导出译文、游戏库同步等）以前没有会话日志、直接被丢掉，现在写进 log/events.log。
     * 单个文件超过 512KB 就改名成 events-old.log（再旧的覆盖掉）；它们和别的日志一起受总容量 10MB 的清理约束。
     */
    private var writingEvent = false

    private fun writeEvent(text: String) {
        val context = appContext ?: return
        // logDirOrNull → ensureDirs 自己也可能写日志，防止递归
        if (writingEvent) return
        writingEvent = true
        try {
            val dir = logDirOrNull(context) ?: return
            val file = File(dir, "events.log")
            if (file.length() > 512 * 1024) {
                val old = File(dir, "events-old.log")
                old.delete()
                file.renameTo(old)
            }
            file.appendText(text)
        } finally {
            writingEvent = false
        }
    }

    private fun logDirOrNull(context: Context): File? =
        if (enabled(context) && SharedFiles.ensureDirs(context)) SharedFiles.logDir() else null

    private fun header(context: Context): String {
        val memory = ActivityManager.MemoryInfo()
        (context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager)?.getMemoryInfo(memory)
        return buildString {
            append("App: ${context.packageName} ${BuildConfig.VERSION_NAME}\n")
            append("Build: ${BuildConfig.BUILD_ID}\n")
            append("Android: ${Build.VERSION.RELEASE} (API ${Build.VERSION.SDK_INT})\n")
            append("Device: ${Build.MANUFACTURER} ${Build.MODEL}, ABI ${Build.SUPPORTED_ABIS.joinToString()}\n")
            append("Memory: total ${memory.totalMem / 1048576} MB, available ${memory.availMem / 1048576} MB, app heap limit ${Runtime.getRuntime().maxMemory() / 1048576} MB\n")
            append("Locale: ${Locale.getDefault()}\n")
            append("Time: ${SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date())}\n")
        }
    }

    private fun stackText(error: Throwable): String {
        val writer = StringWriter()
        error.printStackTrace(PrintWriter(writer))
        return writer.toString()
    }

    /** 开始一局游戏的日志。details 是游戏、设置等描述行（不要放密钥）。 */
    fun startSession(title: String, details: List<String>) {
        val context = appContext ?: return
        sessionFile = null
        try {
            val dir = logDirOrNull(context) ?: return
            prune(dir)
            sessionStartMs = System.currentTimeMillis()
            val file = File(dir, stamp() + "-" + SharedFiles.safeName(title) + ".log")
            file.writeText(header(context) + details.joinToString("\n", postfix = "\n") + "\n")
            sessionFile = file
            // 记下这局没结束：进程被原生崩溃杀掉时，下次启动能找到这份日志补写原因
            context.getSharedPreferences("applog", Context.MODE_PRIVATE).edit()
                .putString("openSession", file.name).putLong("openSessionStart", sessionStartMs).apply()
        } catch (e: Exception) {
            Log.w(TAG, "startSession failed", e)
        }
    }

    fun i(message: String) = line('I', message, null)

    fun w(message: String) = line('W', message, null)

    fun e(message: String, error: Throwable? = null) = line('E', message, error)

    private fun line(level: Char, message: String, error: Throwable?) {
        when (level) {
            'E' -> Log.e(TAG, message, error)
            'W' -> Log.w(TAG, message)
            else -> Log.i(TAG, message)
        }
        val text = "[" + clock() + "] " + level + " " + message + "\n" + (error?.let { stackText(it) } ?: "")
        try {
            val file = sessionFile
            if (file != null) file.appendText(text) else writeEvent(text)
        } catch (ex: Exception) {
            // 写日志失败不影响游戏
        }
    }

    /** 结束本局日志：追加这一局的 logcat（含原生层的日志） */
    fun endSession(reason: String) {
        val file = sessionFile ?: return
        sessionFile = null
        val since = sessionStartMs
        appContext?.getSharedPreferences("applog", Context.MODE_PRIVATE)?.edit()?.remove("openSession")?.apply()
        try {
            file.appendText("[" + clock() + "] END: " + reason + "\n")
            // 翻译诊断：译文库条目数 + 游戏画出的文字是否命中（设置里的「翻译诊断日志」开关）
            try {
                val ctx = appContext
                if (ctx != null && diagEnabled(ctx)) {
                    val diag = WipiNative.nativeTranslateDiag()
                    if (diag.isNotBlank()) file.appendText("\n----- translate diag -----\n" + diag)
                }
            } catch (e: Throwable) {
                // 原生库没加载等情况：忽略
            }
            // 音频诊断：输出流配置、流错误、游戏放过的序列、渲染速度（排查「有电平但没声音」）
            try {
                val audio = WipiNative.nativeAudioDiag()
                if (audio.isNotBlank()) file.appendText("\n----- audio diag -----\n" + audio)
            } catch (e: Throwable) {
                // 原生库没加载等情况：忽略
            }
            val worker = Thread {
                try {
                    val lines = logcatSince(since)
                    if (lines.isNotEmpty()) file.appendText("\n----- logcat -----\n" + lines.joinToString("\n") + "\n")
                } catch (e: Throwable) {
                    // 忽略
                }
            }
            worker.start()
            worker.join(2500)
        } catch (e: Exception) {
            Log.w(TAG, "endSession failed", e)
        }
    }

    private fun writeCrash(thread: Thread, error: Throwable) {
        val context = appContext ?: return
        val dir = logDirOrNull(context) ?: return
        val file = File(dir, stamp() + "-crash.log")
        val text = StringBuilder(header(context))
        text.append("Thread: ").append(thread.name).append("\n")
        sessionFile?.let { text.append("Session log: ").append(it.name).append("\n") }
        text.append("\n").append(stackText(error))
        val tail = logcatSince(if (sessionStartMs > 0) sessionStartMs else System.currentTimeMillis() - 60_000)
        if (tail.isNotEmpty()) text.append("\n----- logcat -----\n").append(tail.joinToString("\n")).append("\n")
        file.writeText(text.toString())
        sessionFile?.appendText("[" + clock() + "] CRASH: " + error + " (see " + file.name + ")\n")
    }

    /** 上次进程是被系统杀掉的（原生崩溃、内存不足、无响应等）时，记一份说明 */
    private fun logPreviousExit(context: Context) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val manager = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager ?: return
        val info = manager.getHistoricalProcessExitReasons(context.packageName, 0, 1).firstOrNull() ?: return
        val prefs = context.getSharedPreferences("applog", Context.MODE_PRIVATE)
        if (info.timestamp <= prefs.getLong("lastExitTs", 0L)) return
        val interesting = setOf(
            ApplicationExitInfo.REASON_CRASH,
            ApplicationExitInfo.REASON_CRASH_NATIVE,
            ApplicationExitInfo.REASON_ANR,
            ApplicationExitInfo.REASON_LOW_MEMORY,
            ApplicationExitInfo.REASON_SIGNALED,
            ApplicationExitInfo.REASON_INITIALIZATION_FAILURE,
            ApplicationExitInfo.REASON_EXCESSIVE_RESOURCE_USAGE,
        )
        if (info.reason !in interesting) {
            prefs.edit().putLong("lastExitTs", info.timestamp).apply()
            return
        }
        val dir = logDirOrNull(context) ?: return // 暂时没有权限：下次再记
        val reason = when (info.reason) {
            ApplicationExitInfo.REASON_CRASH -> "CRASH (Java exception)"
            ApplicationExitInfo.REASON_CRASH_NATIVE -> "CRASH_NATIVE (native crash, e.g. a Rust panic or SIGSEGV)"
            ApplicationExitInfo.REASON_ANR -> "ANR (app not responding)"
            ApplicationExitInfo.REASON_LOW_MEMORY -> "LOW_MEMORY (killed by the system to free memory)"
            ApplicationExitInfo.REASON_SIGNALED -> "SIGNALED (killed by a signal)"
            ApplicationExitInfo.REASON_INITIALIZATION_FAILURE -> "INITIALIZATION_FAILURE"
            else -> "EXCESSIVE_RESOURCE_USAGE"
        }
        val exitTime = SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date(info.timestamp))
        val summary = buildString {
            append("Previous process exit: $reason\n")
            append("Exit time: $exitTime (pid ${info.pid})\n")
            append("Description: ${info.description}\nStatus: ${info.status}\nImportance: ${info.importance}\n")
            append("PSS: ${info.pss} KB, RSS: ${info.rss} KB\n")
        }
        // 系统给的崩溃现场（原生崩溃是 tombstone，ANR 是线程堆栈），只取其中的可读文字
        val trace = try {
            info.traceInputStream?.use { readableStrings(readLimited(it, 2_000_000)) } ?: emptyList()
        } catch (e: Throwable) {
            emptyList()
        }
        // 崩溃前最后的 logcat（只要上个进程的行）
        val tail = try {
            logcatTail(info.pid)
        } catch (e: Throwable) {
            emptyList()
        }
        val detail = buildString {
            if (trace.isNotEmpty()) append("\n----- system trace (readable strings) -----\n").append(trace.joinToString("\n")).append("\n")
            if (tail.isNotEmpty()) append("\n----- last logcat of the crashed process -----\n").append(tail.joinToString("\n")).append("\n")
        }

        // 那一局的游戏日志没有「END」就被杀了：把原因补写进去，不然那份日志到半截就没了
        val openName = prefs.getString("openSession", null)
        var linked = ""
        if (openName != null) {
            val session = File(dir, openName)
            // 这份日志已经有 END 或 CRASH 行就不重复补；很久以前的残留记录（和这次退出对不上）也不管
            val fresh = session.isFile && Math.abs(info.timestamp - session.lastModified()) < 10 * 60_000L
            val done = fresh && session.readText().let { it.contains("] END:") || it.contains("] CRASH:") }
            if (fresh && !done) {
                try {
                    session.appendText("\n[" + exitTime + "] PROCESS KILLED (no END line): " + reason + "\n" + summary + detail)
                    linked = "Interrupted game log: $openName (the crash details were appended to it)\n"
                } catch (e: Exception) {
                    // 忽略
                }
            }
            prefs.edit().remove("openSession").apply()
        }

        val file = File(dir, stamp() + "-lastexit.log")
        file.writeText(header(context) + "\n" + summary + linked + detail)
        prefs.edit().putLong("lastExitTs", info.timestamp).apply()
    }

    private fun readLimited(input: java.io.InputStream, limit: Int): ByteArray {
        val out = java.io.ByteArrayOutputStream()
        val buf = ByteArray(8192)
        while (out.size() < limit) {
            val n = input.read(buf)
            if (n < 0) break
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }

    private val ansi = Regex("\u001B\\[[0-9;]*m")

    /** 二进制数据里连续 4 个以上的可打印字符（tombstone 是 protobuf，里面的信号、abort 信息、函数名都是明文） */
    private fun readableStrings(bytes: ByteArray): List<String> {
        val out = ArrayList<String>()
        val cur = StringBuilder()
        fun flush() {
            if (cur.length >= 4) out.add(cur.toString())
            cur.setLength(0)
        }
        for (b in bytes) {
            val c = b.toInt() and 0xFF
            if (c in 32..126) cur.append(c.toChar()) else flush()
            if (out.size >= 400) break
        }
        flush()
        return out.take(400)
    }

    /** logcat 里属于 pid 的最后几百行（logcat 缓冲区里还留着上个进程的日志） */
    private fun logcatTail(pid: Int): List<String> {
        val process = ProcessBuilder(listOf("logcat", "-d", "-v", "threadtime", "-t", "6000")).redirectErrorStream(true).start()
        val ring = ArrayDeque<String>()
        val pidText = pid.toString()
        process.inputStream.bufferedReader().forEachLine { raw ->
            val parts = raw.split(Regex(" +"), 6)
            if (parts.size >= 5 && parts[2] == pidText) {
                ring.addLast(cleanLogLine(raw))
                if (ring.size > 400) ring.removeFirst()
            }
        }
        process.waitFor(1, TimeUnit.SECONDS)
        process.destroy()
        return ring.toList()
    }

    /** 去掉 Rust tracing 的彩色转义码，日志才能直接读、直接搜 */
    private fun cleanLogLine(line: String): String = ansi.replace(line, "")

    /** 只留最近 MAX_FILES 个；再按总容量（MAX_TOTAL_BYTES）从最旧的开始删，最新的一份无论多大都保留 */
    private fun prune(dir: File) {
        val files = dir.listFiles { f -> f.isFile && f.name.endsWith(".log") } ?: return
        val newestFirst = files.sortedByDescending { it.lastModified() }
        var total = 0L
        newestFirst.forEachIndexed { index, f ->
            total += f.length()
            if (index >= MAX_FILES || (index > 0 && total > MAX_TOTAL_BYTES)) f.delete()
        }
    }

    /** 本进程自 sinceMs 以来的 logcat（应用只能读到自己的日志） */
    private fun logcatSince(sinceMs: Long): List<String> {
        val since = SimpleDateFormat("MM-dd HH:mm:ss.SSS", Locale.US).format(Date(sinceMs))
        val commands = listOf(
            listOf("logcat", "-d", "-v", "threadtime", "-T", since),
            listOf("logcat", "-d", "-v", "threadtime", "-t", "1500"),
        )
        for (command in commands) {
            try {
                val process = ProcessBuilder(command).redirectErrorStream(true).start()
                val ring = ArrayDeque<String>()
                process.inputStream.bufferedReader().forEachLine {
                    ring.addLast(cleanLogLine(it))
                    if (ring.size > MAX_LOGCAT_LINES) ring.removeFirst()
                }
                process.waitFor(1, TimeUnit.SECONDS)
                val ok = !process.isAlive && process.exitValue() == 0
                process.destroy()
                if (ok && ring.isNotEmpty()) return ring.toList()
            } catch (e: Exception) {
                // 换下一个命令
            }
        }
        return emptyList()
    }
}

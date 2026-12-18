// 日志：每次玩游戏在 SD 卡 WIPI Emulator/log/ 写一份文件（设备信息、设置、关键事件、本次运行的 logcat）。
// 崩溃（Java 异常）单独写 *-crash.log；系统杀进程（原生崩溃、内存不足、无响应）下次启动时写 *-lastexit.log（Android 11+）。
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

    private fun logDirOrNull(context: Context): File? =
        if (enabled(context) && SharedFiles.ensureDirs(context)) SharedFiles.logDir() else null

    private fun header(context: Context): String {
        val memory = ActivityManager.MemoryInfo()
        (context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager)?.getMemoryInfo(memory)
        return buildString {
            append("App: ${context.packageName} ${BuildConfig.VERSION_NAME}\n")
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
        val file = sessionFile ?: return
        try {
            file.appendText("[" + clock() + "] " + level + " " + message + "\n" + (error?.let { stackText(it) } ?: ""))
        } catch (ex: Exception) {
            // 写日志失败不影响游戏
        }
    }

    /** 结束本局日志：追加这一局的 logcat（含原生层的日志） */
    fun endSession(reason: String) {
        val file = sessionFile ?: return
        sessionFile = null
        val since = sessionStartMs
        try {
            file.appendText("[" + clock() + "] END: " + reason + "\n")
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
        val file = File(dir, stamp() + "-lastexit.log")
        file.writeText(
            header(context) +
                "\nPrevious process exit: $reason\n" +
                "Exit time: ${SimpleDateFormat("yyyy-MM-dd HH:mm:ss", Locale.US).format(Date(info.timestamp))}\n" +
                "Description: ${info.description}\nStatus: ${info.status}\nImportance: ${info.importance}\n" +
                "PSS: ${info.pss} KB, RSS: ${info.rss} KB\n",
        )
        prefs.edit().putLong("lastExitTs", info.timestamp).apply()
    }

    private fun prune(dir: File) {
        val files = dir.listFiles { f -> f.isFile && f.name.endsWith(".log") } ?: return
        files.sortedByDescending { it.lastModified() }.drop(MAX_FILES).forEach { it.delete() }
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
                    ring.addLast(it)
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

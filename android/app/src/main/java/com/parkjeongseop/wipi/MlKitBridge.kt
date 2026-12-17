// 本机离线翻译（Google ML Kit On-Device Translation）。
// Rust 的翻译线程通过 JNI 调用 MlKitBridge.translate；语言包缺失时返回 null，由 Rust 侧自动换下一个引擎。
// 注意：ML Kit 的模型只做「某语言 ↔ 英语」，韩→中实际是 韩→英→中（Google 官方说明），质量适合“随意、简单”的翻译。

package com.parkjeongseop.wipi

import android.app.NotificationChannel
import android.app.NotificationManager
import android.content.Context
import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.app.NotificationCompat
import com.google.mlkit.common.model.RemoteModelManager
import com.google.mlkit.nl.translate.TranslateRemoteModel
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.nl.translate.TranslateLanguage
import com.google.mlkit.nl.translate.Translation
import com.google.mlkit.nl.translate.Translator
import com.google.mlkit.nl.translate.TranslatorOptions
import com.google.mlkit.common.model.DownloadConditions
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

enum class MlDl { Unknown, Idle, Downloading, Ready, Failed }

object MlKitBridge {
    // ── 下载状态：放在全局，退出设置页再回来仍然看得到；同时发状态栏通知 ──
    var dlState by mutableStateOf(MlDl.Unknown)
        private set
    var dlDetail by mutableStateOf("")
        private set
    private var appCtx: Context? = null
    private const val CH = "mlkit_download"
    private const val NID = 7001

    fun init(context: Context) {
        appCtx = context.applicationContext
    }

    private fun notify(title: String, text: String, ongoing: Boolean) {
        val c = appCtx ?: return
        try {
            val nm = c.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            if (Build.VERSION.SDK_INT >= 26) nm.createNotificationChannel(NotificationChannel(CH, "Translation language packs", NotificationManager.IMPORTANCE_LOW))
            val b = NotificationCompat.Builder(c, CH)
                .setSmallIcon(if (ongoing) android.R.drawable.stat_sys_download else android.R.drawable.stat_sys_download_done)
                .setContentTitle(title).setContentText(text)
                .setOngoing(ongoing).setOnlyAlertOnce(true).setAutoCancel(!ongoing)
            if (ongoing) b.setProgress(0, 0, true) // ML Kit 不提供下载百分比，只能显示“进行中”
            nm.notify(NID, b.build())
        } catch (_: Exception) {
            // 没有通知权限就算了，界面里仍有状态
        }
    }

    private fun models(target: String): List<Pair<String, TranslateRemoteModel>>? {
        val tgt = mlLang(target) ?: return null
        return listOf(
            "Korean" to TranslateRemoteModel.Builder(TranslateLanguage.KOREAN).build(),
            target to TranslateRemoteModel.Builder(tgt).build(),
        )
    }

    /** 查磁盘上的真实状态（不只看内存标记，重启 App 后也准确）。页面打开时调用。 */
    fun refresh(target: String) {
        if (dlState == MlDl.Downloading) return
        val ms = models(target)
        if (ms == null) { dlState = MlDl.Idle; return }
        Thread {
            try {
                val mgr = RemoteModelManager.getInstance()
                val ok = ms.all { Tasks.await(mgr.isModelDownloaded(it.second), 10, TimeUnit.SECONDS) }
                if (ok) ready.add("${TranslateLanguage.KOREAN}>${mlLang(target)}")
                if (dlState != MlDl.Downloading) dlState = if (ok) MlDl.Ready else MlDl.Idle
            } catch (_: Exception) {
                if (dlState != MlDl.Downloading) dlState = MlDl.Idle
            }
        }.start()
    }
    private val translators = ConcurrentHashMap<String, Translator>()
    private val ready = ConcurrentHashMap.newKeySet<String>()

    /** 设备上有没有 Google Play 服务（ML Kit 下载语言包要用）。只做粗略判断，真正能不能用以翻译结果为准。 */
    fun hasPlayServices(context: Context): Boolean = try {
        context.packageManager.getPackageInfo("com.google.android.gms", 0)
        true
    } catch (_: Exception) {
        false
    }

    /**
     * 我们的目标语言代码 → ML Kit 语言代码。ML Kit 只有一种（简体）中文，而 App 里的 toTraditional 只是界面文案用的小字表，
     * 不够转整段游戏文本，所以繁体中文返回 null，让 Rust 侧改用在线翻译（谷歌能直接出繁体）。
     */
    private fun mlLang(code: String): String? = when (code) {
        "zh-CN" -> TranslateLanguage.CHINESE
        "zh-TW" -> null
        else -> TranslateLanguage.fromLanguageTag(code)
    }

    private fun isHangul(s: String) = s.any { it in '\uAC00'..'\uD7A3' || it in '\u1100'..'\u11FF' || it in '\u3130'..'\u318F' }

    private fun translator(src: String, tgt: String): Translator =
        translators.getOrPut("$src>$tgt") {
            Translation.getClient(TranslatorOptions.Builder().setSourceLanguage(src).setTargetLanguage(tgt).build())
        }

    /** 这对语言的模型是否已经就绪；没就绪就在后台开始下载（不阻塞），返回 false。 */
    private fun isReady(key: String, tr: Translator): Boolean {
        if (key in ready) return true
        return try {
            Tasks.await(tr.downloadModelIfNeeded(DownloadConditions.Builder().build()), 1500, TimeUnit.MILLISECONDS)
            ready.add(key)
            true
        } catch (_: Exception) {
            false // 超时＝仍在下载；失败＝没有 Play 服务/没网。下一批再试，期间 Rust 会用备用引擎
        }
    }

    /**
     * 由 Rust 翻译线程调用（JNI）。返回与 texts 等长的译文；语言包没就绪、语言不支持时返回 null。
     * 韩文句子按韩→目标语言翻；不含韩文的（英文等）按英→目标语言翻。
     */
    @JvmStatic
    fun translate(texts: Array<String>, target: String): Array<String>? {
        val tgt = mlLang(target) ?: return null
        val out = Array(texts.size) { "" }
        try {
            for ((i, text) in texts.withIndex()) {
                val src = if (isHangul(text)) TranslateLanguage.KOREAN else TranslateLanguage.ENGLISH
                if (src == tgt || text.isBlank()) {
                    out[i] = text
                    continue
                }
                val key = "$src>$tgt"
                val tr = translator(src, tgt)
                if (!isReady(key, tr)) return null
                val result = Tasks.await(tr.translate(text), 15, TimeUnit.SECONDS)
                out[i] = result
            }
        } catch (_: Exception) {
            return null
        }
        return out
    }

    /**
     * 阻塞地下载「韩语 → 目标语言」需要的语言包（每个约 30MB，韩语和目标语言各一个）。必须在后台线程调用。
     * 成功返回 null，失败返回错误说明（没有 Play 服务、没网、目标语言不支持…）。
     */
    fun prepareBlocking(target: String): String? {
        val ms = models(target) ?: return "unsupported language: $target"
        if (dlState == MlDl.Downloading) return "already downloading"
        dlState = MlDl.Downloading
        return try {
            val mgr = RemoteModelManager.getInstance()
            for ((i, m) in ms.withIndex()) {
                val label = "${i + 1}/${ms.size}"
                dlDetail = label
                notify("语言包下载中 / Downloading", "$label · ${m.first}", true)
                Tasks.await(mgr.download(m.second, DownloadConditions.Builder().build()), 10, TimeUnit.MINUTES)
            }
            ready.add("${TranslateLanguage.KOREAN}>${mlLang(target)}")
            dlState = MlDl.Ready
            notify("语言包已下载完成 / Language packs ready", "离线翻译可以使用了", false)
            null
        } catch (e: Exception) {
            val msg = e.message ?: e.javaClass.simpleName
            dlState = MlDl.Failed
            dlDetail = msg
            notify("语言包下载失败 / Download failed", msg, false)
            msg
        }
    }

    /** 同上，但在新线程里做；完成后回调 (成功?, 说明)。 */
    fun prepare(target: String, onDone: (Boolean, String) -> Unit) {
        Thread {
            val err = prepareBlocking(target)
            onDone(err == null, err ?: "ok")
        }.start()
    }

    /** 这对语言的模型是否已经下载好（只读缓存标记，不触发下载） */
    fun isPrepared(target: String): Boolean {
        val tgt = mlLang(target) ?: return false
        return "${TranslateLanguage.KOREAN}>$tgt" in ready
    }
}

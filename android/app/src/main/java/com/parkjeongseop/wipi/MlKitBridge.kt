// 本机离线翻译（Google ML Kit On-Device Translation）。
// Rust 的翻译线程通过 JNI 调用 MlKitBridge.translate；语言包缺失时返回 null，由 Rust 侧自动换下一个引擎。
// 注意：ML Kit 的模型只做「某语言 ↔ 英语」，韩→中实际是 韩→英→中（Google 官方说明），质量适合“随意、简单”的翻译。

package com.parkjeongseop.wipi

import android.content.Context
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.nl.translate.TranslateLanguage
import com.google.mlkit.nl.translate.Translation
import com.google.mlkit.nl.translate.Translator
import com.google.mlkit.nl.translate.TranslatorOptions
import com.google.mlkit.common.model.DownloadConditions
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit

object MlKitBridge {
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
        val tgt = mlLang(target) ?: return "unsupported language: $target"
        return try {
            val tr = translator(TranslateLanguage.KOREAN, tgt)
            Tasks.await(tr.downloadModelIfNeeded(DownloadConditions.Builder().build()), 10, TimeUnit.MINUTES)
            ready.add("${TranslateLanguage.KOREAN}>$tgt")
            null
        } catch (e: Exception) {
            e.message ?: e.javaClass.simpleName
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

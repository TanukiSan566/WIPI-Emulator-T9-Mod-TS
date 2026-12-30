// 游戏库里的译文标记：id → 语言代码列表

package com.parkjeongseop.wipi

import android.content.Context
import java.io.File
import java.util.Locale

object TranslationBadges {
    /** 在后台线程调用 */
    fun load(context: Context, settings: Settings, games: List<GameEntry>, names: Map<String, String>): Map<String, List<String>> {
        return try {
            val access = SharedFiles.hasAccess(context)
            val shared = if (access) SharedFiles.txtDir().listFiles().orEmpty().filter { it.isFile } else emptyList()
            val rules = if (access) GameProfiles.readRules() else emptyList()
            fun base(g: GameEntry) = SharedFiles.safeName(names[g.name] ?: g.name)
            val bases = games.groupingBy { base(it) }.eachCount()
            val out = HashMap<String, List<String>>()
            for (g in games) {
                val manual = settings.translation.badgeLanguage(g.id)
                val languages = if (manual != "auto") listOf(manual) else {
                    val keys = if ((bases[base(g)] ?: 0) > 1) setOf(base(g) + "-" + g.id.take(4))
                    else setOf(base(g), SharedFiles.safeName(g.name))
                    TranslationScan.languages(File(g.dataDir, "translate"), shared, keys, GameProfiles.translationFor(rules, g, names[g.name]))
                }
                if (languages.isNotEmpty()) out[g.id] = languages
            }
            out
        } catch (e: Exception) {
            AppLog.w("translation badges: $e")
            emptyMap()
        }
    }

    fun languageName(code: String): String {
        val chinese = LocalizedFiles.chinese()
        if (code == "zh-CN") return tr("中文", "Chinese")
        if (code == "zh-TW") return tr("繁体中文", "Chinese (Traditional)")
        val ui = if (chinese) Locale.SIMPLIFIED_CHINESE else Locale.ENGLISH
        return Locale.forLanguageTag(code).getDisplayLanguage(ui).ifEmpty { code }
    }

    fun label(languages: List<String>): String =
        tr("译文：", "Translation: ") + languages.joinToString(tr("、", ", ")) { languageName(it) }
}

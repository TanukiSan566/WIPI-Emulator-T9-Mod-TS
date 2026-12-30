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
                val cleared = settings.translation.cacheCleared(g.id)
                val found = run {
                    val keys = if ((bases[base(g)] ?: 0) > 1) setOf(base(g) + "-" + g.id.take(4))
                    else setOf(base(g), SharedFiles.safeName(g.name), base(g) + "-" + g.id.take(4))
                    TranslationScan.languages(File(g.dataDir, "translate"), shared, keys, GameProfiles.translationFor(rules, g, names[g.name]), cleared)
                }
                // 没有译文就没有标记；手动指定只改变显示的语言
                val languages = if (found.isNotEmpty() && manual != "auto") listOf(manual) else found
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

    /** 行高放不下两行时用的短标记 */
    fun shortLabel(languages: List<String>): String = languages.joinToString("/") { code ->
        if (!LocalizedFiles.chinese()) code.substringBefore('-').uppercase()
        else when (code) {
            "zh-CN" -> "中"
            "zh-TW" -> "繁"
            "en" -> "英"
            "ja" -> "日"
            else -> code.uppercase()
        }
    }

    /** 单个游戏现在的标记语言（翻译页上显示用） */
    fun current(context: Context, game: GameEntry): List<String> {
        val settings = Settings(context)
        val names = GameListExport.displayNames(settings)
        return load(context, settings, listOf(game), names)[game.id].orEmpty()
    }

    fun label(languages: List<String>): String =
        tr("译文：", "Translation: ") + languages.joinToString(tr("、", ", ")) { languageName(it) }
}

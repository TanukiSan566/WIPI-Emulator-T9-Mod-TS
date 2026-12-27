// 共享文件夹里随安装包生成的文件名：中文系统用中文名，其他语言用英文名。换了系统语言后自动改名。

package com.parkjeongseop.wipi

import android.content.Context
import java.io.File
import java.util.Locale

object LocalizedFiles {
    fun chinese(): Boolean = Locale.getDefault().language == "zh"

    /** 安装包自带的专属适配：资源目录名（中文） → 英文名 */
    private val PROFILE_NAMES = mapOf(
        "三国争霸2列王战记" to "Three Kingdoms Conquest 2",
        "创世纪战3第1章" to "War of Genesis 3 Episode 1",
        "红宝石" to "Red Stone",
        "阿尼玛" to "Anima",
        "어스토니시아ep3" to "Astonishia EP3",
    )

    /** 文件名后缀：中文 → 英文。长的在前，避免 "_导出原文.可疑" 被当成 "_导出原文" */
    private val KIND_NAMES = listOf(
        "原文+译文对比" to "Comparison",
        "导出原文.可疑" to "Source.suspect",
        "导出原文" to "Source",
        "导出译文" to "Exported",
        "待翻译" to "Untranslated",
        "待复查" to "Review",
        "译文" to "Translation",
    )

    fun profileName(asset: String): String = if (chinese()) asset else PROFILE_NAMES[asset] ?: asset

    fun kind(zhKind: String): String =
        if (chinese()) zhKind else KIND_NAMES.firstOrNull { it.first == zhKind }?.second ?: zhKind

    /** 用户的译文导入文件：优先当前语言的名字；用户自己建的文件夹可能还是另一种名字 */
    fun translationFile(dir: File): File {
        val names = listOf(kind("译文"), "译文", "Translation").map { File(dir, "${dir.name}_$it.txt") }
        return names.firstOrNull { it.isFile } ?: names.first()
    }

    fun guideName(): String = if (chinese()) "说明.txt" else "Guide.txt"

    /** 专属适配文件夹里的文件名换成当前语言；name 是去掉 "<文件夹名>_" 之后的部分 */
    private fun localizedRest(rest: String): String {
        for ((zh, en) in KIND_NAMES) {
            val from = if (chinese()) en else zh
            val to = if (chinese()) zh else en
            // 只认完整的后缀名（后面接 "." ），.bak 之类照样保留
            if (rest.startsWith("$from.")) return to + rest.substring(from.length)
        }
        return rest
    }

    /** 把自带游戏的文件夹和文件改成当前语言的名字。已经有同名文件时不覆盖；用户自己建的文件夹不动 */
    fun renameProfiles(root: File) {
        try {
            for ((zh, en) in PROFILE_NAMES) {
                if (zh == en) continue
                val old = File(root, if (chinese()) en else zh)
                if (!old.isDirectory) continue
                val dir = File(root, profileName(zh))
                if (!dir.isDirectory && !dir.mkdirs()) continue
                for (f in old.listFiles().orEmpty()) {
                    val prefix = old.name + "_"
                    val name = if (f.name.startsWith(prefix)) dir.name + "_" + localizedRest(f.name.substring(prefix.length)) else f.name
                    val dest = File(dir, name)
                    if (dest.exists() || !f.renameTo(dest)) AppLog.w("profile: ${f.name} not renamed")
                }
                if (old.listFiles().isNullOrEmpty()) old.delete()
                AppLog.i("profile: renamed ${old.name} -> ${dir.name}")
            }
        } catch (e: Exception) {
            AppLog.w("profile: rename failed: $e")
        }
    }

    /**
     * 自带的金手指：只有当另一种语言的那份还是原样（用户没改过）时，才换成当前语言的版本。
     * 不会凭空添加（用户删掉的不会又冒出来）。
     */
    fun swapBundledCheats(context: Context, dir: File) {
        try {
            val current = if (chinese()) "zh" else "en"
            val other = if (chinese()) "en" else "zh"
            val from = context.assets.list("Cheat/$other").orEmpty().singleOrNull() ?: return
            val to = context.assets.list("Cheat/$current").orEmpty().singleOrNull() ?: return
            val old = File(dir, from)
            val new = File(dir, to)
            if (!old.isFile || new.exists()) return
            val bundled = context.assets.open("Cheat/$other/$from").use { it.readBytes() }.toString(Charsets.UTF_8)
            if (old.readText().replace("\r\n", "\n") != bundled.replace("\r\n", "\n")) return
            context.assets.open("Cheat/$current/$to").use { input -> new.outputStream().use { input.copyTo(it) } }
            old.delete()
            AppLog.i("cheat: replaced $from with $to")
        } catch (e: Exception) {
            AppLog.w("cheat: swap failed: $e")
        }
    }
}

// 判断一个游戏已经有哪些语言的译文（游戏库里的 * 和「译文：中文」标记）。
// 本文件不依赖 Android，可单独用 JVM 编译测试。

package com.parkjeongseop.wipi

import java.io.File

object TranslationScan {
    private val CACHE = Regex("^([A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})?)\\.jsonl$")
    private val PLAIN = Regex("^translated\\.([A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})?)\\.txt$")
    private val SHARED_TAIL = Regex("^\\.([A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})?)(\\.numbered)?\\.txt$")
    private val NUMBERED = Regex("^\\s*[0０]\\s*[.．。][0-9０-９ ]+[=＝](.*)$")

    /** 有没有至少一行真正的译文：空行、# 注释、只有编号没有内容的 "0.0001=" 都不算 */
    fun hasText(file: File): Boolean = try {
        file.isFile && file.useLines { lines ->
            lines.any { raw ->
                val line = raw.removePrefix("\uFEFF").trim()
                if (line.isEmpty() || line.startsWith("#")) false
                else NUMBERED.matchEntire(line)?.let { it.groupValues[1].isNotBlank() } ?: true
            }
        }
    } catch (e: Exception) {
        false
    }

    /**
     * @param translateDir 游戏的 data/translate
     * @param shared 共享文件夹 txt/ 里的全部文件
     * @param keys 这个游戏在 txt/ 里可能用的文件名（不含扩展名）
     * @param profile 专属适配文件夹里的译文文件（简体中文），没有则为 null
     * @param cacheOnly 用户清空过译文缓存：只认缓存里实际有的译文，不看磁盘上留下的译文文件
     */
    fun languages(translateDir: File, shared: List<File>, keys: Set<String>, profile: File?, cacheOnly: Boolean = false): List<String> {
        val out = sortedSetOf<String>()
        for (f in translateDir.listFiles().orEmpty()) {
            val cache = CACHE.matchEntire(f.name)
            if (cache != null && f.length() > 0) out.add(cache.groupValues[1])
            val plain = PLAIN.matchEntire(f.name)
            if (!cacheOnly && plain != null && hasText(f)) out.add(plain.groupValues[1])
        }
        for (f in if (cacheOnly) emptyList() else shared) {
            for (key in keys) {
                if (!f.name.startsWith(key)) continue
                val lang = SHARED_TAIL.matchEntire(f.name.substring(key.length))?.groupValues?.get(1) ?: continue
                if (hasText(f)) out.add(lang)
            }
        }
        if (!cacheOnly && profile != null && hasText(profile)) out.add("zh-CN")
        out.remove("ko") // 韩语是原文
        return out.toList()
    }
}

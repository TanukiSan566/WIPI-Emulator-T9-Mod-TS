// 导出存档：游戏的存档（data/db 记录库 + data/fs 文件）复制到 共享文件夹/save/<译名> (<原名>) (SAVE)/
// 本文件不依赖 Android，可单独用 JVM 编译测试。

package com.parkjeongseop.wipi

import java.io.File

object SaveExport {
    /** data/ 下属于游戏存档的目录；translate/ 等不算存档 */
    private val SAVE_DIRS = listOf("db", "fs")
    private val UNSAFE = Regex("[\\\\/:*?\"<>|\\p{Cntrl}]")

    /** 每个名字最多 38 个字：两个韩文名加起来也不超过文件名的 255 字节上限 */
    private fun part(name: String) = name.replace(UNSAFE, "_").trim().trim('.').take(38).trim().ifEmpty { "game" }

    /** 没有译名（或译名和原名相同）时只用原名。[idSuffix] 用来区分重名游戏 */
    fun folderName(original: String, translated: String?, idSuffix: String? = null): String {
        val names = if (translated.isNullOrBlank() || translated == original) part(original)
        else "${part(translated)} (${part(original)})"
        return names + (idSuffix?.let { " [$it]" } ?: "") + " (SAVE)"
    }

    /**
     * 返回复制的文件数；0 表示还没有存档（此时不动已经导出过的内容）。
     * 同名文件夹已经存在时改名为 "<名字>.previous"（只留最近一份），不直接删除。
     * 先复制到临时文件夹，全部成功才换上去。失败时抛异常。
     */
    fun export(dataDir: File, saveRoot: File, folder: String): Int {
        val sources = SAVE_DIRS.map { File(dataDir, it) }.filter { d -> d.walk().any { it.isFile } }
        if (sources.isEmpty()) return 0
        val temp = File(saveRoot, "$folder.tmp")
        temp.deleteRecursively()
        check(temp.mkdirs()) { "cannot create ${temp.path}" }
        var count = 0
        try {
            for (source in sources) {
                for (file in source.walk().filter { it.isFile }) {
                    file.copyTo(File(temp, file.relativeTo(dataDir).path))
                    count++
                }
            }
            val dest = File(saveRoot, folder)
            if (dest.exists()) {
                val previous = File(saveRoot, "$folder.previous")
                previous.deleteRecursively()
                check(dest.renameTo(previous)) { "cannot keep the previous export" }
            }
            check(temp.renameTo(dest)) { "cannot rename ${temp.name}" }
        } finally {
            temp.deleteRecursively()
        }
        return count
    }
}

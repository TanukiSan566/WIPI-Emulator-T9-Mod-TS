// 游戏列表导出：<SD卡>/WIPI Emulator/ 里的两个文件
//   Game list_KR.txt   原名，每行「编号=游戏名」，如 0.00001=아니마
//   Game list_CN.txt   译名，同样的编号（CN 随游戏名语言变：CN/TW/EN/JP…，默认跟随系统语言），如 0.00001=阿尼玛
// 对应关系只看编号，不看行号：排序、增删、改行顺序都不会错位。
// 编号一旦分配就固定，只增不减（删掉的游戏条目保留，重新导入时译名还在）；译名由用户自己填，程序不做机器翻译。
// 游戏库里某个游戏有译名时优先显示译名；光标停留 3 秒后名字滚动，并显示「译名 (原名)」。

package com.parkjeongseop.wipi

import android.content.Context
import java.io.File

object GameListExport {
    private const val BASE = "Game list"
    private val lock = Any()

    /** 语言代码 → 文件名后缀 */
    fun suffix(target: String): String = when (target) {
        "zh-CN" -> "CN"
        "zh-TW" -> "TW"
        "ja" -> "JP"
        "ko" -> "KR"
        "en" -> "EN"
        else -> target.uppercase().replace(Regex("[^A-Z0-9]"), "_")
    }

    fun originalFile(): File = File(SharedFiles.root(), "${BASE}_KR.txt")

    fun translatedFile(target: String): File = File(SharedFiles.root(), "${BASE}_${suffix(target)}.txt")

    /** 5 位小数的编号：1 → 0.00001 */
    private fun key(n: Int) = "0." + n.toString().padStart(5, '0')

    private fun keyNumber(k: String): Int? =
        if (k.startsWith("0.")) k.substring(2).toIntOrNull() else null

    private fun oneLine(s: String) = s.replace(Regex("[\\r\\n]+"), " ").trim()

    /** 读「编号=文字」文件，按文件顺序返回（保持编号字符串原样）；# 开头的是注释 */
    private fun read(file: File): List<Pair<String, String>> {
        if (!file.isFile) return emptyList()
        return file.readLines().mapIndexedNotNull { i, raw ->
            val line = if (i == 0) raw.removePrefix("\uFEFF") else raw
            if (line.isBlank() || line.startsWith("#")) return@mapIndexedNotNull null
            val eq = line.indexOf('=')
            if (eq <= 0) null else line.substring(0, eq).trim() to line.substring(eq + 1).trim()
        }
    }

    /** 在后台线程调用。没开「保存原文」、没有存储权限时什么都不做。 */
    fun sync(context: Context, settings: Settings, games: List<GameEntry>) {
        if (!settings.saveTxt) return
        if (!SharedFiles.ensureDirs(context)) return
        synchronized(lock) {
            try {
                write(settings.resolvedListLanguage(), games)
            } catch (e: Exception) {
                AppLog.e("game list: sync failed", e)
            }
        }
    }

    private fun write(target: String, games: List<GameEntry>) {
        // 旧版本生成的「Game list.txt」是机器翻译的，译名不可用，直接清掉
        File(SharedFiles.root(), "$BASE.txt").let { if (it.isFile) it.delete() }

        val orig = read(originalFile()).toMutableList()
        val known = orig.map { it.second }.toHashSet()
        var next = (orig.mapNotNull { keyNumber(it.first) }.maxOrNull() ?: 0) + 1

        // 新游戏：按名字排序后接在最后，分配新编号
        val fresh = games.map { oneLine(it.name) }.filter { it.isNotEmpty() && it !in known }.distinct()
            .sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it })
        for (n in fresh) orig.add(key(next++) to n)

        val origText = buildString {
            append("# WIPI Emulator game list (original names). Format: number=name\n")
            append("# The number is the ID. Translations in the other file are matched by number, not by line.\n")
            for ((k, v) in orig) append(k).append('=').append(v).append('\n')
        }
        val of = originalFile()
        if (!of.isFile || of.readText() != origText) of.writeText(origText)

        // 韩语就是原名：Game list_KR.txt 本身，不另写译名文件
        if (target == "ko") return

        // 译文文件：保留已有译名（包括用户手改的），为每个编号补一行；译文文件里多出的编号也原样保留
        val tf = translatedFile(target)
        val translated = LinkedHashMap<String, String>()
        for ((k, v) in read(tf)) translated[k] = v
        for ((k, _) in orig) if (k !in translated) translated[k] = ""
        val transText = buildString {
            append("# WIPI Emulator game list (translated names, ").append(suffix(target)).append("). Format: number=translated name\n")
            append("# Fill in the names after the = sign. An empty name means the original name is shown.\n")
            for ((k, v) in translated) append(k).append('=').append(v).append('\n')
        }
        if (!tf.isFile || tf.readText() != transText) tf.writeText(transText)
        AppLog.i("game list: ${orig.size} entries (+${fresh.size} new), ${translated.values.count { it.isNotEmpty() }} translated -> ${tf.name}")
    }

    /**
     * 这个游戏在所有语言的译名文件里填过的译名（不含原名）。txt 文件随译名改名时，用它找到旧名字的文件
     * （比如换了翻译语言，或者你把译名改了）。
     */
    fun translatedVariants(originalName: String): Set<String> {
        return try {
            synchronized(lock) {
                val orig = oneLine(originalName)
                val number = read(originalFile()).firstOrNull { it.second == orig }?.first ?: return emptySet()
                val out = LinkedHashSet<String>()
                val files = SharedFiles.root().listFiles { f ->
                    f.isFile && f.name.startsWith("${BASE}_") && f.name.endsWith(".txt") && f.name != originalFile().name
                } ?: emptyArray()
                for (f in files) {
                    read(f).firstOrNull { it.first == number }?.second?.let { if (it.isNotEmpty() && it != orig) out.add(it) }
                }
                out
            }
        } catch (e: Exception) {
            emptySet()
        }
    }

    /** 原名 → 译名（只含有译名的）。界面用它优先显示译名。读不到文件（没权限等）返回空表。 */
    fun displayNames(settings: Settings): Map<String, String> {
        return try {
            synchronized(lock) {
                val translated = read(translatedFile(settings.resolvedListLanguage())).toMap()
                val out = HashMap<String, String>()
                for ((k, name) in read(originalFile())) {
                    val t = translated[k].orEmpty()
                    if (t.isNotEmpty() && t != name) out[name] = t
                }
                out
            }
        } catch (e: Exception) {
            AppLog.w("game list: read failed: $e")
            emptyMap()
        }
    }
}

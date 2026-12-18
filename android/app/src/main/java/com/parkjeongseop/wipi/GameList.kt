// 游戏列表导出：<SD卡>/WIPI Emulator/Game list.txt
//   每行「原名 | 译名」，方便各国用户知道游戏库里有哪些游戏。
//   译名由本机离线翻译（ML Kit）生成；用户手改过的译名会保留，不会被覆盖。
//   游戏库变化（导入、删除、重命名）或启动 App 时在后台线程更新。

package com.parkjeongseop.wipi

import android.content.Context
import java.io.File

object GameListExport {
    const val FILE_NAME = "Game list.txt"

    private const val SEPARATOR = " | "
    private const val TARGET_PREFIX = "# target: "
    private val lock = Any()

    /** 去掉 (KTF) 这类运营商前缀，只翻译游戏名本身，翻完再把前缀放回去 */
    private val tagPrefix = Regex("^(\\s*[\\(\\[][^\\)\\]]*[\\)\\]])+")

    fun file(): File = File(SharedFiles.root(), FILE_NAME)

    /** 在后台线程调用（会读写文件，并可能调用 ML Kit 翻译）。没开「保存原文」、没有存储权限时什么都不做。 */
    fun sync(context: Context, settings: Settings, games: List<GameEntry>) {
        if (!settings.saveTxt) return
        if (!SharedFiles.ensureDirs(context)) return
        synchronized(lock) {
            try {
                write(settings, games)
            } catch (e: Exception) {
                AppLog.e("game list: sync failed", e)
            }
        }
    }

    private fun oneLine(s: String) = s.replace(Regex("[\\r\\n]+"), " ").trim()

    private fun write(settings: Settings, games: List<GameEntry>) {
        val target = settings.translation.target
        val names = games.map { oneLine(it.name) }.filter { it.isNotEmpty() }.distinct()
            .sortedWith(compareBy(String.CASE_INSENSITIVE_ORDER) { it })

        // 读出旧文件里已有的译名（只认同一目标语言的），手改过的译名因此保留
        val known = HashMap<String, String>()
        val out = file()
        if (out.isFile) {
            val lines = out.readLines().map { it.removePrefix("\uFEFF") }
            val oldTarget = lines.firstOrNull { it.startsWith(TARGET_PREFIX) }?.removePrefix(TARGET_PREFIX)?.trim()
            if (oldTarget == target) {
                for (line in lines) {
                    if (line.startsWith("#")) continue
                    val i = line.lastIndexOf(SEPARATOR.trim())
                    if (i < 0) continue
                    val original = line.substring(0, i).trim()
                    val translated = line.substring(i + 1).trim()
                    if (original.isNotEmpty() && translated.isNotEmpty()) known[original] = translated
                }
            }
        }

        // 还没有译名的：批量翻译（只在翻译引擎是本机离线 ML Kit 时；其他引擎留空，等用户自己填）
        val missing = names.filter { it !in known }
        if (missing.isNotEmpty() && settings.translation.engine == "mlkit") {
            val cores = missing.map { n -> tagPrefix.replace(n, "").trim().ifEmpty { n } }
            val result = try {
                MlKitBridge.translate(cores.toTypedArray(), target)
            } catch (e: Exception) {
                AppLog.w("game list: translate failed: $e")
                null
            }
            if (result != null && result.size == missing.size) {
                for ((i, n) in missing.withIndex()) {
                    val core = oneLine(result[i])
                    if (core.isEmpty()) continue
                    val prefix = tagPrefix.find(n)?.value?.trim().orEmpty()
                    known[n] = if (prefix.isEmpty()) core else "$prefix $core"
                }
            }
        }

        val text = buildString {
            append("# WIPI Emulator game list. Format: original name | translated name\n")
            append("# You can edit the translated names; your edits are kept.\n")
            append(TARGET_PREFIX).append(target).append('\n')
            for (n in names) {
                append(n).append(SEPARATOR).append(known[n].orEmpty()).append('\n')
            }
        }
        if (!out.isFile || out.readText() != text) out.writeText(text)
        AppLog.i("game list: ${names.size} games, ${names.count { known.containsKey(it) }} translated -> ${out.name}")
    }
}

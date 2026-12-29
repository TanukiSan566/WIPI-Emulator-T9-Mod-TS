package com.parkjeongseop.wipi

import android.content.Context
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import java.io.File
import kotlinx.coroutines.delay
import java.nio.ByteBuffer
import java.nio.charset.Charset
import java.nio.charset.CodingErrorAction
import java.util.zip.ZipFile

data class CheatDictOption(val value: String, val label: String)

sealed class CheatPresetParam(val key: String, val label: String, val defaultValue: String) {
    class NumberInput(
        key: String,
        label: String,
        defaultValue: String,
        val min: Long? = null,
        val max: Long? = null,
    ) : CheatPresetParam(key, label, defaultValue)

    class Select(
        key: String,
        label: String,
        defaultValue: String,
        val options: List<CheatDictOption>,
    ) : CheatPresetParam(key, label, defaultValue)
}

data class CheatPresetEntry(
    val id: String,
    val group: String,
    val name: String,
    val desc: String,
    val mode: String, // "toggle" or "once"
    val defaultOn: Boolean,
    val params: List<CheatPresetParam>,
    val ops: List<String>,
)

data class CheatPresetFile(
    val file: File?,
    val displayName: String,
    val title: String,
    val author: String,
    val desc: String,
    val entries: List<CheatPresetEntry>,
    val gameAliases: List<String>,
    val aidAliases: List<String>,
    val pidAliases: List<String>,
)

object CheatFileLocator {
    private const val PREFS_MAP = "cheat_preset_files"
    private const val README_NAME = "README_Cheat.txt"

    private val README_ZH = """
WIPI 模拟器 - 外部金手指预设文件夹 (Cheat/)

把游戏的作弊文件放到本目录即可，命名示例：
  恶魔猎人_Cheat.txt
  010100D5_Cheat.txt   （按 __adf__ 里的 AID 匹配）

也可以在文件头写：
  # game=恶魔猎人, 恶魔猎手, 데몬헌터, 010100D5
  # aid=010100D5
  # pid=PD007673
  # title=恶魔猎人 金手指
  # author=作者名
  # desc=说明文字

语法示例（可直接参考复制后修改成真实地址）：

# 可选字典：用于下拉选择自定义道具/装备
[dict:items]
1=小型生命药水
2=大型生命药水
3=小型魔法药水

[dict:equips]
0x100=铁剑
0x101=魔剑

[基础属性]

[[无限血量（锁满）]]
mode=toggle
desc=每帧把 HP 设为等于 MaxHP
copy4 [0x00100000]+0x10 = [0x00100000]+0x14

[[无限魔力（固定值）]]
mode=toggle
desc=也可以用特征码定位基址（仅开启时扫一次）
aob player = 12 34 ?? ?? 78 9A
w2 ${'$'}player+0x18 = 999

[[血量保底]]
mode=toggle
desc=HP 低于 100 时自动补到 100
min4 0x00123456 = 100

[道具与装备]

[[获取自定义道具]]
mode=once
desc=选择道具和数量后点执行
input=slot:槽位(0-19):0:0..19
select=item:道具:items:1
input=qty:数量:99:1..999
w2 0x00125000+{slot}*4 = {item}
w2 0x00125000+{slot}*4+2 = {qty}

[[发放自定义装备块]]
mode=once
desc=支持直接写入十六进制结构体
hex 0x00126000 = 01 01 63 00 FF 00

[[金币 +10000]]
mode=once
add4 0x00123480 = 10000

[[条件触发示例]]
mode=toggle
if w4 0x00123400 == 1 -> w4 0x00123456 = 9999

指令速查：
  w1 / w2 / w4 <地址> = <值>          写 1/2/4 字节整数（支持 0x 十六进制）
  hex <地址> = AA BB CC               写字节数组
  copy1 / copy2 / copy4 <目标> = <源> 把源地址值复制到目标地址
  min1 / min2 / min4 <地址> = <值>    低于值时补到该值
  max1 / max2 / max4 <地址> = <值>    高于值时限制到该值
  add1 / add2 / add4 <地址> = <增量>  当前值加减（支持负数）
  aob <变量名> = AA ?? BB [@序号] [+偏移]
  if w4 <地址> <==|!=|<|<=|>|>=> <值> -> <指令>
  指针链：[基址]+偏移  或  [[基址]+偏移1]+偏移2
  参数占位：{key}（支持 + - * 运算）
""".trimIndent() + "\n"

    private val README_EN = """
WIPI Emulator - external cheat presets (Cheat/)

Put a game's cheat file in this folder. File name examples:
  DemonHunter_Cheat.txt
  010100D5_Cheat.txt   (matched by the AID in __adf__)

Or add a header to the file:
  # game=DemonHunter, Demon Hunter, 데몬헌터, 010100D5
  # aid=010100D5
  # pid=PD007673
  # title=Demon Hunter Cheats
  # author=your name
  # desc=description

Syntax examples (copy and replace with real addresses):

# Optional dictionaries for drop-down item lists
[dict:items]
1=Small HP Potion
2=Large HP Potion
3=Small MP Potion

[dict:equips]
0x100=Iron Sword
0x101=Magic Sword

[Basic stats]

[[Infinite HP (keep full)]]
mode=toggle
desc=Sets HP to MaxHP every frame
copy4 [0x00100000]+0x10 = [0x00100000]+0x14

[[Infinite MP (fixed value)]]
mode=toggle
desc=A byte pattern can locate the base address (scanned once when enabled)
aob player = 12 34 ?? ?? 78 9A
w2 ${'$'}player+0x18 = 999

[[HP floor]]
mode=toggle
desc=Refills HP to 100 when below 100
min4 0x00123456 = 100

[Items and equipment]

[[Get a chosen item]]
mode=once
desc=Pick item and quantity, then run
input=slot:Slot (0-19):0:0..19
select=item:Item:items:1
input=qty:Quantity:99:1..999
w2 0x00125000+{slot}*4 = {item}
w2 0x00125000+{slot}*4+2 = {qty}

[[Write a custom equipment block]]
mode=once
desc=Writes a raw hex structure
hex 0x00126000 = 01 01 63 00 FF 00

[[Gold +10000]]
mode=once
add4 0x00123480 = 10000

[[Conditional example]]
mode=toggle
if w4 0x00123400 == 1 -> w4 0x00123456 = 9999

Command reference:
  w1 / w2 / w4 <addr> = <value>        write 1/2/4-byte integer (0x hex allowed)
  hex <addr> = AA BB CC              write bytes
  copy1 / copy2 / copy4 <dest> = <src>    copy value from src to dest
  min1 / min2 / min4 <addr> = <value>    raise to value if lower
  max1 / max2 / max4 <addr> = <value>    cap at value if higher
  add1 / add2 / add4 <addr> = <delta>    add to current value (may be negative)
  aob <name> = AA ?? BB [@index] [+offset]
  if w4 <addr> <==|!=|<|<=|>|>=> <value> -> <command>
  Pointer chains: [base]+off  or  [[base]+off1]+off2
  Placeholders: {key} (+ - * supported)
""".trimIndent() + "\n"

    private fun readmeText(): String = if (LocalizedFiles.chinese()) README_ZH else README_EN

    fun candidateDirs(): List<File> {
        val root = SharedFiles.root()
        return listOf(
            File(root, "Cheat"),
            File(root, "cheat"),
        )
    }

    fun ensureCheatDir(context: Context) {
        try {
            val dir = SharedFiles.cheatDir()
            if (!dir.exists()) dir.mkdirs()
            val readme = File(dir, README_NAME)
            if (dir.isDirectory && (!readme.exists() || readme.readText() != readmeText())) {
                readme.writeText(readmeText())
            }
            LocalizedFiles.swapBundledCheats(context, dir)
        } catch (e: Exception) {
            AppLog.w("cheat: ensureCheatDir failed: $e")
        }
    }

    fun listCheatFiles(): List<File> {
        val seen = LinkedHashSet<String>()
        val result = ArrayList<File>()
        for (dir in candidateDirs()) {
            if (!dir.isDirectory) continue
            val files = dir.listFiles() ?: continue
            for (f in files) {
                if (!f.isFile) continue
                val lower = f.name.lowercase()
                if (!lower.endsWith(".txt")) continue
                if (lower.startsWith("readme")) continue
                if (lower.endsWith(".example.txt") || lower.endsWith(".bak.txt")) continue
                if (seen.add(f.absolutePath)) {
                    result.add(f)
                }
            }
        }
        return result.sortedBy { it.name.lowercase() }
    }

    fun rememberManualFile(context: Context, gameId: String, file: File?) {
        context.getSharedPreferences(PREFS_MAP, Context.MODE_PRIVATE).edit {
            if (file == null) remove(gameId) else putString(gameId, file.absolutePath)
        }
    }

    fun manualFile(context: Context, gameId: String): File? {
        val path = context.getSharedPreferences(PREFS_MAP, Context.MODE_PRIVATE).getString(gameId, null) ?: return null
        return File(path).takeIf { it.isFile }
    }

    fun extractAdfIds(gameFile: File?): Pair<String?, String?> {
        if (gameFile == null || !gameFile.isFile) return null to null
        return try {
            ZipFile(gameFile).use { zip ->
                val adfEntry = zip.entries().asSequence().firstOrNull { entry ->
                    val n = entry.name.substringAfterLast('/')
                    n.equals("__adf__", ignoreCase = true)
                } ?: return null to null
                val bytes = zip.getInputStream(adfEntry).use { it.readBytes() }
                val text = String(bytes, Charsets.ISO_8859_1)
                var aid: String? = null
                var pid: String? = null
                for (raw in text.lines()) {
                    val line = raw.trim()
                    if (line.startsWith("AID:", ignoreCase = true)) {
                        aid = line.substringAfter(':').trim().takeIf { it.isNotEmpty() }
                    } else if (line.startsWith("PID:", ignoreCase = true)) {
                        pid = line.substringAfter(':').trim().takeIf { it.isNotEmpty() }
                    }
                }
                aid to pid
            }
        } catch (_: Exception) {
            null to null
        }
    }

    fun readTextSmart(file: File): String {
        val bytes = file.readBytes()
        val decoded = try {
            Charsets.UTF_8.newDecoder()
                .onMalformedInput(CodingErrorAction.REPORT)
                .onUnmappableCharacter(CodingErrorAction.REPORT)
                .decode(ByteBuffer.wrap(bytes))
                .toString()
        } catch (_: Exception) {
            runCatching { String(bytes, Charset.forName("GB18030")) }
                .getOrElse { String(bytes, Charsets.UTF_8) }
        }
        return decoded.removePrefix("\uFEFF")
    }

    private fun normalizeKey(s: String): String =
        s.trim().lowercase().replace(" ", "").replace("_", "")

    private fun stripCheatSuffix(filename: String): String {
        val noExt = filename.substringBeforeLast('.')
        for (suffix in listOf("_cheat", "-cheat", ".cheat", "cheat")) {
            if (noExt.lowercase().endsWith(suffix) && noExt.length > suffix.length) {
                return noExt.substring(0, noExt.length - suffix.length)
            }
        }
        return noExt
    }

    fun findForGame(
        context: Context,
        gameId: String,
        gameEntry: GameEntry?,
        displayName: String?,
        fileKey: String?,
    ): CheatPresetFile? {
        // 1. 优先使用用户手动绑定的文件
        manualFile(context, gameId)?.let { manual ->
            return runCatching { CheatPresetParser.parse(readTextSmart(manual), manual.name, manual) }.getOrNull()
        }

        val files = listCheatFiles()
        if (files.isEmpty()) return null

        val (aid, pid) = extractAdfIds(gameEntry?.gameFile)
        val rawNames = LinkedHashSet<String>()
        listOfNotNull(
            fileKey,
            displayName,
            gameEntry?.name,
            gameEntry?.filename?.substringBeforeLast('.'),
            aid,
            pid,
        ).forEach { n ->
            val t = n.trim()
            if (t.isNotEmpty()) {
                rawNames.add(t)
                rawNames.add(SharedFiles.safeName(t))
            }
        }
        val nameKeys = rawNames.map { normalizeKey(it) }.toSet()
        val aidLower = aid?.lowercase()
        val pidLower = pid?.lowercase()

        // 2. 按文件名精确匹配（例如 恶魔猎人_Cheat.txt / 010100D5_Cheat.txt）
        for (f in files) {
            val stemKey = normalizeKey(stripCheatSuffix(f.name))
            val fullStemKey = normalizeKey(f.name.substringBeforeLast('.'))
            if (stemKey in nameKeys || fullStemKey in nameKeys) {
                return runCatching { CheatPresetParser.parse(readTextSmart(f), f.name, f) }.getOrNull()
            }
        }

        // 3. 扫描文件头 # game= / # aid= / # pid=
        for (f in files) {
            val content = runCatching { readTextSmart(f) }.getOrNull() ?: continue
            val parsed = runCatching { CheatPresetParser.parse(content, f.name, f) }.getOrNull() ?: continue
            val headerGames = parsed.gameAliases.map { normalizeKey(it) }
            val headerAids = parsed.aidAliases.map { it.lowercase() }
            val headerPids = parsed.pidAliases.map { it.lowercase() }
            val matched =
                (aidLower != null && aidLower in headerAids) ||
                (pidLower != null && pidLower in headerPids) ||
                headerGames.any { it in nameKeys }
            if (matched) return parsed
        }
        return null
    }

    fun loadFile(file: File): CheatPresetFile? =
        runCatching { CheatPresetParser.parse(readTextSmart(file), file.name, file) }.getOrNull()
}

object CheatPresetParser {
    private val ACTION_PREFIXES = setOf(
        "w1", "w2", "w4", "hex", "aob", "if",
        "copy1", "copy2", "copy4",
        "min1", "min2", "min4",
        "max1", "max2", "max4",
        "add1", "add2", "add4",
    )

    private fun splitAliases(value: String): List<String> =
        value.split(',', '，', '|', ';', '；').map { it.trim() }.filter { it.isNotEmpty() }

    private fun parseRange(raw: String?): Pair<Long?, Long?> {
        if (raw.isNullOrBlank() || !raw.contains("..")) return null to null
        val (a, b) = raw.split("..", limit = 2)
        return parseLongLiteral(a) to parseLongLiteral(b)
    }

    private fun parseLongLiteral(s: String): Long? {
        val t = s.trim()
        if (t.isEmpty()) return null
        return if (t.startsWith("0x", ignoreCase = true)) {
            t.substring(2).toLongOrNull(16)
        } else if (t.startsWith("-0x", ignoreCase = true)) {
            t.substring(3).toLongOrNull(16)?.let { -it }
        } else {
            t.toLongOrNull()
        }
    }

    private fun parseInlineOptions(spec: String): List<CheatDictOption> =
        spec.split('|').mapNotNull { part ->
            val p = part.trim()
            if (p.isEmpty()) return@mapNotNull null
            if ('=' in p) {
                val (v, l) = p.split('=', limit = 2)
                CheatDictOption(v.trim(), l.trim().ifEmpty { v.trim() })
            } else {
                CheatDictOption(p, p)
            }
        }

    fun parse(content: String, sourceName: String, file: File? = null): CheatPresetFile {
        val gameAliases = ArrayList<String>()
        val aidAliases = ArrayList<String>()
        val pidAliases = ArrayList<String>()
        var title = ""
        var author = ""
        var fileDesc = ""

        val dicts = HashMap<String, MutableList<CheatDictOption>>()
        var currentDict: String? = null
        var currentGroup = tr("常用", "General")

        data class EntryBuilder(
            val id: String,
            val group: String,
            val name: String,
            var desc: String = "",
            var mode: String? = null,
            var defaultOn: Boolean = false,
            val params: MutableList<CheatPresetParam> = ArrayList(),
            val ops: MutableList<String> = ArrayList(),
        )

        val entries = ArrayList<CheatPresetEntry>()
        var cur: EntryBuilder? = null
        var seq = 0

        fun flushEntry() {
            val b = cur ?: return
            cur = null
            if (b.ops.isEmpty()) return
            val mode = when (b.mode?.lowercase()) {
                "once", "button", "single", "apply" -> "once"
                "toggle", "freeze", "loop", "lock" -> "toggle"
                else -> if (b.params.isNotEmpty()) "once" else "toggle"
            }
            entries.add(
                CheatPresetEntry(
                    id = b.id,
                    group = b.group,
                    name = b.name,
                    desc = b.desc,
                    mode = mode,
                    defaultOn = b.defaultOn,
                    params = b.params,
                    ops = b.ops,
                ),
            )
        }

        val lines = content.removePrefix("\uFEFF").lines()
        for ((index, raw) in lines.withIndex()) {
            val line = raw.trim()
            if (line.isEmpty()) continue

            // 元数据头注释（前 40 行有效）
            if (line.startsWith("#") || line.startsWith(";")) {
                if (index < 40) {
                    val body = line.drop(1).trim()
                    if ('=' in body) {
                        val (k, v) = body.split('=', limit = 2)
                        val key = k.trim().lowercase()
                        val valText = v.trim()
                        when (key) {
                            "game", "games" -> gameAliases.addAll(splitAliases(valText))
                            "aid" -> aidAliases.addAll(splitAliases(valText))
                            "pid" -> pidAliases.addAll(splitAliases(valText))
                            "title", "name" -> if (title.isEmpty()) title = valText
                            "author" -> if (author.isEmpty()) author = valText
                            "desc", "description" -> if (fileDesc.isEmpty()) fileDesc = valText
                        }
                    }
                }
                continue
            }
            if (line.startsWith("//")) continue

            // 条目头：[[条目名]]
            if (line.startsWith("[[") && line.endsWith("]]") && line.length > 4) {
                flushEntry()
                currentDict = null
                seq++
                val name = line.substring(2, line.length - 2).trim()
                cur = EntryBuilder(id = "p$seq:$name", group = currentGroup, name = name)
                continue
            }

            // 字典 / 分组头：[dict:xxx] 或 [分组名]
            if (line.startsWith("[") && line.endsWith("]") && line.length > 2) {
                flushEntry()
                val sec = line.substring(1, line.length - 1).trim()
                if (sec.startsWith("dict:", ignoreCase = true)) {
                    val dictName = sec.substring(5).trim().lowercase()
                    currentDict = dictName
                    dicts.getOrPut(dictName) { ArrayList() }
                } else {
                    currentDict = null
                    currentGroup = sec
                }
                continue
            }

            // 字典内容：id=label
            val activeDict = currentDict
            if (activeDict != null) {
                if ('=' in line) {
                    val (k, v) = line.split('=', limit = 2)
                    val id = k.trim()
                    val label = v.trim().ifEmpty { id }
                    if (id.isNotEmpty()) {
                        dicts.getOrPut(activeDict) { ArrayList() }.add(CheatDictOption(id, label))
                    }
                }
                continue
            }

            val b = cur ?: continue
            val firstWord = line.split(Regex("\\s+"), limit = 2)[0].lowercase()
            if (firstWord in ACTION_PREFIXES) {
                b.ops.add(line)
                continue
            }

            if ('=' in line) {
                val (k, v) = line.split('=', limit = 2)
                val key = k.trim().lowercase()
                val valText = v.trim()
                when (key) {
                    "mode" -> b.mode = valText
                    "desc", "description", "note" -> b.desc = valText
                    "default" -> b.defaultOn = valText.lowercase() in setOf("on", "true", "1", "yes")
                    "input" -> {
                        val parts = valText.split(':')
                        if (parts.size >= 3) {
                            val pKey = parts[0].trim()
                            val pLabel = parts[1].trim()
                            val pDef = parts[2].trim()
                            val (min, max) = parseRange(parts.getOrNull(3))
                            if (pKey.isNotEmpty()) {
                                b.params.add(CheatPresetParam.NumberInput(pKey, pLabel, pDef, min, max))
                            }
                        }
                    }
                    "select" -> {
                        val parts = valText.split(':', limit = 4)
                        if (parts.size >= 3) {
                            val pKey = parts[0].trim()
                            val pLabel = parts[1].trim()
                            val source = parts[2].trim()
                            val options = if ('|' in source || '=' in source) {
                                parseInlineOptions(source)
                            } else {
                                dicts[source.lowercase()] ?: emptyList()
                            }
                            if (pKey.isNotEmpty() && options.isNotEmpty()) {
                                val pDef = parts.getOrNull(3)?.trim()?.takeIf { it.isNotEmpty() } ?: options.first().value
                                b.params.add(CheatPresetParam.Select(pKey, pLabel, pDef, options))
                            }
                        }
                    }
                    else -> {
                        // 兼容没写指令前缀的情况，忽略未知属性
                    }
                }
            }
        }
        flushEntry()

        return CheatPresetFile(
            file = file,
            displayName = sourceName,
            title = title,
            author = author,
            desc = fileDesc,
            entries = entries,
            gameAliases = gameAliases,
            aidAliases = aidAliases,
            pidAliases = pidAliases,
        )
    }

    /** 把条目指令里的 {param} 替换成用户值，并化简纯数字四则运算（+ - *），保留 $var。 */
    fun buildScript(entry: CheatPresetEntry, values: Map<String, String>): String {
        val sb = StringBuilder()
        for (rawLine in entry.ops) {
            var line = rawLine
            for (p in entry.params) {
                var v = values[p.key]?.trim().orEmpty().ifEmpty { p.defaultValue }
                if (p is CheatPresetParam.NumberInput) {
                    val n = parseLongLiteral(v)
                    if (n != null) {
                        var clamped = n
                        if (p.min != null && clamped < p.min) clamped = p.min
                        if (p.max != null && clamped > p.max) clamped = p.max
                        v = clamped.toString()
                    }
                }
                line = line.replace("{${p.key}}", v)
            }
            sb.append(simplifyLineExpressions(line)).append('\n')
        }
        return sb.toString()
    }

    private fun simplifyLineExpressions(line: String): String {
        val trimmed = line.trim()
        if (trimmed.lowercase().startsWith("aob ") || trimmed.lowercase().startsWith("hex ")) return trimmed
        if (trimmed.lowercase().startsWith("if ") && "->" in trimmed) {
            val (cond, thenPart) = trimmed.split("->", limit = 2)
            return "${simplifyCondition(cond.trim())} -> ${simplifyLineExpressions(thenPart.trim())}"
        }
        if ('=' !in trimmed) return trimmed
        val (lhs, rhs) = trimmed.split('=', limit = 2)
        val firstSpace = lhs.indexOfFirst { it.isWhitespace() }
        if (firstSpace <= 0) return trimmed
        val cmd = lhs.substring(0, firstSpace).trim()
        val addrPart = lhs.substring(firstSpace).trim()
        val newAddr = simplifyAddr(addrPart)
        val newRhs = if (cmd.lowercase().startsWith("copy")) simplifyAddr(rhs.trim()) else simplifyNumeric(rhs.trim())
        return "$cmd $newAddr = $newRhs"
    }

    private fun simplifyCondition(cond: String): String {
        val ops = listOf("==", "!=", "<=", ">=", "<", ">")
        for (op in ops) {
            if (op in cond) {
                val (lhs, rhs) = cond.split(op, limit = 2)
                val firstSpace = lhs.trim().indexOfFirst { it.isWhitespace() }
                if (firstSpace > 0) {
                    val prefix = lhs.trim().substring(0, firstSpace).trim()
                    val addr = lhs.trim().substring(firstSpace).trim()
                    return "$prefix ${simplifyAddr(addr)} $op ${simplifyNumeric(rhs.trim())}"
                }
            }
        }
        return cond
    }

    private fun simplifyAddr(expr: String): String {
        val s = expr.trim()
        // 含括号 [...] 时递归化简括号内部和外侧纯数字偏移
        if (s.startsWith("[")) {
            var depth = 0
            var close = -1
            for (i in s.indices) {
                when (s[i]) {
                    '[' -> depth++
                    ']' -> {
                        depth--
                        if (depth == 0) {
                            close = i
                            break
                        }
                    }
                }
            }
            if (close > 0) {
                val inner = simplifyAddr(s.substring(1, close))
                val tail = s.substring(close + 1).trim()
                if (tail.isEmpty()) return "[$inner]"
                val tailVal = evalArithmetic(tail)
                return if (tailVal != null) {
                    if (tailVal >= 0) "[$inner]+$tailVal" else "[$inner]$tailVal"
                } else {
                    "[$inner]$tail"
                }
            }
        }
        // 含 $var 时保留变量名，只化简后面的纯数字偏移
        if (s.startsWith("$")) {
            val splitAt = s.indexOfFirst { it == '+' || it == '-' }
            if (splitAt <= 0) return s
            val head = s.substring(0, splitAt).trim()
            val tail = s.substring(splitAt).trim()
            val tailVal = evalArithmetic(tail)
            return if (tailVal != null) {
                if (tailVal >= 0) "$head+$tailVal" else "$head$tailVal"
            } else {
                s
            }
        }
        return simplifyNumeric(s)
    }

    private fun simplifyNumeric(s: String): String {
        val trimmed = s.trim()
        val hasHex = trimmed.contains("0x", ignoreCase = true)
        val v = evalArithmetic(trimmed) ?: return trimmed
        return if (hasHex && v >= 0) "0x${v.toString(16).uppercase()}" else v.toString()
    }

    /** 简单整数四则运算（+ - *，支持括号、0x 十六进制、一元正负号） */
    internal fun evalArithmetic(input: String): Long? {
        val s = input.replace(" ", "").replace("\t", "")
        if (s.isEmpty()) return null
        val parser = object {
            var pos = 0

            fun parseExpr(): Long? {
                var left = parseTerm() ?: return null
                while (pos < s.length && (s[pos] == '+' || s[pos] == '-')) {
                    val op = s[pos++]
                    val right = parseTerm() ?: return null
                    left = if (op == '+') left + right else left - right
                }
                return left
            }

            fun parseTerm(): Long? {
                var left = parseFactor() ?: return null
                while (pos < s.length && s[pos] == '*') {
                    pos++
                    val right = parseFactor() ?: return null
                    left *= right
                }
                return left
            }

            fun parseFactor(): Long? {
                if (pos >= s.length) return null
                if (s[pos] == '+') {
                    pos++
                    return parseFactor()
                }
                if (s[pos] == '-') {
                    pos++
                    return parseFactor()?.let { -it }
                }
                if (s[pos] == '(') {
                    pos++
                    val v = parseExpr() ?: return null
                    if (pos >= s.length || s[pos] != ')') return null
                    pos++
                    return v
                }
                val start = pos
                if (s.startsWith("0x", pos, ignoreCase = true)) {
                    pos += 2
                    val hexStart = pos
                    while (pos < s.length && (s[pos].lowercaseChar() in '0'..'9' || s[pos].lowercaseChar() in 'a'..'f')) {
                        pos++
                    }
                    if (pos == hexStart) return null
                    return s.substring(hexStart, pos).toLongOrNull(16)
                }
                while (pos < s.length && s[pos] in '0'..'9') {
                    pos++
                }
                if (pos == start) return null
                return s.substring(start, pos).toLongOrNull()
            }
        }
        val value = parser.parseExpr() ?: return null
        return if (parser.pos == s.length) value else null
    }
}

private fun formatPresetStatus(status: String): String = when {
    status == "off" -> tr("已关闭", "Off")
    status == "unsupported" -> tr("当前游戏不支持内存作弊", "Not supported for this game")
    status.startsWith("ok:") -> tr("已生效: ${status.removePrefix("ok:")}", "Applied: ${status.removePrefix("ok:")}")
    status.startsWith("miss:") -> tr("未命中特征码: ${status.removePrefix("miss:")}", "Pattern not found: ${status.removePrefix("miss:")}")
    status.startsWith("err:") -> tr("语法错误: ${status.removePrefix("err:")}", "Syntax error: ${status.removePrefix("err:")}")
    else -> status
}

@Composable
fun CheatPresetTab(state: CheatState, headerTaps: Int) {
    val context = LocalContext.current
    val hasAccess = remember(state.presetReloadTick) { SharedFiles.hasAccess(context) }
    var showPicker by remember { mutableStateOf(false) }
    var availableFiles by remember { mutableStateOf<List<File>>(emptyList()) }

    val importLauncher = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri != null) {
            state.importPresetFromUri(context, uri)
        }
    }

    val presetFile = state.presetFile

    // 顶部信息默认收起；点「预设列表」标签后显示 3 秒。滑动列表不会触发。
    var headerShown by remember { mutableStateOf(false) }
    LaunchedEffect(headerTaps) {
        if (headerTaps > 0) {
            headerShown = true
            delay(3_000)
            headerShown = false
        }
    }
    // 没有可用条目或还没授权时保持显示，否则找不到「刷新」「选文件」
    val collapsible = hasAccess && presetFile != null && presetFile.entries.isNotEmpty()

    Column(modifier = Modifier.fillMaxSize()) {
        if (!collapsible || headerShown) {
            // 顶部状态栏（适配窄屏：标题与操作按钮分行显示）
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    presetFile?.let { it.title.ifEmpty { it.displayName } }
                        ?: tr("未找到匹配的作弊文件", "No matching cheat file"),
                    style = MaterialTheme.typography.titleSmall,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    presetFile?.let { "${it.displayName} · ${it.entries.size} " + tr("项", "entries") }
                        ?: "${SharedFiles.cheatDir().absolutePath}",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                // 作者/说明也收进顶部信息里，不再占用列表空间
                val metaLine = listOfNotNull(
                    presetFile?.author?.takeIf { it.isNotEmpty() }?.let { tr("作者：$it", "Author: $it") },
                    presetFile?.desc?.takeIf { it.isNotEmpty() },
                ).joinToString(" · ")
                if (metaLine.isNotEmpty()) {
                    Text(
                        metaLine,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 4,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.End,
                ) {
                    TextButton(onClick = { state.reloadPresets(context) }) {
                        Text(tr("刷新", "Reload"), maxLines = 1, softWrap = false)
                    }
                    TextButton(onClick = {
                        availableFiles = CheatFileLocator.listCheatFiles()
                        showPicker = true
                    }) {
                        Text(tr("选文件", "Pick"), maxLines = 1, softWrap = false)
                    }
                    if (state.presetEnabled.isNotEmpty()) {
                        TextButton(onClick = { state.clearAllPresets() }) {
                            Text(tr("全关", "All off"), maxLines = 1, softWrap = false)
                        }
                    }
                }
            }
            HorizontalDivider()

        }
        if (!hasAccess) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                tonalElevation = 1.dp,
                modifier = Modifier.fillMaxWidth().padding(16.dp),
            ) {
                Column(modifier = Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(tr("需要存储权限才能读取 Cheat/ 文件夹", "Storage permission is required to read Cheat/"), style = MaterialTheme.typography.titleSmall)
                    Text(
                        tr(
                            "授权后，把 <游戏名>_Cheat.txt 放入 ${SharedFiles.cheatDir().absolutePath} 即可自动载入。",
                            "After granting access, put <GameName>_Cheat.txt in ${SharedFiles.cheatDir().absolutePath}.",
                        ),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                        Button(onClick = { SharedFiles.requestAccess(context) }, modifier = Modifier.fillMaxWidth()) {
                            Text(tr("去授权", "Grant"), maxLines = 1, softWrap = false)
                        }
                        OutlinedButton(
                            onClick = { importLauncher.launch(arrayOf("text/*", "application/octet-stream")) },
                            modifier = Modifier.fillMaxWidth(),
                        ) {
                            Text(tr("直接选 txt 导入", "Import txt"), maxLines = 1, softWrap = false)
                        }
                    }
                }
            }
        }

        if (state.supported == false) {
            Text(
                tr("提示：当前游戏尚未就绪或不支持内存写入，暂无法应用作弊。", "Note: memory cheats are unavailable right now."),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
        }

        if (presetFile == null || presetFile.entries.isEmpty()) {
            Column(
                modifier = Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(20.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    if (presetFile == null) {
                        tr(
                            "把作弊文件放到：${SharedFiles.cheatDir().absolutePath}\n推荐命名：恶魔猎手_Cheat.txt 或 010100D5_Cheat.txt（查看同目录 README_Cheat.txt 获取完整写法）。",
                            "Put cheat files in: ${SharedFiles.cheatDir().absolutePath}\nExample: DemonHunter_Cheat.txt or 010100D5_Cheat.txt (see README_Cheat.txt).",
                        )
                    } else {
                        tr("这个作弊文件里还没有解析到有效条目，请检查语法后点「刷新」。", "No valid entries found in this file. Check syntax and tap Reload.")
                    },
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Column(verticalArrangement = Arrangement.spacedBy(8.dp), modifier = Modifier.fillMaxWidth()) {
                    OutlinedButton(
                        onClick = { importLauncher.launch(arrayOf("text/*", "application/octet-stream")) },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(tr("导入 _Cheat.txt", "Import _Cheat.txt"), maxLines = 1, softWrap = false)
                    }
                    OutlinedButton(
                        onClick = {
                            CheatFileLocator.ensureCheatDir(context)
                            state.reloadPresets(context)
                        },
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Text(tr("生成说明模板", "Create README"), maxLines = 1, softWrap = false)
                    }
                }
            }
        } else {
            val grouped = remember(presetFile) { presetFile.entries.groupBy { it.group } }
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 24.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                grouped.forEach { (group, entries) ->
                    item(key = "grp-$group") {
                        Text(
                            group,
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.primary,
                            modifier = Modifier.padding(top = 12.dp, bottom = 2.dp),
                        )
                    }
                    items(entries, key = { it.id }) { entry ->
                        PresetEntryCard(state = state, entry = entry)
                    }
                }
            }
        }
    }

    if (showPicker) {
        AlertDialog(
            onDismissRequest = { showPicker = false },
            title = { Text(tr("选择作弊文件", "Select cheat file")) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    if (availableFiles.isEmpty()) {
                        Text(
                            tr("Cheat/ 目录下暂时没有可用的 .txt 文件。", "No .txt files found in Cheat/."),
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    } else {
                        availableFiles.forEach { f ->
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable {
                                        showPicker = false
                                        state.selectPresetFile(context, f)
                                    }
                                    .padding(vertical = 10.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Text(f.name, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                            }
                            HorizontalDivider()
                        }
                    }
                    Spacer(Modifier.height(4.dp))
                    TextButton(onClick = {
                        showPicker = false
                        importLauncher.launch(arrayOf("text/*", "application/octet-stream"))
                    }) { Text(tr("从手机其他位置导入 txt…", "Import txt from device…")) }
                }
            },
            confirmButton = {
                TextButton(onClick = {
                    showPicker = false
                    state.selectPresetFile(context, null)
                }) { Text(tr("恢复自动匹配", "Auto-match")) }
            },
            dismissButton = {
                TextButton(onClick = { showPicker = false }) { Text(stringResource(R.string.action_cancel)) }
            },
        )
    }
}

@Composable
private fun PresetEntryCard(state: CheatState, entry: CheatPresetEntry) {
    val enabled = entry.id in state.presetEnabled
    val status = state.presetStatus[entry.id]
    val canRun = state.supported == true

    Surface(
        shape = RoundedCornerShape(10.dp),
        tonalElevation = if (enabled) 3.dp else 1.dp,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(modifier = Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = if (entry.mode == "toggle" && canRun) {
                    Modifier.fillMaxWidth().clickable { state.togglePreset(entry, !enabled) }
                } else {
                    Modifier.fillMaxWidth()
                },
            ) {
                if (entry.mode == "toggle") {
                    Checkbox(
                        checked = enabled,
                        enabled = canRun,
                        onCheckedChange = { state.togglePreset(entry, it) },
                    )
                    Spacer(Modifier.width(4.dp))
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(entry.name, style = MaterialTheme.typography.bodyLarge)
                    if (entry.desc.isNotEmpty()) {
                        Text(entry.desc, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                if (entry.mode == "once") {
                    Button(
                        onClick = { state.runPresetOnce(entry) },
                        enabled = canRun,
                    ) { Text(tr("执行", "Apply"), maxLines = 1, softWrap = false) }
                }
            }

            if (entry.params.isNotEmpty()) {
                Column(verticalArrangement = Arrangement.spacedBy(6.dp), modifier = Modifier.padding(start = if (entry.mode == "toggle") 8.dp else 0.dp)) {
                    entry.params.forEach { param ->
                        val curVal = state.presetParamValue(entry, param)
                        when (param) {
                            is CheatPresetParam.NumberInput -> {
                                val rangeHint = if (param.min != null || param.max != null) {
                                    " (${param.min ?: ""}..${param.max ?: ""})"
                                } else {
                                    ""
                                }
                                OutlinedTextField(
                                    value = curVal,
                                    onValueChange = { state.setPresetParam(entry, param.key, it) },
                                    label = { Text("${param.label}$rangeHint") },
                                    singleLine = true,
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
                                    modifier = Modifier.fillMaxWidth(),
                                )
                            }
                            is CheatPresetParam.Select -> {
                                var expanded by remember(entry.id, param.key) { mutableStateOf(false) }
                                val selectedOpt = param.options.firstOrNull { it.value == curVal }
                                Box(modifier = Modifier.fillMaxWidth()) {
                                    OutlinedButton(
                                        onClick = { expanded = true },
                                        modifier = Modifier.fillMaxWidth(),
                                    ) {
                                        Text(
                                            "${param.label}: " + (selectedOpt?.let { "${it.label} (${it.value})" } ?: curVal) + "  ▼",
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    }
                                    DropdownMenu(expanded = expanded, onDismissRequest = { expanded = false }) {
                                        param.options.forEach { opt ->
                                            DropdownMenuItem(
                                                text = { Text("${opt.label} (${opt.value})") },
                                                onClick = {
                                                    expanded = false
                                                    state.setPresetParam(entry, param.key, opt.value)
                                                },
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if (status != null) {
                Text(
                    formatPresetStatus(status),
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                    color = when {
                        status.startsWith("miss:") || status.startsWith("err:") || status == "unsupported" -> MaterialTheme.colorScheme.error
                        status.startsWith("ok:") -> MaterialTheme.colorScheme.primary
                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                    },
                )
            }
        }
    }
}

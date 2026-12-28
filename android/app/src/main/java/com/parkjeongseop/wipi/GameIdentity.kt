package com.parkjeongseop.wipi

import java.io.ByteArrayInputStream
import java.io.File
import java.security.MessageDigest
import java.util.zip.ZipEntry
import java.util.zip.ZipException
import java.util.zip.ZipFile
import java.util.zip.ZipInputStream

/**
 * 导入查重：判断两个游戏包是不是同一个游戏、哪个版本新。
 * 本文件不依赖 Android，可单独用 JVM 编译测试。
 *
 * [key] 靠包内信息认游戏（不看文件名），读不到时为 null。
 * KTF/LGT 要「AID + 游戏名」都一致：很多包共用占位 AID（如 010100D3），只看 AID 会误拒。
 * 反过来，破解包把 AID 换成占位值后，同名游戏的 AID 对不上，所以一方是占位 AID 时只看游戏名。
 */
data class GameIdentity(val fingerprint: String, val key: String?, val version: String?)

enum class Verdict { NEW, SAME_CONTENT, SAME_VERSION, OLDER, NEWER }

/** [index] 是库里对应游戏的下标，NEW 时为 -1。[byNameOnly]：AID 对不上，靠游戏名认出来的 */
data class Match(val verdict: Verdict, val index: Int, val byNameOnly: Boolean = false) {
    /** 要不要问用户：内容完全相同和确定是旧版的直接不导入，其余有疑问的都问 */
    val ask: Boolean
        get() = verdict == Verdict.NEWER || verdict == Verdict.SAME_VERSION || (verdict == Verdict.OLDER && byNameOnly)
}

object GameIdentities {
    private val MARKERS = listOf("__adf__", "app_info", ".msd", ".jad", "meta-inf/manifest.mf")

    fun inspect(bytes: ByteArray): GameIdentity {
        val entries = try {
            unzip(bytes)
        } catch (e: Exception) {
            emptyList()
        }
        if (entries.isEmpty()) return GameIdentity(sha(bytes), null, null)

        // 整个游戏套在一层文件夹里时去掉这层，重新打包过的同一游戏指纹才一致
        val top = entries.first().first.substringBefore('/', "")
        val files = if (top.isNotEmpty() && entries.all { it.first.startsWith("$top/") }) {
            entries.map { it.first.substring(top.length + 1) to it.second }
        } else {
            entries
        }
        val digest = MessageDigest.getInstance("SHA-256")
        for ((name, data) in files.sortedBy { it.first }) {
            digest.update("$name\u0000${sha(data)}\n".toByteArray())
        }
        val info = readInfo(files)
        return GameIdentity(hex(digest.digest()), info?.first, info?.second)
    }

    /** 和库里的游戏比较。先找内容完全相同的，再找同一个游戏里版本最高的那个 */
    fun match(incoming: GameIdentity, library: List<GameIdentity>): Match {
        val same = library.indexOfFirst { it.fingerprint == incoming.fingerprint }
        if (same >= 0) return Match(Verdict.SAME_CONTENT, same)
        val key = incoming.key ?: return Match(Verdict.NEW, -1)
        val version = parseVersion(incoming.version) ?: return Match(Verdict.NEW, -1)

        var best = -1
        var bestVersion: List<Long> = emptyList()
        library.forEachIndexed { i, other ->
            val v = parseVersion(other.version)
            if (other.key != null && sameGame(key, other.key) && v != null && (best < 0 || compare(v, bestVersion) > 0 || (compare(v, bestVersion) == 0 && other.key == key))) {
                best = i
                bestVersion = v
            }
        }
        if (best < 0) return Match(Verdict.NEW, -1)
        val order = compare(version, bestVersion)
        return Match(if (order > 0) Verdict.NEWER else if (order < 0) Verdict.OLDER else Verdict.SAME_VERSION, best, !sameSaveId(key, library[best].key))
    }

    private fun sameGame(a: String, b: String): Boolean {
        if (a == b) return true
        val x = a.split('|', limit = 3)
        val y = b.split('|', limit = 3)
        if (x[0] == "midp" || x[0] != y[0] || x[2] != y[2]) return false
        return placeholderAid(x[1]) || placeholderAid(y[1])
    }

    private fun placeholderAid(aid: String) = aid.length == 8 && aid.startsWith("010100d")

    /** 存档按 AID 分目录：两边 AID 不同时，换成新版后旧存档读不到 */
    fun sameSaveId(a: String?, b: String?): Boolean =
        a?.split('|', limit = 3)?.take(2) == b?.split('|', limit = 3)?.take(2)

    /** "01.00.02" → [1, 0, 2]；不是数字版本号时返回 null */
    fun parseVersion(text: String?): List<Long>? {
        val m = Regex("""^[vV]?\s*(\d{1,12}(\.\d{1,12})*)""").find(text?.trim() ?: return null) ?: return null
        return m.groupValues[1].split('.').map { it.toLong() }
    }

    private fun compare(a: List<Long>, b: List<Long>): Int {
        for (i in 0 until maxOf(a.size, b.size)) {
            val c = a.getOrElse(i) { 0L }.compareTo(b.getOrElse(i) { 0L })
            if (c != 0) return c
        }
        return 0
    }

    /** zip 里的文件名（不含目录）。打不开时返回空表 */
    fun entryNames(bytes: ByteArray): List<String> = try {
        unzip(bytes).map { it.first }
    } catch (e: Exception) {
        emptyList()
    }

    // 按 zip 末尾的目录表读：有些游戏包用流式方式（ZipInputStream）会报
    // "only DEFLATED entries can have EXT descriptor"。目录表坏了的包才退回流式读取
    private fun unzip(bytes: ByteArray): List<Pair<String, ByteArray>> = try {
        val temp = File.createTempFile("import", ".zip")
        try {
            temp.writeBytes(bytes)
            // 韩文文件名多为 EUC-KR，按 ISO-8859-1 读可以原样保留字节且不会抛异常
            ZipFile(temp, Charsets.ISO_8859_1).use { zip ->
                collect(zip.entries().asSequence().map { it to { zip.getInputStream(it).readBytes() } })
            }
        } finally {
            temp.delete()
        }
    } catch (e: ZipException) {
        ZipInputStream(ByteArrayInputStream(bytes), Charsets.ISO_8859_1).use { zip ->
            collect(generateSequence { zip.nextEntry }.map { it to { zip.readBytes() } })
        }
    }

    private fun collect(entries: Sequence<Pair<ZipEntry, () -> ByteArray>>): List<Pair<String, ByteArray>> {
        val out = ArrayList<Pair<String, ByteArray>>()
        var total = 0L
        for ((entry, read) in entries) {
            val name = entry.name.replace('\\', '/')
            val junk = name.startsWith("__MACOSX/") || name.endsWith("Thumbs.db") || name.endsWith(".DS_Store")
            if (entry.isDirectory || junk) continue
            val data = read()
            total += data.size
            require(total <= 256L * 1024 * 1024) { "too large" }
            out.add(name to data)
        }
        return out
    }

    /** (游戏标识, 版本号)。外层的描述文件优先；都没有时才看 jar 里的清单 */
    private fun readInfo(files: List<Pair<String, ByteArray>>): Pair<String, String?>? {
        parseInfo(files)?.let { return it }
        for ((name, data) in files) {
            if (!name.endsWith(".jar", true)) continue
            val inner = try {
                unzip(data)
            } catch (e: Exception) {
                continue
            }
            parseInfo(inner)?.let { return it }
        }
        return null
    }

    private fun parseInfo(files: List<Pair<String, ByteArray>>): Pair<String, String?>? {
        for (marker in MARKERS) {
            val found = files.filter { it.first.lowercase().endsWith(marker) }
                .minByOrNull { p -> p.first.count { it == '/' } } ?: continue
            val fields = HashMap<String, String>()
            for (line in String(found.second, Charsets.ISO_8859_1).split('\n')) {
                val colon = line.indexOf(':')
                if (colon > 0) fields.putIfAbsent(line.substring(0, colon).trim(' ', '\t', '\r'), line.substring(colon + 1))
            }
            val adf = marker == "__adf__" || marker == "app_info"
            val first = normalize(fields[if (adf) "AID" else "MIDlet-Name"])
            val second = normalize(fields[if (adf) "Name" else "MIDlet-Vendor"])
            if (first.isEmpty() || second.isEmpty()) continue
            val platform = when (marker) {
                "__adf__" -> "ktf"
                "app_info" -> "lgt"
                else -> "midp"
            }
            val version = fields[if (adf) "Ver" else "MIDlet-Version"]?.trim(' ', '\t', '\r')
            return "$platform|$first|$second" to version
        }
        return null
    }

    // 只忽略空白和 ASCII 大小写：值是按字节读的韩文，不能做 Unicode 大小写转换
    private fun normalize(value: String?): String = buildString {
        for (c in value.orEmpty()) {
            if (c == ' ' || c == '\t' || c == '\r') continue
            append(if (c in 'A'..'Z') c + 32 else c)
        }
    }


    private fun sha(bytes: ByteArray) = hex(MessageDigest.getInstance("SHA-256").digest(bytes))

    private fun hex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it) }
}

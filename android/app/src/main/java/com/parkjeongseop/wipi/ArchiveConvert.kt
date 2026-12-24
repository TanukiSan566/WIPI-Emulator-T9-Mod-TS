package com.parkjeongseop.wipi

import com.github.junrar.Archive
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.OutputStream
import java.nio.charset.Charset
import java.util.zip.CRC32
import java.util.zip.Inflater
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * 导入时把 ALZ / RAR 压缩包转成模拟器认识的 zip。按文件头判断格式，不看扩展名。
 * ALZ 支持 store / deflate（不支持其 bzip2 变种和加密）；RAR 用 junrar，只支持 RAR4。
 * 本文件不依赖 Android，可单独用 JVM 编译测试。
 */
object ArchiveConvert {
    private const val MAX_TOTAL = 256L * 1024 * 1024
    private val ALZ = byteArrayOf('A'.code.toByte(), 'L'.code.toByte(), 'Z'.code.toByte(), 1)
    private val RAR = byteArrayOf('R'.code.toByte(), 'a'.code.toByte(), 'r'.code.toByte(), '!'.code.toByte())

    fun isArchive(head: ByteArray): Boolean = startsWith(head, ALZ) || startsWith(head, RAR)

    /** ALZ/RAR 返回转换后的 zip；其他内容返回 null；包损坏或不支持时抛异常 */
    fun toZip(bytes: ByteArray): ByteArray? {
        var files = when {
            startsWith(bytes, ALZ) -> readAlz(bytes)
            startsWith(bytes, RAR) -> readRar(bytes)
            else -> return null
        }
        if (files.isEmpty()) throw IOException("archive is empty")
        // 压缩包里只套了一个 zip 时直接用它
        files.singleOrNull()?.let { (name, data) -> if (name.endsWith(".zip", true)) return data }
        // 整个游戏被包在一层文件夹里时去掉这层
        while (files.none { marker(it.first) && '/' !in it.first }) {
            val top = files.first().first.substringBefore('/', "")
            if (top.isEmpty() || !files.all { it.first.startsWith("$top/") }) break
            files = files.map { it.first.removePrefix("$top/") to it.second }
        }
        val out = ByteArrayOutputStream()
        ZipOutputStream(out).use { zip ->
            val seen = HashSet<String>()
            for ((name, data) in files) {
                if (!seen.add(name)) continue
                zip.putNextEntry(ZipEntry(name))
                zip.write(data)
                zip.closeEntry()
            }
        }
        return out.toByteArray()
    }

    private fun marker(name: String): Boolean {
        val n = name.lowercase()
        return n.endsWith("__adf__") || n.endsWith("app_info") || n.endsWith(".msd") || n.endsWith(".jad") ||
            n.endsWith("meta-inf/manifest.mf")
    }

    private fun startsWith(bytes: ByteArray, magic: ByteArray) =
        bytes.size >= magic.size && magic.indices.all { bytes[it] == magic[it] }

    private fun readAlz(b: ByteArray): List<Pair<String, ByteArray>> {
        val files = ArrayList<Pair<String, ByteArray>>()
        var p = 8
        var total = 0L
        fun need(n: Long) {
            if (n < 0 || p + n > b.size) throw IOException("ALZ: truncated")
        }
        fun le(width: Int): Long {
            need(width.toLong())
            var v = 0L
            for (i in 0 until width) v = v or ((b[p + i].toLong() and 0xff) shl (8 * i))
            p += width
            return v
        }
        // 文件记录以 "BLZ\x01" 开头，遇到别的标记（目录结束）就停
        while (p + 4 <= b.size && b[p] == 'B'.code.toByte() && b[p + 1] == 'L'.code.toByte() &&
            b[p + 2] == 'Z'.code.toByte() && b[p + 3] == 1.toByte()
        ) {
            p += 4
            val nameLength = le(2).toInt()
            val attr = le(1).toInt()
            le(4) // DOS 时间
            val descriptor = le(1).toInt()
            le(1)
            val width = descriptor shr 4
            var method = 0
            var crc = 0L
            var packed = 0L
            var size = 0L
            if (width != 0) {
                method = le(1).toInt()
                le(1)
                crc = le(4)
                packed = le(width)
                size = le(width)
            }
            need(nameLength.toLong())
            val name = String(b, p, nameLength, Charset.forName("EUC-KR")).replace('\\', '/')
            p += nameLength
            if (descriptor and 1 != 0) throw IOException("ALZ: encrypted")
            need(packed)
            val start = p
            p += packed.toInt()
            if (attr and 0x10 != 0) continue
            total += size
            if (size < 0 || total > MAX_TOTAL) throw IOException("ALZ: too large")
            val data = when (method) {
                0 -> b.copyOfRange(start, p)
                2 -> inflate(b, start, packed.toInt(), size.toInt())
                else -> throw IOException("ALZ: unsupported method $method")
            }
            if (width != 0 && (data.size.toLong() != size || CRC32().apply { update(data) }.value != crc)) {
                throw IOException("ALZ: checksum mismatch in $name")
            }
            files.add(name to data)
        }
        return files
    }

    private fun inflate(b: ByteArray, offset: Int, length: Int, size: Int): ByteArray {
        val inflater = Inflater(true)
        try {
            inflater.setInput(b, offset, length)
            val out = ByteArray(size)
            var n = 0
            while (n < size && !inflater.finished()) {
                val read = inflater.inflate(out, n, size - n)
                if (read == 0 && (inflater.needsInput() || inflater.needsDictionary())) break
                n += read
            }
            if (n != size) throw IOException("ALZ: bad deflate data")
            return out
        } finally {
            inflater.end()
        }
    }

    private fun readRar(bytes: ByteArray): List<Pair<String, ByteArray>> {
        val files = ArrayList<Pair<String, ByteArray>>()
        var total = 0L
        Archive(ByteArrayInputStream(bytes)).use { archive ->
            if (archive.isEncrypted) throw IOException("RAR: encrypted")
            for (header in archive.fileHeaders) {
                if (header.isDirectory) continue
                if (header.isEncrypted) throw IOException("RAR: encrypted")
                val out = ByteArrayOutputStream()
                archive.extractFile(header, object : OutputStream() {
                    override fun write(value: Int) {
                        count(1)
                        out.write(value)
                    }

                    override fun write(data: ByteArray, offset: Int, length: Int) {
                        count(length)
                        out.write(data, offset, length)
                    }

                    private fun count(n: Int) {
                        total += n
                        if (total > MAX_TOTAL) throw IOException("RAR: too large")
                    }
                })
                files.add(header.fileName.replace('\\', '/') to out.toByteArray())
            }
        }
        return files
    }
}

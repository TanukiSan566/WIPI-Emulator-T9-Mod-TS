// 게임 라이브러리 — 임포트한 게임을 filesDir/games/<UUID>/에 영구 저장하고 관리.
// 표지·게임명은 패키지(zip) 안의 big.icon/__adf__에서 뽑아 캐시한다 (iOS GameLibrary와 대칭).

package com.parkjeongseop.wipi

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import android.provider.OpenableColumns
import org.json.JSONObject
import java.io.File
import java.nio.charset.Charset
import java.util.UUID

data class GameEntry(
    val id: String,
    val name: String,
    val cover: Bitmap?,
    val gameFile: File,
    val filename: String, // 포맷 감지용 원본 파일명(.zip/.jar 확장자 유지)
    val dataDir: File, // 게임별 세이브 경로 (games/<id>/data) — 삭제 시 함께 제거
    val screenMode: Int, // 화면 크기 설정 (SCREEN_MODE_*)
    // 扫描时读一次：排序和显示不用反复访问文件；游戏包更新后值会变，排序缓存随之失效
    val modified: Long = gameFile.lastModified(),
    val size: Long = gameFile.length(),
)

// 화면 크기 설정 — WipiNative.nativeStart의 screenMode와 같은 값
const val SCREEN_MODE_AUTO = 0
const val SCREEN_MODE_DECLARED = 1
const val SCREEN_MODE_FRAME = 2

/** 导入一个文件的结果 */
sealed class ImportResult {
    data class Added(val entry: GameEntry) : ImportResult()

    /** 内容完全相同：不导入 */
    data class Refused(val sourceName: String, val existingName: String, val verdict: Verdict, val newVersion: String?, val oldVersion: String?) :
        ImportResult()

    /** 版本更高、版本相同但内容不同、或认不准：等用户决定 */
    data class Ask(val pending: PendingImport) : ImportResult()

    object Failed : ImportResult()
}

/** “全部替换”的结果。[remaining] 是有风险、仍要逐个问的 */
class BulkReplace(val replaced: Int, val skipped: List<String>, val failed: List<String>, val remaining: List<PendingImport>)

data class PendingImport(
    val uri: Uri,
    val identity: GameIdentity,
    val verdict: Verdict,
    val targetId: String,
    val targetName: String,
    val sourceName: String,
    val newVersion: String?,
    val oldVersion: String?,
    val savesKept: Boolean,
)

class GameLibrary(context: Context) {
    private companion object {
        /** 封面缓存：文件路径 → (修改时间, 图)。刷新列表时不再重新解码几百张图 */
        val covers = java.util.concurrent.ConcurrentHashMap<String, Pair<Long, Bitmap>>()
    }

    private fun loadCover(file: File): Bitmap? {
        if (!file.exists()) return null
        val stamp = file.lastModified()
        covers[file.path]?.let { if (it.first == stamp) return it.second }
        return BitmapFactory.decodeFile(file.path)?.also { covers[file.path] = stamp to it }
    }

    private val root = File(context.filesDir, "games").apply { mkdirs() }
    private val contentResolver = context.contentResolver
    private val identities = HashMap<String, GameIdentity>() // 游戏 id → 查重信息

    /** 저장된 게임들을 스캔 (이름순) */
    fun list(): List<GameEntry> =
        (root.listFiles() ?: emptyArray())
            .filter { it.isDirectory }
            .mapNotNull { load(it) }
            .sortedBy { it.name }

    private fun load(dir: File): GameEntry? {
        val metaFile = File(dir, "meta.json")
        if (!metaFile.exists()) return null
        return try {
            val meta = JSONObject(metaFile.readText())
            val filename = meta.getString("filename")
            val gameFile = File(dir, filename)
            if (!gameFile.exists()) return null

            val cover = loadCover(File(dir, "cover.png"))
            GameEntry(
                id = dir.name,
                name = meta.getString("name"),
                cover = cover,
                gameFile = gameFile,
                filename = filename,
                dataDir = File(dir, "data"),
                screenMode = meta.optInt("screenMode", SCREEN_MODE_AUTO),
            )
        } catch (e: Exception) {
            null
        }
    }

    private class Package(val sourceName: String, val sourceSize: Long, val filename: String, val bytes: ByteArray, val converted: Boolean)

    private fun read(uri: Uri): Package? = try {
        val sourceName = queryDisplayName(uri) ?: uri.lastPathSegment ?: "game.zip"
        contentResolver.openInputStream(uri)?.use { it.readBytes() }?.let { source ->
            // ALZ/RAR 先解包成 zip，之后和普通游戏包一样处理
            val converted = ArchiveConvert.toZip(source)
            val filename = if (converted != null) sourceName.substringBeforeLast('.') + ".zip" else sourceName
            Package(sourceName, source.size.toLong(), filename, converted ?: source, converted != null)
        }
    } catch (e: Exception) {
        AppLog.e("read failed: $uri", e)
        null
    }

    /**
     * 从 SAF Uri 导入游戏。内容相同的不导入；新版、同版本和旧版本返回 [ImportResult.Ask]，由用户决定。
     * [keepBoth] 为 true 时不查重直接添加（用户选了“两个都保留”）。在后台线程调用。
     */
    @Synchronized
    fun importGame(uri: Uri, keepBoth: Boolean = false): ImportResult {
        val pkg = read(uri) ?: return ImportResult.Failed
        val identity = GameIdentities.inspect(pkg.bytes)
        if (!keepBoth) {
            val known = knownIdentities()
            val match = GameIdentities.match(identity, known.map { it.second })
            if (match.verdict != Verdict.NEW) {
                val (id, old) = known[match.index]
                val name = readMeta(id)?.optString("name").orEmpty()
                return if (match.ask) {
                    ImportResult.Ask(pendingImport(uri, identity, match, id, old, name, pkg.sourceName))
                } else {
                    ImportResult.Refused(pkg.sourceName, name, match.verdict, identity.version, old.version)
                }
            }
        }

        val dir = File(root, UUID.randomUUID().toString()).apply { mkdirs() }
        File(dir, pkg.filename).writeBytes(pkg.bytes)
        // 게임명: __adf__(EUC-KR) → 없으면 파일명(확장자 제거)
        val name = WipiNative.nativeGameName(pkg.bytes)
            ?.toString(Charset.forName("EUC-KR"))
            ?: pkg.filename.substringBeforeLast('.')
        writePackageInfo(dir, JSONObject().put("name", name), pkg, pkg.filename, identity)
        return load(dir)?.let { ImportResult.Added(it) } ?: ImportResult.Failed
    }

    private fun pendingImport(uri: Uri, identity: GameIdentity, match: Match, id: String, old: GameIdentity, name: String, sourceName: String) =
        PendingImport(
            uri, identity, match.verdict, id, name, sourceName, identity.version, old.version,
            GameIdentities.sameSaveId(identity.key, old.key),
        )

    /** 每处理完一个询问，剩下的要对照最新的库重新判断；不用再问的返回 null */
    @Synchronized
    fun recheck(pending: PendingImport): PendingImport? {
        val known = knownIdentities()
        val match = GameIdentities.match(pending.identity, known.map { it.second })
        if (!match.ask) return null
        val (id, old) = known[match.index]
        val name = readMeta(id)?.optString("name").orEmpty()
        return pendingImport(pending.uri, pending.identity, match, id, old, name, pending.sourceName)
    }

    /**
     * 全部替换。两种情况会丢东西，不自动替换：版本比库里的旧；AID 不同而旧游戏已经有存档。
     * 同一个游戏只替换一次（列表里版本高的在前），其余的记进 skipped。在后台线程调用。
     */
    @Synchronized
    fun replaceAll(pendings: List<PendingImport>): BulkReplace {
        val done = HashSet<String>()
        var replaced = 0
        val skipped = ArrayList<String>()
        val failed = ArrayList<String>()
        val risky = ArrayList<PendingImport>()
        for (pending in pendings) {
            val current = recheck(pending)
            when {
                current == null || current.targetId in done -> skipped.add(pending.sourceName)
                current.verdict == Verdict.OLDER || (!current.savesKept && hasData(current.targetId)) -> risky.add(current)
                applyUpdate(current) -> {
                    replaced++
                    done.add(current.targetId)
                }
                else -> failed.add(current.sourceName)
            }
        }
        val remaining = risky.mapNotNull { recheck(it) }.filter { it.targetId !in done }
        return BulkReplace(replaced, skipped, failed, remaining)
    }

    private fun hasData(id: String) = File(File(root, id), "data").walk().any { it.isFile }

    /**
     * 用选中的包替换库里的游戏：旧游戏包删除，游戏名、设置、存档目录和翻译保留。
     * 文件名沿用旧的（扩展名跟新包），因为金手指和专用翻译会按文件名匹配。
     */
    @Synchronized
    fun applyUpdate(update: PendingImport): Boolean {
        val dir = File(root, update.targetId)
        val meta = readMeta(update.targetId) ?: return false
        val pkg = read(update.uri) ?: return false
        return try {
            val oldName = meta.getString("filename")
            val filename = oldName.substringBeforeLast('.') + "." + pkg.filename.substringAfterLast('.', "zip")
            // 先写到临时文件，写失败时旧版还在
            val temp = File(dir, "update.tmp")
            temp.writeBytes(pkg.bytes)
            if (!temp.renameTo(File(dir, filename))) return false
            writePackageInfo(dir, meta, pkg, filename, GameIdentities.inspect(pkg.bytes))
            if (oldName != filename) File(dir, oldName).delete()
            true
        } catch (e: Exception) {
            AppLog.e("update failed: ${update.sourceName}", e)
            false
        }
    }

    private fun writePackageInfo(dir: File, meta: JSONObject, pkg: Package, filename: String, identity: GameIdentity) {
        WipiNative.nativeGameIcon(pkg.bytes)?.let { File(dir, "cover.png").writeBytes(it) }
        meta.put("filename", filename).put("declaredScreen", WipiNative.nativeGameScreen(pkg.bytes))
        if (pkg.converted) meta.put("sourceName", pkg.sourceName).put("sourceSize", pkg.sourceSize)
        putIdentity(meta, identity)
        File(dir, "meta.json").writeText(meta.toString())
        identities[dir.name] = identity
    }

    private fun putIdentity(meta: JSONObject, identity: GameIdentity) {
        meta.put("fingerprint", identity.fingerprint)
            .put("gameKey", identity.key.orEmpty())
            .put("version", identity.version.orEmpty())
    }

    /** 库里所有游戏的查重信息。以前导入的游戏第一次用到时读包计算，记进 meta.json */
    private fun knownIdentities(): List<Pair<String, GameIdentity>> =
        root.listFiles().orEmpty().filter { it.isDirectory }.sortedBy { it.name }.mapNotNull { dir ->
            val id = dir.name
            val identity = identities[id] ?: try {
                val meta = readMeta(id)
                if (meta == null) {
                    null
                } else if (meta.has("fingerprint")) {
                    GameIdentity(
                        meta.getString("fingerprint"),
                        meta.optString("gameKey").ifEmpty { null },
                        meta.optString("version").ifEmpty { null },
                    )
                } else {
                    GameIdentities.inspect(File(dir, meta.getString("filename")).readBytes()).also {
                        putIdentity(meta, it)
                        File(dir, "meta.json").writeText(meta.toString())
                    }
                }
            } catch (e: Exception) {
                AppLog.e("identity failed: $id", e)
                null
            }
            identity?.let {
                identities[id] = it
                id to it
            }
        }

    /** 화면 크기 설정을 저장 (meta.json의 다른 항목은 유지) */
    fun setScreenMode(entry: GameEntry, mode: Int) = updateMeta(entry) { it.put("screenMode", mode) }

    /**
     * 게임이 선언한 화면 크기 ((너비 shl 16) or 높이, 240×320이거나 없으면 0).
     * 이 항목이 생기기 전에 임포트한 게임은 처음 물을 때 패키지를 읽어 meta.json에 적어 둔다.
     */
    fun declaredScreen(entry: GameEntry): Int {
        val meta = readMeta(entry.id)
        if (meta != null && meta.has("declaredScreen")) return meta.optInt("declaredScreen")

        val declared = try {
            WipiNative.nativeGameScreen(entry.gameFile.readBytes())
        } catch (e: Exception) {
            return 0
        }
        updateMeta(entry) { it.put("declaredScreen", declared) }
        return declared
    }

    private fun readMeta(id: String): JSONObject? = try {
        JSONObject(File(File(root, id), "meta.json").readText())
    } catch (e: Exception) {
        null
    }

    private fun updateMeta(entry: GameEntry, change: (JSONObject) -> Unit) {
        val meta = readMeta(entry.id) ?: return
        change(meta)
        File(File(root, entry.id), "meta.json").writeText(meta.toString())
    }

    fun delete(entry: GameEntry) {
        File(root, entry.id).deleteRecursively()
        identities.remove(entry.id)
    }

    private fun queryDisplayName(uri: Uri): String? =
        contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)?.use { cursor ->
            if (cursor.moveToFirst()) cursor.getString(0) else null
        }
}

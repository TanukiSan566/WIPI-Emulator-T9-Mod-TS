// SD 卡根目录的共享文件夹：<SD卡>/WIPI Emulator/{log, txt, Game list_*.txt}
//   log/  每次玩游戏的日志、崩溃记录
//   txt/  游戏原文（游戏名.txt）和用户译文（游戏名.<语言>.txt，行号与原文一一对应）
// 游戏启动前导入用户译文（优先于机器翻译），游戏结束后导出原文和当前译文。
// 读写都用普通 java.io.File：Android 11+ 需要「管理所有文件」权限，Android 10 及以下需要存储权限。

package com.parkjeongseop.wipi

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Environment
import java.io.File
import android.provider.Settings as AndroidSettings

fun Context.findActivity(): Activity? {
    var c: Context? = this
    while (c is ContextWrapper) {
        if (c is Activity) return c
        c = c.baseContext
    }
    return null
}

object SharedFiles {
    /** 程序名：SD 卡根目录下的文件夹名（英文，各国用户通用；不随系统语言变化，避免换语言后找不到文件） */
    const val ROOT_NAME = "WIPI Emulator"

    /** 旧版本用的中文文件夹名：第一次有权限访问时自动并入新文件夹 */
    private const val LEGACY_ROOT_NAME = "WIPI模拟器"

    private const val PERMISSION_REQUEST = 1001

    fun root(): File = File(Environment.getExternalStorageDirectory(), ROOT_NAME)

    fun txtDir(): File = File(root(), "txt")

    fun logDir(): File = File(root(), "log")

    fun cheatDir(): File = File(root(), "Cheat")

    fun saveDir(): File = File(root(), "save")

    fun hasAccess(context: Context): Boolean =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else {
            context.checkSelfPermission(Manifest.permission.WRITE_EXTERNAL_STORAGE) == PackageManager.PERMISSION_GRANTED
        }

    /** 打开系统授权页（Android 11+：管理所有文件；更低版本：弹出存储权限请求） */
    fun requestAccess(context: Context) {
        val activity = context.findActivity()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val uri = Uri.parse("package:" + context.packageName)
            val intents = listOf(
                Intent(AndroidSettings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION, uri),
                Intent(AndroidSettings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION),
            )
            for (intent in intents) {
                try {
                    if (activity == null) intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    (activity ?: context).startActivity(intent)
                    return
                } catch (e: Exception) {
                    AppLog.w("requestAccess failed: " + e)
                }
            }
        } else {
            activity?.requestPermissions(
                arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE, Manifest.permission.READ_EXTERNAL_STORAGE),
                PERMISSION_REQUEST,
            )
        }
    }

    /** log/ 和 txt/ 就绪返回 true；没有权限或创建失败返回 false */
    fun ensureDirs(context: Context): Boolean {
        if (!hasAccess(context)) return false
        migrateLegacyRoot()
        return try {
            val txt = txtDir()
            val log = logDir()
            val ok = (txt.isDirectory || txt.mkdirs()) && (log.isDirectory || log.mkdirs())
            if (ok) {
                writeReadme()
                CheatFileLocator.ensureCheatDir(context)
                GameProfiles.prepare(context)
            }
            ok
        } catch (e: Exception) {
            false
        }
    }

    /**
     * 旧版本的中文文件夹「WIPI模拟器」→ 新的英文文件夹。新文件夹还不存在就直接改名；
     * 两个都在（例如用户已经手动建过）就把旧文件夹里新文件夹没有的文件复制过去，全部复制成功后才删旧文件夹。
     */
    private fun migrateLegacyRoot() {
        try {
            val legacy = File(Environment.getExternalStorageDirectory(), LEGACY_ROOT_NAME)
            val current = root()
            if (!legacy.isDirectory) return
            if (!current.exists() && legacy.renameTo(current)) {
                AppLog.i("shared folder: renamed $LEGACY_ROOT_NAME -> $ROOT_NAME")
                return
            }
            var allCopied = true
            legacy.walkTopDown().filter { it.isFile }.forEach { from ->
                val dest = File(current, from.relativeTo(legacy).path)
                if (!dest.exists()) {
                    try {
                        dest.parentFile?.mkdirs()
                        from.copyTo(dest)
                    } catch (e: Exception) {
                        allCopied = false
                        AppLog.w("shared folder: copy failed ${from.name}: $e")
                    }
                }
            }
            if (allCopied) legacy.deleteRecursively()
            AppLog.i("shared folder: merged $LEGACY_ROOT_NAME into $ROOT_NAME (complete=$allCopied)")
        } catch (e: Exception) {
            AppLog.w("shared folder: migrate failed: $e")
        }
    }

    private fun writeReadme() {
        val file = File(root(), "README.txt")
        val text = readmeText()
        // 内容变了（例如新增了游戏列表）就更新说明
        if (file.exists() && file.readText() == text) return
        file.writeText(text)
    }

    private fun readmeText(): String =

            tr(
                "WIPI 模拟器 共享文件夹\n\n" +
                    "log/  每次玩游戏的日志和崩溃记录。出问题时，把里面最新的文件发给开发者。\n" +
                    "save/  游戏菜单「导出存档」的结果，每个游戏一个「译名 (原名) (SAVE)」文件夹。\n" +
                    "Game list_KR.txt / Game list_CN.txt  游戏列表：前者是原名，后者是译名（CN 随设置里的“游戏名语言”变，默认跟随系统），每行「编号=名字」，按编号对应，不看行号。在译名文件里填好后，游戏库优先显示译名；光标停留 3 秒后名字滚动并显示「译名 (原名)」。\n" +
                    "txt/  游戏原文和译文：\n" +
                    "  游戏名.txt          （Game list 译名文件里填了译名就用译名，否则用原名）游戏运行中出现过的原文，每行一句（句内换行写成 \\n），程序自动追加。\n" +
                    "  游戏名.zh-CN.txt    译文，行号与原文一一对应，行数必须一致；空行表示还没有译文。\n" +
                    "Game_translate_profile/ 里有专用文件夹的游戏（简体中文）只用自己的文件夹，不放进 txt/；要改译文请改里面的 游戏名_译文.txt。\n" +
                    "编辑译文文件后，下次启动该游戏时会自动导入，并优先于机器翻译。\n" +
                    "请不要在译文文件里增删行，否则译文会错位。\n",
                "WIPI Emulator shared folder\n\n" +
                    "log/  A log for every play session, plus crash reports. If something goes wrong, send the newest file to the developer.\n" +
                    "save/  Created by \"Export save files\" in the game menu: one \"translation (original) (SAVE)\" folder per game.\n" +
                    "Game list_KR.txt / Game list_CN.txt  Your game library: original names and translated names (CN follows Settings > Game name language, which defaults to the system language), one per line as \"number=name\"; the two files are matched by number, not by line. Fill in names in the translated file and the library shows them first; after 3 seconds on an item the name scrolls and shows \"translation (original)\".\n" +
                    "txt/  Game source text and translations:\n" +
                    "  GameName.txt          (named after the translated game name if you filled one in Game list, otherwise the original name) Source text seen while playing, one sentence per line (line breaks inside a sentence are written as \\n). Appended automatically.\n" +
                    "  GameName.zh-CN.txt    Your translation. Line N is the translation of line N of the source, so the line counts must match; an empty line means not translated yet.\n" +
                    "Games with their own folder in Game_translate_profile/ (Simplified Chinese) use only that folder, not txt/; edit the _Translation.txt file there.\n" +
                    "After you edit a translation file it is imported the next time you start that game and takes priority over machine translation.\n" +
                    "Do not add or remove lines in the translation file, or the translations will shift out of place.\n",
            )

    /** 文件名里不能出现的字符换成下划线 */
    private val UNSAFE_NAME_CHARS = Regex("[\\\\/:*?\"<>|\\p{Cntrl}]")

    fun safeName(name: String): String {
        val cleaned = name.replace(UNSAFE_NAME_CHARS, "_").trim().trim('.')
        return cleaned.take(60).ifEmpty { "game" }
    }

    /**
     * 复制到 games/ 时用的文件名：有译名是「译名(原名).扩展名」，没有就保持原文件名。
     * 译名里已经带着原名（堡垒(포트리스)）时不再重复一遍。
     */
    fun exportedGameName(filename: String, original: String, translated: String?): String {
        val shown = translated?.trim().orEmpty()
        if (shown.isEmpty() || shown == original) return filename
        val extension = filename.substringAfterLast('.', "zip")
        // 各截 40 字：韩文、汉字一个占 3 字节，文件名上限 255 字节
        val name = safeName(shown.take(40))
        val full = if (shown.contains(original)) name else "$name(${safeName(original.take(40))})"
        return "$full.$extension"
    }

    /**
     * 游戏在 txt/ 里的文件名（不含扩展名）：当前游戏名语言的 Game list_xx.txt 里填了译名就用译名，
     * 没有译名就用原名；重名游戏加上 id 前四位区分。
     */
    fun fileKey(entry: GameEntry, all: List<GameEntry>, names: Map<String, String> = emptyMap()): String {
        val base = safeName(names[entry.name] ?: entry.name)
        val duplicated = all.any { it.id != entry.id && safeName(names[it.name] ?: it.name) == base }
        return if (duplicated) base + "-" + entry.id.take(4) else base
    }

    /**
     * 译名出现、改动、被删掉或换了语言之后，把 txt/ 里这个游戏旧名字的文件
     * （游戏名.txt、游戏名.export.txt、游戏名.<语言>.txt）改成现在的名字，原文和译文都不会丢。
     * 目标名字已经有文件时不覆盖（只记日志）；别的游戏正在用的名字不会被动。
     */
    fun migrateTxtNames(entry: GameEntry, all: List<GameEntry>, names: Map<String, String>) {
        try {
            val dir = txtDir()
            if (!dir.isDirectory) return
            val desired = fileKey(entry, all, names)
            // 只算一遍每个游戏的基础文件名（以前对每个游戏再扫一遍全库，库一大就是 N×N 次正则，主线程卡 10 秒以上）
            val bases = HashMap<String, Int>()
            for (g in all) bases.merge(safeName(names[g.name] ?: g.name), 1, Int::plus)
            val others = all.filter { it.id != entry.id }.map {
                val b = safeName(names[it.name] ?: it.name)
                if ((bases[b] ?: 0) > 1) b + "-" + it.id.take(4) else b
            }.toSet()
            val old = LinkedHashSet<String>()
            for (n in listOf(entry.name) + GameListExport.translatedVariants(entry.name)) {
                old.add(safeName(n))
                old.add(safeName(n) + "-" + entry.id.take(4))
            }
            old.remove(desired)
            old.removeAll(others)
            val files = dir.listFiles() ?: return
            for (cand in old) {
                val pattern = Regex("^" + Regex.escape(cand) + "\\.(([A-Za-z]{2,6}(-[A-Za-z0-9]{2,8})?)\\.)?txt$")
                for (f in files) {
                    if (!f.isFile || !pattern.matches(f.name)) continue
                    val dest = File(dir, desired + f.name.substring(cand.length)) // 保留 ".zh-CN.txt" 这样的后缀
                    if (dest.exists()) {
                        AppLog.w("txt: ${f.name} not renamed, ${dest.name} already exists")
                        continue
                    }
                    if (!f.renameTo(dest)) {
                        f.copyTo(dest)
                        f.delete()
                    }
                    AppLog.i("txt: renamed ${f.name} -> ${dest.name}")
                }
            }
        } catch (e: Exception) {
            AppLog.w("txt: rename failed: $e")
        }
    }

    /**
     * 游戏启动前调用：准备目录并导入用户译文。没开保存原文、没有权限或出错时返回 null（游戏照常运行）。
     */
    fun begin(context: Context, settings: Settings, entry: GameEntry, all: List<GameEntry>): ShareSession? {
        if (!settings.saveTxt) return null
        if (!ensureDirs(context)) {
            AppLog.i("txt: shared folder not available (no storage access)")
            return null
        }
        return try {
            val names = GameListExport.displayNames(settings)
            migrateTxtNames(entry, all, names)
            val session = ShareSession(entry, fileKey(entry, all, names), settings.translation.target, System.currentTimeMillis())
            session.importUserTranslation()
            GameProfiles.exclusiveDir(context, settings, entry)?.let {
                session.profileDir = it
                GameProfiles.retireTxt(it, fileKey(entry, all, names))
            }
            session
        } catch (e: Exception) {
            AppLog.e("txt: begin failed", e)
            null
        }
    }
}

private val NUMBERED_LINE = Regex("^[\\uFEFF \\t]*[0０][ ]*[.．。][ ]*[0-9０-９ ]+[=＝]")

/** 文件里大部分非空行是不是 `0.0001=译文` 这种编号格式（`#` 注释和 `@原文=译文` 不算行数） */
private fun looksNumbered(file: File): Boolean {
    val rows = file.readLines().map { it.removePrefix("\uFEFF") }
        .filter { it.isNotBlank() && !it.startsWith("#") && !it.startsWith("@") }
    if (rows.isEmpty()) return false
    return rows.count { NUMBERED_LINE.containsMatchIn(it) } * 10 >= rows.size * 9
}

/**
 * 「重新编号」：先按旧编号把译文文件导入译文库，再丢掉旧清单重新导出，最后按新编号写出译文。
 * 旧编号的译文文件一律改名停用（加 .old-时间），否则下次启动会按新编号套错句子。
 * 任何一步导入失败就原样返回，不改编号。返回 "ok:条数" 或 "error:..."
 */
fun renumberGame(entry: GameEntry, key: String, target: String, profile: File?): String {
    val data = entry.dataDir.absolutePath
    val txt = SharedFiles.txtDir()
    val numberedName = Regex("^" + Regex.escape(key) + "\\.([A-Za-z]{2,6}(-[A-Za-z0-9]{2,8})?)(\\.numbered)?\\.txt$")
    val old = ArrayList<Pair<File, String>>() // 文件，语言
    for (f in txt.listFiles().orEmpty()) {
        val lang = numberedName.matchEntire(f.name)?.groupValues?.get(1) ?: continue
        if (lang == "export" || lang == "debug") continue
        if (looksNumbered(f)) old.add(f to lang)
    }
    if (profile != null) {
        val f = LocalizedFiles.translationFile(profile)
        if (f.isFile && looksNumbered(f)) old.add(f to "zh-CN")
    }
    // 旧的先导入，同一句以新文件为准
    old.sortBy { it.first.lastModified() }
    val index = File(entry.dataDir, "translate/export_index.txt")
    if (index.exists()) {
        for ((f, lang) in old) {
            val r = WipiNative.nativeImportNumbered(data, lang, f.absolutePath)
            if (r.startsWith("error:")) return "error:${f.name}: ${r.removePrefix("error:")}"
        }
    } else if (old.isNotEmpty()) {
        return "error:没有旧编号清单，无法导入 ${old.first().first.name}"
    }
    val own = profile != null && target == "zh-CN"
    // 专用游戏的编号原文由后面的 exportInto 生成，这里只写到应用私有目录
    val export = if (own) File(entry.dataDir, "translate/renumber.tmp.txt") else File(txt, "$key.export.txt")
    val result = WipiNative.nativeRenumber(data, entry.gameFile.absolutePath, export.absolutePath)
    if (own) export.delete()
    if (!result.startsWith("ok:")) return result
    val stamp = System.currentTimeMillis()
    for ((f, lang) in old) {
        if (!f.renameTo(File(f.path + ".old-$stamp"))) AppLog.w("renumber: could not rename ${f.name}")
        AppLog.i("renumber: retired ${f.name} ($lang)")
    }
    for (lang in (old.map { it.second } + target).distinct()) {
        if (own && lang == "zh-CN") continue
        val out = File(txt, "$key.$lang.numbered.txt")
        AppLog.i("renumber: ${out.name} -> ${WipiNative.nativeExportTranslations(data, lang, out.absolutePath)}")
    }
    if (profile != null) GameProfiles.exportInto(profile, entry, target)
    return result
}

/**
 * 退出游戏后的译文导出放到后台单线程做：游戏大、译文多时要好几秒，放在主线程会“无响应”（ANR）被系统关掉。
 * [run] 和 [whenIdle] 只能在主线程调用。
 */
object ExportQueue {
    private val executor = java.util.concurrent.Executors.newSingleThreadExecutor()
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private var pending = 0
    private var waiting: (() -> Unit)? = null

    /** 后台执行 work；全部做完后回到主线程：有排队的启动请求就执行它，否则执行 idle */
    fun run(work: () -> Unit, idle: () -> Unit = {}) {
        pending++
        executor.execute {
            try {
                work()
            } catch (e: Throwable) {
                AppLog.e("export: background task failed", e)
            }
            main.post {
                pending--
                if (pending == 0) {
                    val next = waiting
                    waiting = null
                    if (next != null) next() else idle()
                }
            }
        }
    }

    /** 没有正在进行的导出就返回 false（调用方照常继续）；否则记下 block，导出完再执行，返回 true */
    fun whenIdle(block: () -> Unit): Boolean {
        if (pending == 0) return false
        waiting = block
        return true
    }
}

/** 一局游戏里原文/译文和 SD 卡共享文件夹的同步 */
class ShareSession internal constructor(
    private val entry: GameEntry,
    private val key: String,
    private val target: String,
    private val startedAt: Long,
) {
    /** 本局游戏的专属配置文件夹（没有专属配置时为 null）：游戏结束时原文和译文也放一份进去 */
    var profileDir: File? = null

    private val translateDir = File(entry.dataDir, "translate")
    private val privateSource = File(translateDir, "source.txt")
    private val privateTranslated = File(translateDir, "translated.$target.txt")
    private val sharedSource = File(SharedFiles.txtDir(), "$key.txt")
    private val sharedTranslated = File(SharedFiles.txtDir(), "$key.$target.txt")

    /**
     * 把 txt/游戏名.<语言>.txt 导入翻译库（用户译文覆盖机器翻译）。
     * 行数比原文少就用空行补齐（原文是启动后才新增的），比原文多则拒绝，避免错位。
     */
    fun importUserTranslation() {
        // 应用数据被清掉时，用 SD 卡上的原文恢复，保证用户译文的行号仍然对得上
        if (!privateSource.exists() && sharedSource.exists()) {
            translateDir.mkdirs()
            sharedSource.copyTo(privateSource, overwrite = false)
            AppLog.i("txt: restored source.txt from shared folder")
        }
        // 编号格式（0.0001=译文）的译文：直接按编号导入。以前这种文件被当成逐行格式，行数对不上就被拒绝；
        // 游戏结束时共享文件夹里的 .zh-CN.txt 会被普通格式的导出覆盖，所以先留一份 .numbered.txt 备份，之后每次启动也会导入它
        val numberedKeep = File(SharedFiles.txtDir(), "$key.$target.numbered.txt")
        if (sharedTranslated.exists() && looksNumbered(sharedTranslated)) {
            try {
                sharedTranslated.copyTo(numberedKeep, overwrite = true)
            } catch (e: Exception) {
                AppLog.w("txt: could not back up numbered translation: $e")
            }
        }
        if (numberedKeep.exists()) {
            translateDir.mkdirs()
            val dir = entry.dataDir.absolutePath
            var r = WipiNative.nativeImportNumbered(dir, target, numberedKeep.absolutePath)
            if (r.startsWith("error:")) {
                // 还没有这个游戏的编号清单：先导出一次再导入
                val tmp = File(translateDir, "export.tmp.txt")
                WipiNative.nativeExportNumbered(dir, entry.gameFile.absolutePath, tmp.absolutePath)
                tmp.delete()
                r = WipiNative.nativeImportNumbered(dir, target, numberedKeep.absolutePath)
            }
            AppLog.i("txt: numbered import ${numberedKeep.name} -> $r")
        }
        if (!sharedTranslated.exists() || !privateSource.exists()) return
        if (looksNumbered(sharedTranslated)) return // 编号文件已按编号导入，不能再当逐行格式

        val sourceCount = privateSource.readLines().size
        val lines = sharedTranslated.readLines().toMutableList()
        if (lines.isNotEmpty()) lines[0] = lines[0].removePrefix("\uFEFF") // Windows 记事本的 BOM
        if (lines.size > sourceCount) {
            AppLog.w("txt: ${sharedTranslated.name} has ${lines.size} lines but source has $sourceCount; not imported")
            return
        }
        while (lines.size < sourceCount) lines.add("")

        translateDir.mkdirs()
        privateTranslated.writeText(lines.joinToString("\n") + "\n")
        val result = WipiNative.nativeTranslateImport(entry.dataDir.absolutePath, target)
        AppLog.i("txt: import ${sharedTranslated.name} -> $result")
    }

    /** 把原文同步到 txt/游戏名.txt（应用切到后台时也调用，防止被系统杀掉后丢失） */
    fun syncSource() {
        if (ownsFiles()) return
        try {
            if (privateSource.exists()) copyIfChanged(privateSource, sharedSource)
        } catch (e: Exception) {
            AppLog.e("txt: sync source failed", e)
        }
    }

    /** 游戏结束后：同步原文，并把当前译文（含用户译文和机器翻译，行号与原文一致）导出到 txt/ */
    fun exportAll() {
        if (!ownsFiles()) exportShared()
        // 专属配置文件夹里放编号格式（和「导出原文」一致）。不放在 exportShared 里：
        // 自带字库的游戏可能没有 source.txt，但游戏包和内存里扫到的原文仍然要导出
        profileDir?.let { GameProfiles.exportInto(it, entry, target) }
    }

    /** 有专用文件夹的游戏（简体中文目标）只读写专用文件夹，不再往 txt/ 放一份 */
    private fun ownsFiles(): Boolean = profileDir != null && target == "zh-CN"

    private fun exportShared() {
        try {
            if (!privateSource.exists()) return
            copyIfChanged(privateSource, sharedSource)
            // 游戏运行期间用户在 SD 卡上改过译文：先并入，再整份导出，避免被覆盖掉
            if (sharedTranslated.exists() && sharedTranslated.lastModified() > startedAt) importUserTranslation()
            val result = WipiNative.nativeTranslateExport(entry.dataDir.absolutePath, target)
            if (result.startsWith("ok:") && privateTranslated.exists()) {
                privateTranslated.copyTo(sharedTranslated, overwrite = true)
            }
            AppLog.i("txt: export ${sharedTranslated.name} -> $result")
        } catch (e: Exception) {
            AppLog.e("txt: export failed", e)
        }
    }

    private fun copyIfChanged(from: File, to: File) {
        if (to.exists() && to.length() == from.length() && to.lastModified() >= from.lastModified()) return
        from.copyTo(to, overwrite = true)
    }
}

/**
 * 游戏专属适配：共享文件夹/Game_translate_profile/<游戏>/ 下的 <游戏>_Code.txt（规则）和 <游戏>_译文.txt。
 * 安装包里带的游戏会自动创建文件；自己新建的文件夹同样生效，不用改模拟器。
 */
object GameProfiles {
    private const val DIR = "Game_translate_profile"

    /** 共享文件夹里和这个游戏匹配的专属配置文件夹；没有专属配置或没有存储权限时返回 null */
    fun dirFor(context: Context, settings: Settings, entry: GameEntry): File? {
        if (!SharedFiles.hasAccess(context)) return null
        return try {
            val root = File(SharedFiles.root(), DIR)
            copyBundled(context, root)
            find(root, settings, entry)?.first
        } catch (e: Exception) {
            AppLog.e("profile: lookup failed", e)
            null
        }
    }

    /**
     * 游戏库标记用：和这个游戏匹配的专属译文文件（只读，不创建任何文件）。
     * [rules] 是 [readRules] 的结果，整个库只读一次。
     */
    fun translationFor(rules: List<Pair<File, List<String>>>, entry: GameEntry, translated: String?): File? {
        val ids = listOf(entry.name, entry.filename, translated.orEmpty()).joinToString("\n")
        val dir = rules.firstOrNull { (_, marks) -> marks.any { ids.contains(it, ignoreCase = true) } }?.first ?: return null
        return LocalizedFiles.translationFile(dir)
    }

    /** 每个专属配置文件夹和它的 match 列表 */
    fun readRules(): List<Pair<File, List<String>>> =
        File(SharedFiles.root(), DIR).listFiles().orEmpty().filter { it.isDirectory }.sortedBy { it.name }.mapNotNull { dir ->
            val code = File(dir, "${dir.name}_Code.txt")
            if (!code.isFile) return@mapNotNull null
            dir to matchMarks(code.readText().removePrefix("\uFEFF"))
        }

    private fun matchMarks(code: String): List<String> = code.lineSequence().map { it.substringBefore('#') }
        .firstOrNull { it.substringBefore('=').trim() == "match" }
        ?.substringAfter('=')?.split(',', '，')?.map { it.trim() }?.filter { it.isNotEmpty() }.orEmpty()

    /** 这个游戏的导入导出是否只走专用文件夹：是就返回该文件夹。专用译文只支持简体中文目标 */
    fun exclusiveDir(context: Context, settings: Settings, entry: GameEntry): File? =
        if (settings.translation.target == "zh-CN") dirFor(context, settings, entry) else null

    /** 专用文件夹里某类文件的完整路径，kind 同 [copyExport] */
    fun fileIn(dir: File, kind: String): File = File(dir, "${dir.name}_${LocalizedFiles.kind(kind)}.txt")

    /** 以前放在 txt/ 里的这个游戏的文件移到 专用文件夹/旧版txt备份/，不删除；重名时加时间后缀 */
    fun retireTxt(dir: File, key: String) {
        try {
            val pattern = Regex("^" + Regex.escape(key) + "(\\.(export(\\.可疑)?|debug|[A-Za-z]{2,6}(-[A-Za-z0-9]{2,8})?(\\.numbered)?))?\\.txt$")
            val old = SharedFiles.txtDir().listFiles().orEmpty().filter { it.isFile && pattern.matches(it.name) }
            if (old.isEmpty()) return
            val backup = File(dir, if (LocalizedFiles.chinese()) "旧版txt备份" else "old-txt").apply { mkdirs() }
            for (f in old) {
                var dest = File(backup, f.name)
                if (dest.exists()) dest = File(backup, "${f.nameWithoutExtension}.${System.currentTimeMillis()}.txt")
                if (f.renameTo(dest)) AppLog.i("profile: moved txt/${f.name} into ${dir.name}")
                else AppLog.w("profile: could not move txt/${f.name}")
            }
        } catch (e: Exception) {
            AppLog.w("profile: retire txt failed: $e")
        }
    }

    /** 应用启动时就把自带的专属配置建好（并按系统语言改名） */
    fun prepare(context: Context) {
        try {
            copyBundled(context, File(SharedFiles.root(), DIR))
        } catch (e: Exception) {
            AppLog.w("profile: prepare failed: $e")
        }
    }

    /** 按 _Code.txt 的 match 找游戏的专属配置：返回（文件夹，规则内容） */
    private fun find(root: File, settings: Settings, entry: GameEntry): Pair<File, String>? {
        val ids = listOf(entry.name, entry.filename, GameListExport.displayNames(settings)[entry.name].orEmpty()).joinToString("\n")
        for (dir in root.listFiles().orEmpty().filter { it.isDirectory }.sortedBy { it.name }) {
            val codeFile = File(dir, "${dir.name}_Code.txt")
            if (!codeFile.isFile) continue
            val code = codeFile.readText().removePrefix("\uFEFF")
            val marks = matchMarks(code)
            if (marks.any { ids.contains(it, ignoreCase = true) }) return dir to code
        }
        return null
    }

    /**
     * 把一个导出成功的文件复制到专属配置文件夹，命名为 <游戏>_<kind>.txt。
     * kind 只用「导出原文 / 导出译文 / debug」，不会碰作为导入输入的 <游戏>_译文.txt。
     */
    fun copyExport(dir: File, kind: String, from: File) {
        try {
            val out = File(dir, "${dir.name}_${LocalizedFiles.kind(kind)}.txt")
            from.copyTo(out, overwrite = true)
            AppLog.i("profile: copied ${out.name}")
            // 原文旁边的“可疑短串”文件跟着走；这次没有就删掉上次的
            if (kind == "导出原文") {
                val suspect = File(from.parentFile, "${from.nameWithoutExtension}.可疑.txt")
                val copy = File(dir, "${dir.name}_${LocalizedFiles.kind("导出原文.可疑")}.txt")
                if (suspect.isFile) suspect.copyTo(copy, overwrite = true) else copy.delete()
            }
            if (kind == "导出译文") copyReports(dir, from)
        } catch (e: Exception) {
            AppLog.w("profile: copy $kind failed: $e")
        }
    }

    /** 译文旁边的“待翻译 / 待复查”清单改成专属文件名；这次没有就删掉上次的 */
    private fun copyReports(dir: File, translated: File) {
        for (kind in listOf("待翻译", "待复查")) {
            val from = File(translated.parentFile, "${translated.nameWithoutExtension}.$kind.txt")
            val to = fileIn(dir, kind)
            if (from.isFile) from.copyTo(to, overwrite = true) else to.delete()
        }
    }

    /** 直接在专属配置文件夹里生成编号原文和同编号的译文 */
    fun exportInto(dir: File, entry: GameEntry, target: String) {
        try {
            val data = entry.dataDir.absolutePath
            val source = File(dir, "${dir.name}_${LocalizedFiles.kind("导出原文")}.txt")
            val s = WipiNative.nativeExportNumbered(data, entry.gameFile.absolutePath, source.absolutePath)
            if (!s.startsWith("ok:")) {
                AppLog.i("profile: export ${source.name} -> $s")
                return
            }
            // 模拟器内核写出的“可疑”文件固定叫 *.可疑.txt，这里改成当前语言的名字
            val suspect = File(dir, "${source.nameWithoutExtension}.可疑.txt")
            val suspectName = File(dir, "${dir.name}_${LocalizedFiles.kind("导出原文.可疑")}.txt")
            if (suspect.isFile && suspect != suspectName) {
                suspectName.delete()
                suspect.renameTo(suspectName)
            }
            val translated = File(dir, "${dir.name}_${LocalizedFiles.kind("导出译文")}.txt")
            val n = WipiNative.nativeExportTranslations(data, target, translated.absolutePath)
            if (n.startsWith("ok:")) {
                copyReports(dir, translated)
                // 只留专属文件名的那份
                for (kind in listOf("待翻译", "待复查")) File(dir, "${translated.nameWithoutExtension}.$kind.txt").delete()
            }
            AppLog.i("profile: export ${source.name} -> $s, ${translated.name} -> $n")
        } catch (e: Exception) {
            AppLog.e("profile: export failed", e)
        }
    }

    /**
     * 每次启动游戏前调用（在 [SharedFiles.begin] 之后、启动模拟器之前）。
     * 返回用到的共享专属配置文件夹（没有匹配或没有存储权限时为 null）。
     */
    fun apply(context: Context, settings: Settings, entry: GameEntry): File? {
        WipiNative.nativeSetGameProfile("") // 清掉上一个游戏的规则
        try {
            copyVnetPatches(context)
            val shared = if (SharedFiles.hasAccess(context)) File(SharedFiles.root(), DIR).also { copyBundled(context, it) } else null
            // 没有存储权限时直接用安装包自带的规则
            val root = shared ?: File(context.cacheDir, DIR).also { it.deleteRecursively(); copyBundled(context, it) }
            val (dir, code) = find(root, settings, entry) ?: return null
            val sharedDir = dir.takeIf { shared != null }
            WipiNative.nativeSetGameProfile(code)
            AppLog.i("profile: ${dir.name} rules loaded")
            // 译文导入失败不能影响本局结束时的导出
            try {
                importTranslation(entry, settings.translation.target, LocalizedFiles.translationFile(dir), sharedDir)
            } catch (e: Exception) {
                AppLog.e("profile: translation import failed", e)
            }
            return sharedDir
        } catch (e: Exception) {
            AppLog.e("profile: load failed", e)
        }
        return null
    }

    /** 安装包自带的单游戏联网补丁放进 共享文件夹/vnet/；已有的文件不覆盖 */
    private fun copyVnetPatches(context: Context) {
        if (!SharedFiles.hasAccess(context)) return
        try {
            val dir = File(SharedFiles.root(), "vnet").apply { mkdirs() }
            for (name in context.assets.list("vnet").orEmpty()) {
                // 用户可能按旧说明放在共享文件夹根目录，那份优先级较低，一并视为已有
                val out = File(dir, name)
                if (out.exists() || File(SharedFiles.root(), name).exists()) continue
                context.assets.open("vnet/$name").use { input -> out.outputStream().use { input.copyTo(it) } }
            }
        } catch (e: Exception) {
            AppLog.w("vnet: copy bundled patches failed: $e")
        }
    }

    private fun copyBundled(context: Context, root: File) {
        root.mkdirs()
        LocalizedFiles.renameProfiles(root)
        // 说明文件按语言二选一
        File(root, if (LocalizedFiles.chinese()) "Guide.txt" else "说明.txt").delete()
        for (name in context.assets.list(DIR).orEmpty()) {
            val children = context.assets.list("$DIR/$name").orEmpty()
            if (children.isEmpty()) {
                val asset = if (LocalizedFiles.chinese()) "$DIR/$name" else "guide/Guide.txt"
                copy(context, asset, File(root, LocalizedFiles.guideName()))
            } else {
                val dir = File(root, LocalizedFiles.profileName(name)).apply { mkdirs() }
                for (child in children) {
                    val rest = child.removePrefix("${name}_").removeSuffix(".txt")
                    val file = if (child.startsWith("${name}_")) "${dir.name}_${LocalizedFiles.kind(rest)}.txt" else child
                    copy(context, "$DIR/$name/$child", File(dir, file))
                }
            }
        }
    }

    /** 已有的文件不覆盖。例外：上一版只有说明文字的 _Code.txt（没有 format =）换成规则版，旧文件留作 .bak */
    private fun copy(context: Context, asset: String, out: File) {
        if (out.exists()) {
            val oldNote = (out.name.endsWith("_Code.txt") && out.readLines().none { it.trimStart('\uFEFF', ' ').startsWith("format") }) ||
                (out.name == "说明.txt" && !out.readText().contains("可疑"))
            if (!oldNote) return
            out.copyTo(File(out.path + ".bak"), overwrite = true)
        }
        context.assets.open(asset).use { input -> out.outputStream().use { input.copyTo(it) } }
    }

    private fun importTranslation(entry: GameEntry, target: String, translated: File, sharedDir: File?) {
        if (target != "zh-CN" || !translated.isFile) return
        val translateDir = File(entry.dataDir, "translate").apply { mkdirs() }
        val data = entry.dataDir.absolutePath
        var r = WipiNative.nativeImportNumbered(data, target, translated.absolutePath)
        if (r.startsWith("error:")) {
            // 导入器要求先有这个游戏的编号清单
            val tmp = File(translateDir, "export.tmp.txt")
            val s = WipiNative.nativeExportNumbered(data, entry.gameFile.absolutePath, tmp.absolutePath)
            if (sharedDir != null && s.startsWith("ok:")) copyExport(sharedDir, "导出原文", tmp)
            tmp.delete()
            r = WipiNative.nativeImportNumbered(data, target, translated.absolutePath)
        }
        AppLog.i("profile: translation import ${translated.name} -> $r")
    }
}

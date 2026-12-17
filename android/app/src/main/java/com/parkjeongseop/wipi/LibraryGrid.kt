// Doja 风格分页游戏列表（每页 5 行）：排序（日期/ABC/大小）、实体方向键、A-Z 触摸定位、文件夹批量导入
package com.parkjeongseop.wipi

import android.content.Context
import android.icu.text.Transliterator
import android.net.Uri
import android.os.Build
import android.provider.DocumentsContract
import android.view.KeyEvent
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.zip.ZipInputStream

/** 实体按键转给当前的游戏列表（MainActivity.dispatchKeyEvent 调用） */
object LibraryKeys {
    var listener: ((KeyEvent) -> Boolean)? = null
}

private const val PAGE_SIZE = 5
private val LETTERS = ('A'..'Z').toList() + '#'

private val pinyin: Transliterator? by lazy {
    if (Build.VERSION.SDK_INT >= 29) Transliterator.getInstance("Han-Latin; Latin-ASCII") else null
}

/** 去掉 (KTF) 这类前缀后取首字母；韩文按罗马音，中文按拼音 */
private fun sortKey(name: String): Pair<Char, String> {
    val s = name.replace(Regex("^(\\s*[\\(\\[][^\\)\\]]*[\\)\\]])+"), "").trim().ifEmpty { name }
    val c = s.firstOrNull() ?: '#'
    val initial = when {
        c in '가'..'힣' -> {
            val i = c.code - 0xAC00
            val lead = "GGNDDRMBBSS?JJCKTPH"[i / 588]
            if (lead != '?') lead else "AAYYEEYYOWWOYUWWWYEUI"[i % 588 / 28]
        }
        c in '\u4e00'..'\u9fff' -> pinyin?.transliterate(c.toString())?.firstOrNull()?.uppercaseChar() ?: '#'
        else -> c.uppercaseChar()
    }
    return (if (initial in 'A'..'Z') initial else '#') to s.lowercase()
}

private fun formatSize(bytes: Long): String =
    if (bytes >= 1024 * 1024) String.format("%.1f MB", bytes / 1048576.0) else "${(bytes + 1023) / 1024} KB"

/**
 * Doja 风格的分页列表：每页 5 行（编号 + 图标 + 名称 + 大小），选中项高亮边框，
 * 右侧字母条（ABC 排序时可触摸滑动定位），底部 “< 第 x/y 页 共 n 个 >” 翻页栏。
 * 实体键：上下逐个移动（长按加速），左右整页翻（长按连续翻），确认键启动，菜单键打开菜单。
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun GameGrid(games: List<GameEntry>, keysEnabled: Boolean, onPlay: (GameEntry) -> Unit, onMenu: (GameEntry) -> Unit, menu: @Composable (GameEntry) -> Unit) {
    val prefs = LocalContext.current.getSharedPreferences("settings", Context.MODE_PRIVATE)
    var sort by remember { mutableStateOf(prefs.getString("librarySort", "abc") ?: "abc") }
    val sorted = remember(games, sort) {
        when (sort) {
            "date" -> games.sortedByDescending { it.gameFile.lastModified() }
            "size" -> games.sortedByDescending { it.gameFile.length() }
            else -> games.sortedWith(compareBy({ LETTERS.indexOf(sortKey(it.name).first) }, { sortKey(it.name).second }))
        }
    }
    var selected by remember(sort) { mutableIntStateOf(0) }
    val index = selected.coerceIn(0, (sorted.size - 1).coerceAtLeast(0))
    val pageCount = ((sorted.size + PAGE_SIZE - 1) / PAGE_SIZE).coerceAtLeast(1)
    val page = index / PAGE_SIZE
    val currentLetter = sorted.getOrNull(index)?.let { sortKey(it.name).first }

    fun movePage(delta: Int) {
        selected = (index + delta * PAGE_SIZE).coerceIn(0, sorted.lastIndex.coerceAtLeast(0))
    }

    DisposableEffect(keysEnabled, sorted) {
        val handler: (KeyEvent) -> Boolean = { e ->
            val down = e.action == KeyEvent.ACTION_DOWN
            val current = selected.coerceIn(0, sorted.lastIndex)
            // 长按上下逐渐加速（最多 10 倍）；左右短按翻一页，长按加速连翻
            val speed = 1 + (e.repeatCount / 6).coerceAtMost(9)
            val delta = when (e.keyCode) {
                KeyEvent.KEYCODE_DPAD_UP -> -speed
                KeyEvent.KEYCODE_DPAD_DOWN -> speed
                KeyEvent.KEYCODE_DPAD_LEFT -> -PAGE_SIZE * (1 + (e.repeatCount / 6).coerceAtMost(5))
                KeyEvent.KEYCODE_DPAD_RIGHT -> PAGE_SIZE * (1 + (e.repeatCount / 6).coerceAtMost(5))
                KeyEvent.KEYCODE_PAGE_UP -> -PAGE_SIZE
                KeyEvent.KEYCODE_PAGE_DOWN -> PAGE_SIZE
                else -> null
            }
            when {
                delta != null -> {
                    if (down) selected = (current + delta).coerceIn(0, sorted.lastIndex)
                    true
                }
                e.keyCode == KeyEvent.KEYCODE_DPAD_CENTER || e.keyCode == KeyEvent.KEYCODE_ENTER -> {
                    if (!down) onPlay(sorted[current])
                    true
                }
                e.keyCode == KeyEvent.KEYCODE_MENU -> {
                    if (!down) onMenu(sorted[current])
                    true
                }
                else -> false
            }
        }
        LibraryKeys.listener = if (!keysEnabled || sorted.isEmpty()) null else handler
        onDispose { LibraryKeys.listener = null }
    }

    val accent = MaterialTheme.colorScheme.primary
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp)) {
            listOf("date" to tr("日期", "Date"), "abc" to "ABC", "size" to tr("大小", "Size")).forEach { (id, label) ->
                TextButton(modifier = Modifier.weight(1f), onClick = {
                    sort = id
                    prefs.edit().putString("librarySort", id).apply()
                }) { Text(if (sort == id) "● $label" else label) }
            }
        }
        Row(Modifier.weight(1f).fillMaxWidth()) {
            // 当前页的 5 行
            Column(
                Modifier.weight(1f).fillMaxHeight().padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                for (slot in 0 until PAGE_SIZE) {
                    val i = page * PAGE_SIZE + slot
                    val game = sorted.getOrNull(i)
                    if (game == null) {
                        Spacer(Modifier.weight(1f))
                        continue
                    }
                    val isSelected = i == index
                    Box(Modifier.weight(1f).fillMaxWidth()) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            modifier = Modifier
                                .fillMaxSize()
                                .clip(RoundedCornerShape(14.dp))
                                .background(if (isSelected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface)
                                .border(
                                    if (isSelected) 3.dp else 1.dp,
                                    if (isSelected) accent else MaterialTheme.colorScheme.outline,
                                    RoundedCornerShape(14.dp),
                                )
                                .combinedClickable(onClick = { selected = i; onPlay(game) }, onLongClick = { selected = i; onMenu(game) })
                                .padding(horizontal = 8.dp, vertical = 4.dp),
                        ) {
                            Text(
                                "${i + 1}.",
                                fontSize = 11.sp,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.width(34.dp),
                                maxLines = 1,
                            )
                            Box(
                                Modifier.fillMaxHeight().aspectRatio(1f).padding(vertical = 2.dp)
                                    .clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceVariant),
                                Alignment.Center,
                            ) {
                                game.cover?.let {
                                    Image(it.asImageBitmap(), null, Modifier.fillMaxSize().padding(3.dp), filterQuality = FilterQuality.None)
                                } ?: Text(sortKey(game.name).first.toString())
                            }
                            Text(
                                game.name,
                                fontSize = 14.sp,
                                lineHeight = 17.sp,
                                fontWeight = if (isSelected) FontWeight.Bold else FontWeight.Normal,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                            )
                            Text(formatSize(game.gameFile.length()), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                        }
                        menu(game)
                    }
                }
            }
            if (sort == "abc") {
                // 右侧字母条：当前字母放大高亮；按住上下滑动即可定位
                Column(
                    Modifier.width(26.dp).fillMaxHeight().pointerInput(sorted) {
                        fun jump(y: Float) {
                            val letter = (y / size.height * LETTERS.size).toInt().coerceIn(0, LETTERS.lastIndex)
                            val target = sorted.indexOfFirst { LETTERS.indexOf(sortKey(it.name).first) >= letter }
                            selected = if (target < 0) sorted.lastIndex else target
                        }
                        awaitEachGesture {
                            jump(awaitFirstDown().position.y)
                            while (true) {
                                val change = awaitPointerEvent().changes.firstOrNull() ?: break
                                if (!change.pressed) break
                                jump(change.position.y)
                                change.consume()
                            }
                        }
                    },
                ) {
                    LETTERS.forEach {
                        val on = it == currentLetter
                        Box(Modifier.weight(1f).fillMaxWidth(), Alignment.Center) {
                            Text(
                                it.toString(),
                                fontSize = if (on) 15.sp else 9.sp,
                                lineHeight = if (on) 16.sp else 10.sp,
                                fontWeight = if (on) FontWeight.ExtraBold else FontWeight.Normal,
                                color = if (on) accent else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    }
                }
            }
        }
        // 底部翻页栏：< 第 x/y 页 共 n 个 >
        Row(
            Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceVariant).padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TextButton(onClick = { movePage(-1) }, enabled = page > 0) { Text("◀", fontSize = 18.sp, color = accent) }
            Text(
                tr("第${page + 1}/${pageCount}页 共${sorted.size}个", "Page ${page + 1}/$pageCount · ${sorted.size} games"),
                modifier = Modifier.weight(1f),
                textAlign = TextAlign.Center,
                fontSize = 14.sp,
            )
            TextButton(onClick = { movePage(1) }, enabled = page < pageCount - 1) { Text("▶", fontSize = 18.sp, color = accent) }
        }
    }
}

/** 包内有功能机游戏的特征文件才算游戏 */
private fun looksLikeGame(context: Context, uri: Uri): Boolean =
    context.contentResolver.openInputStream(uri)?.use { input ->
        val zip = ZipInputStream(input)
        generateSequence { zip.nextEntry }.any {
            val n = it.name.lowercase()
            n.endsWith("__adf__") || n.endsWith("app_info") || n.endsWith(".jar") || n.endsWith(".msd") ||
                n.endsWith(".jad") || n.endsWith(".class") || n == "meta-inf/manifest.mf"
        }
    } ?: false

/** 递归扫描文件夹并导入；已导入过的（同名同大小）跳过。返回 (导入, 跳过, 失败)。在后台线程调用。 */
fun importFolder(context: Context, tree: Uri, library: GameLibrary, progress: (String) -> Unit): Triple<Int, Int, Int> {
    val known = library.list().map { it.filename to it.gameFile.length() }.toHashSet()
    var added = 0
    var skipped = 0
    var failed = 0
    val folders = ArrayDeque(listOf(DocumentsContract.getTreeDocumentId(tree)))
    val columns = arrayOf(
        DocumentsContract.Document.COLUMN_DOCUMENT_ID,
        DocumentsContract.Document.COLUMN_DISPLAY_NAME,
        DocumentsContract.Document.COLUMN_MIME_TYPE,
        DocumentsContract.Document.COLUMN_SIZE,
    )
    while (folders.isNotEmpty()) {
        try {
            val children = DocumentsContract.buildChildDocumentsUriUsingTree(tree, folders.removeFirst())
            context.contentResolver.query(children, columns, null, null, null)?.use { c ->
                while (c.moveToNext()) {
                    val id = c.getString(0)
                    val name = c.getString(1) ?: continue
                    if (c.getString(2) == DocumentsContract.Document.MIME_TYPE_DIR) {
                        folders.add(id)
                        continue
                    }
                    if (!name.endsWith(".zip", true) && !name.endsWith(".jar", true)) continue
                    val size = c.getLong(3)
                    if ((name to size) in known || size > 64L * 1024 * 1024) {
                        skipped++
                        continue
                    }
                    progress(name)
                    try {
                        val uri = DocumentsContract.buildDocumentUriUsingTree(tree, id)
                        when {
                            !looksLikeGame(context, uri) -> skipped++
                            library.importGame(uri) != null -> { added++; known.add(name to size) }
                            else -> failed++
                        }
                    } catch (e: Exception) {
                        AppLog.e("import failed: $name", e)
                        failed++
                    }
                }
            }
        } catch (e: Exception) {
            AppLog.e("scan folder failed", e)
            failed++
        }
    }
    return Triple(added, skipped, failed)
}

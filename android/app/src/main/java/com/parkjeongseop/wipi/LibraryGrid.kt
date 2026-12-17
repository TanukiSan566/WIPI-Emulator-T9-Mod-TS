// 5 列游戏列表：排序（日期/ABC/大小）、实体方向键、A-Z 触摸定位、文件夹批量导入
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
import androidx.compose.foundation.lazy.grid.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.zip.ZipInputStream

/** 实体按键转给当前的游戏列表（MainActivity.dispatchKeyEvent 调用） */
object LibraryKeys {
    var listener: ((KeyEvent) -> Boolean)? = null
}

private const val COLS = 5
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
    val state = rememberLazyGridState()
    val index = selected.coerceIn(0, (sorted.size - 1).coerceAtLeast(0))

    // 选中项移出屏幕时跟着滚动
    LaunchedEffect(index, sorted) {
        val visible = state.layoutInfo.visibleItemsInfo
        val end = state.layoutInfo.viewportEndOffset
        val shown = visible.any { it.index == index && it.offset.y >= 0 && it.offset.y + it.size.height <= end }
        if (!shown) {
            val below = visible.isNotEmpty() && index > visible.first().index
            val rows = (visible.size / COLS - 1).coerceAtLeast(0)
            state.scrollToItem((if (below) index - rows * COLS else index).coerceAtLeast(0))
        }
    }

    DisposableEffect(keysEnabled, sorted) {
        val handler: (KeyEvent) -> Boolean = { e ->
            val down = e.action == KeyEvent.ACTION_DOWN
            val current = selected.coerceIn(0, sorted.lastIndex)
            val page = (state.layoutInfo.visibleItemsInfo.size / COLS).coerceAtLeast(1) * COLS
            // 长按上下逐渐加速；左右短按移动一格，长按翻页
            val speed = 1 + (e.repeatCount / 8).coerceAtMost(3)
            val delta = when (e.keyCode) {
                KeyEvent.KEYCODE_DPAD_UP -> -COLS * speed
                KeyEvent.KEYCODE_DPAD_DOWN -> COLS * speed
                KeyEvent.KEYCODE_DPAD_LEFT -> if (e.repeatCount > 0) -page else -1
                KeyEvent.KEYCODE_DPAD_RIGHT -> if (e.repeatCount > 0) page else 1
                KeyEvent.KEYCODE_PAGE_UP -> -page
                KeyEvent.KEYCODE_PAGE_DOWN -> page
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

    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp)) {
            listOf("date" to tr("日期", "Date"), "abc" to "ABC", "size" to tr("大小", "Size")).forEach { (id, label) ->
                TextButton(modifier = Modifier.weight(1f), onClick = {
                    sort = id
                    prefs.edit().putString("librarySort", id).apply()
                }) { Text(if (sort == id) "● $label" else label) }
            }
        }
        Row(Modifier.fillMaxSize()) {
            LazyVerticalGrid(
                columns = GridCells.Fixed(COLS),
                state = state,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp),
                modifier = Modifier.weight(1f).fillMaxHeight().padding(horizontal = 3.dp),
            ) {
                itemsIndexed(sorted, key = { _, g -> g.id }) { i, game ->
                    Box {
                        Column(
                            horizontalAlignment = Alignment.CenterHorizontally,
                            modifier = Modifier
                                .background(if (i == index) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surface)
                                .combinedClickable(onClick = { selected = i; onPlay(game) }, onLongClick = { selected = i; onMenu(game) })
                                .padding(2.dp),
                        ) {
                            Box(Modifier.fillMaxWidth().aspectRatio(1f).background(MaterialTheme.colorScheme.surfaceVariant), Alignment.Center) {
                                game.cover?.let {
                                    Image(it.asImageBitmap(), null, Modifier.fillMaxSize().padding(3.dp), filterQuality = FilterQuality.None)
                                } ?: Text(sortKey(game.name).first.toString())
                            }
                            Text(game.name, fontSize = 9.sp, lineHeight = 11.sp, minLines = 2, maxLines = 2, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
                        }
                        menu(game)
                    }
                }
            }
            if (sort == "abc") {
                // 按住上下滑动即可定位到字母
                Column(
                    Modifier.width(20.dp).fillMaxHeight().pointerInput(sorted) {
                        fun jump(y: Float) {
                            val letter = (y / size.height * LETTERS.size).toInt().coerceIn(0, LETTERS.lastIndex)
                            val target = sorted.indexOfFirst { LETTERS.indexOf(sortKey(it.name).first) >= letter }
                            selected = if (target < 0) sorted.lastIndex else target
                            state.requestScrollToItem(selected)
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
                        Box(Modifier.weight(1f).fillMaxWidth(), Alignment.Center) { Text(it.toString(), fontSize = 8.sp, lineHeight = 9.sp) }
                    }
                }
            }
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

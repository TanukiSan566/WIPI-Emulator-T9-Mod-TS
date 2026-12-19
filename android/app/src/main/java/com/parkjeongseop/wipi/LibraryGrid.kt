// Doja 风格分页游戏列表（每页 5 行）：排序（日期/ABC/大小）、实体方向键、A-Z 触摸定位、文件夹批量导入
package com.parkjeongseop.wipi

import android.content.Context
import android.icu.text.Transliterator
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.view.KeyEvent
import androidx.compose.foundation.*
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import java.util.zip.ZipInputStream
import kotlinx.coroutines.delay

/** 实体按键转给当前的游戏列表（MainActivity.dispatchKeyEvent 调用） */
object LibraryKeys {
    var listener: ((KeyEvent) -> Boolean)? = null

    /** 按住多久算长按 */
    const val LONG_PRESS_MS = 450L

    /**
     * 长按确认键弹出菜单后，这次按键剩下的事件（重复按下/松手）必须吞掉：
     * 弹菜单会让列表的按键监听被撤掉，这些事件会落到 Compose 的默认焦点（顶栏“批量导入”）上并触发点击。
     * 按键事件的 downTime 在同一次按压里不变，所以按它识别，不用清标志。
     */
    @Volatile var swallowDownTime = -1L

    fun isCenter(code: Int) = code == KeyEvent.KEYCODE_DPAD_CENTER || code == KeyEvent.KEYCODE_ENTER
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

/**
 * 游戏名：平时最多两行；光标停留超过 3 秒就改成单行滚动字幕，
 * 有译名时滚动的内容是「译名 (原名)」，让人看到原名。
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun GameTitle(shown: String, original: String, selected: Boolean, modifier: Modifier) {
    var scrolling by remember { mutableStateOf(false) }
    LaunchedEffect(selected, shown) {
        scrolling = false
        if (selected) {
            delay(3000)
            scrolling = true
        }
    }
    val text = if (scrolling && shown != original) "$shown ($original)" else shown
    Text(
        text,
        fontSize = 14.sp,
        lineHeight = 17.sp,
        fontWeight = if (selected) FontWeight.Bold else FontWeight.Normal,
        maxLines = if (scrolling) 1 else 2,
        softWrap = !scrolling,
        overflow = if (scrolling) TextOverflow.Clip else TextOverflow.Ellipsis,
        modifier = if (scrolling) modifier.basicMarquee(iterations = Int.MAX_VALUE, initialDelayMillis = 0) else modifier,
    )
}

private fun formatSize(bytes: Long): String =
    if (bytes >= 1024 * 1024) String.format("%.1f MB", bytes / 1048576.0) else "${(bytes + 1023) / 1024} KB"

private val WHEEL_CURRENT = Color(0xFFFFD600)
private const val WHEEL_SLOTS = 5

/**
 * Doja 风格的分页列表：每页 5 行（编号 + 图标 + 名称 + 大小），选中项高亮边框，
 * 右侧字母轮盘（只列出有游戏的字母，当前字母黄色放大，上下拖动/点按切换）+ 位置进度条，
 * 底部 “< 第 x/y 页 共 n 个 >” 翻页栏。
 * 实体键：上下逐个移动，长按加速并跨页、首尾循环；左右整页翻；确认键启动；
 * 左软键/菜单键：轻按 = 当前游戏菜单，长按 = 主菜单（排序、跳页、导入、设置）。
 * 确认键（中间键）：轻按 = 启动游戏，长按 = 当前游戏菜单（导出原文 / 导入翻译 / 导出翻译（排错）/ 测试声音 / 画面大小 / 删除）。
 * 启动位置：可选“上次玩的游戏”（默认）或“第一个”，在 ⋮ 菜单里切换。
 */
@OptIn(ExperimentalFoundationApi::class)
@Composable
fun GameGrid(
    games: List<GameEntry>,
    keysEnabled: Boolean,
    onPlay: (GameEntry) -> Unit,
    onMenu: (GameEntry) -> Unit,
    onImportFolder: () -> Unit = {},
    onAddGame: () -> Unit = {},
    onSettings: () -> Unit = {},
    /** 原名 → 译名（Game list_xx.txt）。有译名的游戏优先显示译名 */
    names: Map<String, String> = emptyMap(),
    menu: @Composable (GameEntry) -> Unit,
) {
    fun shown(g: GameEntry): String = names[g.name] ?: g.name
    val prefs = LocalContext.current.getSharedPreferences("settings", Context.MODE_PRIVATE)
    var sort by remember { mutableStateOf(prefs.getString("librarySort", "abc") ?: "abc") }
    val sorted = remember(games, sort, names) {
        when (sort) {
            "date" -> games.sortedByDescending { it.gameFile.lastModified() }
            "size" -> games.sortedByDescending { it.gameFile.length() }
            else -> games.sortedWith(compareBy({ LETTERS.indexOf(sortKey(shown(it)).first) }, { sortKey(shown(it)).second }))
        }
    }
    var startPos by remember { mutableStateOf(prefs.getString("libraryStartPos", "last") ?: "last") } // "last" | "first"
    // 记住上次玩的/打开菜单的游戏（用 id，增删游戏或换排序后仍能找到）
    fun markLast(game: GameEntry) = prefs.edit().putString("lastGameId", game.id).apply()
    val play = { game: GameEntry -> markLast(game); onPlay(game) }
    val openMenu = { game: GameEntry -> markLast(game); onMenu(game) }
    // 进入列表（或换排序）时的初始位置：上次玩的游戏在当前排序里的位置；找不到就是第一个
    var selected by remember(sort) {
        val lastId = prefs.getString("lastGameId", null)
        mutableIntStateOf(if (startPos == "last" && lastId != null) sorted.indexOfFirst { it.id == lastId }.coerceAtLeast(0) else 0)
    }
    var mainMenu by remember { mutableStateOf(false) }
    var jumpDialog by remember { mutableStateOf(false) }
    val index = selected.coerceIn(0, (sorted.size - 1).coerceAtLeast(0))
    val pageCount = ((sorted.size + PAGE_SIZE - 1) / PAGE_SIZE).coerceAtLeast(1)
    val page = index / PAGE_SIZE
    val currentLetter = sorted.getOrNull(index)?.let { sortKey(shown(it)).first }
    // 轮盘上只放有游戏的字母（没有死停靠点）
    val activeLetters = remember(sorted, sort, names) {
        if (sort != "abc") emptyList() else LETTERS.filter { l -> sorted.any { sortKey(shown(it)).first == l } }
    }

    fun movePage(delta: Int) {
        selected = (index + delta * PAGE_SIZE).coerceIn(0, sorted.lastIndex.coerceAtLeast(0))
    }

    val softKey = remember { booleanArrayOf(false, false) } // [按下中, 已触发长按]
    val centerKey = remember { booleanArrayOf(false, false) } // 确认键：[按下中, 已触发长按]
    val centerTimer = remember { Handler(Looper.getMainLooper()) }
    val centerTask = remember { arrayOfNulls<Runnable>(1) }
    val centerDown = remember { longArrayOf(-1L) } // 当前这次确认键按压的 downTime
    val overlayOpen = mainMenu || jumpDialog

    DisposableEffect(keysEnabled, sorted, overlayOpen) {
        val handler: (KeyEvent) -> Boolean = { e ->
            val down = e.action == KeyEvent.ACTION_DOWN
            val current = selected.coerceIn(0, sorted.lastIndex)
            val last = sorted.lastIndex
            // 长按时越过首尾回绕到另一端（短按停在首尾）
            fun move(delta: Int): Int {
                val t = current + delta
                return when {
                    t > last -> if (e.repeatCount > 0 && current == last) 0 else last
                    t < 0 -> if (e.repeatCount > 0 && current == 0) last else 0
                    else -> t
                }
            }
            val speed = 1 + (e.repeatCount / 6).coerceAtMost(9)
            val pageSpeed = 1 + (e.repeatCount / 6).coerceAtMost(5)
            val delta = when (e.keyCode) {
                KeyEvent.KEYCODE_DPAD_UP -> -speed
                KeyEvent.KEYCODE_DPAD_DOWN -> speed
                KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_PAGE_UP -> -PAGE_SIZE * pageSpeed
                KeyEvent.KEYCODE_DPAD_RIGHT, KeyEvent.KEYCODE_PAGE_DOWN -> PAGE_SIZE * pageSpeed
                else -> null
            }
            when {
                delta != null -> {
                    if (down) selected = move(delta)
                    true
                }
                LibraryKeys.isCenter(e.keyCode) -> {
                    // 有的机器的确认键按住时不发“重复按下”事件，所以不能只靠 repeatCount：
                    // 按下时起一个计时器，到点就自动弹出菜单（不用等松手）；松手时再按按住的时长兜底判断一次
                    val game = sorted[current]
                    if (down) centerDown[0] = e.downTime
                    fun fire() {
                        if (centerKey[0] && !centerKey[1]) {
                            centerKey[1] = true
                            LibraryKeys.swallowDownTime = centerDown[0]
                            openMenu(game) // 长按 = 游戏菜单
                        }
                    }
                    if (down) {
                        if (e.repeatCount == 0) {
                            centerKey[0] = true; centerKey[1] = false
                            centerTask[0]?.let { centerTimer.removeCallbacks(it) }
                            val task = Runnable { fire() }
                            centerTask[0] = task
                            centerTimer.postDelayed(task, LibraryKeys.LONG_PRESS_MS)
                        } else if (e.isLongPress || e.eventTime - e.downTime >= LibraryKeys.LONG_PRESS_MS) fire()
                    } else {
                        centerTask[0]?.let { centerTimer.removeCallbacks(it) }
                        if (centerKey[0] && !centerKey[1]) {
                            if (e.eventTime - e.downTime >= LibraryKeys.LONG_PRESS_MS) { LibraryKeys.swallowDownTime = e.downTime; openMenu(game) } // 长按 = 游戏菜单
                            else play(game) // 轻按 = 启动游戏
                        }
                        centerKey[0] = false; centerKey[1] = false
                    }
                    true
                }
                e.keyCode == KeyEvent.KEYCODE_MENU || e.keyCode == KeyEvent.KEYCODE_SOFT_LEFT -> {
                    if (down) {
                        if (e.repeatCount == 0) { softKey[0] = true; softKey[1] = false }
                        else if (softKey[0] && !softKey[1]) { softKey[1] = true; mainMenu = true } // 长按 = 主菜单
                    } else {
                        if (softKey[0] && !softKey[1]) openMenu(sorted[current]) // 轻按 = 游戏菜单
                        softKey[0] = false; softKey[1] = false
                    }
                    true
                }
                else -> false
            }
        }
        LibraryKeys.listener = if (!keysEnabled || sorted.isEmpty() || overlayOpen) null else handler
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
            Box {
                TextButton(onClick = { mainMenu = true }) { Text("⋮", fontSize = 18.sp) }
                DropdownMenu(expanded = mainMenu, onDismissRequest = { mainMenu = false }) {
                    listOf("date" to tr("按日期排序", "Sort by date"), "abc" to tr("按 ABC 排序", "Sort by ABC"), "size" to tr("按大小排序", "Sort by size")).forEach { (id, label) ->
                        DropdownMenuItem(text = { Text(if (sort == id) "● $label" else label) }, onClick = {
                            sort = id; prefs.edit().putString("librarySort", id).apply(); mainMenu = false
                        })
                    }
                    HorizontalDivider()
                    listOf("last" to tr("启动位置：上次玩的游戏", "Start at: last played"), "first" to tr("启动位置：第一个游戏", "Start at: first game")).forEach { (id, label) ->
                        DropdownMenuItem(text = { Text(if (startPos == id) "● $label" else label) }, onClick = {
                            startPos = id; prefs.edit().putString("libraryStartPos", id).apply(); mainMenu = false
                        })
                    }
                    HorizontalDivider()
                    DropdownMenuItem(text = { Text(tr("跳转到页…", "Go to page…")) }, onClick = { mainMenu = false; jumpDialog = true })
                    DropdownMenuItem(text = { Text(tr("批量导入文件夹", "Import folder")) }, onClick = { mainMenu = false; onImportFolder() })
                    DropdownMenuItem(text = { Text(tr("添加游戏", "Add game")) }, onClick = { mainMenu = false; onAddGame() })
                    DropdownMenuItem(text = { Text(tr("设置 / 按键映射", "Settings / key mapping")) }, onClick = { mainMenu = false; onSettings() })
                }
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
                                .combinedClickable(onClick = { selected = i; play(game) }, onLongClick = { selected = i; openMenu(game) })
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
                                } ?: Text(sortKey(shown(game)).first.toString())
                            }
                            GameTitle(
                                shown = shown(game),
                                original = game.name,
                                selected = isSelected,
                                modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                            )
                            Text(formatSize(game.gameFile.length()), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                        }
                        menu(game)
                    }
                }
            }
            if (sort == "abc" && activeLetters.isNotEmpty()) {
                // 右侧字母轮盘：5 个字母，当前字母黄色放大；上下拖动逐个切换，点按直接跳
                val n = activeLetters.size
                val cur = activeLetters.indexOf(currentLetter).coerceAtLeast(0)
                val start = if (n <= WHEEL_SLOTS) 0 else (cur - 1).coerceIn(0, n - WHEEL_SLOTS)
                Row(Modifier.fillMaxHeight()) {
                    Column(
                        Modifier.width(34.dp).fillMaxHeight().pointerInput(activeLetters, sorted) {
                            fun letterNow(): Int =
                                activeLetters.indexOf(sortKey(shown(sorted[selected.coerceIn(0, sorted.lastIndex)])).first).coerceAtLeast(0)
                            fun jumpTo(letterIdx: Int) {
                                val letter = activeLetters[letterIdx.coerceIn(0, activeLetters.lastIndex)]
                                val target = sorted.indexOfFirst { sortKey(shown(it)).first == letter }
                                if (target >= 0) selected = target
                            }
                            awaitEachGesture {
                                val down = awaitFirstDown()
                                val cell = size.height / WHEEL_SLOTS.toFloat()
                                val wheelStart = if (n <= WHEEL_SLOTS) 0 else (letterNow() - 1).coerceIn(0, n - WHEEL_SLOTS)
                                var moved = false
                                var acc = 0f
                                var lastY = down.position.y
                                while (true) {
                                    val change = awaitPointerEvent().changes.firstOrNull() ?: break
                                    if (!change.pressed) break
                                    val y = change.position.y
                                    if (!moved && kotlin.math.abs(y - down.position.y) > viewConfiguration.touchSlop) {
                                        moved = true
                                        lastY = y
                                        continue
                                    }
                                    if (moved) {
                                        acc += -(y - lastY) / cell * 1.4f
                                        lastY = y
                                        while (kotlin.math.abs(acc) >= 1f) {
                                            val s = if (acc > 0) 1 else -1
                                            jumpTo(letterNow() + s)
                                            acc -= s
                                        }
                                        change.consume()
                                    }
                                }
                                if (!moved) jumpTo(wheelStart + (down.position.y / cell).toInt().coerceIn(0, WHEEL_SLOTS - 1))
                            }
                        },
                    ) {
                        for (slot in 0 until minOf(WHEEL_SLOTS, n)) {
                            val letter = activeLetters[start + slot]
                            val on = letter == currentLetter
                            Box(Modifier.weight(1f).fillMaxWidth(), Alignment.Center) {
                                Text(
                                    letter.toString(),
                                    fontSize = if (on) 28.sp else 15.sp,
                                    fontWeight = if (on) FontWeight.ExtraBold else FontWeight.Normal,
                                    color = if (on) WHEEL_CURRENT else MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                    // 位置条：当前游戏在整个库里的位置
                    val progress = if (sorted.size <= 1) 0f else index / (sorted.size - 1).toFloat()
                    Column(Modifier.width(4.dp).fillMaxHeight().padding(vertical = 6.dp).background(MaterialTheme.colorScheme.outline.copy(alpha = 0.3f))) {
                        Spacer(Modifier.weight(progress.coerceAtLeast(0.0001f)))
                        Box(Modifier.fillMaxWidth().height(22.dp).background(WHEEL_CURRENT))
                        Spacer(Modifier.weight((1f - progress).coerceAtLeast(0.0001f)))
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
                modifier = Modifier.weight(1f).clickable { jumpDialog = true },
                textAlign = TextAlign.Center,
                fontSize = 14.sp,
            )
            TextButton(onClick = { movePage(1) }, enabled = page < pageCount - 1) { Text("▶", fontSize = 18.sp, color = accent) }
        }
    }

    if (jumpDialog) {
        var text by remember { mutableStateOf("") }
        val go = {
            text.toIntOrNull()?.let { n -> selected = ((n.coerceIn(1, pageCount) - 1) * PAGE_SIZE).coerceAtMost(sorted.lastIndex) }
            jumpDialog = false
        }
        AlertDialog(
            onDismissRequest = { jumpDialog = false },
            title = { Text(tr("跳转到页（1–$pageCount）", "Go to page (1–$pageCount)")) },
            text = {
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it.filter(Char::isDigit).take(5) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                )
            },
            confirmButton = { TextButton(onClick = go) { Text(tr("跳转", "Go")) } },
            dismissButton = { TextButton(onClick = { jumpDialog = false }) { Text(tr("取消", "Cancel")) } },
        )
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

// Doja 风格分页游戏列表（每页 5 行）：排序（日期/ABC/大小）、实体方向键、A-Z 触摸定位、搜索（含 T9 数字）、文件夹批量导入
package com.parkjeongseop.wipi

import androidx.compose.ui.text.style.TextDecoration
import android.content.Context
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.draw.drawBehind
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
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay

/** 实体按键转给当前的游戏列表（MainActivity.dispatchKeyEvent 调用） */
object LibraryKeys {
    var listener: ((KeyEvent) -> Boolean)? = null

    /** 按住多久算长按 */
    const val LONG_PRESS_MS = 450L

    /**
     * 长按确认键弹出菜单后，这次按键剩下的事件（重复按下/松手）必须吞掉：
     * 弹菜单会让列表的按键监听被撤掉，这些事件会落到 Compose 的默认焦点（顶栏按钮）上并触发点击。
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

private val pinyinCache = HashMap<Char, String?>()

private fun pinyinOf(c: Char): String? =
    pinyinCache.getOrPut(c) { pinyin?.transliterate(c.toString()) }

/** 实体键打出的搜索字符（数字或字母）；其他键返回 null */
private fun typedChar(e: KeyEvent): Char? = when {
    e.isCtrlPressed || e.isMetaPressed -> null
    e.keyCode in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> '0' + (e.keyCode - KeyEvent.KEYCODE_0)
    e.keyCode in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 -> '0' + (e.keyCode - KeyEvent.KEYCODE_NUMPAD_0)
    else -> e.unicodeChar.toChar().takeIf { it.isLetter() }
}

private val TAG_PREFIX = Regex("^(\\s*[\\(\\[][^\\)\\]]*[\\)\\]])+")
private val sortKeys = java.util.concurrent.ConcurrentHashMap<String, Pair<Char, String>>()

/** 排序用的键，每个名字只算一次（拼音转换很慢，排序时会反复用到） */
private fun sortKey(name: String): Pair<Char, String> = sortKeys.getOrPut(name) { makeSortKey(name) }

/** 排好序的列表缓存：切换排序、玩完游戏回到列表时直接用。只在界面线程访问 */
private object SortedCache {
    private var games: List<GameEntry>? = null
    private var names: Map<String, String>? = null
    private val lists = HashMap<String, List<GameEntry>>()

    fun get(games: List<GameEntry>, names: Map<String, String>, mode: String, build: () -> List<GameEntry>): List<GameEntry> {
        if (games != this.games || names != this.names) {
            lists.clear()
            this.games = games
            this.names = names
        }
        return lists.getOrPut(mode, build)
    }
}

/** 搜索索引缓存：同一个游戏只建一次 */
private val searchEntries = HashMap<List<String>, GameSearch.Entry>()

/** 去掉 (KTF) 这类前缀后取首字母；韩文按罗马音，中文按拼音 */
private fun makeSortKey(name: String): Pair<Char, String> {
    val s = name.replace(TAG_PREFIX, "").trim().ifEmpty { name }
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

/** 画一颗尽量大的五角星。内圈比标准星形胖一些，三位数字放得下 */
private fun DrawScope.drawStar(color: Color) {
    val outer = minOf(size.width / 1.902f, size.height / 1.809f)
    val inner = outer * 0.55f
    val cx = size.width / 2
    val cy = size.height / 2 + outer * 0.095f
    val path = Path()
    for (k in 0 until 10) {
        val r = if (k % 2 == 0) outer else inner
        val angle = Math.toRadians(k * 36.0 - 90)
        val x = cx + r * kotlin.math.cos(angle).toFloat()
        val y = cy + r * kotlin.math.sin(angle).toFloat()
        if (k == 0) path.moveTo(x, y) else path.lineTo(x, y)
    }
    path.close()
    drawPath(path, color)
}
private const val WHEEL_SLOTS = 5

/**
 * Doja 风格的分页列表：每页 5 行（编号 + 图标 + 名称 + 大小），选中项高亮边框，
 * 右侧字母轮盘（只列出有游戏的字母，当前字母黄色放大，上下拖动/点按切换）+ 位置进度条，
 * 底部 “< 第 x/y 页 共 n 个 >” 翻页栏。
 * 实体键：上下逐个移动，长按加速并跨页、首尾循环；左右整页翻；确认键启动；
 * 左软键/菜单键：轻按 = 当前游戏菜单，长按 = 主菜单（排序、跳页、导入、设置）。
 * 确认键（中间键）：轻按 = 启动游戏，长按 = 当前游戏菜单（导出原文 / 导入翻译 / 导出翻译（排错）/ 测试声音 / 画面大小 / 删除）。
 * 启动位置：可选“上次玩的游戏”（默认）或“第一个”，在 ⋮ 菜单里切换。
 * 搜索：直接按数字键（T9）或点 🔍；# 键或点输入框调出输入法打中文/英文/韩文；* 清空；返回键删一个字，删空后退出搜索。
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
    /** 游戏 id → 已有译文的语言代码 */
    badges: Map<String, List<String>> = emptyMap(),
    /** 要把光标移过去的游戏 id（原文页的“在游戏列表中定位”），移完调用 [onLocated] */
    locateId: String? = null,
    onLocated: () -> Unit = {},
    menu: @Composable (GameEntry) -> Unit,
) {
    fun shown(g: GameEntry): String = names[g.name] ?: g.name
    val context = LocalContext.current
    val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    remember { Favorites.load(context) }
    val favorites = Favorites.ids
    var sort by remember { mutableStateOf(prefs.getString("librarySort", "abc") ?: "abc") }
    // 收藏夹（sort == "fav"）按 ABC 排，只显示收藏的游戏
    val ordered = remember(games, sort, names) {
        val mode = if (sort == "fav") "abc" else sort
        SortedCache.get(games, names, mode) {
            when (mode) {
                "date" -> games.sortedByDescending { it.modified }
                "size" -> games.sortedByDescending { it.size }
                else -> games.sortedWith(compareBy({ LETTERS.indexOf(sortKey(shown(it)).first) }, { sortKey(shown(it)).second }))
            }
        }
    }
    // 不在收藏夹时，收藏变化不会换列表对象，后面的东西都不用重算
    val sorted = remember(ordered, sort, favorites) {
        if (sort == "fav") ordered.filter { it.id in favorites } else ordered
    }
    fun changeSort(id: String) {
        sort = id
        prefs.edit().putString("librarySort", id).apply()
    }
    var startPos by remember { mutableStateOf(prefs.getString("libraryStartPos", "last") ?: "last") } // "last" | "first"
    // 记住上次玩的/打开菜单的游戏（用 id，增删游戏或换排序后仍能找到）
    fun markLast(game: GameEntry) = prefs.edit().putString("lastGameId", game.id).apply()
    val play = { game: GameEntry -> markLast(game); onPlay(game) }
    val openMenu = { game: GameEntry -> markLast(game); onMenu(game) }
    // 光标按游戏 id 记，不按序号：译名是后台读进来的，读完列表会重新排序，记序号会指到别的游戏
    fun startId(): String? = if (startPos == "last") prefs.getString("lastGameId", null) else null
    var selectedId by remember(sort) { mutableStateOf(startId()) }
    var fallback by remember(sort) { mutableIntStateOf(0) } // 找不到这个 id（比如刚删掉）时停在原来的位置
    fun mainIndex(): Int {
        val i = sorted.indexOfFirst { it.id == selectedId }
        return if (i >= 0) i else fallback.coerceIn(0, (sorted.size - 1).coerceAtLeast(0))
    }
    // 收藏排序里取消收藏时，光标留在原来的位置，不跟着游戏跳到后面
    val previousFavorites = remember { arrayOf(favorites) }
    LaunchedEffect(favorites) {
        val removed = previousFavorites[0] - favorites
        previousFavorites[0] = favorites
        if (sort == "fav" && selectedId in removed) selectedId = null
    }
    // 搜索状态
    var searching by remember { mutableStateOf(false) }
    var field by remember { mutableStateOf(TextFieldValue("")) }
    var hit by remember { mutableIntStateOf(0) } // 搜索结果里的光标
    var typing by remember { mutableStateOf(false) } // 输入框有焦点（正在用输入法）
    var focusRequest by remember { mutableStateOf(false) }
    val fieldFocus = remember { FocusRequester() }
    val focusManager = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    // 只有搜索时才建索引
    val entries = remember(sorted, names, searching) {
        if (!searching) emptyList() else sorted.map { g ->
            val keys = listOf(shown(g), g.name, g.filename.substringBeforeLast('.'))
            searchEntries.getOrPut(keys) { GameSearch.Entry(keys, ::pinyinOf) }
        }
    }
    val query = if (searching) field.text else ""
    val filtering = GameSearch.normalize(query).isNotEmpty()
    val list = remember(sorted, entries, query) {
        if (filtering) GameSearch.search(entries, query).map { sorted[it] } else sorted
    }
    fun currentIndex(): Int = if (filtering) hit.coerceIn(0, (list.size - 1).coerceAtLeast(0)) else mainIndex()
    fun select(i: Int) {
        if (filtering) hit = i
        else {
            selectedId = sorted.getOrNull(i)?.id
            fallback = i
        }
    }
    fun setQuery(text: String) {
        field = TextFieldValue(text, TextRange(text.length))
        hit = 0
    }
    fun leaveField() {
        typing = false
        keyboard?.hide()
        focusManager.clearFocus()
    }
    fun closeSearch() {
        leaveField()
        searching = false
        focusRequest = false
        setQuery("")
    }
    fun openTextInput() {
        searching = true
        focusRequest = true
    }
    LaunchedEffect(locateId, sort) {
        val id = locateId ?: return@LaunchedEffect
        // 要定位的游戏不在收藏夹里：先切回 ABC，下一轮再定位
        if (sort == "fav" && sorted.none { it.id == id }) {
            changeSort("abc")
            return@LaunchedEffect
        }
        val at = sorted.indexOfFirst { it.id == id }
        if (at >= 0) {
            closeSearch() // 搜索结果里可能没有这个游戏
            markLast(sorted[at])
            selectedId = id
            fallback = at
        }
        onLocated()
    }
    var mainMenu by remember { mutableStateOf(false) }
    var jumpDialog by remember { mutableStateOf(false) }
    val index = currentIndex()
    val pageCount = ((list.size + PAGE_SIZE - 1) / PAGE_SIZE).coerceAtLeast(1)
    val page = index / PAGE_SIZE
    val currentLetter = list.getOrNull(index)?.let { sortKey(shown(it)).first }
    // 轮盘上只放有游戏的字母（没有死停靠点）
    val byLetter = sort == "abc" || sort == "fav"
    val activeLetters = remember(sorted, sort, names) {
        if (!byLetter) emptyList() else sorted.mapTo(HashSet()) { sortKey(shown(it)).first }.let { used -> LETTERS.filter { it in used } }
    }

    fun movePage(delta: Int) {
        select((index + delta * PAGE_SIZE).coerceIn(0, list.lastIndex.coerceAtLeast(0)))
    }

    val softKey = remember { booleanArrayOf(false, false) } // [按下中, 已触发长按]
    val centerKey = remember { booleanArrayOf(false, false) } // 确认键：[按下中, 已触发长按]
    val centerTimer = remember { Handler(Looper.getMainLooper()) }
    val centerTask = remember { arrayOfNulls<Runnable>(1) }
    val centerDown = remember { longArrayOf(-1L) } // 当前这次确认键按压的 downTime
    val overlayOpen = mainMenu || jumpDialog

    // sort 必须在这里：换排序会换掉光标状态，按键处理要跟着换
    DisposableEffect(keysEnabled, sort, sorted, list, filtering, overlayOpen) {
        val handler: (KeyEvent) -> Boolean = { e ->
            val down = e.action == KeyEvent.ACTION_DOWN
            val current = currentIndex()
            val last = list.lastIndex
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
            val ch = typedChar(e)
            val isBack = e.keyCode == KeyEvent.KEYCODE_BACK || e.keyCode == KeyEvent.KEYCODE_DEL
            val vertical = e.keyCode == KeyEvent.KEYCODE_DPAD_UP || e.keyCode == KeyEvent.KEYCODE_DPAD_DOWN
            when {
                // 搜索中按返回/删除键：删一个字（按住则全清），没字了就退出搜索
                searching && isBack -> {
                    if (down) {
                        when {
                            field.text.isEmpty() -> if (e.repeatCount == 0) closeSearch()
                            e.repeatCount == 0 -> setQuery(field.text.dropLast(1))
                            else -> setQuery("")
                        }
                    }
                    true
                }
                // 正在用输入法：上下键/确认键回到列表，其余按键留给输入框
                typing && (vertical || LibraryKeys.isCenter(e.keyCode)) -> {
                    if (down && e.repeatCount == 0) {
                        leaveField()
                        LibraryKeys.swallowDownTime = e.downTime
                    }
                    true
                }
                typing -> false
                // T9 直接搜索：按数字（或实体字母键）就开始
                ch != null -> {
                    if (down && e.repeatCount == 0) {
                        searching = true
                        setQuery(field.text + ch)
                    }
                    true
                }
                e.keyCode == KeyEvent.KEYCODE_POUND -> {
                    if (down && e.repeatCount == 0) openTextInput()
                    true
                }
                searching && e.keyCode == KeyEvent.KEYCODE_STAR -> {
                    if (down) setQuery("")
                    true
                }
                delta != null -> {
                    if (down && list.isNotEmpty()) select(move(delta))
                    true
                }
                list.isEmpty() -> LibraryKeys.isCenter(e.keyCode)
                LibraryKeys.isCenter(e.keyCode) -> {
                    // 有的机器的确认键按住时不发“重复按下”事件，所以不能只靠 repeatCount：
                    // 按下时起一个计时器，到点就自动弹出菜单（不用等松手）；松手时再按按住的时长兜底判断一次
                    val game = list[current]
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
                        // 轻按 = 游戏菜单；收藏夹是空的时候打开主菜单
                        if (softKey[0] && !softKey[1]) list.getOrNull(current)?.let(openMenu) ?: run { mainMenu = true }
                        softKey[0] = false; softKey[1] = false
                    }
                    true
                }
                else -> false
            }
        }
        LibraryKeys.listener = if (!keysEnabled || games.isEmpty() || overlayOpen) null else handler
        onDispose { LibraryKeys.listener = null }
    }

    val accent = MaterialTheme.colorScheme.primary
    Column(Modifier.fillMaxSize()) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 4.dp)) {
            listOf("date" to tr("日期", "Date"), "abc" to "ABC", "size" to tr("大小", "Size")).forEach { (id, label) ->
                TextButton(modifier = Modifier.weight(1f), contentPadding = PaddingValues(0.dp), onClick = { changeSort(id) }) {
                    // 小屏幕上按钮不换行，用加粗下划线表示当前排序
                    Text(
                        label,
                        maxLines = 1,
                        softWrap = false,
                        fontWeight = if (sort == id) FontWeight.ExtraBold else FontWeight.Normal,
                        textDecoration = if (sort == id) TextDecoration.Underline else TextDecoration.None,
                    )
                }
            }
            // 收藏夹开关：亮黄星 = 只看收藏，熄灭 = 回到 ABC
            TextButton(modifier = Modifier.weight(1f), contentPadding = PaddingValues(0.dp), onClick = { changeSort(if (sort == "fav") "abc" else "fav") }) {
                Text(
                    if (sort == "fav") "★" else "☆",
                    fontSize = 20.sp,
                    maxLines = 1,
                    color = if (sort == "fav") WHEEL_CURRENT else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            IconButton(modifier = Modifier.size(36.dp), onClick = { if (searching) closeSearch() else openTextInput() }) {
                Icon(Icons.Filled.Search, tr("搜索", "Search"), tint = accent)
            }
            Box {
                IconButton(modifier = Modifier.size(36.dp), onClick = { mainMenu = true }) { Text("⋮", fontSize = 18.sp) }
                DropdownMenu(expanded = mainMenu, onDismissRequest = { mainMenu = false }) {
                    listOf("date" to tr("按日期排序", "Sort by date"), "abc" to tr("按 ABC 排序", "Sort by ABC"), "size" to tr("按大小排序", "Sort by size"), "fav" to tr("收藏夹", "Favorites")).forEach { (id, label) ->
                        DropdownMenuItem(text = { Text(if (sort == id) "● $label" else label) }, onClick = {
                            changeSort(id); mainMenu = false
                        })
                    }
                    HorizontalDivider()
                    listOf("last" to tr("启动位置：上次玩的游戏", "Start at: last played"), "first" to tr("启动位置：第一个游戏", "Start at: first game")).forEach { (id, label) ->
                        DropdownMenuItem(text = { Text(if (startPos == id) "● $label" else label) }, onClick = {
                            startPos = id; prefs.edit().putString("libraryStartPos", id).apply(); mainMenu = false
                        })
                    }
                    HorizontalDivider()
                    DropdownMenuItem(text = { Text(tr("搜索游戏", "Search games")) }, onClick = { mainMenu = false; openTextInput() })
                    DropdownMenuItem(text = { Text(tr("跳转到页…", "Go to page…")) }, onClick = { mainMenu = false; jumpDialog = true })
                    DropdownMenuItem(text = { Text(tr("批量导入文件夹", "Import folder")) }, onClick = { mainMenu = false; onImportFolder() })
                    DropdownMenuItem(text = { Text(tr("添加游戏", "Add game")) }, onClick = { mainMenu = false; onAddGame() })
                    DropdownMenuItem(text = { Text(tr("设置 / 按键映射", "Settings / key mapping")) }, onClick = { mainMenu = false; onSettings() })
                }
            }
        }
        if (searching) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.padding(horizontal = 10.dp).fillMaxWidth()
                    .border(1.dp, accent, RoundedCornerShape(12.dp)).padding(start = 10.dp),
            ) {
                Box(Modifier.weight(1f).padding(vertical = 8.dp)) {
                    if (field.text.isEmpty()) {
                        Text(tr("按数字键搜索，# 键打字", "Type digits, # for keyboard"), fontSize = 14.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                    }
                    BasicTextField(
                        value = field,
                        onValueChange = {
                            if (it.text != field.text) hit = 0
                            field = it
                        },
                        singleLine = true,
                        textStyle = TextStyle(color = MaterialTheme.colorScheme.onSurface, fontSize = 16.sp),
                        cursorBrush = SolidColor(accent),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                        keyboardActions = KeyboardActions(onSearch = { leaveField() }),
                        modifier = Modifier.fillMaxWidth().focusRequester(fieldFocus).onFocusChanged { typing = it.isFocused },
                    )
                }
                Text("✕", fontSize = 16.sp, modifier = Modifier.clickable { closeSearch() }.padding(horizontal = 12.dp, vertical = 8.dp))
            }
            // 输入框出现之后才能要焦点
            LaunchedEffect(focusRequest) {
                if (focusRequest) {
                    fieldFocus.requestFocus()
                    keyboard?.show()
                    focusRequest = false
                }
            }
        }
        Row(Modifier.weight(1f).fillMaxWidth()) {
            // 当前页的 5 行
            Column(
                Modifier.weight(1f).fillMaxHeight().padding(start = 10.dp, end = 4.dp, top = 4.dp, bottom = 4.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (sort == "fav" && !filtering && list.isEmpty()) {
                    Box(Modifier.fillMaxSize(), Alignment.Center) {
                        Text(
                            tr("还没有收藏\n长按游戏可以添加", "No favorites yet\nLong-press a game to add one"),
                            textAlign = TextAlign.Center,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                } else for (slot in 0 until PAGE_SIZE) {
                    val i = page * PAGE_SIZE + slot
                    val game = list.getOrNull(i)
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
                                .combinedClickable(onClick = { select(i); play(game) }, onLongClick = { select(i); openMenu(game) })
                                .padding(horizontal = 8.dp, vertical = 4.dp),
                        ) {
                            // 序号；收藏的游戏把序号写在黄色五角星里面
                            if (game.id in favorites) {
                                Box(Modifier.width(34.dp).fillMaxHeight().drawBehind { drawStar(WHEEL_CURRENT) }, Alignment.Center) {
                                    Text(
                                        "${i + 1}",
                                        fontSize = 10.sp,
                                        lineHeight = 11.sp,
                                        fontWeight = FontWeight.ExtraBold,
                                        color = Color.Black,
                                        maxLines = 1,
                                        softWrap = false,
                                        modifier = Modifier.offset(y = 2.dp), // 五角星的中心比方框中心略低
                                    )
                                }
                            } else {
                                Text(
                                    "${i + 1}.",
                                    fontSize = 11.sp,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.width(34.dp),
                                    maxLines = 1,
                                )
                            }
                            Box(
                                Modifier.fillMaxHeight().aspectRatio(1f).padding(vertical = 2.dp)
                                    .clip(RoundedCornerShape(8.dp)).background(MaterialTheme.colorScheme.surfaceVariant),
                                Alignment.Center,
                            ) {
                                game.cover?.let {
                                    Image(it.asImageBitmap(), null, Modifier.fillMaxSize().padding(3.dp), filterQuality = FilterQuality.None)
                                } ?: Text(sortKey(shown(game)).first.toString())
                            }
                            val languages = badges[game.id]
                            Box(Modifier.weight(1f).fillMaxHeight().padding(horizontal = 8.dp), Alignment.CenterStart) {
                                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                                    GameTitle(
                                        shown = shown(game),
                                        original = game.name,
                                        selected = isSelected,
                                        modifier = Modifier.weight(1f),
                                    )
                                    // 已有译文的语言：中/英/日…（其他界面语言为 CN/EN/JP…）
                                    if (languages != null) {
                                        Text(
                                            TranslationBadges.shortLabel(languages),
                                            fontSize = 11.sp,
                                            lineHeight = 13.sp,
                                            color = accent,
                                            maxLines = 1,
                                            modifier = Modifier.padding(start = 4.dp),
                                        )
                                    }
                                }
                            }
                            Text(formatSize(game.size), fontSize = 11.sp, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                        }
                        menu(game)
                    }
                }
            }
            if (!filtering && byLetter && activeLetters.isNotEmpty()) {
                // 右侧字母轮盘：5 个字母，当前字母黄色放大；上下拖动逐个切换，点按直接跳
                val n = activeLetters.size
                val cur = activeLetters.indexOf(currentLetter).coerceAtLeast(0)
                val start = if (n <= WHEEL_SLOTS) 0 else (cur - 1).coerceIn(0, n - WHEEL_SLOTS)
                Row(Modifier.fillMaxHeight()) {
                    Column(
                        Modifier.width(34.dp).fillMaxHeight().pointerInput(activeLetters, sorted) {
                            fun letterNow(): Int =
                                activeLetters.indexOf(sortKey(shown(sorted[mainIndex()])).first).coerceAtLeast(0)
                            fun jumpTo(letterIdx: Int) {
                                val letter = activeLetters[letterIdx.coerceIn(0, activeLetters.lastIndex)]
                                val target = sorted.indexOfFirst { sortKey(shown(it)).first == letter }
                                if (target >= 0) select(target)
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
                when {
                    !filtering -> tr("第${page + 1}/${pageCount}页 共${sorted.size}个", "Page ${page + 1}/$pageCount · ${sorted.size} games")
                    list.isEmpty() -> tr("没有匹配的游戏", "No matching games")
                    else -> tr("第${page + 1}/${pageCount}页 找到${list.size}个", "Page ${page + 1}/$pageCount · ${list.size} found")
                },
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
            text.toIntOrNull()?.let { n -> select(((n.coerceIn(1, pageCount) - 1) * PAGE_SIZE).coerceAtMost(list.lastIndex).coerceAtLeast(0)) }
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

private fun newerThan(a: List<Long>, b: List<Long>): Boolean {
    for (i in 0 until maxOf(a.size, b.size)) {
        val c = a.getOrElse(i) { 0L }.compareTo(b.getOrElse(i) { 0L })
        if (c != 0) return c > 0
    }
    return false
}

/** 包内有功能机游戏的特征文件才算游戏 */
private fun looksLikeGame(context: Context, uri: Uri): Boolean =
    context.contentResolver.openInputStream(uri)?.use { it.readBytes() }?.let { source ->
        GameIdentities.entryNames(ArchiveConvert.toZip(source) ?: source).any {
            val n = it.lowercase()
            n.endsWith("__adf__") || n.endsWith("app_info") || n.endsWith(".jar") || n.endsWith(".msd") ||
                n.endsWith(".jad") || n.endsWith(".class") || n == "meta-inf/manifest.mf"
        }
    } ?: false

/** 批量导入的结果 */
class FolderSummary(
    val added: Int,
    val skipped: Int, // 不是游戏或太大
    val failed: Int,
    val refused: List<ImportResult.Refused>,
    val asks: List<PendingImport>, // 等用户决定的
)

/** 递归扫描文件夹并导入，内容相同的不导入，版本有冲突的留给用户决定。在后台线程调用。 */
fun importFolder(context: Context, tree: Uri, library: GameLibrary, progress: (String) -> Unit): FolderSummary {
    var added = 0
    var skipped = 0
    var failed = 0
    val refused = ArrayList<ImportResult.Refused>()
    val asks = LinkedHashMap<String, PendingImport>() // 内容指纹 → 待确认（同一内容只问一次）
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
                    if (listOf(".zip", ".jar", ".alz", ".rar").none { name.endsWith(it, true) }) continue
                    val size = c.getLong(3)
                    if (size > 64L * 1024 * 1024) {
                        skipped++
                        continue
                    }
                    progress(name)
                    try {
                        val uri = DocumentsContract.buildDocumentUriUsingTree(tree, id)
                        if (!looksLikeGame(context, uri)) {
                            skipped++
                            continue
                        }
                        when (val result = library.importGame(uri)) {
                            is ImportResult.Added -> added++
                            is ImportResult.Refused -> refused.add(result)
                            is ImportResult.Ask -> asks.putIfAbsent(result.pending.identity.fingerprint, result.pending)
                            ImportResult.Failed -> failed++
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
    // 版本高的先问：用户更新之后，同一游戏的较旧版本会被 recheck 去掉
    val order = Comparator<PendingImport> { a, b ->
        val x = GameIdentities.parseVersion(a.newVersion).orEmpty()
        val y = GameIdentities.parseVersion(b.newVersion).orEmpty()
        if (newerThan(x, y)) -1 else if (newerThan(y, x)) 1 else 0
    }
    return FolderSummary(added, skipped, failed, refused, asks.values.sortedWith(order))
}

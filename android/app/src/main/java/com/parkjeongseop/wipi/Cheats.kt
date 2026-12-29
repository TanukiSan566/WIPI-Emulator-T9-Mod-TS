// 메모리 치트 (iOS CheatView가 명세): 값 검색 → 좁히기 → 주소 저장 → 값 쓰기/고정.
// 검색 상태는 코어(wipi_core::cheat)가 세션 동안 들고 있고, 여기는 화면 상태와 게임별 저장 목록을 맡는다.

package com.parkjeongseop.wipi

import android.content.Context
import android.net.Uri
import java.io.File
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/** 화면에 보여 줄 검색 후보 수 */
private const val RESULT_LIMIT = 50

/** 코어가 보관하는 후보 수 상한 (wipi_core::cheat::MAX_CANDIDATES) */
private const val MAX_CANDIDATES = 1_000_000L

/** 검색 폭: 0 = 자동(값이 들어가는 모든 폭) */
private val WIDTHS = listOf(0, 4, 2, 1)

/** 검색 후보 하나. 주소·값은 u32 비트 패턴, 폭은 바이트. */
data class CheatResult(val address: Int, val width: Int, val value: Int)

/** 저장된 치트. 주소가 곧 식별자다 (코어의 고정 목록도 주소로 구분). */
data class SavedCheat(val name: String, val address: Int, val width: Int, val value: Int, val frozen: Boolean)

/** 4바이트 값은 부호 있는 수로, 1·2바이트는 부호 없는 수로 보여 준다 */
fun cheatValueText(value: Int, width: Int): String = when (width) {
    1 -> (value and 0xFF).toString()
    2 -> (value and 0xFFFF).toString()
    else -> value.toString()
}

/** 음수도 받는다 (폭에 맞춰 잘림). 숫자가 아니거나 32비트를 넘으면 null. */
fun parseCheatValue(text: String): Int? =
    text.trim().toLongOrNull()?.takeIf { it in Int.MIN_VALUE.toLong()..0xFFFF_FFFFL }?.toInt()

/** 게임 한 판(세션) 동안의 치트 상태. 화면을 닫았다 열어도 검색 진행이 유지된다. */
// ── preset list tab support ──
class CheatState(
    context: Context,
    private val gameId: String,
    private val gameEntry: GameEntry? = null,
    private val displayName: String? = null,
    private val fileKey: String? = null,
) {
    private val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    private val paramPrefs = context.getSharedPreferences(PRESET_PARAM_PREFS, Context.MODE_PRIVATE)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    // 네이티브 호출은 에뮬레이터 스레드의 응답을 기다리므로 백그라운드에서, 요청 순서대로 하나씩
    private val lock = Mutex()

    /** null = 확인 중 */
    var supported by mutableStateOf<Boolean?>(null)
        private set
    var busy by mutableStateOf(false)
        private set

    /** 직전 검색의 일치 수 (null = 아직 검색 안 함) */
    var matchCount by mutableStateOf<Long?>(null)
        private set
    var results by mutableStateOf<List<CheatResult>>(emptyList())
        private set
    val saved = mutableStateListOf<SavedCheat>()

    /** 저장된 치트 주소의 현재 값 (읽을 수 없는 주소는 없음) */
    var current by mutableStateOf<Map<Int, Int>>(emptyMap())
        private set

    // 外部 Cheat/*.txt 预设状态
    var presetFile by mutableStateOf<CheatPresetFile?>(null)
        private set
    var presetReloadTick by mutableIntStateOf(0)
        private set
    var presetEnabled by mutableStateOf<Set<String>>(emptySet())
        private set
    var presetStatus by mutableStateOf<Map<String, String>>(emptyMap())
        private set
    private var presetParams by mutableStateOf<Map<String, String>>(emptyMap())
    private var presetsInitialized = false

    init {
        saved += load()
        presetParams = loadPresetParams()
        native({ WipiNative.nativeCheatSupported() }) { supported = it }
        reloadPresets(context)
    }

    fun close() = scope.cancel()

    private fun <T> native(block: () -> T, then: (T) -> Unit = {}) {
        scope.launch {
            then(lock.withLock { withContext(Dispatchers.IO) { block() } })
        }
    }

    // 후보마다 두 원소: (주소 << 32 | 값), 폭
    private fun readResults(): List<CheatResult> =
        WipiNative.nativeCheatResults(RESULT_LIMIT)?.toList()?.chunked(2)?.map { (packed, width) ->
            CheatResult((packed ushr 32).toInt(), width.toInt(), packed.toInt())
        } ?: emptyList()

    fun search(value: Int, width: Int, refine: Boolean) {
        busy = true
        native({ WipiNative.nativeCheatSearch(value, width, refine) to readResults() }) { (count, found) ->
            busy = false
            if (count >= 0) {
                matchCount = count
                results = found
            }
        }
    }

    /** 후보와 저장된 치트의 현재 값을 다시 읽는다 (화면을 열 때 — 그 사이 게임이 값을 바꿨을 수 있다) */
    fun refresh() {
        if (matchCount != null) native({ readResults() }) { results = it }
        val cheats = saved.toList()
        native({
            cheats.mapNotNull { cheat ->
                WipiNative.nativeCheatRead(cheat.address, cheat.width).takeIf { it >= 0 }?.let { cheat.address to it.toInt() }
            }.toMap()
        }) { current = it }
    }

    fun add(result: CheatResult) {
        if (saved.none { it.address == result.address }) {
            saved += SavedCheat("", result.address, result.width, result.value, false)
            current = current + (result.address to result.value)
            persist()
        }
    }

    private fun update(address: Int, change: (SavedCheat) -> SavedCheat): SavedCheat? {
        val index = saved.indexOfFirst { it.address == address }
        if (index < 0) return null
        saved[index] = change(saved[index])
        persist()
        return saved[index]
    }

    fun rename(cheat: SavedCheat, name: String) {
        update(cheat.address) { it.copy(name = name) }
    }

    /** 값을 바꾼다. 고정 중이면 새 값으로 바로 고정한다. */
    fun setValue(cheat: SavedCheat, value: Int) {
        val updated = update(cheat.address) { it.copy(value = value) } ?: return
        if (updated.frozen) native({ WipiNative.nativeCheatFreeze(updated.address, updated.width, updated.value) })
    }

    /** 값을 한 번 쓴다 */
    fun write(cheat: SavedCheat) {
        native({ WipiNative.nativeCheatWrite(cheat.address, cheat.width, cheat.value) }) { ok ->
            if (ok) current = current + (cheat.address to cheat.value)
        }
    }

    fun setFrozen(cheat: SavedCheat, frozen: Boolean) {
        val updated = update(cheat.address) { it.copy(frozen = frozen) } ?: return
        if (frozen) {
            native({ WipiNative.nativeCheatFreeze(updated.address, updated.width, updated.value) }) { ok ->
                if (ok) {
                    current = current + (updated.address to updated.value)
                } else {
                    // 이번 실행에선 쓸 수 없는 주소 (게임을 다시 시작해 메모리 배치가 달라진 경우)
                    update(updated.address) { it.copy(frozen = false) }
                }
            }
        } else {
            native({ WipiNative.nativeCheatUnfreeze(updated.address) })
        }
    }

    fun remove(cheat: SavedCheat) {
        saved.removeAll { it.address == cheat.address }
        persist()
        native({ WipiNative.nativeCheatUnfreeze(cheat.address) })
    }

    // 저장: 게임 id → [{name, address, width, value}]. 고정 여부는 저장하지 않는다 —
    // 주소는 실행마다 달라질 수 있어 다음 실행에선 꺼진 상태로 불러온다.

    private fun load(): List<SavedCheat> = try {
        val array = JSONArray(prefs.getString(gameId, "[]"))
        (0 until array.length()).map { index ->
            val item = array.getJSONObject(index)
            SavedCheat(item.getString("name"), item.getInt("address"), item.getInt("width"), item.getInt("value"), false)
        }
    } catch (e: Exception) {
        emptyList()
    }

    private fun persist() {
        val array = JSONArray()
        saved.forEach {
            array.put(JSONObject().put("name", it.name).put("address", it.address).put("width", it.width).put("value", it.value))
        }
        prefs.edit { putString(gameId, array.toString()) }
    }

    // ── 外部 Cheat/*.txt 预设操作 ──

    private fun paramStorageKey(entry: CheatPresetEntry, paramKey: String) = "${entry.id}::$paramKey"

    fun presetParamValue(entry: CheatPresetEntry, param: CheatPresetParam): String =
        presetParams[paramStorageKey(entry, param.key)] ?: param.defaultValue

    private fun resolvedParamMap(entry: CheatPresetEntry): Map<String, String> =
        entry.params.associate { it.key to presetParamValue(entry, it) }

    fun setPresetParam(entry: CheatPresetEntry, paramKey: String, value: String) {
        val k = paramStorageKey(entry, paramKey)
        presetParams = presetParams + (k to value)
        savePresetParams()
        if (entry.mode == "toggle" && entry.id in presetEnabled) {
            togglePreset(entry, true)
        }
    }

    fun reloadPresets(context: Context) {
        val appCtx = context.applicationContext
        val previouslyEnabled = presetEnabled.toSet()
        scope.launch {
            val loaded = withContext(Dispatchers.IO) {
                CheatFileLocator.findForGame(appCtx, gameId, gameEntry, displayName, fileKey)
            }
            presetFile = loaded
            presetReloadTick++
            if (loaded == null) {
                if (previouslyEnabled.isNotEmpty()) clearAllPresets()
                return@launch
            }
            if (!presetsInitialized) {
                presetsInitialized = true
                return@launch
            }
            // 热重载时对仍存在的已启用项重新下发最新脚本
            val byId = loaded.entries.associateBy { it.id }
            val stillValid = previouslyEnabled.filter { it in byId.keys }.toSet()
            if (stillValid.size != previouslyEnabled.size) {
                val dropped = previouslyEnabled - stillValid
                dropped.forEach { id -> native({ WipiNative.nativeCheatSetPreset(id, "", false) }) }
                presetEnabled = stillValid
            }
            stillValid.forEach { id ->
                byId[id]?.let { togglePreset(it, true) }
            }
        }
    }

    fun selectPresetFile(context: Context, file: File?) {
        CheatFileLocator.rememberManualFile(context, gameId, file)
        clearAllPresets()
        reloadPresets(context)
    }

    fun importPresetFromUri(context: Context, uri: Uri) {
        val appCtx = context.applicationContext
        scope.launch {
            val savedFile = withContext(Dispatchers.IO) {
                try {
                    val dir = SharedFiles.cheatDir()
                    if (!dir.exists()) dir.mkdirs()
                    val fallbackName = (fileKey ?: displayName ?: gameEntry?.name ?: gameId) + "_Cheat.txt"
                    val name = appCtx.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                        if (c.moveToFirst()) c.getString(0) else null
                    }?.takeIf { it.isNotBlank() } ?: fallbackName
                    val safe = SharedFiles.safeName(name.substringBeforeLast('.')) + ".txt"
                    val target = if (dir.isDirectory && SharedFiles.hasAccess(appCtx)) {
                        File(dir, safe)
                    } else {
                        File(File(appCtx.filesDir, "cheats").apply { mkdirs() }, safe)
                    }
                    appCtx.contentResolver.openInputStream(uri)?.use { input ->
                        target.outputStream().use { output -> input.copyTo(output) }
                    }
                    target
                } catch (e: Exception) {
                    AppLog.w("cheat: importPresetFromUri failed: $e")
                    null
                }
            }
            if (savedFile != null) {
                selectPresetFile(appCtx, savedFile)
            }
        }
    }

    fun togglePreset(entry: CheatPresetEntry, enable: Boolean) {
        if (!enable) {
            presetEnabled = presetEnabled - entry.id
            native({ WipiNative.nativeCheatSetPreset(entry.id, "", false) }) { status ->
                presetStatus = presetStatus + (entry.id to status)
            }
            return
        }
        val script = CheatPresetParser.buildScript(entry, resolvedParamMap(entry))
        presetEnabled = presetEnabled + entry.id
        native({ WipiNative.nativeCheatSetPreset(entry.id, script, true) }) { status ->
            presetStatus = presetStatus + (entry.id to status)
            if (!status.startsWith("ok:")) {
                presetEnabled = presetEnabled - entry.id
            }
        }
    }

    fun runPresetOnce(entry: CheatPresetEntry) {
        val script = CheatPresetParser.buildScript(entry, resolvedParamMap(entry))
        native({ WipiNative.nativeCheatRunPreset(script) }) { status ->
            presetStatus = presetStatus + (entry.id to status)
        }
    }

    fun clearAllPresets() {
        presetEnabled = emptySet()
        presetStatus = emptyMap()
        native({ WipiNative.nativeCheatClearPresets() })
    }

    private fun loadPresetParams(): Map<String, String> = try {
        val obj = JSONObject(paramPrefs.getString(gameId, "{}"))
        val out = HashMap<String, String>()
        val keys = obj.keys()
        while (keys.hasNext()) {
            val k = keys.next()
            out[k] = obj.optString(k, "")
        }
        out
    } catch (_: Exception) {
        emptyMap()
    }

    private fun savePresetParams() {
        val obj = JSONObject()
        presetParams.forEach { (k, v) -> obj.put(k, v) }
        paramPrefs.edit { putString(gameId, obj.toString()) }
    }

    /** 导出地址前后各 128 字节（共 256B）十六进制快照到 Cheat/dump_<ADDR>.txt，用于制作 AOB 特征码 */
    fun dumpAround(context: Context, centerAddr: Int) {
        val appCtx = context.applicationContext
        native({
            val start = (centerAddr and 3.inv()) - 0x80
            val total = 0x100
            val bytes = IntArray(total) { -1 }
            var off = 0
            while (off < total) {
                val raw = WipiNative.nativeCheatRead(start + off, 4)
                if (raw >= 0L) {
                    val v = raw.toInt()
                    bytes[off] = v and 0xFF
                    bytes[off + 1] = (v ushr 8) and 0xFF
                    bytes[off + 2] = (v ushr 16) and 0xFF
                    bytes[off + 3] = (v ushr 24) and 0xFF
                }
                off += 4
            }
            val sb = StringBuilder()
            sb.append("TARGET=0x%08X  RANGE=0x%08X..0x%08X\n".format(centerAddr, start, start + total))
            var row = 0
            while (row < total) {
                val addr = start + row
                val hexPart = (0 until 16).joinToString(" ") { i ->
                    val b = bytes[row + i]
                    if (b >= 0) "%02X".format(b) else "??"
                }
                val u32Part = (0 until 16 step 4).joinToString(" ") { i ->
                    val b0 = bytes[row + i]
                    if (b0 < 0) "????????"
                    else {
                        val v = (bytes[row + i] and 0xFF) or
                            ((bytes[row + i + 1] and 0xFF) shl 8) or
                            ((bytes[row + i + 2] and 0xFF) shl 16) or
                            ((bytes[row + i + 3] and 0xFF) shl 24)
                        "%08X".format(v)
                    }
                }
                val mark = if (centerAddr in addr until (addr + 16)) "  <-- TARGET" else ""
                sb.append("0x%08X: %-47s | %s%s\n".format(addr, hexPart, u32Part, mark))
                row += 16
            }
            val dir = if (SharedFiles.hasAccess(appCtx)) {
                SharedFiles.cheatDir().apply { mkdirs() }
            } else {
                File(appCtx.filesDir, "cheats").apply { mkdirs() }
            }
            val out = File(dir, "dump_%08X.txt".format(centerAddr))
            out.writeText(sb.toString())
            out.absolutePath
        }) { savedPath ->
            android.widget.Toast.makeText(
                appCtx,
                tr("已导出: $savedPath", "Dumped: $savedPath"),
                android.widget.Toast.LENGTH_LONG,
            ).show()
        }
    }

    companion object {
        private const val PREFS = "cheats"
        private const val PRESET_PARAM_PREFS = "cheat_preset_params"

        /** 게임을 지울 때 그 게임의 저장된 치트도 지운다 */
        fun forget(context: Context, gameId: String) {
            context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit { remove(gameId) }
            context.getSharedPreferences(PRESET_PARAM_PREFS, Context.MODE_PRIVATE).edit { remove(gameId) }
            CheatFileLocator.rememberManualFile(context, gameId, null)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun CheatScreen(state: CheatState, onClose: () -> Unit) {
    BackHandler(onBack = onClose)
    val context = androidx.compose.ui.platform.LocalContext.current
    var selectedTab by rememberSaveable { mutableIntStateOf(if (state.presetFile?.entries?.isNotEmpty() == true) 0 else 1) }
    var userPickedTab by rememberSaveable { mutableStateOf(false) }
    // 每点一次「预设列表」标签加 1，用来临时展开预设页顶部信息
    var presetTabTaps by remember { mutableIntStateOf(0) }
    LaunchedEffect(state.presetFile) {
        if (!userPickedTab && state.presetFile?.entries?.isNotEmpty() == true) {
            selectedTab = 0
        }
    }
    LaunchedEffect(state) {
        state.refresh()
        state.reloadPresets(context)
    }

    val presetCount = state.presetFile?.entries?.size ?: 0
    val tabTitles = listOf(
        if (presetCount > 0) stringResource(R.string.cheat_tab_presets) + " ($presetCount)" else stringResource(R.string.cheat_tab_presets),
        stringResource(R.string.cheat_tab_search),
    )

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(stringResource(R.string.cheat_title)) },
                navigationIcon = {
                    IconButton(onClick = onClose) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.action_back)) }
                },
            )
        },
    ) { innerPadding ->
        Column(modifier = Modifier.fillMaxSize().padding(innerPadding)) {
            SingleChoiceSegmentedButtonRow(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
            ) {
                tabTitles.forEachIndexed { index, label ->
                    SegmentedButton(
                        selected = selectedTab == index,
                        onClick = {
                            userPickedTab = true
                            selectedTab = index
                            if (index == 0) presetTabTaps++
                        },
                        shape = SegmentedButtonDefaults.itemShape(index, tabTitles.size),
                        icon = {},
                    ) { Text(label, maxLines = 1, softWrap = false) }
                }
            }
            if (selectedTab == 0) {
                CheatPresetTab(state, presetTabTaps)
            } else {
                when (state.supported) {
                    null -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) { CircularProgressIndicator() }
                    false -> Text(
                        stringResource(R.string.cheat_unsupported),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(16.dp),
                    )
                    true -> CheatList(state, PaddingValues(0.dp))
                }
            }
        }
    }
}

@Composable
private fun SectionHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(top = 20.dp, bottom = 4.dp),
    )
}

@Composable
private fun Note(text: String) {
    Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun CheatList(state: CheatState, innerPadding: PaddingValues) {
    val context = androidx.compose.ui.platform.LocalContext.current
    var valueText by rememberSaveable { mutableStateOf("") }
    var width by rememberSaveable { mutableIntStateOf(0) }
    val value = parseCheatValue(valueText)
    val matchCount = state.matchCount

    LazyColumn(
        modifier = Modifier.fillMaxSize().padding(innerPadding),
        contentPadding = PaddingValues(start = 16.dp, end = 16.dp, bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        item {
            SectionHeader(stringResource(R.string.cheat_search_header))
            Note(stringResource(R.string.cheat_howto))
        }
        item {
            OutlinedTextField(
                value = valueText,
                onValueChange = { valueText = it },
                label = { Text(stringResource(R.string.cheat_value)) },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                modifier = Modifier.fillMaxWidth(),
            )
        }
        item {
            SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth()) {
                WIDTHS.forEachIndexed { index, option ->
                    SegmentedButton(
                        selected = option == width,
                        onClick = { width = option },
                        shape = SegmentedButtonDefaults.itemShape(index, WIDTHS.size),
                        icon = {},
                    ) { Text(if (option == 0) stringResource(R.string.cheat_width_auto) else stringResource(R.string.cheat_width_bytes, option)) }
                }
            }
        }
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Button(
                    onClick = { value?.let { state.search(it, width, refine = false) } },
                    enabled = value != null && !state.busy,
                    modifier = Modifier.weight(1f),
                ) { Text(stringResource(R.string.cheat_new_search)) }
                OutlinedButton(
                    onClick = { value?.let { state.search(it, width, refine = true) } },
                    enabled = value != null && !state.busy && (matchCount ?: 0) > 0,
                    modifier = Modifier.weight(1f),
                ) { Text(stringResource(R.string.cheat_refine)) }
            }
        }
        item {
            when {
                state.busy -> Note(stringResource(R.string.cheat_searching))
                matchCount == null -> {}
                matchCount == 0L -> Note(stringResource(R.string.cheat_no_match))
                else -> Column {
                    Text(stringResource(R.string.cheat_match_count, matchCount), style = MaterialTheme.typography.titleSmall)
                    if (matchCount > MAX_CANDIDATES) {
                        Note(stringResource(R.string.cheat_too_many))
                    } else if (matchCount > state.results.size) {
                        Note(stringResource(R.string.cheat_showing_first, state.results.size))
                    }
                }
            }
        }
        items(state.results, key = { "result-${it.address}" }) { result ->
            val isSaved = state.saved.any { it.address == result.address }
            Row(verticalAlignment = Alignment.CenterVertically) {
                Column(modifier = Modifier.weight(1f)) {
                    Text("0x%08X".format(result.address), fontFamily = FontFamily.Monospace)
                    Text(
                        stringResource(R.string.cheat_width_bytes, result.width),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                Text(cheatValueText(result.value, result.width), fontFamily = FontFamily.Monospace)
                TextButton(onClick = { state.dumpAround(context, result.address) }) {
                    Text(tr("导", "D"), maxLines = 1, softWrap = false)
                }
                IconButton(onClick = { state.add(result) }, enabled = !isSaved) {
                    Icon(if (isSaved) Icons.Filled.Check else Icons.Filled.Add, stringResource(R.string.cheat_add))
                }
            }
        }

        item {
            SectionHeader(stringResource(R.string.cheat_saved_header))
            Note(stringResource(if (state.saved.isEmpty()) R.string.cheat_saved_empty else R.string.cheat_saved_footer))
        }
        items(state.saved, key = { "saved-${it.address}" }) { cheat ->
            SavedCheatRow(state, cheat)
            HorizontalDivider(modifier = Modifier.padding(top = 8.dp))
        }
    }
}

@Composable
private fun SavedCheatRow(state: CheatState, cheat: SavedCheat) {
    // 입력 중인 글자는 여기서 들고, 숫자로 읽힐 때만 상태에 반영한다
    var valueText by remember(cheat.address) { mutableStateOf(cheatValueText(cheat.value, cheat.width)) }

    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            OutlinedTextField(
                value = cheat.name,
                onValueChange = { state.rename(cheat, it) },
                label = { Text(stringResource(R.string.cheat_name)) },
                singleLine = true,
                modifier = Modifier.weight(1f),
            )
            IconButton(onClick = { state.remove(cheat) }) { Icon(Icons.Filled.Delete, stringResource(R.string.action_delete)) }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            OutlinedTextField(
                value = valueText,
                onValueChange = { text ->
                    valueText = text
                    parseCheatValue(text)?.let { state.setValue(cheat, it) }
                },
                label = { Text(stringResource(R.string.cheat_value)) },
                supportingText = {
                    // "0x40001234 · 4바이트 · 현재 1200"
                    val current = state.current[cheat.address]?.let {
                        " · " + stringResource(R.string.cheat_current, cheatValueText(it, cheat.width))
                    }
                    Text(
                        "0x%08X · ".format(cheat.address) + stringResource(R.string.cheat_width_bytes, cheat.width) + current.orEmpty(),
                        fontFamily = FontFamily.Monospace,
                    )
                },
                singleLine = true,
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                modifier = Modifier.weight(1f),
            )
            TextButton(onClick = { state.write(cheat) }) { Text(stringResource(R.string.cheat_write)) }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Switch(checked = cheat.frozen, onCheckedChange = { state.setFrozen(cheat, it) })
                Text(stringResource(R.string.cheat_freeze), style = MaterialTheme.typography.labelSmall)
            }
        }
    }
}

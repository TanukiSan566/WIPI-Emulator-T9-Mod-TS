// 설정 (SharedPreferences) + 설정/오픈소스 고지 플로우.
// 화면은 Material 3 표준 설정 패턴: Scaffold + TopAppBar(뒤로가기) + ListItem 행 +
// 컬러 카테고리 서브헤더. 변경은 즉시 적용되므로 "완료" 버튼 없음 (Android 관례).
// 기능·항목 구성(사운드/진동/정보, 고지 목록→상세)은 iOS와 동일.

package com.parkjeongseop.wipi

import android.content.Context
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.automirrored.filled.VolumeUp
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material.icons.filled.Vibration
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.edit
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver

class Settings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)
    val translation = TranslationPrefs(prefs)

    var soundEnabled: Boolean
        get() = prefs.getBoolean("soundEnabled", true)
        set(value) = prefs.edit { putBoolean("soundEnabled", value) }

    var pcmVolume: Float
        get() = prefs.getFloat("pcmVolume", 1.0f)
        set(value) = prefs.edit { putFloat("pcmVolume", value) }

    var midiVolume: Float
        get() = prefs.getFloat("midiVolume", 1.0f)
        set(value) = prefs.edit { putFloat("midiVolume", value) }

    var vibrationEnabled: Boolean
        get() = prefs.getBoolean("vibrationEnabled", true)
        set(value) = prefs.edit { putBoolean("vibrationEnabled", value) }

    var vibrationScale: Float
        get() = prefs.getFloat("vibrationScale", 1.0f)
        set(value) = prefs.edit { putFloat("vibrationScale", value) }

    var keypadHaptics: Boolean
        get() = prefs.getBoolean("keypadHaptics", true)
        set(value) = prefs.edit { putBoolean("keypadHaptics", value) }

    /** 屏幕虚拟按键，默认隐藏（有实体键盘的手机） */
    private val showKeypadState = mutableStateOf(prefs.getBoolean("showKeypad", false))
    var showKeypad: Boolean
        get() = showKeypadState.value
        set(value) {
            showKeypadState.value = value
            prefs.edit { putBoolean("showKeypad", value) }
        }

    var showPerformance: Boolean
        get() = prefs.getBoolean("showPerformance", false)
        set(value) = prefs.edit { putBoolean("showPerformance", value) }

    /** 游戏列表（游戏库里显示的游戏名）用哪种语言；"auto" = 跟随系统语言 */
    private val listLanguageState = mutableStateOf(prefs.getString("listLanguage", "auto") ?: "auto")
    var listLanguage: String
        get() = listLanguageState.value
        set(value) {
            listLanguageState.value = value
            prefs.edit { putString("listLanguage", value) }
        }

    /** 把 "auto" 换算成实际语言代码 */
    fun resolvedListLanguage(): String = listLanguage.let { if (it == "auto") defaultTargetLanguage() else it }

    /** 游戏原文保存到 SD 卡 txt/，并从那里读取用户译文 */
    var saveTxt: Boolean
        get() = prefs.getBoolean("saveTxt", true)
        set(value) = prefs.edit { putBoolean("saveTxt", value) }

    /** 日志保存到 SD 卡 log/（AppLog 直接读同一个键） */
    var saveLog: Boolean
        get() = prefs.getBoolean("saveLog", true)
        set(value) = prefs.edit { putBoolean("saveLog", value) }

    /** 翻译诊断日志：游戏结束时把「译文库条目数、游戏画出的文字是否命中」写进会话日志（AppLog 直接读这个键） */
    /** 游戏福利离线化：开启后启用虚拟联网/增值服务规则，未匹配二进制请求立即返回 EOF 防卡死 */
    private val offlineWelfareState = mutableStateOf(prefs.getBoolean("offlineWelfare", true))
    var offlineWelfare: Boolean
        get() = offlineWelfareState.value
        set(value) {
            offlineWelfareState.value = value
            prefs.edit { putBoolean("offlineWelfare", value) }
            WipiNative.nativeSetVnetEnabled(value)
        }

    var translateDiag: Boolean
        get() = prefs.getBoolean("translateDiag", true)
        set(value) = prefs.edit { putBoolean("translateDiag", value) }

    /** 是否已经问过存储权限（只在第一次启动时问） */
    var storagePrompted: Boolean
        get() = prefs.getBoolean("storagePrompted", false)
        set(value) = prefs.edit { putBoolean("storagePrompted", value) }

    // 아래 셋은 에뮬 화면이 뒤에 떠 있는 채로 바뀌므로 Compose 상태로 들고 있다 (바꾸면 바로 다시 그려짐)

    private val keypadLayoutState = mutableStateOf(
        KeypadLayout.entries.firstOrNull { it.name == prefs.getString("keypadLayout", null) } ?: KeypadLayout.Phone,
    )
    var keypadLayout: KeypadLayout
        get() = keypadLayoutState.value
        set(value) {
            keypadLayoutState.value = value
            prefs.edit { putString("keypadLayout", value.name) }
        }

    private val screenScaleState = mutableStateOf(
        ScreenScale.entries.firstOrNull { it.name == prefs.getString("screenScale", null) } ?: ScreenScale.Auto,
    )
    var screenScale: ScreenScale
        get() = screenScaleState.value
        set(value) {
            screenScaleState.value = value
            prefs.edit { putString("screenScale", value.name) }
        }

    private val keypadSizeState = mutableStateOf(
        KeypadSize.entries.firstOrNull { it.name == prefs.getString("keypadSize", null) } ?: KeypadSize.Normal,
    )
    var keypadSize: KeypadSize
        get() = keypadSizeState.value
        set(value) {
            keypadSizeState.value = value
            prefs.edit { putString("keypadSize", value.name) }
        }

    /** 게임 속도 (퍼센트, 100 = 원래 속도) */
    private val gameSpeedState = mutableIntStateOf(prefs.getInt("gameSpeed", 100))
    var gameSpeed: Int
        get() = gameSpeedState.intValue
        set(value) {
            gameSpeedState.intValue = value
            prefs.edit { putInt("gameSpeed", value) }
        }

    /** 低内存模式：不做即时编译，改用解释执行。下次启动游戏时生效 */
    private val lowMemoryState = mutableStateOf(prefs.getBoolean("lowMemory", false))
    var lowMemory: Boolean
        get() = lowMemoryState.value
        set(value) {
            lowMemoryState.value = value
            prefs.edit { putBoolean("lowMemory", value) }
        }

    /** 帧率上限（0 = 不限） */
    private val frameLimitState = mutableIntStateOf(prefs.getInt("frameLimit", 30))
    var frameLimit: Int
        get() = frameLimitState.intValue
        set(value) {
            frameLimitState.intValue = value
            prefs.edit { putInt("frameLimit", value) }
        }

    /** 하드웨어 버튼 → 휴대폰 키 (ButtonMap 형식) */
    private val buttonMapState = mutableStateOf(ButtonMap.decode(prefs.getString("buttonMap", null)))
    var buttonMap: Map<Int, String>
        get() = buttonMapState.value
        set(value) {
            buttonMapState.value = value
            prefs.edit { putString("buttonMap", ButtonMap.encode(value)) }
        }

    init {
        // 返回键现在可以映射：旧版本保存的映射补一次默认（返回键 → CLR），之后你清除就不会再补
        if (!prefs.getBoolean("backMapped", false)) {
            prefs.edit { putBoolean("backMapped", true) }
            if (android.view.KeyEvent.KEYCODE_BACK !in buttonMapState.value) {
                buttonMap = buttonMapState.value + (android.view.KeyEvent.KEYCODE_BACK to "CLR")
            }
        }
    }

    /** 현재 설정 기준 유효 볼륨 (pcm, midi — 사운드 off면 0) */
    fun effectiveVolumes(): Pair<Float, Float> =
        if (soundEnabled) pcmVolume to midiVolume else 0f to 0f
}

/** 화면 키패드 배치. 값 이름이 저장 형식이다 (iOS KeypadLayout의 rawValue와 같은 구성). */
enum class KeypadLayout(val labelRes: Int) {
    /** 피처폰 그대로: 방향키·소프트키 3줄 + 숫자 4줄 */
    Phone(R.string.keypad_layout_phone),

    /** 왼쪽 방향키 + 오른쪽 숫자키 — 줄 수가 줄어 게임 화면이 커진다 */
    Gamepad(R.string.keypad_layout_gamepad),

    /** Gamepad의 좌우 반전 (방향키 오른쪽) */
    GamepadMirrored(R.string.keypad_layout_gamepad_mirrored),
}

/** 게임 화면 크기 (iOS ScreenScale과 같은 규칙) */
enum class ScreenScale(val labelRes: Int) {
    /** 태블릿에서는 선명하게, 휴대폰에서는 꽉 채우기 */
    Auto(R.string.screen_scale_auto),
    /** 들어가는 가장 큰 배율 (정수가 아니면 픽셀 크기가 고르지 않다) */
    Fill(R.string.screen_scale_fill),
    /** 들어가는 가장 큰 정수 배율 — 모든 픽셀이 같은 크기 */
    Sharp(R.string.screen_scale_sharp),
    /** 정수 배율에서 한 단계 아래 */
    Small(R.string.screen_scale_small);

    /**
     * width×height 영역(px)에 게임 화면을 그릴 때 게임 픽셀 하나의 크기(px). 정수 배율은 기기 픽셀 기준이다.
     * large는 자동이 선명하게를 고를지.
     */
    fun pixelSize(width: Float, height: Float, large: Boolean): Float {
        val fit = minOf(width / SCREEN_WIDTH, height / SCREEN_HEIGHT)
        if (fit < 1f) return maxOf(fit, 0f)
        val whole = kotlin.math.floor(fit)
        return when (this) {
            Auto -> if (large) whole else fit
            Fill -> fit
            Sharp -> whole
            Small -> maxOf(1f, whole - 1f)
        }
    }
}

enum class KeypadSize(val labelRes: Int, val keyHeight: Int) {
    Small(R.string.keypad_size_small, 36),
    Normal(R.string.keypad_size_normal, 44),
    Large(R.string.keypad_size_large, 54),
}

val GAME_SPEEDS = listOf(50, 100, 150, 200, 300)

// ── 설정 플로우: 설정 ⇄ 고지 목록 ⇄ 라이선스 상세 ──

private enum class SettingsPage { Settings, Controls, Translation, Licenses }

@Composable
fun SettingsFlow(settings: Settings, games: List<GameEntry>, sourceActions: SourceGameActions, onVolumeChanged: () -> Unit, onSpeedChanged: () -> Unit, onClose: () -> Unit) {
    var page by remember { mutableStateOf(SettingsPage.Settings) }
    var detail by remember { mutableStateOf<License?>(null) }

    BackHandler {
        when {
            detail != null -> detail = null
            page != SettingsPage.Settings -> page = SettingsPage.Settings
            else -> onClose()
        }
    }

    when {
        detail != null -> LicenseDetailPage(detail!!, onBack = { detail = null })
        page == SettingsPage.Licenses -> LicensesPage(
            onSelect = { detail = it },
            onBack = { page = SettingsPage.Settings },
        )
        page == SettingsPage.Controls -> ControlsPage(settings, onBack = { page = SettingsPage.Settings })
        page == SettingsPage.Translation -> TranslationFlow(settings.translation, games, sourceActions, onBack = { page = SettingsPage.Settings })
        else -> SettingsPage(
            settings = settings,
            onVolumeChanged = onVolumeChanged,
            onSpeedChanged = onSpeedChanged,
            onShowControls = { page = SettingsPage.Controls },
            onShowTranslation = { page = SettingsPage.Translation },
            onShowLicenses = { page = SettingsPage.Licenses },
            onBack = onClose,
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun SettingsScaffold(title: String, onBack: () -> Unit, content: @Composable (Modifier) -> Unit) {
    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text(title) },
                navigationIcon = {
                    IconButton(onClick = onBack) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.action_back)) }
                },
            )
        },
    ) { innerPadding ->
        content(Modifier.padding(innerPadding))
    }
}

/** Material 설정 화면의 카테고리 서브헤더 */
@Composable
internal fun CategoryHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 16.dp, top = 20.dp, bottom = 4.dp),
    )
}

/** 몇 개 중 하나를 고르는 설정 행 (Material 3 segmented button) */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun <T> ChoiceItem(title: String, description: String?, options: List<T>, selected: T, label: @Composable (T) -> String, onSelect: (T) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = {
            Column {
                SingleChoiceSegmentedButtonRow(modifier = Modifier.fillMaxWidth().padding(top = 8.dp)) {
                    options.forEachIndexed { index, option ->
                        SegmentedButton(
                            selected = option == selected,
                            onClick = { onSelect(option) },
                            shape = SegmentedButtonDefaults.itemShape(index, options.size),
                            icon = {},
                        ) { Text(label(option), maxLines = 1) }
                    }
                }
                description?.let {
                    Text(
                        it,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(top = 8.dp),
                    )
                }
            }
        },
    )
}

/** 100 → "1×", 150 → "1.5×" */
fun speedLabel(percent: Int): String = if (percent % 100 == 0) "${percent / 100}×" else "${percent / 100.0}×"

@Composable
private fun SettingsPage(
    settings: Settings,
    onVolumeChanged: () -> Unit,
    onSpeedChanged: () -> Unit,
    onShowControls: () -> Unit,
    onShowTranslation: () -> Unit,
    onShowLicenses: () -> Unit,
    onBack: () -> Unit,
) {
    var soundEnabled by remember { mutableStateOf(settings.soundEnabled) }
    var pcmVolume by remember { mutableStateOf(settings.pcmVolume) }
    var midiVolume by remember { mutableStateOf(settings.midiVolume) }
    var vibrationEnabled by remember { mutableStateOf(settings.vibrationEnabled) }
    var vibrationScale by remember { mutableStateOf(settings.vibrationScale) }
    var keypadHaptics by remember { mutableStateOf(settings.keypadHaptics) }
    var showPerformance by remember { mutableStateOf(settings.showPerformance) }
    var saveTxt by remember { mutableStateOf(settings.saveTxt) }
    var saveLog by remember { mutableStateOf(settings.saveLog) }
    var translateDiag by remember { mutableStateOf(settings.translateDiag) }
    var offlineWelfare by remember { mutableStateOf(settings.offlineWelfare) }
    var lowMemory by remember { mutableStateOf(settings.lowMemory) }

    // 从系统授权页回来时刷新权限状态
    val context = LocalContext.current
    var accessTick by remember { mutableIntStateOf(0) }
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_RESUME) accessTick++
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    val hasAccess = remember(accessTick) { SharedFiles.hasAccess(context) }

    SettingsScaffold(title = stringResource(R.string.settings_title), onBack = onBack) { modifier ->
        Column(modifier = modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
            CategoryHeader(stringResource(R.string.settings_sound_header))
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_sound)) },
                supportingContent = { Text(stringResource(R.string.settings_sound_desc)) },
                leadingContent = { Icon(Icons.AutoMirrored.Filled.VolumeUp, null) },
                trailingContent = {
                    Switch(checked = soundEnabled, onCheckedChange = {
                        soundEnabled = it
                        settings.soundEnabled = it
                        onVolumeChanged()
                    })
                },
            )
            if (soundEnabled) {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_music)) },
                    supportingContent = {
                        Slider(value = midiVolume, valueRange = 0f..1f, onValueChange = {
                            midiVolume = it
                            settings.midiVolume = it
                            onVolumeChanged()
                        })
                    },
                    trailingContent = { Text("${(midiVolume * 100).toInt()}%") },
                )
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_effects)) },
                    supportingContent = {
                        Column {
                            Slider(value = pcmVolume, valueRange = 0f..1f, onValueChange = {
                                pcmVolume = it
                                settings.pcmVolume = it
                                onVolumeChanged()
                            })
                            Text(
                                stringResource(R.string.settings_sound_footer),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    trailingContent = { Text("${(pcmVolume * 100).toInt()}%") },
                )
            }

            CategoryHeader(stringResource(R.string.settings_vibration_header))
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_vibration)) },
                supportingContent = { Text(stringResource(R.string.settings_vibration_desc)) },
                leadingContent = { Icon(Icons.Filled.Vibration, null) },
                trailingContent = {
                    Switch(checked = vibrationEnabled, onCheckedChange = {
                        vibrationEnabled = it
                        settings.vibrationEnabled = it
                    })
                },
            )
            if (vibrationEnabled) {
                ListItem(
                    headlineContent = { Text(stringResource(R.string.settings_vibration_strength)) },
                    supportingContent = {
                        Column {
                            Slider(value = vibrationScale, valueRange = 0f..1.5f, onValueChange = {
                                vibrationScale = it
                                settings.vibrationScale = it
                            })
                            Text(
                                stringResource(R.string.settings_vibration_footer),
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                    },
                    trailingContent = { Text("${(vibrationScale * 100).toInt()}%") },
                )
            }

            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_keypad_haptics)) },
                supportingContent = { Text(stringResource(R.string.settings_keypad_haptics_desc)) },
                trailingContent = {
                    Switch(checked = keypadHaptics, onCheckedChange = {
                        keypadHaptics = it
                        settings.keypadHaptics = it
                    })
                },
            )

            CategoryHeader(stringResource(R.string.settings_keypad_header))
            // “隐藏”是默认项：不显示虚拟按键，游戏画面放到最大
            ChoiceItem<KeypadLayout?>(
                title = stringResource(R.string.settings_keypad_layout),
                description = stringResource(R.string.settings_keypad_layout_footer),
                options = listOf<KeypadLayout?>(null) + KeypadLayout.entries,
                selected = if (settings.showKeypad) settings.keypadLayout else null,
                label = { option -> if (option == null) tr("隐藏", "Hidden") else stringResource(option.labelRes) },
                onSelect = { option ->
                    if (option != null) settings.keypadLayout = option
                    settings.showKeypad = option != null
                },
            )
            ChoiceItem(
                title = stringResource(R.string.settings_screen_scale),
                description = stringResource(R.string.settings_screen_scale_footer),
                options = ScreenScale.entries,
                selected = settings.screenScale,
                label = { stringResource(it.labelRes) },
                onSelect = { settings.screenScale = it },
            )
            ChoiceItem(
                title = stringResource(R.string.settings_keypad_size),
                description = null,
                options = KeypadSize.entries,
                selected = settings.keypadSize,
                label = { stringResource(it.labelRes) },
                onSelect = { settings.keypadSize = it },
            )
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_controls)) },
                supportingContent = { Text(stringResource(R.string.settings_controls_desc)) },
                leadingContent = { Icon(Icons.Filled.SportsEsports, null) },
                trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                modifier = Modifier.clickable(onClick = onShowControls),
            )

            CategoryHeader(tr("游戏列表", "Game list"))
            ChoiceItem(
                title = tr("游戏名语言", "Game name language"),
                description = tr(
                    "“自动”跟随系统语言。译名来自共享文件夹里对应的 Game list 文件（简体 CN、繁体 TW、英文 EN、日文 JP）；没有填译名的游戏显示韩文原名。",
                    "Auto follows the system language. Names come from the matching Game list file in the shared folder (CN, TW, EN, JP); games without a name there show the Korean original.",
                ),
                options = listOf("auto", "zh-CN", "zh-TW", "en", "ja", "ko"),
                selected = settings.listLanguage,
                label = {
                    when (it) {
                        "auto" -> tr("自动", "Auto")
                        "zh-CN" -> "简中"
                        "zh-TW" -> "繁中"
                        "en" -> "EN"
                        "ja" -> "日本語"
                        else -> "한국어"
                    }
                },
                onSelect = { settings.listLanguage = it },
            )

            CategoryHeader(tr("翻译", "Translation"))
            ListItem(
                headlineContent = { Text(tr("翻译设置", "Translation settings")) },
                supportingContent = { Text(tr("机器翻译、AI翻译（OpenAI / DeepSeek）、游戏原文与离线翻译", "Machine translation, AI translation (OpenAI / DeepSeek), game source text")) },
                trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                modifier = Modifier.clickable(onClick = onShowTranslation),
            )

            CategoryHeader(stringResource(R.string.settings_share_header))
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_share_location)) },
                supportingContent = {
                    Column {
                        Text(SharedFiles.root().path)
                        Text(
                            stringResource(if (hasAccess) R.string.settings_share_access_ok else R.string.settings_share_access_need),
                            color = if (hasAccess) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error,
                        )
                    }
                },
                modifier = Modifier.clickable(enabled = !hasAccess) { SharedFiles.requestAccess(context) },
            )
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_save_txt)) },
                supportingContent = { Text(stringResource(R.string.settings_save_txt_desc)) },
                trailingContent = {
                    Switch(checked = saveTxt, onCheckedChange = {
                        saveTxt = it
                        settings.saveTxt = it
                    })
                },
            )
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_save_log)) },
                supportingContent = { Text(stringResource(R.string.settings_save_log_desc)) },
                trailingContent = {
                    Switch(checked = saveLog, onCheckedChange = {
                        saveLog = it
                        settings.saveLog = it
                    })
                },
            )
            ListItem(
                headlineContent = { Text(tr("翻译诊断日志", "Translation diagnostics log")) },
                supportingContent = {
                    Text(
                        tr(
                            "每局结束时在日志里记录译文库条目数，以及游戏画出的文字有没有命中译文，用来排查“导入了译文却不生效”。需要同时打开上面的保存日志；日志总容量超过 10MB 会自动清理旧文件。",
                            "At the end of each game, writes how many translations are loaded and whether the on-screen text matched them. Requires Save log above. Old logs are removed once the total exceeds 10 MB.",
                        ),
                    )
                },
                trailingContent = {
                    Switch(checked = translateDiag, onCheckedChange = {
                        translateDiag = it
                        settings.translateDiag = it
                    })
                },
            )
            Text(
                stringResource(R.string.settings_share_footer),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )

            CategoryHeader(tr("离线福利与网络", "Offline Benefits & Network"))
            ListItem(
                headlineContent = { Text(tr("游戏福利离线化", "Offline Benefits Mode")) },
                supportingContent = {
                    Text(
                        tr(
                            "开启后模拟老服务器联网/计费/短信成功，并加载 vnet_rules.txt 与单游戏 *_Patch.txt；未适配的私有协议自动断开(EOF)以防止卡死 40 秒。",
                            "Simulates offline billing/network/SMS success and loads vnet_rules.txt plus per-game *_Patch.txt. Unmatched binary sockets return EOF cleanly instead of hanging.",
                        ),
                    )
                },
                trailingContent = {
                    Switch(checked = offlineWelfare, onCheckedChange = {
                        offlineWelfare = it
                        settings.offlineWelfare = it
                    })
                },
            )

            CategoryHeader(stringResource(R.string.settings_performance_header))
            ChoiceItem(
                title = stringResource(R.string.settings_game_speed),
                description = stringResource(R.string.settings_game_speed_footer),
                options = GAME_SPEEDS,
                selected = settings.gameSpeed,
                label = { speedLabel(it) },
                onSelect = {
                    settings.gameSpeed = it
                    onSpeedChanged()
                },
            )
            val noLimit = stringResource(R.string.settings_frame_limit_off)
            ChoiceItem(
                title = stringResource(R.string.settings_frame_limit),
                description = stringResource(R.string.settings_frame_limit_footer),
                options = listOf(0, 10, 15, 20, 30, 45),
                selected = settings.frameLimit,
                label = { if (it == 0) noLimit else it.toString() },
                onSelect = {
                    settings.frameLimit = it
                    onSpeedChanged()
                },
            )
            ListItem(
                headlineContent = { Text(tr("低内存模式", "Low memory mode")) },
                supportingContent = {
                    Text(
                        tr(
                            "关掉即时编译，内存占用更小，适合容易闪退的游戏；运算量大的游戏会变慢。下次启动游戏时生效。",
                            "Turns off ahead-of-time compilation to use less memory, for games that crash. CPU-heavy games run slower. Applies the next time a game starts.",
                        ),
                    )
                },
                trailingContent = {
                    Switch(checked = lowMemory, onCheckedChange = {
                        lowMemory = it
                        settings.lowMemory = it
                    })
                },
            )
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_show_performance)) },
                supportingContent = { Text(stringResource(R.string.settings_show_performance_footer)) },
                trailingContent = {
                    Switch(checked = showPerformance, onCheckedChange = {
                        showPerformance = it
                        settings.showPerformance = it
                    })
                },
            )

            CategoryHeader(stringResource(R.string.settings_info_header))
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_licenses)) },
                trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                modifier = Modifier.clickable(onClick = onShowLicenses),
            )
            ListItem(
                headlineContent = { Text(stringResource(R.string.settings_version)) },
                supportingContent = { Text(BuildConfig.VERSION_NAME) },
            )
        }
    }
}

// ── 오픈소스 고지 (iOS와 동일 내용, 목록 → 상세) ──

private fun mit(copyright: String) = """
$copyright

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
""".trimIndent()

data class License(val name: String, val roleRes: Int, val text: String)

private val licenses = listOf(
    License("wie", R.string.license_role_wie, mit("Copyright 2020 Inseok Lee")),
    License("RustJava", R.string.license_role_rustjava, mit("Copyright 2020 Inseok Lee")),
    License("smaf", R.string.license_role_smaf, mit("Copyright 2020 Inseok Lee")),
    License(
        "rodio / cpal", R.string.license_role_rodio,
        mit("Copyright (c) The Rodio Project Contributors") +
            "\n\n---\n\ncpal is licensed under the Apache License, Version 2.0.\nhttp://www.apache.org/licenses/LICENSE-2.0"
    ),
    License("rustysynth", R.string.license_role_rustysynth, mit("Copyright (c) 2021 Nobuaki Tanaka")),
    License(
        "GeneralUser GS", R.string.license_role_soundfont,
        "GeneralUser GS by S. Christian Collins\n(schristiancollins.com/generaluser.php)\n\n" +
            "Licensed under the GeneralUser GS License v2.0: free to use, modify and distribute, " +
            "including in commercial software, with attribution appreciated. No warranty is provided."
    ),
)

@Composable
private fun LicensesPage(onSelect: (License) -> Unit, onBack: () -> Unit) {
    SettingsScaffold(title = stringResource(R.string.licenses_title), onBack = onBack) { modifier ->
        LazyColumn(modifier = modifier.fillMaxSize()) {
            item {
                Text(
                    stringResource(R.string.licenses_credit),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            items(licenses) { license ->
                ListItem(
                    headlineContent = { Text(license.name) },
                    supportingContent = { Text(stringResource(license.roleRes)) },
                    trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
                    modifier = Modifier.clickable { onSelect(license) },
                )
                HorizontalDivider()
            }
            item {
                Text(
                    stringResource(R.string.licenses_footer),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(16.dp),
                )
            }
        }
    }
}

@Composable
private fun LicenseDetailPage(license: License, onBack: () -> Unit) {
    SettingsScaffold(title = license.name, onBack = onBack) { modifier ->
        Text(
            license.text,
            fontSize = 11.sp,
            fontFamily = FontFamily.Monospace,
            modifier = modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
        )
    }
}

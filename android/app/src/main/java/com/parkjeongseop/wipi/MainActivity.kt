package com.parkjeongseop.wipi

import androidx.compose.runtime.saveable.rememberSaveable
import android.graphics.Bitmap
import android.widget.Toast
import androidx.compose.runtime.rememberCoroutineScope
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import android.net.Uri
import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.WindowManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.relocation.BringIntoViewRequester
import androidx.compose.foundation.relocation.bringIntoViewRequester
import androidx.compose.foundation.focusable
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Pause
import androidx.compose.material.icons.filled.PauseCircle
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.foundation.layout.heightIn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import java.io.File
import kotlin.math.roundToInt

const val SCREEN_WIDTH = 240
const val SCREEN_HEIGHT = 320
const val SOUNDFONT_NAME = "GeneralUser-GS.sf2"

private enum class Screen { Library, Emulator }

/** 报错界面的实体键处理（由 ErrorOverlay 注册） */
private object ErrorKeys {
    var listener: ((KeyEvent) -> Boolean)? = null
}

/** 实体按键触发的暂停开关（由 EmulatorScreen 注册） */
object EmulatorHooks {
    var togglePause: (() -> Unit)? = null
    var paused = false
    /** 设置/金手指页面打开时，按键留给界面（返回键才能关闭设置页） */
    var overlay = false
    /** 游戏画面被暂停层、设置或金手指盖住时，任何实体按键都不能传给游戏 */
    val gameCovered get() = paused || overlay
}

class MainActivity : ComponentActivity() {
    private lateinit var library: GameLibrary
    private lateinit var settings: Settings

    /** 每次回到前台 +1：用来让游戏列表重读 SD 卡上的译名文件 */
    private var resumeTick by mutableStateOf(0)

    override fun onResume() {
        super.onResume()
        resumeTick++
    }
    private lateinit var haptics: Haptics

    /** 当前这局游戏和 SD 卡共享文件夹（txt/）的同步；没开或没有权限时为 null */
    private var share: ShareSession? = null

    /** 에뮬 화면에서만 하드웨어 키를 게임으로 전달 */
    private var emulatorActive = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)

        AppLog.init(this)
        WipiNative.init(this)
        LocalMtBridge.init(this)
        MlKitBridge.init(this)
        library = GameLibrary(this)
        settings = Settings(this)
        haptics = Haptics(this)

        setContent {
            WipiTheme {
                WipiApp()
            }
        }
    }

    override fun onStop() {
        super.onStop()
        // 被切到后台后可能被系统杀掉：先把已记录的原文同步到 SD 卡
        share?.syncSource()
    }

    override fun onDestroy() {
        super.onDestroy()
        WipiNative.nativeStop()
        LocalMtBridge.release()
        val session = share
        share = null
        ExportQueue.run({
            session?.exportAll()
            AppLog.endSession("activity destroyed")
        })
    }

    @Composable
    private fun WipiApp() {
        var screen by remember { mutableStateOf(Screen.Library) }
        var games by remember { mutableStateOf(library.list()) }
        var errorMessage by remember { mutableStateOf<String?>(null) }
        var showSettings by remember { mutableStateOf(false) } // iOS sheet 대응 오버레이
        // 실행 중인 게임의 치트 상태 (게임 한 판 동안 유지) + 치트 화면 오버레이
        var cheats by remember { mutableStateOf<CheatState?>(null) }
        var showCheats by remember { mutableStateOf(false) }
        // 第一次启动时说明为什么需要存储权限（只问一次；之后可在设置里授权）
        var askStorage by remember { mutableStateOf(false) }
        // 游戏库变化（导入/删除/改名）或刚获得存储权限时，更新 SD 卡文件夹里的「Game list.txt」
        // displayNames：Game list_xx.txt 里的译名（原名 → 译名），游戏库优先显示译名；回到前台时重读，用户在文件里改了就生效
        var displayNames by remember { mutableStateOf<Map<String, String>>(emptyMap()) }
        LaunchedEffect(games, askStorage, resumeTick, showSettings) {
            if (!askStorage) {
                displayNames = withContext(Dispatchers.IO) {
                    GameListExport.sync(this@MainActivity, settings, games)
                    GameListExport.displayNames(settings)
                }
            }
        }
        // 译文标记：导入/翻译/玩过之后重新扫描
        var badges by remember { mutableStateOf<Map<String, List<String>>>(emptyMap()) }
        var badgeTick by remember { mutableStateOf(0) }
        LaunchedEffect(Unit) {
            if (!SharedFiles.hasAccess(this@MainActivity) && !settings.storagePrompted) askStorage = true
        }

        fun closeGame() {
            WipiNative.nativeStop()
            LocalMtBridge.releaseAsync()
            val session = share
            share = null
            cheats?.close()
            cheats = null
            showCheats = false
            screen = Screen.Library
            // 译文导出在后台做，界面立刻回到游戏库
            ExportQueue.run(
                work = {
                    session?.exportAll()
                    AppLog.endSession("game closed")
                },
                idle = {
                    badgeTick++
                    // 每关一个游戏约有几十 MB 释放不掉，累积到约 1GB 会闪退：
                    // 占用偏高时重启进程，内存整个还给系统（有错误提示时不重启，免得提示丢失）
                    // 要等导出做完再重启，否则文件只写了一半
                    val pssKb = android.os.Debug.getPss()
                    if (screen == Screen.Library && errorMessage == null && pssKb > 550 * 1024) {
                        android.util.Log.i("WIPI", "restart to free memory, pss=${pssKb}KB")
                        startActivity(android.content.Intent.makeRestartActivityTask(componentName))
                        Runtime.getRuntime().exit(0)
                    }
                },
            )
        }

        // ── 开始游戏前的“预翻译”询问：先把已记录的原文翻一部分，避免进游戏后实时翻译卡顿 ──
        var pretr by remember { mutableStateOf<GameEntry?>(null) }
        var pretrStats by remember { mutableStateOf(longArrayOf(0, 0)) }
        var pretrRunning by remember { mutableStateOf(false) }
        var pretrProgress by remember { mutableStateOf(0f) }
        var pretrText by remember { mutableStateOf("") }
        var pretrNever by remember { mutableStateOf(false) }
        var translationGame by remember { mutableStateOf<GameEntry?>(null) }
        var locateId by remember { mutableStateOf<String?>(null) } // 原文页点“在游戏列表中定位”的游戏
        var openingFile by remember { mutableStateOf<String?>(null) } // 正在为“打开文件位置”复制游戏
        var pretrFull by remember { mutableStateOf(false) } // 长按菜单里的“翻译全文”：先把游戏里的全部文字翻完再玩
        val pretrScope = rememberCoroutineScope()

        fun launchGame(entry: GameEntry) {
            // 上一局的译文还在后台保存：等它写完再启动，避免同时读写同一批文件
            if (ExportQueue.whenIdle { launchGame(entry) }) {
                android.widget.Toast.makeText(
                    this@MainActivity,
                    if (java.util.Locale.getDefault().language == "zh") "正在保存上一局译文，稍后自动开始…" else "Saving translations, starting shortly…",
                    android.widget.Toast.LENGTH_SHORT,
                ).show()
                return
            }
            entry.dataDir.mkdirs()
            if (start(entry, games)) {
                errorMessage = null
                cheats = CheatState(
                    this@MainActivity,
                    entry.id,
                    gameEntry = entry,
                    displayName = displayNames[entry.name] ?: entry.name,
                    fileKey = SharedFiles.fileKey(entry, games, displayNames),
                )
                screen = Screen.Emulator
            } else {
                // 동기 실패는 형식 문제가 아니라 시작 자체 실패 (형식 오류는 로드 후 kind로 안내됨)
                val message = pendingError() ?: getString(R.string.error_start_failed)
                AppLog.e("start failed: $message")
                AppLog.endSession("start failed")
                share = null
                errorMessage = message
            }
        }

        fun playRequested(entry: GameEntry) {
            val t = settings.translation
            if (t.enabled && t.askPretranslate) {
                val stats = WipiNative.nativeTranslateStats(entry.dataDir.absolutePath, t.target)
                // 还有至少 5 句没翻译才问（第一次玩还没有原文记录，不会问）
                if (stats.size >= 2 && stats[0] - stats[1] >= 5) {
                    pretrStats = stats
                    pretrNever = false
                    pretrText = ""
                    pretrProgress = 0f
                    pretr = entry
                    return
                }
            }
            launchGame(entry)
        }

        /** percent=20：翻到约 20% 就开始游戏（译文继续在游戏里实时补）；percent=100：全部翻完再开始 */
        fun runPretranslate(entry: GameEntry, percent: Int) {
            if (pretrNever) settings.translation.askPretranslate = false
            pretrRunning = true
            pretrProgress = 0f
            val dir = entry.dataDir.absolutePath
            pretrScope.launch {
                if (pretrFull) {
                    // 先把游戏包里能读到的全部韩文列成清单（和原文一起翻），再翻
                    pretrText = tr("正在读取游戏里的全部文字…", "Reading all text in the game…")
                    withContext(Dispatchers.IO) {
                        WipiNative.nativeExportNumbered(dir, entry.gameFile.absolutePath, File(cacheDir, "full_export.txt").absolutePath)
                    }
                }
                val poll = launch {
                    while (isActive) {
                        val pr = WipiNative.nativeTranslateProgress()
                        if (pr.size >= 2 && pr[1] > 0) {
                            pretrProgress = pr[0].toFloat() / pr[1]
                            pretrText = "${pr[0]} / ${pr[1]}"
                            if (percent < 100 && pr[0] * 100 >= pr[1] * percent) WipiNative.nativeTranslateCancel()
                        }
                        delay(250)
                    }
                }
                // 本机离线翻译：语言包还没下载就先下载（否则预翻译会白白退回谷歌在线、又被限流）
                val tp = settings.translation
                if (tp.translator != "ai" && tp.engine == "mlkit" && !MlKitBridge.isPrepared(tp.target)) {
                    pretrText = tr("正在下载离线语言包（约 30–60MB）…", "Downloading offline language packs…")
                    val err = withContext(Dispatchers.IO) { MlKitBridge.prepareBlocking(tp.target) }
                    if (err != null) AppLog.e("mlkit prepare failed: $err")
                }
                // 本地模型：没下载就先提示，翻译会自动改用备用引擎；批量预翻译用 4 线程，结束后立刻释放内存
                if (tp.translator != "ai" && tp.engine == "local") {
                    LocalMtBridge.setBatchMode(true)
                    if (!LocalMtBridge.isInstalled(this@MainActivity)) Toast.makeText(this@MainActivity, tr("本地模型还没下载，先用备用引擎", "Local model not downloaded, using fallback"), Toast.LENGTH_LONG).show()
                }
                val r = withContext(Dispatchers.IO) { WipiNative.nativeTranslateSource(dir, settings.translation.offlineConfigJson()) }
                LocalMtBridge.setBatchMode(false)
                LocalMtBridge.release()
                poll.cancel()
                pretrRunning = false
                pretr = null
                pretrFull = false
                if (r.startsWith("error:")) {
                    Toast.makeText(this@MainActivity, tr("预翻译失败，直接开始游戏：${r.removePrefix("error:")}", "Pre-translation failed, starting anyway: ${r.removePrefix("error:")}"), Toast.LENGTH_LONG).show()
                }
                launchGame(entry)
            }
        }

        /** 长按菜单“翻译全文”：用当前设置的翻译方式（在线 / 本机离线 / 本地模型 / AI）把全部文字翻完，再启动游戏 */
        fun translateFull(entry: GameEntry) {
            if (pretrRunning) return
            pretrFull = true
            pretrNever = false
            pretrStats = longArrayOf(0, 0)
            pretrText = ""
            pretr = entry
            runPretranslate(entry, 100)
        }

        LaunchedEffect(games, displayNames, resumeTick, showSettings, translationGame, pretr, screen, badgeTick) {
            if (screen == Screen.Library) {
                badges = if (!settings.translation.showBadge) emptyMap() else withContext(Dispatchers.IO) {
                    TranslationBadges.load(this@MainActivity, settings, games, displayNames)
                }
            }
        }

        emulatorActive = screen == Screen.Emulator
        androidx.compose.runtime.SideEffect {
            EmulatorHooks.overlay = showSettings || showCheats
            if (EmulatorHooks.overlay) releaseAllSources()
        }

        val sourceActions = SourceGameActions(
            names = displayNames,
            // 游戏运行中（从游戏里打开设置）没有列表可回，不显示定位按钮
            locate = if (screen == Screen.Library) {
                { entry ->
                    showSettings = false
                    translationGame = null
                    locateId = entry.id
                }
            } else {
                null
            },
            openFile = { entry -> openGameLocation(entry, displayNames, pretrScope) { openingFile = it } },
        )

        Box(modifier = Modifier.fillMaxSize()) {
            when (screen) {
                Screen.Library -> LibraryScreen(
                    games = games,
                    names = displayNames,
                    badges = badges,
                    onTranslationsChanged = { badgeTick++ },
                    error = errorMessage,
                    onDismissError = { errorMessage = null },
                    onPlay = { entry -> playRequested(entry) },
                    onDelete = { entry ->
                        library.delete(entry)
                        CheatState.forget(this@MainActivity, entry.id)
                        Favorites.set(this@MainActivity, entry.id, false)
                        games = library.list()
                    },
                    declaredScreen = { entry -> library.declaredScreen(entry) },
                    onScreenMode = { entry, mode ->
                        library.setScreenMode(entry, mode)
                        games = library.list()
                    },
                    onSettings = { showSettings = true },
                    keysEnabled = !showSettings && translationGame == null && !askStorage && pretr == null,
                    onRefresh = { games = library.list() },
                    onTranslateFull = { entry -> translateFull(entry) },
                    onTranslateSettings = { entry -> translationGame = entry },
                    locateId = locateId,
                    onLocated = { locateId = null },
                )

                Screen.Emulator -> EmulatorScreen(
                    onError = { message ->
                        AppLog.e("error: $message")
                        errorMessage = message
                        closeGame()
                    },
                    onExit = { closeGame() },
                    onSettings = { showSettings = true },
                    onCheats = { showCheats = true },
                )
            }

            // 설정은 오버레이(iOS sheet 대응) — 에뮬 화면이 뒤에 살아있고 폴링도 계속된다
            if (showSettings) {
                SettingsFlow(
                    settings = settings,
                    games = games,
                    sourceActions = sourceActions,
                    onVolumeChanged = {
                        val (pcm, midi) = settings.effectiveVolumes()
                        WipiNative.nativeSetVolume(pcm, midi)
                    },
                    onSpeedChanged = {
                        WipiNative.nativeSetSpeed(settings.gameSpeed)
                        WipiNative.nativeSetFrameLimit(settings.frameLimit)
                    },
                    onClose = { showSettings = false },
                )
            }

            // 游戏菜单里的“翻译设置”：直接打开这个游戏的原文页
            translationGame?.let { game ->
                GameTranslationFlow(settings.translation, game, games, sourceActions, onClose = { translationGame = null })
            }
            openingFile?.let {
                AlertDialog(onDismissRequest = {}, confirmButton = {}, title = { Text(tr("正在处理…", "Working…")) }, text = { Text(it) })
            }

            // 치트도 오버레이 — 일시정지 메뉴에서 열고, 닫으면 일시정지 메뉴로 돌아간다
            if (showCheats) {
                cheats?.let { CheatScreen(state = it, onClose = { showCheats = false }) }
            }

            pretr?.let { entry ->
                val untranslated = pretrStats[0] - pretrStats[1]
                AlertDialog(
                    onDismissRequest = { if (!pretrRunning) pretr = null },
                    title = { Text(if (pretrFull) tr("翻译全文", "Translate all text") else tr("先预翻译再开始？", "Pre-translate first?")) },
                    text = {
                        Column {
                            if (pretrFull) Text(tr(
                                "正在用当前设置的翻译方式翻译这个游戏里的全部文字，翻完会自动开始游戏。已有译文的句子会跳过。想停就点下面的按钮，已翻好的会保留。",
                                "Translating all text in this game with the current engine; the game starts when done. Already translated lines are skipped.",
                            )) else Text(tr(
                                "这个游戏已记录 ${pretrStats[0]} 句原文，还有 $untranslated 句没翻译。游戏里第一次遇到的句子要现翻，会有点卡；先翻一部分，开头会更流畅。按句子在游戏里出现的顺序翻，先翻开头的内容。",
                                "$untranslated of ${pretrStats[0]} recorded lines are not translated yet. Translating some first avoids stutter at the start.",
                            ))
                            if (pretrRunning || pretrFull) {
                                androidx.compose.material3.LinearProgressIndicator(progress = { pretrProgress }, modifier = Modifier.fillMaxWidth().padding(top = 12.dp))
                                Text(pretrText, modifier = Modifier.padding(top = 4.dp))
                            } else {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    modifier = Modifier.padding(top = 8.dp).clickable { pretrNever = !pretrNever },
                                ) {
                                    androidx.compose.material3.Checkbox(checked = pretrNever, onCheckedChange = { pretrNever = it })
                                    Text(tr("以后不再询问（可在翻译设置里重新打开）", "Don't ask again"))
                                }
                            }
                        }
                    },
                    confirmButton = {
                        Column(horizontalAlignment = Alignment.End) {
                            if (pretrRunning) {
                                TextButton(onClick = { WipiNative.nativeTranslateCancel() }) { Text(if (pretrFull) tr("停止翻译并开始游戏", "Stop and start the game") else tr("现在就开始游戏", "Start now")) }
                            } else {
                                TextButton(onClick = { runPretranslate(entry, 100) }) { Text(tr("全部翻译完再开始（推荐）", "Translate all, then start (recommended)")) }
                                TextButton(onClick = { runPretranslate(entry, 20) }) { Text(tr("翻译约 20% 后开始", "Translate ~20%, then start")) }
                                TextButton(onClick = {
                                    if (pretrNever) settings.translation.askPretranslate = false
                                    pretr = null
                                    launchGame(entry)
                                }) { Text(tr("直接开始", "Start without")) }
                            }
                        }
                    },
                )
            }

            if (askStorage) {
                AlertDialog(
                    onDismissRequest = {
                        settings.storagePrompted = true
                        askStorage = false
                    },
                    title = { Text(stringResource(R.string.storage_dialog_title)) },
                    text = { Text(stringResource(R.string.storage_dialog_message, SharedFiles.ROOT_NAME)) },
                    confirmButton = {
                        TextButton(onClick = {
                            settings.storagePrompted = true
                            askStorage = false
                            SharedFiles.requestAccess(this@MainActivity)
                        }) { Text(stringResource(R.string.storage_dialog_grant)) }
                    },
                    dismissButton = {
                        TextButton(onClick = {
                            settings.storagePrompted = true
                            askStorage = false
                        }) { Text(stringResource(R.string.storage_dialog_later)) }
                    },
                )
            }
        }
    }

    /** 보류 중 오류를 사용자 안내 문구 + 진단 원문으로 변환 (없으면 null). iOS WipiCore.describeError와 동일 카피. */
    private fun pendingError(): String? {
        val kind = IntArray(1)
        val detail = WipiNative.nativeGetError(kind) ?: return null
        return when (kind[0]) {
            0 -> getString(R.string.error_load_failed, detail)
            else -> getString(R.string.error_runtime, detail)
        }
    }

    /** 게임 로드 및 에뮬레이터 시작 + 사운드·속도 설정 적용 */
    private fun start(entry: GameEntry, all: List<GameEntry>): Boolean {
        heldSources.clear()
        keyHolds.clear()
        val bytes = entry.gameFile.readBytes()
        val dataDir = entry.dataDir

        AppLog.startSession(entry.name, sessionDetails(entry))
        noticeGameId = "${entry.id}"
        // 用户在 SD 卡 txt/ 里放的译文，要在翻译库被打开之前导入（失败也不影响游戏）
        share = SharedFiles.begin(this, settings, entry, all)
        // 游戏专属文字替换规则：必须在启动模拟器之前设好
        val profileDir = GameProfiles.apply(this, settings, entry)
        share?.profileDir = profileDir

        WipiNative.nativeSetLowMemory(settings.lowMemory) // 必须在启动前设好
        val ok = WipiNative.nativeStart(bytes, entry.filename, dataDir.absolutePath, soundfontPath(), SCREEN_MODE_AUTO) // 屏幕尺寸固定自动，以前手动选过的也按自动
        AppLog.i("nativeStart -> $ok")
        if (ok) {
            // 번역·원문 기록 (실패해도 게임은 그대로 실행)
            val translating = WipiNative.nativeTranslateStart(dataDir.absolutePath, settings.translation.configJson())
            AppLog.i("nativeTranslateStart -> $translating")
            // 诊断：已记录过的原文里，有多少句在译文库里找得到（ok:有译文的/已记录的）。导入后这里应当大于 0
            AppLog.i("translate: cached/recorded at start -> ${WipiNative.nativeTranslateExport(dataDir.absolutePath, settings.translation.target)}")
            val (pcm, midi) = settings.effectiveVolumes()
            WipiNative.nativeSetVolume(pcm, midi)
            WipiNative.nativeSetSpeed(settings.gameSpeed)
            WipiNative.nativeSetFrameLimit(settings.frameLimit)
            WipiNative.nativeSetVnetEnabled(settings.offlineWelfare)
        }
        return ok
    }

    /** 日志开头记录的游戏与设置（不含任何密钥） */
    private fun sessionDetails(entry: GameEntry): List<String> {
        val t = settings.translation
        return listOf(
            "Game: ${entry.name} (${entry.filename}), id ${entry.id}, size ${entry.gameFile.length()} bytes, screenMode ${entry.screenMode}",
            "Translation: enabled=${t.enabled}, target=${t.target}, translator=${t.translator}, engine=${t.engine}, aiProvider=${t.aiProvider}, recordSource=${t.recordSource}",
            "Display: keypadLayout=${settings.keypadLayout}, keypadSize=${settings.keypadSize}, screenScale=${settings.screenScale}, speed=${settings.gameSpeed}%, lowMemory=${settings.lowMemory}",
            "Shared folder: ${SharedFiles.root().path}, access=${SharedFiles.hasAccess(this)}, saveTxt=${settings.saveTxt}, saveLog=${settings.saveLog}",
        )
    }

    /** assets의 사운드폰트를 filesDir로 복사하고 경로 반환 (실패 시 빈 문자열 → MIDI 무음) */
    private fun soundfontPath(): String = try {
        val file = File(filesDir, SOUNDFONT_NAME)
        if (!file.exists()) {
            assets.open(SOUNDFONT_NAME).use { input ->
                file.outputStream().use { output -> input.copyTo(output) }
            }
        }
        file.absolutePath
    } catch (e: Exception) {
        ""
    }

    // ── 하드웨어 입력: 키보드·게임패드 버튼은 설정의 버튼 지정(ButtonMap), 왼쪽 스틱은 방향키 ──

    /** 눌린 하드웨어 입력 → 그것이 누른 휴대폰 키. 놓을 때는 누를 때의 키를 놓는다 (그사이 지정이 바뀌어도) */
    private val heldSources = mutableMapOf<Any, String>()

    /** 휴대폰 키마다 누르고 있는 입력 수 — 두 입력이 같은 키를 누르면 둘 다 놓을 때 키를 뗀다 */
    private val keyHolds = mutableMapOf<String, Int>()

    /** 日志里显示的输入来源：硬件键码名 / 摇杆 */
    private fun describeSource(source: Any): String =
        if (source is Int) KeyEvent.keyCodeToString(source) else source.toString()

    private fun pressSource(source: Any, key: String) {
        if (source in heldSources) return
        heldSources[source] = key
        val count = keyHolds[key] ?: 0
        keyHolds[key] = count + 1
        AppLog.i("key down $key (from ${describeSource(source)})")
        if (count == 0) WipiNative.nativeKeyDown(key) // 키 반복은 Rust 쪽에서 처리
    }

    /** 界面盖住游戏时松开所有还按着的键，免得恢复后一直卡在按下状态 */
    private fun releaseAllSources() {
        heldSources.keys.toList().forEach { releaseSource(it) }
    }

    private fun releaseSource(source: Any): Boolean {
        val key = heldSources.remove(source) ?: return false
        val count = keyHolds[key] ?: 1
        AppLog.i("key up $key (from ${describeSource(source)})")
        if (count <= 1) {
            keyHolds.remove(key)
            WipiNative.nativeKeyUp(key)
        } else {
            keyHolds[key] = count - 1
        }
        return true
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val capture = KeyCapture.listener
        if (capture != null && ButtonMap.assignable(event.keyCode)) {
            if (event.action == KeyEvent.ACTION_DOWN && event.repeatCount == 0) capture(event.keyCode)
            return true
        }
        // 报错界面挡着时，按键全部归它，不能漏到下面的游戏列表
        if (ErrorKeys.listener?.invoke(event) == true) return true
        // 长按确认键开出菜单的那次按压：剩下的重复按下/松手不能再传给界面（否则会点到顶栏按钮）
        if (!emulatorActive && LibraryKeys.isCenter(event.keyCode) && event.downTime == LibraryKeys.swallowDownTime) return true
        if (!emulatorActive && LibraryKeys.listener?.invoke(event) == true) return true
        // 暂停层（上面没有别的页面）：实体按键一律无效，只能点屏幕继续。音量键照常交给系统
        if (emulatorActive && EmulatorHooks.paused && !EmulatorHooks.overlay && ButtonMap.assignable(event.keyCode)) return true
        if (emulatorActive && !EmulatorHooks.gameCovered) {
            // 已映射的按键（含返回键、中间键、右键）直接交给游戏；返回键没映射时才走系统返回
            if (settings.buttonMap.containsKey(event.keyCode)) {
                if (event.action == KeyEvent.ACTION_DOWN) onKeyDown(event.keyCode, event) else onKeyUp(event.keyCode, event)
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean {
        // 金手指/设置打开时走系统默认处理：返回键就是安卓返回键，即使它映射给了游戏
        if (!emulatorActive || EmulatorHooks.gameCovered) return super.onKeyDown(keyCode, event)
        val key = settings.buttonMap[keyCode] ?: return super.onKeyDown(keyCode, event)
        if (key == "PAUSE") {
            if (event.repeatCount == 0) EmulatorHooks.togglePause?.invoke()
            return true
        }
        pressSource(keyCode, key)
        return true
    }

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean {
        if (releaseSource(keyCode)) return true
        if (emulatorActive && !EmulatorHooks.gameCovered && keyCode in settings.buttonMap) return true
        return super.onKeyUp(keyCode, event)
    }

    /** 게임패드 왼쪽 스틱 → 방향키 (iOS GCController leftThumbstick 매핑과 동일, 임계값 0.5) */
    override fun onGenericMotionEvent(event: MotionEvent): Boolean {
        if (!emulatorActive || EmulatorHooks.gameCovered || event.source and InputDevice.SOURCE_JOYSTICK == 0) {
            return super.onGenericMotionEvent(event)
        }

        val x = event.getAxisValue(MotionEvent.AXIS_X)
        val y = event.getAxisValue(MotionEvent.AXIS_Y)

        fun update(key: String, active: Boolean) {
            if (active) pressSource("stick:$key", key) else releaseSource("stick:$key")
        }
        update("LEFT", x < -0.5f)
        update("RIGHT", x > 0.5f)
        update("UP", y < -0.5f)
        update("DOWN", y > 0.5f)
        return true
    }

    // ── 에뮬레이터 화면 (iOS EmulatorScreenView가 명세) ──

    private var noticeGameId = ""

    /** 在线翻译连不上：每个游戏只提醒一次（记在本机，以后不再提醒） */
    private fun remindEngineTrouble() {
        val prefs = getSharedPreferences("engine_notice", android.content.Context.MODE_PRIVATE)
        if (prefs.getBoolean(noticeGameId, false)) return
        prefs.edit().putBoolean(noticeGameId, true).apply()
        Toast.makeText(
            this,
            tr("在线翻译连不上，请到翻译设置换个引擎（本游戏只提醒一次）", "Online translation is failing. Switch engines in Translation settings (shown once per game)."),
            Toast.LENGTH_LONG,
        ).show()
    }

    /** 还没有画面时的提示：首次启动要编译游戏代码，黑屏久了容易被当成打不开 */
    @Composable
    private fun LoadingHint() {
        var seconds by remember { mutableStateOf(0) }
        LaunchedEffect(Unit) {
            while (true) {
                kotlinx.coroutines.delay(1000)
                seconds++
            }
        }
        androidx.compose.foundation.layout.Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text(stringResource(R.string.emulator_loading), color = Color.White)
            if (seconds >= 3) {
                Text(
                    tr("首次启动要编译游戏代码，可能需要几十秒，请稍等（已 $seconds 秒）", "First launch compiles the game and can take a while ($seconds s)"),
                    color = Color.White,
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                )
            }
        }
    }

    @Composable
    private fun EmulatorScreen(onError: (String) -> Unit, onExit: () -> Unit, onSettings: () -> Unit, onCheats: () -> Unit) {
        val bitmap = remember { Bitmap.createBitmap(SCREEN_WIDTH, SCREEN_HEIGHT, Bitmap.Config.ARGB_8888) }
        val pixels = remember { IntArray(SCREEN_WIDTH * SCREEN_HEIGHT) }
        val vibrateOut = remember { LongArray(2) }
        var frame by remember { mutableStateOf<ImageBitmap?>(null) }
        var paused by remember { mutableStateOf(false) }
        // 성능 표시: 화면에 새로 나간 프레임을 세어 1초마다 FPS로 표시 (설정이 꺼져 있으면 null)
        var performanceText by remember { mutableStateOf<String?>(null) }
        // 게임이 요청한 문자 입력 (입력 창에 처음 채울 문자열). 답할 때까지 다음 요청을 가져오지 않는다
        var textRequest by remember { mutableStateOf<String?>(null) }

        // 系统返回：游戏中打开暂停层；暂停层上返回无效（继续靠点屏幕，退出靠「退出游戏」按钮）
        BackHandler {
            if (!paused) {
                paused = true
                WipiNative.nativeSetPaused(true)
            }
        }

        // 实体“暂停”键（默认 F3）
        androidx.compose.runtime.SideEffect {
            EmulatorHooks.paused = paused
            if (paused) releaseAllSources()
        }
        DisposableEffect(Unit) {
            EmulatorHooks.togglePause = {
                paused = !paused
                WipiNative.nativeSetPaused(paused)
            }
            onDispose { EmulatorHooks.togglePause = null; EmulatorHooks.paused = false }
        }

        // 게임 중 화면 자동꺼짐 방지
        DisposableEffect(Unit) {
            window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            onDispose { window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) }
        }

        // 포커스를 잃으면(ON_PAUSE — iOS .inactive 대응) 일시정지.
        // 복귀해도 자동 재개하지 않고 오버레이 유지 (탭해야 재개)
        val lifecycleOwner = LocalLifecycleOwner.current
        DisposableEffect(lifecycleOwner) {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_PAUSE && !paused) {
                    paused = true
                    WipiNative.nativeSetPaused(true)
                }
            }
            lifecycleOwner.lifecycle.addObserver(observer)
            onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
        }

        LaunchedEffect(Unit) {
            var sampledAt = System.nanoTime()
            var presentedFrames = 0
            while (isActive) {
                if (WipiNative.nativeGetFrame(pixels)) {
                    bitmap.setPixels(pixels, 0, SCREEN_WIDTH, 0, 0, SCREEN_WIDTH, SCREEN_HEIGHT)
                    frame = bitmap.asImageBitmap().also { it.prepareToDraw() }
                    presentedFrames++
                }
                if (settings.showPerformance) {
                    val now = System.nanoTime()
                    if (now - sampledAt >= 1_000_000_000L) {
                        val fps = presentedFrames * 1_000_000_000.0 / (now - sampledAt)
                        performanceText = "${fps.roundToInt()} FPS  CPU ${WipiNative.nativeCpuLoad()}%"
                        sampledAt = now
                        presentedFrames = 0
                    }
                } else if (performanceText != null) {
                    performanceText = null
                }
                // enabled가 아니어도 요청은 소비해야 큐가 쌓이지 않는다
                if (WipiNative.nativePollVibrate(vibrateOut) && settings.vibrationEnabled) {
                    haptics.play(vibrateOut[0], vibrateOut[1].toInt(), settings.vibrationScale)
                }
                if (textRequest == null) {
                    WipiNative.nativePollTextInput()?.let { textRequest = it }
                }
                WipiNative.nativePollEngineTrouble()?.let { remindEngineTrouble() }
                if (WipiNative.nativePollExit()) {
                    onExit()
                    break
                }
                pendingError()?.let {
                    onError(it)
                    return@LaunchedEffect
                }
                // delay(16)은 DefaultExecutor 스레드로 넘어가 프레임과 어긋난다 — 다음 vsync에 맞춘다
                withFrameNanos { }
            }
        }

        // targetSdk 35+는 edge-to-edge가 강제라, 시스템 바 영역을 비워 두지 않으면 게임 화면 윗줄이
        // 상태바 밑으로, 키패드 아랫줄이 제스처 바 밑으로 들어간다.
        val hideBars = !settings.showKeypad
        DisposableEffect(hideBars) {
            val bars = WindowCompat.getInsetsController(window, window.decorView)
            bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (hideBars) bars.hide(WindowInsetsCompat.Type.systemBars())
            onDispose { bars.show(WindowInsetsCompat.Type.systemBars()) }
        }
        Box(modifier = Modifier.fillMaxSize().background(Color(0xFF202020)).systemBarsPadding()) {
            val density = LocalDensity.current
            // 게임 화면 — 게임 픽셀 하나를 pixel(px) 크기로, 영역 가운데에 (ScreenScale.pixelSize)
            val screen: @Composable (Modifier, Float) -> Unit = { modifier, pixel ->
                Box(modifier = modifier, contentAlignment = Alignment.Center) {
                    frame?.let {
                        Image(
                            bitmap = it,
                            contentDescription = null,
                            contentScale = ContentScale.FillBounds,
                            filterQuality = FilterQuality.None,
                            modifier = with(density) { Modifier.size((SCREEN_WIDTH * pixel).toDp(), (SCREEN_HEIGHT * pixel).toDp()) },
                        )
                    } ?: LoadingHint()
                }
            }

            // 기기 방향이 아니라 쓸 수 있는 영역의 비율로 배치를 고른다 — 휴대폰 가로·태블릿·화면 분할이 한 경로
            BoxWithConstraints(modifier = Modifier.fillMaxSize()) {
                // 짧은 변이 600dp 이상이면 태블릿으로 보고 자동이 선명하게를 고른다. 휴대폰은 배율이 작아(가로 약 3배)
                // 정수로 내리면 화면이 크게 줄어서 꽉 채운다
                val large = minOf(maxWidth, maxHeight) >= 600.dp
                // 가로 배치의 게임 화면: 높이에 맞춰 설정한 크기로
                val sidePixel = settings.screenScale.pixelSize(constraints.maxWidth.toFloat(), constraints.maxHeight.toFloat(), large)
                val screenWidth = with(density) { (SCREEN_WIDTH * sidePixel).toDp() }
                val sideWidth = (maxWidth - screenWidth) / 2
                if (!settings.showKeypad) {
                    val fit = minOf(constraints.maxWidth.toFloat() / SCREEN_WIDTH, constraints.maxHeight.toFloat() / SCREEN_HEIGHT)
                    screen(Modifier.fillMaxSize(), fit)
                } else if (sideWidth >= MIN_SIDE_PANEL_WIDTH) {
                    // 가로: 게임 화면을 가운데 최대 높이로, 방향키와 숫자키를 양옆에
                    Row(modifier = Modifier.fillMaxSize(), verticalAlignment = Alignment.CenterVertically) {
                        SideKeypad(
                            layout = settings.keypadLayout,
                            size = settings.keypadSize,
                            hapticsEnabled = settings.keypadHaptics,
                            left = true,
                            // 위쪽은 성능 표시·일시정지·설정 아이콘 자리
                            modifier = Modifier.weight(1f).fillMaxHeight().padding(start = 8.dp, end = 8.dp, top = 48.dp, bottom = 8.dp),
                        )
                        screen(Modifier.width(screenWidth).fillMaxHeight(), sidePixel)
                        SideKeypad(
                            layout = settings.keypadLayout,
                            size = settings.keypadSize,
                            hapticsEnabled = settings.keypadHaptics,
                            left = false,
                            modifier = Modifier.weight(1f).fillMaxHeight().padding(start = 8.dp, end = 8.dp, top = 48.dp, bottom = 8.dp),
                        )
                    }
                } else {
                    Column(modifier = Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally) {
                        BoxWithConstraints(modifier = Modifier.fillMaxWidth().weight(1f)) {
                            val pixel = settings.screenScale.pixelSize(constraints.maxWidth.toFloat(), constraints.maxHeight.toFloat(), large)
                            screen(Modifier.fillMaxSize(), pixel)
                        }
                        // 넓은 세로 화면(태블릿)에서는 키패드가 끝까지 늘어나지 않게 폭을 제한한다
                        Keypad(
                            layout = settings.keypadLayout,
                            size = settings.keypadSize,
                            hapticsEnabled = settings.keypadHaptics,
                            modifier = Modifier.widthIn(max = MAX_KEYPAD_WIDTH).fillMaxWidth().padding(8.dp),
                        )
                    }
                }
            }

            // 좌상단: 성능 표시 (설정에서 켠 경우)
            performanceText?.let {
                Text(
                    it,
                    color = Color.White,
                    fontSize = 12.sp,
                    fontFamily = FontFamily.Monospace,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .padding(10.dp)
                        .background(Color.Black.copy(alpha = 0.55f), RoundedCornerShape(4.dp))
                        .padding(horizontal = 6.dp, vertical = 3.dp),
                )
            }

            // 우상단: 일시정지 + 설정 (iOS와 동일 구성)
            Row(modifier = Modifier.align(Alignment.TopEnd)) {
                IconButton(onClick = {
                    if (!paused) {
                        paused = true
                        WipiNative.nativeSetPaused(true)
                    }
                }) {
                    Icon(Icons.Filled.Pause, stringResource(R.string.emulator_paused), tint = Color.White.copy(alpha = 0.6f))
                }
                IconButton(onClick = onSettings) {
                    Icon(Icons.Filled.Settings, stringResource(R.string.action_settings), tint = Color.White.copy(alpha = 0.6f))
                }
            }

            textRequest?.let { initial ->
                TextInputDialog(initial) { text ->
                    WipiNative.nativeAnswerTextInput(text)
                    textRequest = null
                }
            }

            if (paused) {
                Box(
                    modifier = Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.6f)).pointerInput(Unit) {
                        detectTapGestures {
                            paused = false
                            WipiNative.nativeSetPaused(false)
                        }
                    },
                    contentAlignment = Alignment.Center,
                ) {
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Icon(
                            Icons.Filled.PauseCircle, null,
                            tint = Color.White,
                            modifier = Modifier.size(64.dp),
                        )
                        Text(stringResource(R.string.emulator_paused), color = Color.White, fontSize = 18.sp, modifier = Modifier.padding(top = 8.dp))
                        Text(stringResource(R.string.emulator_resume_hint), color = Color.White.copy(alpha = 0.7f), fontSize = 14.sp)
                        Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.padding(top = 24.dp)) {
                            FilledTonalButton(onClick = onCheats) {
                                Text(stringResource(R.string.cheat_title))
                            }
                            Button(onClick = onExit) {
                                Text(stringResource(R.string.emulator_exit))
                            }
                        }
                    }
                }
            }
        }
    }

    // ── 运行报错界面 ──

    @Composable
    private fun ErrorOverlay(message: String, keysEnabled: Boolean, onDismiss: () -> Unit) {
        val dismiss by rememberUpdatedState(onDismiss)
        // 设置页等盖在上面时（keysEnabled=false）不接管按键
        DisposableEffect(keysEnabled) {
            // 只认报错出现之后才按下的键，松手时才关闭：游戏里按住没放的键不会一闪就把报错关掉
            var armed = -1L
            if (keysEnabled) ErrorKeys.listener = listener@{ e ->
                val code = e.keyCode
                if (!ButtonMap.assignable(code)) return@listener false // 音量键等照常交给系统
                val mapped = settings.buttonMap[code]
                val closes = code == KeyEvent.KEYCODE_BACK || LibraryKeys.isCenter(code) || mapped == "OK" || mapped == "CLR"
                if (closes) {
                    if (e.action == KeyEvent.ACTION_DOWN && e.repeatCount == 0) armed = e.downTime
                    else if (e.action == KeyEvent.ACTION_UP && e.downTime == armed && !e.isCanceled) dismiss()
                }
                true
            }
            onDispose { ErrorKeys.listener = null }
        }
        BackHandler(enabled = keysEnabled) { dismiss() } // 手势返回
        Box(
            modifier = Modifier.fillMaxSize().background(Color.Black.copy(alpha = 0.6f))
                .pointerInput(Unit) { detectTapGestures { } } // 挡住触摸
                .systemBarsPadding().padding(24.dp),
            contentAlignment = Alignment.Center,
        ) {
            Column(
                modifier = Modifier.fillMaxWidth()
                    .background(MaterialTheme.colorScheme.errorContainer, RoundedCornerShape(12.dp))
                    .padding(16.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Text(
                    message,
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    fontSize = 14.sp,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.weight(1f, fill = false).verticalScroll(rememberScrollState()),
                )
                Text(
                    tr("按返回键或确定键返回游戏菜单", "Press Back or OK to return to the game list"),
                    color = MaterialTheme.colorScheme.onErrorContainer,
                    fontSize = 12.sp,
                    textAlign = TextAlign.Center,
                    modifier = Modifier.padding(vertical = 12.dp),
                )
                Button(onClick = { dismiss() }) { Text(tr("返回游戏菜单", "Back to game list")) }
            }
        }
    }

    /** 把游戏文件复制到共享文件夹的 games/ 并打开那个文件夹（应用私有目录别的程序打不开） */
    private fun openGameLocation(game: GameEntry, names: Map<String, String>, scope: kotlinx.coroutines.CoroutineScope, onBusy: (String?) -> Unit) {
        fun toast(text: String) = Toast.makeText(this@MainActivity, text, Toast.LENGTH_LONG).show()
        if (!SharedFiles.ensureDirs(this@MainActivity)) {
            toast(tr("请先授权访问存储，再操作一次", "Grant storage access, then try again"))
            SharedFiles.requestAccess(this@MainActivity)
            return
        }
        onBusy(game.name)
        scope.launch {
            val dir = File(SharedFiles.root(), "games")
            val dest = File(dir, SharedFiles.exportedGameName(game.filename, game.name, names[game.name]))
            val copied = withContext(Dispatchers.IO) {
                try {
                    dir.mkdirs()
                    // 以前按原文件名复制过的那份改成新名字，免得同一个游戏放两个文件
                    val old = File(dir, game.filename)
                    if (old != dest && !dest.exists() && old.isFile && old.length() == game.gameFile.length()) old.renameTo(dest)
                    if (!dest.exists() || dest.length() != game.gameFile.length()) game.gameFile.copyTo(dest, overwrite = true)
                    true
                } catch (e: Exception) {
                    AppLog.i("open location: copy failed: ${e.message}")
                    false
                }
            }
            onBusy(null)
            if (!copied) {
                toast(tr("复制游戏文件失败", "Could not copy the game file"))
                return@launch
            }
            val uri = android.net.Uri.parse("content://com.android.externalstorage.documents/document/primary%3A" + android.net.Uri.encode("${SharedFiles.root().name}/games"))
            val opened = try {
                startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW).setDataAndType(uri, "vnd.android.document/directory").addFlags(android.content.Intent.FLAG_ACTIVITY_NEW_TASK))
                true
            } catch (e: Exception) {
                false
            }
            toast(
                if (opened) tr("游戏文件：${dest.absolutePath}", "Game file: ${dest.absolutePath}")
                else tr("已复制到：${dest.absolutePath}（请用文件管理器打开）", "Copied to: ${dest.absolutePath} (open it with a file manager)"),
            )
        }
    }

    // ── 게임 라이브러리 화면 (iOS LibraryView가 명세) ──

    @OptIn(ExperimentalFoundationApi::class, ExperimentalMaterial3Api::class)
    @Composable
    private fun LibraryScreen(
        games: List<GameEntry>,
        names: Map<String, String> = emptyMap(),
        badges: Map<String, List<String>> = emptyMap(),
        onTranslationsChanged: () -> Unit = {},
        error: String?,
        onDismissError: () -> Unit,
        onPlay: (GameEntry) -> Unit,
        onDelete: (GameEntry) -> Unit,
        declaredScreen: (GameEntry) -> Int,
        onScreenMode: (GameEntry, Int) -> Unit,
        onSettings: () -> Unit,
        keysEnabled: Boolean,
        onRefresh: () -> Unit,
        onTranslateFull: (GameEntry) -> Unit = {},
        onTranslateSettings: (GameEntry) -> Unit = {},
        locateId: String? = null,
        onLocated: () -> Unit = {},
    ) {
        var busy by remember { mutableStateOf<String?>(null) }
        val scope = rememberCoroutineScope()
        var asks by remember { mutableStateOf(listOf<PendingImport>()) } // 逐个询问
        var notice by remember { mutableStateOf<String?>(null) } // 导入结果说明

        fun refusedLine(r: ImportResult.Refused): String = r.sourceName + "\n  → " + when (r.verdict) {
            Verdict.SAME_CONTENT -> tr("已有完全相同的：${r.existingName}", "identical to: ${r.existingName}")
            Verdict.OLDER -> tr("已有更新版本 ${r.oldVersion}（本文件 ${r.newVersion}）：${r.existingName}", "newer ${r.oldVersion} exists (this is ${r.newVersion}): ${r.existingName}")
            else -> r.existingName
        }

        // replace: true 替换旧版，false 两个都保留
        fun resolveAsk(pending: PendingImport, replace: Boolean) {
            val rest = asks.drop(1)
            asks = emptyList()
            busy = pending.sourceName
            scope.launch {
                val (ok, remaining) = withContext(Dispatchers.IO) {
                    val done = if (replace) library.applyUpdate(pending) else library.importGame(pending.uri, keepBoth = true) is ImportResult.Added
                    done to rest.mapNotNull { library.recheck(it) }
                }
                busy = null
                asks = remaining
                onRefresh()
                if (!ok) notice = tr("处理失败：${pending.sourceName}", "Failed: ${pending.sourceName}")
            }
        }

        fun replaceAllAsks() {
            val all = asks
            asks = emptyList()
            busy = ""
            scope.launch {
                val r = withContext(Dispatchers.IO) { library.replaceAll(all) }
                busy = null
                asks = r.remaining
                onRefresh()
                val lines = mutableListOf(tr("已替换 ${r.replaced} 个", "Replaced ${r.replaced}"))
                if (r.remaining.isNotEmpty()) {
                    lines.add(tr("还有 ${r.remaining.size} 个有风险（版本较旧，或会读不到现有存档），接下来逐个确认", "${r.remaining.size} are risky (older, or existing saves would not load); you will be asked one by one"))
                }
                if (r.skipped.isNotEmpty()) lines.add(tr("跳过（同一游戏已替换过或无需处理）：", "Skipped:") + "\n" + r.skipped.joinToString("\n"))
                if (r.failed.isNotEmpty()) lines.add(tr("失败：", "Failed:") + "\n" + r.failed.joinToString("\n"))
                notice = lines.joinToString("\n\n")
            }
        }

        val folderPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { tree ->
            if (tree != null) {
                busy = ""
                scope.launch {
                    val r = withContext(Dispatchers.IO) { importFolder(this@MainActivity, tree, library) { busy = it } }
                    busy = null
                    onRefresh()
                    asks = r.asks
                    val counts = tr(
                        "导入 ${r.added} 个，重复/旧版拒绝 ${r.refused.size} 个，不是游戏 ${r.skipped} 个，失败 ${r.failed} 个，待确认 ${r.asks.size} 个",
                        "Imported ${r.added}, duplicates/older refused ${r.refused.size}, not games ${r.skipped}, failed ${r.failed}, to confirm ${r.asks.size}",
                    )
                    notice = (listOf(counts) + r.refused.map { refusedLine(it) }).joinToString("\n\n")
                }
            }
        }
        busy?.let {
            AlertDialog(onDismissRequest = {}, confirmButton = {}, title = { Text(tr("正在处理…", "Working…")) }, text = { Text(it) })
        }
        var importError by remember { mutableStateOf<String?>(null) }
        val readError = stringResource(R.string.import_read_error)
        var deleteTarget by remember { mutableStateOf<GameEntry?>(null) }
        var renumberTarget by remember { mutableStateOf<GameEntry?>(null) }
        // 길게 누른 게임의 메뉴. menuScreen은 그 게임이 선언한 화면 크기 (0이면 화면 크기 항목을 숨김)
        var menuTarget by remember { mutableStateOf<GameEntry?>(null) }
        var menuIndex by remember { mutableStateOf(0) }      // 菜单里当前选中的一项（上下键移动）
        var menuArmed by remember { mutableStateOf(false) }  // 菜单打开后确认键是否已按下（过滤掉长按开菜单那次的松手）
        val menuFocus = remember { FocusRequester() }
        val menuOpenedAt = remember { longArrayOf(0L) }      // 菜单弹出的时刻（uptimeMillis）：更早按下的键都算“长按开菜单”那次的，不能当选择
        LaunchedEffect(menuTarget) {
            if (menuTarget != null) {
                menuIndex = 0
                menuArmed = false
                menuOpenedAt[0] = android.os.SystemClock.uptimeMillis()
                // 菜单窗口刚弹出时焦点节点可能还没挂上，requestFocus 会抛异常：隔一会儿重试，直到拿到焦点
                var tries = 0
                while (tries < 20) {
                    delay(50)
                    val r = runCatching { menuFocus.requestFocus() }
                    val v: Any? = r.getOrNull()
                    if (r.isSuccess && v != false) break
                    tries++
                }
            }
        }
        var menuScreen by remember { mutableStateOf(0) }

        fun toast(text: String) = Toast.makeText(this@MainActivity, text, Toast.LENGTH_LONG).show()

        fun exportText(game: GameEntry) {
            if (!SharedFiles.ensureDirs(this@MainActivity)) {
                toast(tr("请先授权访问存储，再导出一次", "Grant storage access, then export again"))
                SharedFiles.requestAccess(this@MainActivity)
                return
            }
            busy = game.name
            scope.launch {
                val own = withContext(Dispatchers.IO) { GameProfiles.exclusiveDir(this@MainActivity, settings, game) }
                // 专用游戏：先写到缓存，再按专用文件名放进它的文件夹
                val out = if (own != null) File(cacheDir, "profile_source.txt")
                    else File(SharedFiles.txtDir(), SharedFiles.fileKey(game, games, names) + ".export.txt")
                val shown = own?.let { GameProfiles.fileIn(it, "导出原文") } ?: out
                val r = withContext(Dispatchers.IO) {
                    SharedFiles.migrateTxtNames(game, games, names)
                    game.dataDir.mkdirs()
                    val result = WipiNative.nativeExportNumbered(game.dataDir.absolutePath, game.gameFile.absolutePath, out.absolutePath)
                    if (result.startsWith("ok:")) {
                        GameProfiles.dirFor(this@MainActivity, settings, game)?.let { GameProfiles.copyExport(it, "导出原文", out) }
                    }
                    result
                }
                busy = null
                AppLog.i("txt: numbered export ${shown.name} -> $r")
                toast(
                    if (r.startsWith("ok:")) tr("已导出 ${r.removePrefix("ok:")} 条：${shown.absolutePath}", "Exported ${r.removePrefix("ok:")} lines: ${shown.absolutePath}")
                    else tr("导出失败：${r.removePrefix("error:")}", "Export failed: ${r.removePrefix("error:")}"),
                )
            }
        }

        // 导出翻译：① txt/游戏名.debug.txt 对照排错文件（译文库 + 可疑条目 + 最近一局的翻译诊断）
        //          ② txt/游戏名.<语言>.numbered.txt 与「导出原文」同编号的 `0.0001=译文`（自用译文格式，可直接「导入翻译」）
        // 先刷新一遍编号原文（含这局从内存扫到的新文案），保证 ② 的编号和 .export.txt 一致、没翻的行留空
        fun exportDebug(game: GameEntry) {
            if (!SharedFiles.ensureDirs(this@MainActivity)) {
                toast(tr("请先授权访问存储，再导出一次", "Grant storage access, then export again"))
                SharedFiles.requestAccess(this@MainActivity)
                return
            }
            busy = game.name
            scope.launch {
                val target = settings.translation.target
                val key = SharedFiles.fileKey(game, games, names)
                val own = withContext(Dispatchers.IO) { GameProfiles.exclusiveDir(this@MainActivity, settings, game) }
                // 专用游戏：三个文件先写到缓存，再按专用文件名放进它的文件夹，txt/ 里不留
                val work = if (own != null) File(cacheDir, "profile_export").apply { deleteRecursively(); mkdirs() } else SharedFiles.txtDir()
                val out = File(work, "$key.debug.txt")
                val numbered = File(work, "$key.$target.numbered.txt")
                val source = File(work, "$key.export.txt")
                val shownNumbered = own?.let { GameProfiles.fileIn(it, "导出译文") } ?: numbered
                val shownDebug = own?.let { GameProfiles.fileIn(it, "debug") } ?: out
                val results = withContext(Dispatchers.IO) {
                    try {
                        game.dataDir.mkdirs()
                        val dir = game.dataDir.absolutePath
                        val s = WipiNative.nativeExportNumbered(dir, game.gameFile.absolutePath, source.absolutePath)
                        // 现有编号文件里可能有还没导入的手改译文：先导入再覆盖写出。导入失败就不覆盖
                        val kept = if (numbered.isFile) WipiNative.nativeImportNumbered(dir, target, numbered.absolutePath) else "ok:"
                        val n = if (kept.startsWith("error:")) kept else WipiNative.nativeExportTranslations(dir, target, numbered.absolutePath)
                        val d = WipiNative.nativeExportDebug(dir, target, out.absolutePath)
                        GameProfiles.dirFor(this@MainActivity, settings, game)?.let {
                            if (s.startsWith("ok:")) GameProfiles.copyExport(it, "导出原文", source)
                            if (n.startsWith("ok:")) GameProfiles.copyExport(it, "导出译文", numbered)
                            if (d.startsWith("ok:")) GameProfiles.copyExport(it, "debug", out)
                        }
                        Triple(s, n, d)
                    } catch (e: Throwable) {
                        Triple("error:${e.message}", "error:${e.message}", "error:${e.message}")
                    }
                }
                busy = null
                AppLog.i("txt: translation export ${shownNumbered.name} -> ${results.second}; debug ${shownDebug.name} -> ${results.third}; source ${source.name} -> ${results.first}")
                val (_, n, d) = results
                toast(
                    if (n.startsWith("ok:") && d.startsWith("ok:"))
                        tr("已导出：\n译文 ${n.removePrefix("ok:")} 行有译文：${shownNumbered.absolutePath}\n对照排错：${shownDebug.absolutePath}", "Exported:\nTranslations (${n.removePrefix("ok:")} lines translated): ${shownNumbered.absolutePath}\nDebug: ${shownDebug.absolutePath}")
                    else tr("导出失败：${(if (n.startsWith("error:")) n else d).removePrefix("error:")}", "Export failed: ${(if (n.startsWith("error:")) n else d).removePrefix("error:")}"),
                )
            }
        }

        // 重新编号：清掉旧清单里的乱码。旧编号的译文文件会先导入再停用（见 renumberGame）
        fun renumber(game: GameEntry) {
            if (!SharedFiles.ensureDirs(this@MainActivity)) {
                toast(tr("请先授权访问存储，再操作一次", "Grant storage access, then try again"))
                SharedFiles.requestAccess(this@MainActivity)
                return
            }
            busy = game.name
            scope.launch {
                val target = settings.translation.target
                val r = withContext(Dispatchers.IO) {
                    try {
                        SharedFiles.migrateTxtNames(game, games, names)
                        renumberGame(game, SharedFiles.fileKey(game, games, names), target, GameProfiles.dirFor(this@MainActivity, settings, game))
                    } catch (e: Throwable) {
                        "error:${e.message}"
                    }
                }
                busy = null
                AppLog.i("txt: renumber ${game.name} -> $r")
                toast(
                    if (r.startsWith("ok:")) tr("已重新编号，共 ${r.removePrefix("ok:")} 条", "Renumbered: ${r.removePrefix("ok:")} lines")
                    else tr("重新编号失败：${r.removePrefix("error:")}", "Renumber failed: ${r.removePrefix("error:")}"),
                )
            }
        }

        // 导出存档到 共享文件夹/save/<译名> (<原名>) (SAVE)/
        fun exportSave(game: GameEntry) {
            if (!SharedFiles.ensureDirs(this@MainActivity)) {
                toast(tr("请先授权访问存储，再导出一次", "Grant storage access, then export again"))
                SharedFiles.requestAccess(this@MainActivity)
                return
            }
            busy = game.name
            scope.launch {
                val twins = games.count { it.name == game.name } > 1
                val folder = SaveExport.folderName(game.name, names[game.name], if (twins) game.id.take(4) else null)
                val result = withContext(Dispatchers.IO) {
                    runCatching { SaveExport.export(game.dataDir, SharedFiles.saveDir(), folder) }
                }
                busy = null
                val path = File(SharedFiles.saveDir(), folder).absolutePath
                AppLog.i("save export: ${game.name} -> $result")
                toast(
                    result.fold(
                        { n ->
                            if (n == 0) tr("这个游戏还没有存档", "This game has no save files yet")
                            else tr("已导出 $n 个存档文件：$path", "Exported $n save files: $path")
                        },
                        { e -> tr("导出存档失败：${e.message}", "Save export failed: ${e.message}") },
                    ),
                )
            }
        }

        // 测试声音：不经过游戏，直接放三声哔（约 1.6 秒）。听得到 = 输出通路没问题；听不到 = 手机媒体音量/静音/输出设备
        fun testSound() {
            val r = try {
                WipiNative.nativeTestSound()
            } catch (e: Throwable) {
                "error:${e.message}"
            }
            AppLog.i("test sound -> $r")
            toast(
                if (r == "started") tr("正在播放测试音（三声哔）。听不到的话，请检查手机的媒体音量和静音开关", "Playing a test tone (three beeps). If you hear nothing, check the media volume and silent switch")
                else tr("测试声音失败：$r", "Test sound failed: $r"),
            )
        }

        // 游戏文件存在应用私有目录，文件管理器进不去：复制一份到「WIPI Emulator/games」再打开该文件夹
        var importTextId by rememberSaveable { mutableStateOf<String?>(null) }
        val textPicker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            val game = games.firstOrNull { it.id == importTextId }
            if (uri != null && game != null) {
                busy = game.name
                scope.launch {
                    val target = settings.translation.target
                    var lastImportStat = ""
                    val r = withContext(Dispatchers.IO) {
                        try {
                            val tmp = File(cacheDir, "import.txt")
                            contentResolver.openInputStream(uri)!!.use { input -> tmp.outputStream().use { input.copyTo(it) } }
                            val dir = game.dataDir.absolutePath
                            val result = WipiNative.nativeImportNumbered(dir, target, tmp.absolutePath)
                            tmp.delete()
                            if (result.startsWith("ok:")) lastImportStat = WipiNative.nativeTranslateExport(dir, target)
                            // 同步更新共享文件夹里的译文文件，否则下次开局会被里面的旧机器翻译盖回去
                            SharedFiles.migrateTxtNames(game, games, names)
                            val shared = File(SharedFiles.txtDir(), "${SharedFiles.fileKey(game, games, names)}.$target.txt")
                            if (result.startsWith("ok:") && SharedFiles.hasAccess(this@MainActivity) && shared.exists() &&
                                WipiNative.nativeTranslateExport(dir, target).startsWith("ok:")
                            ) {
                                File(game.dataDir, "translate/translated.$target.txt").copyTo(shared, overwrite = true)
                            }
                            result
                        } catch (e: Exception) {
                            "error:${e.message}"
                        }
                    }
                    busy = null
                    onTranslationsChanged()
                    AppLog.i("txt: numbered import game=${game.name} id=${game.id} target=$target -> $r; recorded-with-translation=${lastImportStat.removePrefix("ok:")}")
                    toast(
                        if (r.startsWith("ok:")) tr("导入完成（写入/认出）：${r.removePrefix("ok:")}；已记录原文中有译文：${lastImportStat.removePrefix("ok:")}", "Imported (changed/matched): ${r.removePrefix("ok:")}; recorded lines with translation: ${lastImportStat.removePrefix("ok:")}")
                        else tr("导入失败：${r.removePrefix("error:")}", "Import failed: ${r.removePrefix("error:")}"),
                    )
                }
            }
        }

        // zip/jar만 (iOS allowedContentTypes 대응). octet-stream은 파일관리자가 타입을 모르는 경우 대비
        val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
            if (uri != null) {
                busy = ""
                scope.launch {
                    val result = withContext(Dispatchers.IO) { library.importGame(uri) }
                    busy = null
                    onRefresh()
                    when (result) {
                        is ImportResult.Added -> {}
                        is ImportResult.Refused -> notice = tr("没有导入：", "Not imported:") + "\n\n" + refusedLine(result)
                        is ImportResult.Ask -> asks = listOf(result.pending)
                        ImportResult.Failed -> importError = readError
                    }
                }
            }
        }

        var addMenu by remember { mutableStateOf(false) } // 顶栏 + 的菜单

        // Material 표준: TopAppBar(좌정렬 타이틀 + 우측 액션들)
        Scaffold(
            topBar = {
                TopAppBar(
                    title = { Text(stringResource(R.string.app_name), maxLines = 1, overflow = TextOverflow.Ellipsis, fontSize = 20.sp) },
                    actions = {
                        Box {
                            IconButton(onClick = { addMenu = true }) { Icon(Icons.Filled.Add, stringResource(R.string.action_add_game)) }
                            DropdownMenu(expanded = addMenu, onDismissRequest = { addMenu = false }) {
                                DropdownMenuItem(text = { Text(tr("添加游戏", "Add game")) }, onClick = {
                                    addMenu = false
                                    picker.launch(GAME_MIME_TYPES)
                                })
                                DropdownMenuItem(text = { Text(tr("批量导入文件夹", "Import folder")) }, onClick = {
                                    addMenu = false
                                    folderPicker.launch(null)
                                })
                            }
                        }
                        IconButton(onClick = onSettings) { Icon(Icons.Filled.Settings, stringResource(R.string.action_settings)) }
                    },
                )
            },
        ) { innerPadding ->
            Box(modifier = Modifier.fillMaxSize().padding(innerPadding)) {
                Column(modifier = Modifier.fillMaxSize()) {
                if (games.isEmpty()) {
                    Column(
                        modifier = Modifier.fillMaxSize(),
                        verticalArrangement = Arrangement.Center,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        Icon(
                            Icons.Filled.SportsEsports, null,
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(48.dp),
                        )
                        Text(stringResource(R.string.library_empty_title), style = MaterialTheme.typography.titleMedium, modifier = Modifier.padding(top = 12.dp))
                        Text(
                            stringResource(R.string.library_empty_hint),
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                        )
                    }
                } else {
                    GameGrid(
                        games = games,
                        names = names,
                        badges = badges,
                        keysEnabled = keysEnabled && !addMenu && error == null && menuTarget == null && deleteTarget == null && renumberTarget == null && importError == null && busy == null && notice == null && asks.isEmpty(),
                        onPlay = onPlay,
                        onMenu = { menuTarget = it },
                        onImportFolder = { folderPicker.launch(null) },
                        onAddGame = { picker.launch(GAME_MIME_TYPES) },
                        onSettings = onSettings,
                        locateId = locateId,
                        onLocated = onLocated,
                    ) { game ->
                                // 菜单项（实体键和触摸共用）：上下键选择、确认键执行
                                val context = LocalContext.current
                                val favorite = game.id in Favorites.ids
                                val entries = buildList {
                                    add(GameMenuEntry(if (favorite) tr("取消收藏", "Remove from favorites") else tr("★ 添加收藏", "★ Add to favorites")) {
                                        Favorites.set(context, game.id, !favorite)
                                    })
                                    add(GameMenuEntry(tr("翻译设置", "Translation settings")) { onTranslateSettings(game) })
                                    add(GameMenuEntry(tr("翻译全文（翻完再玩）", "Translate all text, then play")) { onTranslateFull(game) })
                                    add(GameMenuEntry(tr("导出原文", "Export source text")) { exportText(game) })
                                    add(GameMenuEntry(tr("导入翻译", "Import translation")) {
                                        importTextId = game.id
                                        textPicker.launch(arrayOf("text/*", "application/octet-stream"))
                                    })
                                    add(GameMenuEntry(tr("导出存档", "Export save files")) { exportSave(game) })
                                    add(GameMenuEntry(tr("导出翻译（译文 + 对照）", "Export translation (numbered + debug)")) { exportDebug(game) })
                                    add(GameMenuEntry(tr("重新编号", "Renumber source text")) { renumberTarget = game })
                                    add(GameMenuEntry(tr("测试声音", "Test sound")) { testSound() })
                                    add(GameMenuEntry(tr("打开游戏文件所在位置", "Open game file location")) { openGameLocation(game, names, scope) { busy = it } })
                                    add(GameMenuEntry(stringResource(R.string.action_delete), danger = true, dividerBefore = true) { deleteTarget = game })
                                }
                                // 菜单比屏幕高时会滚动：按键移动选中项后要把它滚进可见范围，否则光标跑到屏幕外
                                val itemViews = remember(entries.size) { List(entries.size) { BringIntoViewRequester() } }
                                LaunchedEffect(menuIndex, menuTarget) {
                                    if (menuTarget?.id == game.id) runCatching { itemViews.getOrNull(menuIndex)?.bringIntoView() }
                                }
                                DropdownMenu(
                                    expanded = menuTarget?.id == game.id,
                                    onDismissRequest = { menuTarget = null },
                                    modifier = Modifier
                                        .onPreviewKeyEvent { ev ->
                                            val ne = ev.nativeKeyEvent
                                            val down = ev.type == KeyEventType.KeyDown
                                            val up = ev.type == KeyEventType.KeyUp
                                            when (ne.keyCode) {
                                                KeyEvent.KEYCODE_DPAD_UP, KeyEvent.KEYCODE_DPAD_DOWN -> {
                                                    if (down && entries.isNotEmpty()) {
                                                        val step = if (ne.keyCode == KeyEvent.KEYCODE_DPAD_UP) -1 else 1
                                                        menuIndex = (menuIndex + step + entries.size) % entries.size
                                                    }
                                                    true
                                                }
                                                KeyEvent.KEYCODE_DPAD_LEFT, KeyEvent.KEYCODE_DPAD_RIGHT -> true
                                                KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_ENTER -> {
                                                    // 只认菜单打开之后才按下的确认键：长按开菜单的那次按键，松手时不算选择
                                                    // downTime 早于菜单弹出时刻 = 长按开菜单的那次按键（含它的重复按下/松手），一律不算
                                                    if (down) {
                                                        if (ne.repeatCount == 0 && ne.downTime >= menuOpenedAt[0]) menuArmed = true
                                                    } else if (up && menuArmed) {
                                                        menuArmed = false
                                                        entries.getOrNull(menuIndex)?.let { menuTarget = null; it.run() }
                                                    }
                                                    true
                                                }
                                                else -> false
                                            }
                                        }
                                        .focusRequester(menuFocus)
                                        .focusable(),
                                ) {
                                    entries.forEachIndexed { i, e ->
                                        if (e.dividerBefore) HorizontalDivider()
                                        DropdownMenuItem(
                                            text = { Text(e.label, color = if (e.danger) MaterialTheme.colorScheme.error else Color.Unspecified) },
                                            leadingIcon = if (e.checked != null) { { if (e.checked) Icon(Icons.Filled.Check, null) else Spacer(Modifier.size(24.dp)) } } else null,
                                            modifier = Modifier.bringIntoViewRequester(itemViews[i]).background(if (i == menuIndex) MaterialTheme.colorScheme.primaryContainer else Color.Transparent),
                                            onClick = {
                                                // 刚弹出的 350ms 内的点击一律忽略：防止长按的尾巴误点中菜单项
                                                if (android.os.SystemClock.uptimeMillis() - menuOpenedAt[0] >= 350L) { menuTarget = null; e.run() }
                                            },
                                        )
                                    }
                                }
                    }
                }
            }
            }
        }

        // 运行报错：全屏盖住列表，只能按返回键 / 确定键（或点按钮）回到游戏菜单
        error?.let { ErrorOverlay(it, keysEnabled, onDismissError) }

        // 批量导入时先看结果说明，关掉后再逐个询问更新
        notice?.let {
            AlertDialog(
                onDismissRequest = { notice = null },
                title = { Text(tr("导入结果", "Import result")) },
                text = { Text(it, modifier = Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) },
                confirmButton = { TextButton(onClick = { notice = null }) { Text(tr("知道了", "OK")) } },
            )
        }
        asks.firstOrNull()?.takeIf { notice == null && busy == null }?.let { pending ->
            val title = when (pending.verdict) {
                Verdict.NEWER -> tr("发现新版本，是否更新并删除旧版本？", "Newer version found. Replace the old one?")
                Verdict.OLDER -> tr("导入的版本较旧，是否允许降级？", "Older version. Allow downgrade?")
                else -> tr("版本相同但内容不同", "Same version, different content")
            }
            val warning = if (pending.savesKept) {
                tr("替换会删除旧版游戏包，存档和翻译保留（金手指可能需要重新找）。", "Replacing deletes the old package; saves and translations are kept (cheats may need to be redone).")
            } else {
                tr("注意：两个包的 AID 不同，替换后旧存档可能读不到。拿不准请选“两个都保留”。", "Warning: the AID differs, so old saves may not load after replacing. If unsure, keep both.")
            }
            var all by remember { mutableStateOf(false) } // 勾选后“替换旧版”处理全部
            AlertDialog(
                onDismissRequest = { asks = asks.drop(1) },
                title = { Text(title, fontSize = 18.sp) },
                text = {
                    Text(
                        tr("已有：${pending.targetName}（${pending.oldVersion}）\n导入：${pending.sourceName}（${pending.newVersion}）", "Have: ${pending.targetName} (${pending.oldVersion})\nNew: ${pending.sourceName} (${pending.newVersion})") +
                            "\n\n$warning" + if (asks.size > 1) tr("\n\n还剩 ${asks.size} 个待确认", "\n\n${asks.size} left") else "",
                        fontSize = 13.sp,
                        modifier = Modifier.heightIn(max = 280.dp).verticalScroll(rememberScrollState()),
                    )
                },
                // 两个一行，小屏幕上给说明文字留出高度
                confirmButton = {
                    Column(horizontalAlignment = Alignment.End) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            // 降级要逐个确认，所以降级弹窗没有“全部”
                            val batch = asks.count { it.verdict != Verdict.OLDER }
                            val canAll = pending.verdict != Verdict.OLDER && batch > 1
                            if (canAll) Checkbox(checked = all, onCheckedChange = { all = it })
                            TextButton(onClick = { if (all && canAll) replaceAllAsks() else resolveAsk(pending, true) }) {
                                Text(
                                    if (all && canAll) tr("全部替换（$batch）", "Replace all ($batch)")
                                    else if (pending.verdict == Verdict.NEWER) tr("更新并删除旧版", "Update")
                                    else if (pending.verdict == Verdict.OLDER) tr("降级替换", "Downgrade")
                                    else tr("替换旧版", "Replace"),
                                )
                            }
                        }
                        Row {
                            TextButton(onClick = { resolveAsk(pending, false) }) { Text(tr("两个都保留", "Keep both")) }
                            TextButton(onClick = { asks = asks.drop(1) }) { Text(tr("不导入", "Skip")) }
                        }
                        if (asks.size > 1) {
                            TextButton(onClick = { asks = emptyList() }) { Text(tr("剩下的都不导入", "Skip all remaining")) }
                        }
                    }
                },
            )
        }

        // 임포트 실패 알럿 (iOS alert 대응)
        importError?.let {
            AlertDialog(
                onDismissRequest = { importError = null },
                title = { Text(stringResource(R.string.import_failed_title)) },
                text = { Text(it) },
                confirmButton = { TextButton(onClick = { importError = null }) { Text(stringResource(R.string.action_ok)) } },
            )
        }

        renumberTarget?.let { target ->
            AlertDialog(
                onDismissRequest = { renumberTarget = null },
                title = { Text(tr("重新编号？", "Renumber?")) },
                text = { Text(tr("旧的 0.0001 编号会全部改变。本机的编号译文会先导入再改名停用（.old），按新编号重新导出。发给别人或另存在别处的旧编号译文不能再导入。", "All 0.0001 numbers will change. Numbered translation files on this phone are imported first, then retired (.old) and re-exported. Old numbered files kept elsewhere must not be imported afterwards.")) },
                confirmButton = {
                    TextButton(onClick = {
                        renumberTarget = null
                        renumber(target)
                    }) { Text(stringResource(R.string.action_ok)) }
                },
                dismissButton = { TextButton(onClick = { renumberTarget = null }) { Text(stringResource(R.string.action_cancel)) } },
            )
        }

        // 삭제 확인 (iOS contextMenu의 확인 단계 대응 — 세이브까지 지워지므로 필수)
        deleteTarget?.let { target ->
            AlertDialog(
                onDismissRequest = { deleteTarget = null },
                title = { Text(stringResource(R.string.delete_game_title)) },
                text = { Text(stringResource(R.string.delete_game_message, target.name)) },
                confirmButton = {
                    TextButton(onClick = {
                        onDelete(target)
                        deleteTarget = null
                    }) { Text(stringResource(R.string.action_delete), color = MaterialTheme.colorScheme.error) }
                },
                dismissButton = { TextButton(onClick = { deleteTarget = null }) { Text(stringResource(R.string.action_cancel)) } },
            )
        }
    }
}

// ── 키패드 (iOS Keypad와 동일: 배치 3종 + 키 크기, 눌림 피드백 포함) ──

private typealias Key = Pair<String, String>

private val DIRECTION_ROWS = listOf(
    listOf("SOFT_L" to "◁", "UP" to "▲", "SOFT_R" to "▷"),
    listOf("LEFT" to "◀", "OK" to "OK", "RIGHT" to "▶"),
    listOf("CALL" to "📞", "DOWN" to "▼", "CLR" to "CLR"),
)

private val NUMBER_ROWS = listOf(
    listOf("1" to "1", "2" to "2", "3" to "3"),
    listOf("4" to "4", "5" to "5", "6" to "6"),
    listOf("7" to "7", "8" to "8", "9" to "9"),
    listOf("*" to "*", "0" to "0", "#" to "#"),
)

// 게임패드 배치: 기능 키 한 줄 + (방향키 | 숫자키). null은 빈 칸.
private val GAMEPAD_TOP_ROW = listOf(listOf("SOFT_L" to "◁", "CALL" to "📞", "CLR" to "CLR", "SOFT_R" to "▷"))

private val DPAD_ROWS = listOf(
    listOf(null, "UP" to "▲", null),
    listOf("LEFT" to "◀", "OK" to "OK", "RIGHT" to "▶"),
    listOf(null, "DOWN" to "▼", null),
)

private val KEY_SPACING = 4.dp

/** 가로 배치에서 게임 화면 한쪽 옆에 남아야 하는 최소 폭 — 이보다 좁으면 세로 배치(게임 화면 아래 키패드)로 그린다 */
private val MIN_SIDE_PANEL_WIDTH = 150.dp

/** 세로 배치에서 키패드의 최대 폭 — 태블릿에서 키가 옆으로 길게 늘어나지 않게 */
private val MAX_KEYPAD_WIDTH = 480.dp

// 가로 배치의 양옆 패널: 기능 키 두 개 + 방향키 / 숫자키
private val SIDE_DPAD_TOP_ROW = listOf(listOf("SOFT_L" to "◁", "CALL" to "📞"))
private val SIDE_NUMBER_TOP_ROW = listOf(listOf("CLR" to "CLR", "SOFT_R" to "▷"))

/**
 * 가로 배치의 한쪽 패널. 방향키 쪽은 기능 키 한 줄 + 방향키 3줄, 숫자 쪽은 기능 키 한 줄 + 숫자 4줄.
 * 좌우 반전 배치면 양쪽이 바뀐다. 키는 정사각형에 가깝게, 패널 폭과 높이 중 좁은 쪽에 맞춰 크기를 정한다.
 */
@Composable
fun SideKeypad(layout: KeypadLayout, size: KeypadSize, hapticsEnabled: Boolean, left: Boolean, modifier: Modifier = Modifier) {
    val dpad = left != (layout == KeypadLayout.GamepadMirrored)
    BoxWithConstraints(modifier = modifier, contentAlignment = Alignment.Center) {
        // 숫자 쪽 기준(5줄)으로 키 한 칸을 정해 양쪽 키 크기를 맞춘다
        val byWidth = (maxWidth - KEY_SPACING * 2) / 3
        val byHeight = (maxHeight - KEY_SPACING * 4) / 5
        val key = minOf(byWidth, byHeight, size.keyHeight.dp * 1.6f)
        val gridWidth = key * 3 + KEY_SPACING * 2
        Column(verticalArrangement = Arrangement.spacedBy(KEY_SPACING), modifier = Modifier.width(gridWidth)) {
            KeyGrid(if (dpad) SIDE_DPAD_TOP_ROW else SIDE_NUMBER_TOP_ROW, hapticsEnabled, Modifier.fillMaxWidth().height(key))
            val rows = if (dpad) DPAD_ROWS else NUMBER_ROWS
            KeyGrid(rows, hapticsEnabled, Modifier.fillMaxWidth().height(key * rows.size + KEY_SPACING * (rows.size - 1)))
        }
    }
}

@Composable
fun Keypad(layout: KeypadLayout, size: KeypadSize, hapticsEnabled: Boolean, modifier: Modifier = Modifier) {
    val keyHeight = size.keyHeight.dp
    fun rowsHeight(rows: Int) = keyHeight * rows + KEY_SPACING * (rows - 1)

    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(KEY_SPACING)) {
        if (layout == KeypadLayout.Phone) {
            KeyGrid(DIRECTION_ROWS + NUMBER_ROWS, hapticsEnabled, Modifier.fillMaxWidth().height(rowsHeight(7)))
        } else {
            KeyGrid(GAMEPAD_TOP_ROW, hapticsEnabled, Modifier.fillMaxWidth().height(keyHeight))
            // 방향키 3줄을 숫자키 4줄 높이에 맞춘다 — 그만큼 방향키가 커진다
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.fillMaxWidth().height(rowsHeight(4))) {
                val mirrored = layout == KeypadLayout.GamepadMirrored
                val half = Modifier.weight(1f).fillMaxHeight()
                KeyGrid(if (mirrored) NUMBER_ROWS else DPAD_ROWS, hapticsEnabled, half)
                KeyGrid(if (mirrored) DPAD_ROWS else NUMBER_ROWS, hapticsEnabled, half)
            }
        }
    }
}

/** 키를 격자로 채운다 — 줄과 칸이 주어진 크기를 똑같이 나눠 갖는다 */
@Composable
private fun KeyGrid(rows: List<List<Key?>>, hapticsEnabled: Boolean, modifier: Modifier = Modifier) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(KEY_SPACING)) {
        rows.forEach { row ->
            Row(horizontalArrangement = Arrangement.spacedBy(KEY_SPACING), modifier = Modifier.fillMaxWidth().weight(1f)) {
                row.forEach { cell ->
                    val cellModifier = Modifier.weight(1f).fillMaxHeight()
                    if (cell == null) {
                        Spacer(cellModifier)
                    } else {
                        KeyButton(key = cell.first, label = cell.second, hapticsEnabled = hapticsEnabled, modifier = cellModifier)
                    }
                }
            }
        }
    }
}

@Composable
fun KeyButton(key: String, label: String, hapticsEnabled: Boolean, modifier: Modifier = Modifier) {
    var pressed by remember { mutableStateOf(false) }
    val view = androidx.compose.ui.platform.LocalView.current

    Box(
        modifier = modifier
            .background(Color(0xFF404040).copy(alpha = if (pressed) 0.6f else 1f), RoundedCornerShape(8.dp))
            .pointerInput(key) {
                detectTapGestures(
                    onPress = {
                        pressed = true
                        // 키 다운 시 가벼운 탭 — 하드웨어 키/게임패드에는 적용하지 않음 (물리 피드백 존재)
                        if (hapticsEnabled) view.performHapticFeedback(android.view.HapticFeedbackConstants.VIRTUAL_KEY)
                        AppLog.i("key down $key (from touch button)")
                        WipiNative.nativeKeyDown(key)
                        try {
                            awaitRelease()
                        } finally {
                            pressed = false
                            AppLog.i("key up $key (from touch button)")
                            WipiNative.nativeKeyUp(key)
                        }
                    },
                )
            },
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontSize = 16.sp)
    }
}

/** 游戏长按菜单的一项 */
private class GameMenuEntry(
    val label: String,
    val checked: Boolean? = null,
    val danger: Boolean = false,
    val dividerBefore: Boolean = false,
    val run: () -> Unit,
)

/** 添加游戏时可选的类型：zip/jar，以及导入时会解包的 ALZ/RAR（octet-stream 兜底文件管理器认不出的类型） */
private val GAME_MIME_TYPES = arrayOf(
    "application/zip", "application/java-archive", "application/octet-stream",
    "application/vnd.rar", "application/x-rar-compressed", "application/x-rar",
    "application/x-alz", "application/x-alz-compressed",
)

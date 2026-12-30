// 번역 설정 + 화면. 기계 번역과 AI 번역은 설정 화면을 따로 둔다.
// 게임별 원문(source.txt)·번역 파일 관리와 원문 통째 번역(기계/AI)도 여기서 한다.

package com.parkjeongseop.wipi

import androidx.compose.foundation.layout.Row
import androidx.compose.material3.RadioButton
import androidx.compose.ui.Alignment
import androidx.compose.material3.TextButton
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Surface
import androidx.compose.foundation.layout.fillMaxSize
import android.content.SharedPreferences
import android.net.Uri
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.ListItem
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.core.content.edit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.util.Locale

/** 跟随系统语言：简体中文 → zh；繁体中文 → zh 转繁体；其他语言（含不在支持列表内的）→ 默认英文 */
fun tr(zh: String, en: String): String {
    val locale = Locale.getDefault()
    return when {
        locale.language != "zh" -> en
        isTraditionalChinese(locale) -> toTraditional(zh)
        else -> zh
    }
}

/** 跟随系统的语言代码：中文分简繁；其他语言在支持列表里就用它，不在就用英文 */
fun defaultTargetLanguage(locale: Locale = Locale.getDefault()): String {
    if (locale.language == "zh") return if (isTraditionalChinese(locale)) "zh-TW" else "zh-CN"
    // 部分系统上印尼语返回旧代码 in
    val language = if (locale.language == "in") "id" else locale.language
    return if (language in TARGET_LANGUAGES) language else "en"
}

val TARGET_LANGUAGES = listOf("zh-CN", "zh-TW", "en", "ja", "ko", "ru", "es", "fr", "de", "pt", "it", "vi", "th", "id", "ar", "tr")

fun languageLabel(code: String): String = when (code) {
    "zh-CN" -> tr("简体中文", "Chinese (Simplified)")
    "zh-TW" -> tr("繁體中文", "Chinese (Traditional)")
    "en" -> "English"
    "ja" -> "日本語"
    "ko" -> "한국어"
    "ru" -> "Русский"
    "es" -> "Español"
    "fr" -> "Français"
    "de" -> "Deutsch"
    "pt" -> "Português"
    "it" -> "Italiano"
    "vi" -> "Tiếng Việt"
    "th" -> "ไทย"
    "id" -> "Bahasa Indonesia"
    "ar" -> "العربية"
    else -> "Türkçe"
}

val MACHINE_ENGINES = listOf("mlkit", "local", "google", "deepl_free", "deepl", "baidu", "youdao")

fun engineLabel(e: String): String = when (e) {
    "mlkit" -> tr("本机离线翻译（Google ML Kit，无限速，默认）", "On-device (Google ML Kit, no rate limit, default)")
    "local" -> tr("本地轻量模型（Hy-MT，纯 CPU，需下载约 1.2GB，默认不启用）", "Local small model (Hy-MT, CPU-only, ~1.2GB download, off by default)")
    "google" -> tr("谷歌翻译在线（免 Key，会被限流）", "Google online (no key, rate-limited)")
    "deepl_free" -> tr("DeepL 网页版（免 Key，易被限流）", "DeepL web (no key, rate-limited)")
    "deepl" -> tr("DeepL 官方 API（需 Key）", "DeepL API (key)")
    "baidu" -> tr("百度翻译（需 AppID + 密钥）", "Baidu (appid + key)")
    else -> tr("有道翻译（需 AppKey + 密钥）", "Youdao (appKey + secret)")
}

val AI_PROVIDERS = listOf("deepseek", "openai", "custom")

fun providerLabel(p: String): String = when (p) {
    "deepseek" -> "DeepSeek"
    "openai" -> "OpenAI"
    else -> tr("自定义（OpenAI 兼容接口）", "Custom (OpenAI-compatible)")
}

/** 번역 설정 저장소 (Settings와 같은 SharedPreferences). 값은 Rust `wipi_translate::Config` JSON으로 넘어간다. */
class TranslationPrefs(private val prefs: SharedPreferences) {
    init {
        // 微软免 Key 接口现在会返回 404、DeepL 容易被限速：旧的默认值（微软）迁移成谷歌，只做一次
        if (!prefs.getBoolean("tr_engineV2", false)) {
            prefs.edit {
                putBoolean("tr_engineV2", true)
                val old = prefs.getString("tr_engine", null)
                if (old == null || old == "microsoft" || old == "deepl_free") putString("tr_engine", "google")
            }
        }
    }
    init {
        // V3：微软免 Key 接口已失效（404），谷歌在线接口容易 429。旧的默认值（微软/谷歌/DeepL 网页版）一次性改成本机离线翻译；
        // 没有 Google Play 服务的设备上它会自动退回谷歌在线翻译，所以不会更差。
        if (!prefs.getBoolean("tr_engineV3", false)) {
            prefs.edit {
                putBoolean("tr_engineV3", true)
                val old = prefs.getString("tr_engine", null)
                if (old == null || old == "microsoft" || old == "google" || old == "deepl_free") putString("tr_engine", "mlkit")
            }
        }
    }
    private fun str(key: String, def: String = "") = prefs.getString("tr_$key", def) ?: def
    private fun put(key: String, v: String) = prefs.edit { putString("tr_$key", v) }
    private fun flag(key: String, def: Boolean) = prefs.getBoolean("tr_$key", def)
    private fun putFlag(key: String, v: Boolean) = prefs.edit { putBoolean("tr_$key", v) }

    // 공통
    var enabled by mutableStateOf0(flag("enabled", true)) { putFlag("enabled", it) }
    var target by mutableStateOf0(str("target", defaultTargetLanguage())) { put("target", it) }
    /** "machine" | "ai" */
    var translator by mutableStateOf0(str("translator", "machine")) { put("translator", it) }
    var fallback by mutableStateOf0(flag("fallback", true)) { putFlag("fallback", it) }
    var waitOnMiss by mutableStateOf0(flag("waitOnMiss", false)) { putFlag("waitOnMiss", it) }
    var recordSource by mutableStateOf0(flag("recordSource", true)) { putFlag("recordSource", it) }
    /** 开始游戏前询问是否先预翻译已记录的原文 */
    var askPretranslate by mutableStateOf0(flag("askPretranslate", true)) { putFlag("askPretranslate", it) }

    /** 游戏库里显示「* + 译文语言」标记 */
    var showBadge by mutableStateOf0(flag("showBadge", true)) { putFlag("showBadge", it) }

    /** 清空过译文缓存的游戏：标记只看缓存，重新导入/启动游戏后缓存里有译文了才再显示 */
    fun cacheCleared(gameId: String): Boolean = str("cleared_$gameId", "") == "1"
    fun setCacheCleared(gameId: String, cleared: Boolean) = put("cleared_$gameId", if (cleared) "1" else "")

    /** 单个游戏手动指定的标记语言；"auto" = 按已有的译文文件判断 */
    fun badgeLanguage(gameId: String): String = str("badge_$gameId", "auto")
    fun setBadgeLanguage(gameId: String, code: String) = put("badge_$gameId", code)

    /** 程序替换翻译（专用适配） */
    var gameText by mutableStateOf0(flag("gameText", true)) { putFlag("gameText", it) }

    // 기계 번역
    var engine by mutableStateOf0(str("engine", "mlkit")) { put("engine", it) }
    var deeplKey by mutableStateOf0(str("deeplKey")) { put("deeplKey", it) }
    var baiduAppid by mutableStateOf0(str("baiduAppid")) { put("baiduAppid", it) }
    var baiduKey by mutableStateOf0(str("baiduKey")) { put("baiduKey", it) }
    var youdaoAppkey by mutableStateOf0(str("youdaoAppkey")) { put("youdaoAppkey", it) }
    var youdaoSecret by mutableStateOf0(str("youdaoSecret")) { put("youdaoSecret", it) }

    // AI 번역
    var aiProvider by mutableStateOf0(str("aiProvider", "deepseek")) { put("aiProvider", it) }
    var openaiKey by mutableStateOf0(str("openaiKey")) { put("openaiKey", it) }
    var openaiModel by mutableStateOf0(str("openaiModel", "gpt-4o-mini")) { put("openaiModel", it) }
    var deepseekKey by mutableStateOf0(str("deepseekKey")) { put("deepseekKey", it) }
    var deepseekModel by mutableStateOf0(str("deepseekModel", "deepseek-chat")) { put("deepseekModel", it) }
    var aiBase by mutableStateOf0(str("aiBase")) { put("aiBase", it) }
    var aiKey by mutableStateOf0(str("aiKey")) { put("aiKey", it) }
    var aiModel by mutableStateOf0(str("aiModel")) { put("aiModel", it) }
    var aiPrompt by mutableStateOf0(str("aiPrompt")) { put("aiPrompt", it) }

    fun configJson(): String = JSONObject()
        .put("enabled", enabled).put("target", target).put("translator", translator)
        .put("engine", engine).put("fallback", fallback).put("wait_on_miss", waitOnMiss).put("record_source", recordSource).put("game_text", gameText)
        .put("deepl_key", deeplKey).put("baidu_appid", baiduAppid).put("baidu_key", baiduKey)
        .put("youdao_appkey", youdaoAppkey).put("youdao_secret", youdaoSecret)
        .put("ai_provider", aiProvider)
        .put("openai_key", openaiKey).put("openai_model", openaiModel)
        .put("deepseek_key", deepseekKey).put("deepseek_model", deepseekModel)
        .put("ai_base", aiBase).put("ai_key", aiKey).put("ai_model", aiModel).put("ai_prompt", aiPrompt)
        .toString()

    /** 통째 번역에 쓸 설정 — 게임 중 설정과 같지만 번역은 켜진 것으로 본다 */
    fun offlineConfigJson(): String = JSONObject(configJson()).put("enabled", true).toString()
}

/** 값이 바뀌면 저장까지 하는 Compose 상태 위임 */
private fun <T> mutableStateOf0(initial: T, save: (T) -> Unit): kotlin.properties.ReadWriteProperty<Any?, T> = object : kotlin.properties.ReadWriteProperty<Any?, T> {
    private val state = mutableStateOf(initial)
    override fun getValue(thisRef: Any?, property: kotlin.reflect.KProperty<*>): T = state.value
    override fun setValue(thisRef: Any?, property: kotlin.reflect.KProperty<*>, value: T) {
        state.value = value
        save(value)
    }
}

private enum class TrPage { Home, Machine, Ai, Source }

/** 原文页用到的游戏库信息和操作 */
class SourceGameActions(
    /** 原名 → 译名（共享文件夹的 Game list_xx.txt） */
    val names: Map<String, String> = emptyMap(),
    /** 回到游戏列表并把光标移到这个游戏；游戏运行中没有列表可回，为 null */
    val locate: ((GameEntry) -> Unit)? = null,
    /** 打开游戏文件所在的文件夹 */
    val openFile: ((GameEntry) -> Unit)? = null,
) {
    fun shown(game: GameEntry): String = names[game.name] ?: game.name
}

@Composable
fun TranslationFlow(p: TranslationPrefs, games: List<GameEntry>, actions: SourceGameActions, onBack: () -> Unit) {
    var page by remember { mutableStateOf(TrPage.Home) }
    BackHandler(enabled = page != TrPage.Home) { page = TrPage.Home }
    when (page) {
        TrPage.Home -> TranslationHome(p, onBack, { page = it })
        TrPage.Machine -> MachinePage(p) { page = TrPage.Home }
        TrPage.Ai -> AiPage(p) { page = TrPage.Home }
        TrPage.Source -> SourcePage(p, games, actions) { page = TrPage.Home }
    }
}

/** 从游戏菜单进来：先显示这个游戏的原文页（翻译、导入导出、清除缓存），返回键回到游戏列表 */
@Composable
fun GameTranslationFlow(p: TranslationPrefs, game: GameEntry, games: List<GameEntry>, actions: SourceGameActions, onClose: () -> Unit) {
    var general by remember { mutableStateOf(false) }
    Surface(Modifier.fillMaxSize()) {
        if (general) {
            // TranslationFlow 自己处理子页面的返回；在它的首页按返回回到这个游戏的页面
            BackHandler { general = false }
            TranslationFlow(p, games, actions) { general = false }
        } else {
            BackHandler(onBack = onClose)
            GameSourcePage(p, game, actions, onBack = onClose, onGeneralSettings = { general = true })
        }
    }
}

@Composable
private fun SwitchItem(title: String, desc: String?, checked: Boolean, onChange: (Boolean) -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = desc?.let { { Text(it) } },
        trailingContent = { Switch(checked = checked, onCheckedChange = onChange) },
    )
}

@Composable
private fun NavItem(title: String, desc: String, onClick: () -> Unit) {
    ListItem(
        headlineContent = { Text(title) },
        supportingContent = { Text(desc) },
        trailingContent = { Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null) },
        modifier = Modifier.clickable(onClick = onClick),
    )
}

@Composable
private fun Field(label: String, value: String, secret: Boolean = false, onChange: (String) -> Unit) {
    var v by remember(value) { mutableStateOf(value) }
    OutlinedTextField(
        value = v,
        onValueChange = { v = it; onChange(it.trim()) },
        label = { Text(label) },
        singleLine = true,
        visualTransformation = if (secret) PasswordVisualTransformation() else androidx.compose.ui.text.input.VisualTransformation.None,
        keyboardOptions = KeyboardOptions(keyboardType = if (secret) KeyboardType.Password else KeyboardType.Text),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
    )
}

@Composable
private fun TranslationHome(p: TranslationPrefs, onBack: () -> Unit, go: (TrPage) -> Unit) {
    SettingsScaffold(title = tr("翻译", "Translation"), onBack = onBack) { modifier ->
        Column(modifier.verticalScroll(rememberScrollState())) {
            SwitchItem(
                tr("实时翻译", "Live translation"),
                tr("打开：遇到还没有译文的句子就现场翻译，译文保存后下次直接使用。关闭：不再请求任何翻译（不联网、不占用模型），但已有的译文（包括你导入的译文文件）照常显示；没有译文的句子显示韩文原文。",
                    "On: translate sentences that have no translation yet. Off: no new requests (no network, no model), but existing translations - including imported ones - are still shown; sentences without one stay in Korean."),
                p.enabled,
            ) { p.enabled = it }
            ChoiceItem(tr("目标语言", "Target language"), null, TARGET_LANGUAGES, p.target, { languageLabel(it) }) { p.target = it }

            CategoryHeader(tr("翻译方式", "Translator"))
            ChoiceItem(
                tr("使用哪一种", "Use"),
                tr("机器翻译和 AI 翻译是两个独立功能，设置分开。", "Machine translation and AI translation are separate features."),
                listOf("machine", "ai"), p.translator,
                { if (it == "ai") tr("AI 翻译（OpenAI / DeepSeek）", "AI translation (OpenAI / DeepSeek)") else tr("机器翻译（本机离线 / 谷歌等）", "Machine translation (on-device / Google etc.)") },
            ) { p.translator = it }
            NavItem(tr("机器翻译设置", "Machine translation"), engineLabel(p.engine)) { go(TrPage.Machine) }
            NavItem(tr("AI 翻译设置", "AI translation"), providerLabel(p.aiProvider)) { go(TrPage.Ai) }
            SwitchItem(tr("失败时自动改用备用翻译", "Fall back automatically"), tr("打开后总是优先在线翻译（即使引擎选的是本地），联不上时等 2 秒重试，再失败换本地模型 / ML Kit；约 20 秒后自动回到在线。被限流时歇得更久。", "Online first (even if a local engine is selected), retry after 2s, then fall back to on-device; goes back online after ~20s."), p.fallback) { p.fallback = it }
            SwitchItem(tr("先等译文再显示（可能卡顿）", "Wait for translation (may stutter)"), tr("打开后新句子最多让游戏停顿约 1 秒等译文；默认关闭：译文没到时先留空，到了立刻换上，游戏不卡。", "Pauses the game up to ~1s per new line. Off by default: text stays blank until the translation arrives."), p.waitOnMiss) { p.waitOnMiss = it }

            SwitchItem(
                tr("游戏列表显示译文标记", "Mark translated games in the list"),
                tr("已有译文的游戏名前加 *，名字下面显示译文语言。", "Adds * before games that have a translation, and shows the translation language under the name."),
                p.showBadge,
            ) { p.showBadge = it }

            CategoryHeader(tr("游戏原文", "Game source text"))
            SwitchItem(tr("开始游戏前询问预翻译", "Ask to pre-translate before playing"), tr("还有未翻译的原文时，开始游戏前问你要不要先翻一部分（约 20% 或全部），避免进游戏后卡顿。", "Offer to pre-translate recorded text before starting a game."), p.askPretranslate) { p.askPretranslate = it }
            SwitchItem(tr("程序替换翻译（专用适配）", "In-game text replacement"), tr("用于自带字库画字、普通文字翻译抓不到的游戏（规则在共享文件夹的 Game_translate_profile 里）。关闭后显示原文。下次启动游戏生效。", "For titles that draw text with their own glyphs. Takes effect on the next game start."), p.gameText) { p.gameText = it }
            SwitchItem(tr("记录游戏原文", "Record source text"), tr("每个游戏单独保存一份原文文件 source.txt（不重复）。", "Saves a per-game source.txt (deduplicated)."), p.recordSource) { p.recordSource = it }
            NavItem(tr("游戏原文与离线翻译", "Source text & offline translation"), tr("用机器翻译或 AI 把原文文件整个翻译，也可导出给外部 AI、再导入译文。", "Translate a game's source file in one go, or export/import.")) { go(TrPage.Source) }
        }
    }
}

@Composable
private fun MachinePage(p: TranslationPrefs, onBack: () -> Unit) {
    SettingsScaffold(title = tr("机器翻译", "Machine translation"), onBack = onBack) { modifier ->
        Column(modifier.verticalScroll(rememberScrollState())) {
            val ctx = LocalContext.current
            ChoiceItem(tr("翻译引擎", "Engine"), tr("在线的免 Key 引擎用的是非官方接口，可能被限流或失效；本机离线翻译没有这个问题。", "Online keyless engines use unofficial endpoints; on-device translation has no such limits."), MACHINE_ENGINES, p.engine, { engineLabel(it) }) { p.engine = it }
            when (p.engine) {
                "mlkit" -> {
                    val hasGms = remember { MlKitBridge.hasPlayServices(ctx) }
                    Text(
                        if (hasGms) tr(
                            "语言包只在第一次使用时下载（韩语和目标语言各约 30MB），之后完全离线、没有次数和字数限制。韩文→中文会先转成英文再转中文，质量适合一般对话；游戏里被拆成碎片的句子效果有限。繁体中文暂不支持离线，会自动改用谷歌在线翻译。",
                            "Language packs (~30MB each for Korean and the target) are downloaded once; afterwards translation is offline with no limits. Korean→Chinese pivots through English. Traditional Chinese falls back to Google online.",
                        ) else tr(
                            "这台设备没有 Google Play 服务，本机离线翻译用不了，会自动改用谷歌在线翻译。",
                            "Google Play services not found - falling back to Google online.",
                        ),
                        modifier = Modifier.padding(16.dp, 8.dp),
                    )
                    val dl = MlKitBridge.dlState
                    LaunchedEffect(p.target) { MlKitBridge.refresh(p.target) }
                    val notifPerm = androidx.activity.compose.rememberLauncherForActivityResult(
                        androidx.activity.result.contract.ActivityResultContracts.RequestPermission(),
                    ) { MlKitBridge.prepare(p.target) { _, _ -> } }
                    OutlinedButton(
                        enabled = hasGms && dl != MlDl.Downloading && dl != MlDl.Ready,
                        onClick = {
                            if (android.os.Build.VERSION.SDK_INT >= 33 &&
                                androidx.core.content.ContextCompat.checkSelfPermission(ctx, android.Manifest.permission.POST_NOTIFICATIONS) != android.content.pm.PackageManager.PERMISSION_GRANTED
                            ) notifPerm.launch(android.Manifest.permission.POST_NOTIFICATIONS) // 为了在状态栏显示下载进度
                            else MlKitBridge.prepare(p.target) { _, _ -> }
                        },
                        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp),
                    ) {
                        Text(
                            when (dl) {
                                MlDl.Downloading -> tr("正在下载（${MlKitBridge.dlDetail}）…", "Downloading (${MlKitBridge.dlDetail})…")
                                MlDl.Ready -> tr("离线语言包已就绪 ✓", "Language packs ready ✓")
                                MlDl.Failed -> tr("下载失败，点此重试", "Failed - tap to retry")
                                else -> tr("现在下载离线语言包（建议用 Wi-Fi）", "Download language packs now (Wi-Fi recommended)")
                            },
                        )
                    }
                    if (dl == MlDl.Downloading) {
                        LinearProgressIndicator(modifier = Modifier.fillMaxWidth().padding(16.dp, 8.dp))
                        Text(tr("下载在后台继续，可以退出本页；完成后状态栏会提示。", "Keeps downloading in the background; a notification shows when done."), modifier = Modifier.padding(16.dp, 0.dp))
                    }
                    if (dl == MlDl.Failed) Text(tr("原因：${MlKitBridge.dlDetail}", "Reason: ${MlKitBridge.dlDetail}"), modifier = Modifier.padding(16.dp, 8.dp))
                    Text(tr("离线翻译由 Google ML Kit 提供。", "On-device translation powered by Google ML Kit."), modifier = Modifier.padding(16.dp, 0.dp))
                }
                "local" -> LocalModelSection()
                "deepl" -> Field("DeepL Auth Key", p.deeplKey, true) { p.deeplKey = it }
                "baidu" -> {
                    Field("AppID", p.baiduAppid) { p.baiduAppid = it }
                    Field(tr("密钥", "Secret key"), p.baiduKey, true) { p.baiduKey = it }
                }
                "youdao" -> {
                    Field("AppKey", p.youdaoAppkey) { p.youdaoAppkey = it }
                    Field(tr("应用密钥", "App secret"), p.youdaoSecret, true) { p.youdaoSecret = it }
                }
            }
        }
    }
}

@Composable
private fun AiPage(p: TranslationPrefs, onBack: () -> Unit) {
    SettingsScaffold(title = tr("AI 翻译", "AI translation"), onBack = onBack) { modifier ->
        Column(modifier.verticalScroll(rememberScrollState())) {
            ChoiceItem(tr("AI 服务", "Provider"), tr("在「翻译」页把翻译方式切到 AI 翻译才会使用。", "Select AI translation on the previous page to use it."), AI_PROVIDERS, p.aiProvider, { providerLabel(it) }) { p.aiProvider = it }
            when (p.aiProvider) {
                "openai" -> {
                    Field("OpenAI API Key", p.openaiKey, true) { p.openaiKey = it }
                    Field(tr("模型（默认 gpt-4o-mini）", "Model (default gpt-4o-mini)"), p.openaiModel) { p.openaiModel = it }
                }
                "deepseek" -> {
                    Field("DeepSeek API Key", p.deepseekKey, true) { p.deepseekKey = it }
                    Field(tr("模型（默认 deepseek-chat）", "Model (default deepseek-chat)"), p.deepseekModel) { p.deepseekModel = it }
                }
                else -> {
                    Field(tr("接口地址（如 http://192.168.1.2:11434/v1）", "Base URL (e.g. http://host:11434/v1)"), p.aiBase) { p.aiBase = it }
                    Field("API Key", p.aiKey, true) { p.aiKey = it }
                    Field(tr("模型名", "Model"), p.aiModel) { p.aiModel = it }
                }
            }
            Field(tr("自定义提示词（可选，{lang} = 目标语言）", "Custom prompt (optional, {lang} = target)"), p.aiPrompt) { p.aiPrompt = it }
            Text(
                tr("AI 一次会翻译一批句子，适合整份原文的离线翻译；实时翻译时每句都要等接口返回，建议先离线翻译再玩。", "AI translates in batches - best for offline translation of the whole source file."),
                modifier = Modifier.padding(16.dp),
            )
        }
    }
}

@Composable
private fun SourcePage(p: TranslationPrefs, games: List<GameEntry>, actions: SourceGameActions, onBack: () -> Unit) {
    var selected by remember { mutableStateOf<GameEntry?>(null) }
    BackHandler(enabled = selected != null) { selected = null }
    val g = selected
    if (g == null) {
        SettingsScaffold(title = tr("游戏原文", "Game source text"), onBack = onBack) { modifier ->
            Column(modifier.verticalScroll(rememberScrollState())) {
                if (games.isEmpty()) Text(tr("还没有游戏。", "No games yet."), Modifier.padding(16.dp))
                games.forEach { game ->
                    val stats = remember(game.id, p.target) { WipiNative.nativeTranslateStats(game.dataDir.absolutePath, p.target) }
                    val count = tr("原文 ${stats[0]} 句，已翻译 ${stats[1]} 句", "${stats[0]} lines, ${stats[1]} translated")
                    val shown = actions.shown(game)
                    NavItem(shown, if (shown == game.name) count else "${game.name}\n$count") { selected = game }
                }
            }
        }
    } else {
        GameSourcePage(p, g, actions, onBack = { selected = null })
    }
}

@Composable
private fun GameSourcePage(p: TranslationPrefs, game: GameEntry, actions: SourceGameActions, onBack: () -> Unit, onGeneralSettings: (() -> Unit)? = null) {
    val ctx = LocalContext.current
    val scope = rememberCoroutineScope()
    val dir = game.dataDir.absolutePath
    var tick by remember { mutableIntStateOf(0) }
    var message by remember { mutableStateOf("") }
    var running by remember { mutableStateOf(false) }
    var progress by remember { mutableStateOf(0f) }
    var confirmClear by remember { mutableStateOf(false) }
    val stats = remember(tick, p.target) { WipiNative.nativeTranslateStats(dir, p.target) }
    val tdir = File(game.dataDir, "translate")

    fun report(raw: String, okText: (String) -> String) {
        message = if (raw.startsWith("ok:")) okText(raw.removePrefix("ok:")) else raw.removePrefix("error:")
        tick++
    }

    // 在这一页导出时，专属配置文件夹里也生成一份（编号格式）
    fun mirrorToProfile() {
        GameProfiles.dirFor(ctx, Settings(ctx), game)?.let { GameProfiles.exportInto(it, game, p.target) }
    }

    val saveSource = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        val f = File(tdir, "source.txt")
        message = if (f.exists()) {
            ctx.contentResolver.openOutputStream(uri)?.use { it.write(f.readBytes()) }
            mirrorToProfile()
            tr("已导出原文文件", "Source exported")
        } else tr("还没有原文，先玩一会儿这个游戏。", "No source yet - play the game first.")
    }
    val saveTranslated = rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument("text/plain")) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        val r = WipiNative.nativeTranslateExport(dir, p.target)
        if (r.startsWith("ok:")) {
            ctx.contentResolver.openOutputStream(uri)?.use { it.write(File(tdir, "translated.${p.target}.txt").readBytes()) }
            mirrorToProfile()
        }
        report(r) { tr("已导出译文文件（$it 行已翻译）", "Exported ($it translated)") }
    }
    val openTranslated = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
        uri ?: return@rememberLauncherForActivityResult
        tdir.mkdirs()
        ctx.contentResolver.openInputStream(uri)?.use { File(tdir, "translated.${p.target}.txt").writeBytes(it.readBytes()) }
        report(WipiNative.nativeTranslateImport(dir, p.target)) { tr("已导入，更新了 $it 句译文", "Imported, $it lines updated") }
    }

    LaunchedEffect(running) {
        while (running) {
            val pr = WipiNative.nativeTranslateProgress()
            progress = if (pr[1] > 0) pr[0].toFloat() / pr[1] else 0f
            delay(400)
        }
    }

    if (confirmClear) {
        AlertDialog(
            onDismissRequest = { confirmClear = false },
            title = { Text(tr("清除译文缓存？", "Clear translations?")) },
            text = { Text(tr("这个游戏在模拟器里的译文会被删除，原文保留。共享文件夹里的译文文件不会删除，下次启动游戏时会重新导入。", "Deletes this game's cached translations; source text is kept. Translation files in the shared folder are not deleted and are imported again on the next start.")) },
            confirmButton = {
                TextButton(onClick = {
                    confirmClear = false
                    val n = WipiNative.nativeTranslateClear(dir)
                    p.setCacheCleared(game.id, true)
                    p.setBadgeLanguage(game.id, "auto")
                    message = tr("已清除译文缓存（$n 个文件），原文保留", "Cleared $n cache files; source kept")
                    tick++
                }) { Text(tr("清除", "Clear")) }
            },
            dismissButton = { TextButton(onClick = { confirmClear = false }) { Text(tr("取消", "Cancel")) } },
        )
    }

    SettingsScaffold(title = actions.shown(game), onBack = onBack) { modifier ->
        Column(modifier.verticalScroll(rememberScrollState()).padding(bottom = 24.dp)) {
            ListItem(
                headlineContent = { Text(tr("原文 ${stats[0]} 句，已翻译 ${stats[1]} 句", "${stats[0]} lines, ${stats[1]} translated")) },
                supportingContent = {
                    Column {
                        if (actions.shown(game) != game.name) Text(tr("原名：${game.name}", "Original name: ${game.name}"))
                        Text(tr("目标语言：${languageLabel(p.target)}　方式：${if (p.translator == "ai") "AI" else engineLabel(p.engine).substringBefore('（')}", "Target: ${languageLabel(p.target)}"))
                    }
                },
            )
            var badge by remember(game.id, tick) { mutableStateOf(p.badgeLanguage(game.id)) }
            var choosing by remember { mutableStateOf(false) }
            val detected = remember(tick, badge) { TranslationBadges.current(ctx, game) }
            val choiceName: @Composable (String) -> String =
                { if (it == "auto") tr("自动", "Automatic") else TranslationBadges.languageName(it) }
            ListItem(
                modifier = Modifier.clickable { choosing = true },
                headlineContent = { Text(tr("列表里的译文语言", "Translation language label")) },
                supportingContent = {
                    Text(
                        if (detected.isEmpty()) tr("无（还没有译文）", "None (no translation yet)")
                        else choiceName(badge) + "  →  " + TranslationBadges.label(detected),
                    )
                },
            )
            if (choosing) {
                AlertDialog(
                    onDismissRequest = { choosing = false },
                    title = { Text(tr("列表里的译文语言", "Translation language label")) },
                    text = {
                        Column(Modifier.verticalScroll(rememberScrollState())) {
                            for (option in listOf("auto") + TARGET_LANGUAGES.filter { it != "ko" }) {
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    modifier = Modifier.fillMaxWidth().clickable {
                                        badge = option
                                        p.setBadgeLanguage(game.id, option)
                                        choosing = false
                                    },
                                ) {
                                    RadioButton(selected = option == badge, onClick = null, modifier = Modifier.padding(8.dp))
                                    Text(choiceName(option))
                                }
                            }
                        }
                    },
                    confirmButton = { TextButton(onClick = { choosing = false }) { Text(tr("取消", "Cancel")) } },
                )
            }
            if (running) LinearProgressIndicator(progress = { progress }, modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp))
            if (message.isNotEmpty()) Text(message, Modifier.padding(16.dp, 8.dp))

            Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = androidx.compose.foundation.layout.Arrangement.spacedBy(8.dp)) {
                Button(
                    enabled = !running && stats[0] > stats[1],
                    onClick = {
                        running = true
                        message = tr("翻译中…", "Translating…")
                        scope.launch {
                            val r = withContext(Dispatchers.IO) { WipiNative.nativeTranslateSource(dir, p.offlineConfigJson()) }
                            running = false
                            report(r) { tr("完成，新翻译了 $it 句", "Done, $it new lines") }
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                ) { Text(tr("用当前翻译方式翻译全部原文", "Translate all source text")) }
                if (running) OutlinedButton(onClick = { WipiNative.nativeTranslateCancel() }, modifier = Modifier.fillMaxWidth()) { Text(tr("停止", "Stop")) }
                OutlinedButton(enabled = !running, onClick = { saveSource.launch("${game.name}-source.txt") }, modifier = Modifier.fillMaxWidth()) { Text(tr("导出原文文件（给外部 AI 翻译）", "Export source file")) }
                OutlinedButton(enabled = !running, onClick = { openTranslated.launch(arrayOf("text/*")) }, modifier = Modifier.fillMaxWidth()) { Text(tr("导入译文文件（行数须与原文一致）", "Import translated file (same line count)")) }
                OutlinedButton(enabled = !running, onClick = { saveTranslated.launch("${game.name}-${p.target}.txt") }, modifier = Modifier.fillMaxWidth()) { Text(tr("导出当前译文文件", "Export translated file")) }
                OutlinedButton(enabled = !running, onClick = { confirmClear = true }, modifier = Modifier.fillMaxWidth()) { Text(tr("清除译文缓存", "Clear translations")) }
                actions.locate?.let { locate ->
                    OutlinedButton(enabled = !running, onClick = { locate(game) }, modifier = Modifier.fillMaxWidth()) { Text(tr("在游戏列表中定位", "Show in game list")) }
                }
                actions.openFile?.let { openFile ->
                    OutlinedButton(enabled = !running, onClick = { openFile(game) }, modifier = Modifier.fillMaxWidth()) { Text(tr("打开游戏文件所在位置", "Open game file location")) }
                }
                if (onGeneralSettings != null) {
                    OutlinedButton(enabled = !running, onClick = onGeneralSettings, modifier = Modifier.fillMaxWidth()) { Text(tr("翻译引擎与开关（全部游戏通用）", "Engine and switches (all games)")) }
                }
            }
            HorizontalDivider(Modifier.padding(vertical = 12.dp))
            Text(
                tr("文件位置（应用私有目录）：\n${tdir.absolutePath}\nsource.txt = 原文，每行一句；translated.${p.target}.txt = 译文，行号与原文一一对应。句内换行用 \\n 表示。",
                    "Files: ${tdir.absolutePath}\nsource.txt = one source line per row; translated.${p.target}.txt = same line numbers. Newlines inside a line are written as \\n."),
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
}

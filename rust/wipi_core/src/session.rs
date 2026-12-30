//! 에뮬레이터 세션 관리 — Android(JNI)/iOS(C ABI) 브리지가 공유.
//!
//! Threading model: start()가 tick 루프를 도는 전용 에뮬레이터 스레드를 만든다.
//! UI 스레드는 채널로 키 이벤트를 보내고 take_frame()으로 최신 프레임을 폴링한다.
//! 콜백 없음 — 브리지 계층에 런타임 의존성이 생기지 않는다.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{Receiver, Sender, channel},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use wie_backend::{NextTick, Emulator, Event, KeyCode};

use crate::{
    ScreenMode,
    cheat::{Cheats, Target},
    platform::{CapturedFrame, MobilePlatform, SharedPlatform, VibrationRequest},
};

/// 에뮬레이터 스레드에서 실행할 치트 작업. 게스트 메모리는 에뮬레이터가 소유하므로 그 스레드만 만진다.
type CheatJob = Box<dyn FnOnce(&mut Cheats, Target) + Send>;

enum KeyEvent {
    Down(KeyCode),
    Up(KeyCode),
}

/// 에러 종류 — 호스트가 사용자 안내 문구를 고르는 기준. message는 영어 진단 원문(로그/제보용).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ErrorKind {
    /// 게임 로드 실패 (지원하지 않는 형식, 손상된 파일 등)
    LoadFailed,
    /// 실행 중 오류 (미구현 API 등 호환성 문제)
    Runtime,
}

#[derive(Clone, Debug)]
pub struct SessionError {
    pub kind: ErrorKind,
    pub message: String,
}

/// A tick shorter than this ran no guest code: every task was asleep or waiting.
const IDLE_TICK: Duration = Duration::from_micros(20);
/// How long the emulator thread sleeps after an idle tick. A title's timers and `Thread.sleep`
/// wake up to this much late, which is far below a frame; spinning instead keeps a core at 100%
/// for a title that needs a tenth of it, and a phone answers that with heat and a throttled CPU.
const IDLE_SLEEP: Duration = Duration::from_micros(500);

struct Session {
    key_tx: Sender<KeyEvent>,
    cheat_tx: Sender<CheatJob>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    /// Share of the last second the emulator thread spent running the title, in percent. At 100
    /// the title is asking for more than the interpreter delivers and its frame rate is ours.
    load: Arc<AtomicU32>,
    platform: Arc<MobilePlatform>,
    error: Arc<Mutex<Option<SessionError>>>,
    thread: Option<JoinHandle<()>>,
}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

/// SESSION 的锁。别的线程 panic 时正好拿着锁会让锁“中毒”，之后每个 JNI 调用的 unwrap 都会 panic，
/// 而 panic 穿过 extern "system" 函数会直接 abort 整个进程（SIGABRT）。数据本身还是好的，照常继续用。
fn lock_session() -> std::sync::MutexGuard<'static, Option<Session>> {
    SESSION.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock_error(error: &Mutex<Option<SessionError>>) -> std::sync::MutexGuard<'_, Option<SessionError>> {
    error.lock().unwrap_or_else(|e| e.into_inner())
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic in emulator core".to_string())
}

fn parse_key(key: &str) -> Option<KeyCode> {
    Some(match key {
        "UP" => KeyCode::UP,
        "DOWN" => KeyCode::DOWN,
        "LEFT" => KeyCode::LEFT,
        "RIGHT" => KeyCode::RIGHT,
        "OK" => KeyCode::OK,
        "0" => KeyCode::NUM0,
        "1" => KeyCode::NUM1,
        "2" => KeyCode::NUM2,
        "3" => KeyCode::NUM3,
        "4" => KeyCode::NUM4,
        "5" => KeyCode::NUM5,
        "6" => KeyCode::NUM6,
        "7" => KeyCode::NUM7,
        "8" => KeyCode::NUM8,
        "9" => KeyCode::NUM9,
        "#" => KeyCode::HASH,
        "*" => KeyCode::STAR,
        "CLR" => KeyCode::CLEAR,
        "SOFT_L" => KeyCode::LEFT_SOFT_KEY,
        "SOFT_R" => KeyCode::RIGHT_SOFT_KEY,
        "CALL" => KeyCode::CALL,
        "HANGUP" => KeyCode::HANGUP,
        _ => return None,
    })
}

const KEY_NAMES: [&str; 22] = [
    "UP", "DOWN", "LEFT", "RIGHT", "OK", "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "#", "*", "CLR", "SOFT_L", "SOFT_R", "CALL", "HANGUP",
];

/// 按键日志用的名字（和 parse_key 互为反函数）
fn key_name(key: KeyCode) -> &'static str {
    KEY_NAMES.iter().copied().find(|n| parse_key(n) == Some(key)).unwrap_or("?")
}

const DEFAULT_VNET_RULES_TEMPLATE: &str = "\
# WIPI 模拟器 - 虚拟网络/增值服务规则文件 (启动游戏时自动热加载，无需重编 APK)
#
# 语法说明:
#   [目标过滤]         例如 [222.237.78.175]、[be=6010]、[121.189.62.172] 或 [*] 全局
#   左侧匹配关键词:    普通子串 | hex:十六进制 | exact:hex:十六进制 | exact:ascii:文本
#   右侧响应动作:      hex:十六进制 | ascii:文本 | cstr:末尾补0文本 | eof (立即断开-1) | ignore (静默)
#   特殊键:            DEFAULT=eof  (未命中规则时的默认兜底；推荐 eof 避免卡死40秒和空包闪退)
#
# 单游戏专用规则:
#   把文件放到 /storage/emulated/0/WIPI Emulator/vnet/<游戏文件名>_Patch.txt
#   或在文件头写 # game=游戏名，启动该游戏时自动叠加并覆盖同名规则！
#
# 排错: 查看导出的 .log，搜索 'vnet: tx' 即可看到游戏实际发出的请求包

# 恶魔猎手 计费服 (222.237.78.175:10020)
[222.237.78.175]
CASH|=hex:000453415348
CKN_C|=hex:0018534b4e5f437c33303030307c33303030307c33303030307c
CKN_U|=hex:0005534b4e5f55
IR2=hex:000449524f4b

[*]
DEFAULT=eof
";

fn parse_hex_bytes(hex: &str) -> Option<Vec<u8>> {
    let clean: String = hex.chars().filter(|c| !c.is_whitespace()).collect();
    if clean.is_empty() || clean.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::with_capacity(clean.len() / 2);
    for i in (0..clean.len()).step_by(2) {
        out.push(u8::from_str_radix(&clean[i..i + 2], 16).ok()?);
    }
    Some(out)
}

fn parse_vnet_pattern(pat: &str) -> Option<(Vec<u8>, bool)> {
    let pat = pat.trim();
    if pat.is_empty() {
        return None;
    }
    if let Some(rest) = pat.strip_prefix("exact:") {
        let (bytes, _) = parse_vnet_pattern(rest)?;
        return Some((bytes, true));
    }
    if let Some(hex) = pat.strip_prefix("hex:") {
        return Some((parse_hex_bytes(hex)?, false));
    }
    if let Some(ascii) = pat.strip_prefix("ascii:") {
        return Some((ascii.as_bytes().to_vec(), false));
    }
    Some((pat.as_bytes().to_vec(), false))
}

fn parse_vnet_action(val: &str) -> Option<wie_backend::VnetAction> {
    let val = val.trim();
    if val.eq_ignore_ascii_case("eof") || val.eq_ignore_ascii_case("close") || val == "__EOF__" {
        return Some(wie_backend::VnetAction::Eof);
    }
    if val.eq_ignore_ascii_case("ignore") || val.eq_ignore_ascii_case("silent") || val == "__IGNORE__" {
        return Some(wie_backend::VnetAction::Ignore);
    }
    if let Some(hex) = val.strip_prefix("hex:") {
        Some(wie_backend::VnetAction::Reply(parse_hex_bytes(hex)?))
    } else if let Some(ascii) = val.strip_prefix("ascii:") {
        Some(wie_backend::VnetAction::Reply(ascii.as_bytes().to_vec()))
    } else if let Some(text) = val.strip_prefix("cstr:") {
        let mut v = text.as_bytes().to_vec();
        v.push(0);
        Some(wie_backend::VnetAction::Reply(v))
    } else {
        Some(wie_backend::VnetAction::Reply(val.as_bytes().to_vec()))
    }
}

fn parse_vnet_file(content: &str, out_rules: &mut Vec<wie_backend::VnetRule>, out_default: &mut Option<wie_backend::VnetAction>) -> usize {
    let mut current_target: Option<String> = None;
    let mut added = 0usize;
    for raw_line in content.trim_start_matches('\u{feff}').lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let sec = line[1..line.len() - 1].trim();
            current_target = if sec.is_empty()
                || sec == "*"
                || sec.eq_ignore_ascii_case("all")
                || sec.eq_ignore_ascii_case("global")
            {
                None
            } else {
                Some(sec.to_string())
            };
            continue;
        }
        if let Some((pat_raw, val_raw)) = line.split_once('=') {
            let pat_raw = pat_raw.trim();
            let Some(action) = parse_vnet_action(val_raw) else {
                continue;
            };
            if pat_raw.eq_ignore_ascii_case("DEFAULT") || pat_raw == "__DEFAULT__" {
                *out_default = Some(action);
                added += 1;
            } else if let Some((pat, exact)) = parse_vnet_pattern(pat_raw) {
                out_rules.push(wie_backend::VnetRule {
                    target: current_target.clone(),
                    pattern: pat,
                    exact,
                    action,
                });
                added += 1;
            }
        }
    }
    added
}

fn game_stem(filename: &str) -> String {
    let lower = filename.to_lowercase();
    for ext in [".zip", ".jar", ".jad"] {
        if lower.ends_with(ext) && filename.len() > ext.len() {
            return filename[..filename.len() - ext.len()].to_string();
        }
    }
    filename.to_string()
}

fn load_game_patch_files(base_dir: &str, stem: &str, out_rules: &mut Vec<wie_backend::VnetRule>, out_default: &mut Option<wie_backend::VnetAction>) {
    let patch_name = format!("{stem}_Patch.txt");
    let candidates = [
        format!("{base_dir}/vnet/{patch_name}"),
        format!("{base_dir}/{patch_name}"),
    ];
    for p in candidates {
        if let Ok(content) = std::fs::read_to_string(&p) {
            let n = parse_vnet_file(&content, out_rules, out_default);
            tracing::info!("vnet: loaded {n} game patch entries from {p}");
            return;
        }
    }
    // 扫描 vnet/*_Patch.txt，支持头部 `# game=游戏名或译名` 匹配
    let vnet_dir = format!("{base_dir}/vnet");
    if let Ok(entries) = std::fs::read_dir(&vnet_dir) {
        let stem_lower = stem.to_lowercase();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.ends_with("_Patch.txt") {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let matched = content
                .trim_start_matches('\u{feff}')
                .lines()
                .take(12)
                .any(|ln| {
                    let ln = ln.trim();
                    if let Some(rest) = ln.strip_prefix("# game=").or_else(|| ln.strip_prefix("#game=")) {
                        rest.split([',', '|']).any(|g| g.trim().to_lowercase() == stem_lower)
                    } else {
                        false
                    }
                });
            if matched {
                let n = parse_vnet_file(&content, out_rules, out_default);
                tracing::info!("vnet: loaded {n} game patch entries from {} (header match)", path.display());
                return;
            }
        }
    }
}

fn load_vnet_rules_from_file(filename: &str) {
    let primary_dir = "/storage/emulated/0/WIPI Emulator";
    let fallback_dir = "/sdcard/WIPI Emulator";
    let primary = format!("{primary_dir}/vnet_rules.txt");
    let fallback = format!("{fallback_dir}/vnet_rules.txt");

    let (base_dir, path, content) = if let Ok(c) = std::fs::read_to_string(&primary) {
        (primary_dir, primary, c)
    } else if let Ok(c) = std::fs::read_to_string(&fallback) {
        (fallback_dir, fallback, c)
    } else {
        let dir = std::path::Path::new(primary_dir);
        if dir.is_dir() {
            if let Err(e) = std::fs::write(&primary, DEFAULT_VNET_RULES_TEMPLATE) {
                tracing::warn!("vnet: failed to create {primary}: {e}");
            } else {
                tracing::info!("vnet: created default rules template at {primary}");
            }
            let _ = std::fs::create_dir_all(dir.join("vnet"));
        }
        (primary_dir, primary, DEFAULT_VNET_RULES_TEMPLATE.to_string())
    };

    let mut rules = Vec::new();
    let mut default_action = Some(wie_backend::VnetAction::Eof);

    // 高优先级：先放单游戏 *_Patch.txt（匹配顺序从前到后）
    let stem = game_stem(filename);
    load_game_patch_files(base_dir, &stem, &mut rules, &mut default_action);

    // 全局规则：vnet_rules.txt
    let global_added = parse_vnet_file(&content, &mut rules, &mut default_action);
    tracing::info!(
        "vnet: loaded {} total rules (global={global_added}, default={:?}, enabled={}) from {path}",
        rules.len(),
        default_action.as_ref().map(|a| match a {
            wie_backend::VnetAction::Reply(_) => "reply",
            wie_backend::VnetAction::Eof => "eof",
            wie_backend::VnetAction::Ignore => "ignore",
        }),
        wie_backend::VirtualNet::is_global_enabled(),
    );
    wie_backend::VirtualNet::set_global_rules_v2(rules, default_action);
}

/// 全局开关：游戏福利离线化（虚拟联网 / 增值服务总开关）
pub fn set_vnet_enabled(enabled: bool) {
    wie_backend::VirtualNet::set_global_enabled(enabled);
    tracing::info!("vnet: global enabled={enabled}");
}

fn emulator_thread(
    platform: Arc<MobilePlatform>,
    filename: String,
    game_data: Vec<u8>,
    screen_mode: ScreenMode,
    key_rx: Receiver<KeyEvent>,
    cheat_rx: Receiver<CheatJob>,
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    load: Arc<AtomicU32>,
    error: Arc<Mutex<Option<SessionError>>>,
) {
    raise_thread_priority();
    load_vnet_rules_from_file(&filename);

    // 游戏加载阶段的 panic 以前会让线程悄悄死掉（界面只是卡住）：这里接住，当作“加载失败”报给界面，并写进日志
    let created = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::create_emulator(Box::new(SharedPlatform(platform.clone())), &filename, &game_data, screen_mode)
    }));
    let created = match created {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(payload) => {
            let message = panic_message(payload.as_ref());
            tracing::error!("emulator creation panicked: {message}");
            Err(format!("core panic while loading: {message}"))
        }
    };
    let mut emulator = match created {
        Ok(x) => x,
        Err(message) => {
            *lock_error(&error) = Some(SessionError {
                kind: ErrorKind::LoadFailed,
                message,
            });
            return;
        }
    };

    let mut pressed: HashMap<KeyCode, Instant> = HashMap::new();
    // 按下的起点（连发会刷新 pressed 里的时间，所以单独记）；以及“已松开但还没满最短按住时间”的键。
    // 手指轻点只有几十毫秒，若 Down/Up 在同一个 tick 里一起处理，靠“每帧查询按键状态”的游戏会漏掉这次按键，
    // 表现为软键/确认键偶尔没反应、菜单退不回去。
    let mut down_at: HashMap<KeyCode, Instant> = HashMap::new();
    let mut pending_up: Vec<KeyCode> = Vec::new();
    const MIN_HOLD: Duration = Duration::from_millis(80);
    // 按键日志：每个键交给游戏时记一行；松开后 400ms 内画面有没有刷新也记一行，用来判断“游戏收到了但没反应”
    let mut watch: Option<(&'static str, Instant, bool)> = None;
    let mut watch_frames: u64 = 0; // watch 开始时已绘制的帧数：用来看松手后游戏有没有画新画面
    let mut cheats = Cheats::default();
    let mut load_window = Instant::now();
    let mut busy = Duration::ZERO;
    // 玩游戏时每隔几秒扫一遍游戏内存里的韩文（补全「导出原文」，见 wipi_translate::memscan）
    let mut last_text_scan = Instant::now();

    while !stop.load(Ordering::SeqCst) {
        // 치트 작업은 일시정지 중에도 처리한다 (치트 화면은 일시정지 메뉴에서 연다).
        // 게스트 메모리가 없는 타이틀이면 작업을 버려 요청 쪽이 "미지원"을 받는다.
        run_cheat_jobs(emulator.as_mut(), &mut cheats, &cheat_rx);

        // 일시정지: tick을 멈춰 게임 세계를 얼린다 (RetroArch 등 에뮬 표준의 auto-pause).
        // 키 이벤트는 채널에 남아 재개 후 처리된다.
        if paused.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(50));
            load.store(0, Ordering::Relaxed);
            load_window = Instant::now();
            busy = Duration::ZERO;
            continue;
        }

        let tick_start = Instant::now();

        if cheats.has_frozen()
            && let Some(target) = cheat_target(emulator.as_mut())
        {
            cheats.apply(target);
        }

        // 코어의 panic(에뮬레이션 버그)이 스레드를 조용히 죽이면 앱은 "프리즈"로만
        // 보인다 — catch_unwind로 Runtime 에러로 승격해 호스트가 표시하게 한다.
        // panic 후엔 emulator를 다시 만지지 않고 곧장 break하므로 AssertUnwindSafe가 안전하다.
        let step = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            while let Ok(event) = key_rx.try_recv() {
                match event {
                    KeyEvent::Down(key) => {
                        // 上一次轻点还没来得及松开就又按了：先松开旧的，再按新的
                        if let Some(i) = pending_up.iter().position(|k| *k == key) {
                            pending_up.remove(i);
                            if pressed.remove(&key).is_some() {
                                emulator.handle_event(Event::Keyup(key));
                                tracing::info!("KEYLOG up {} -> game (re-pressed before release)", key_name(key));
                            }
                            down_at.remove(&key);
                        }
                        if let std::collections::hash_map::Entry::Vacant(e) = pressed.entry(key) {
                            emulator.handle_event(Event::Keydown(key));
                            tracing::info!("KEYLOG down {} -> game", key_name(key));
                            e.insert(Instant::now());
                            down_at.insert(key, Instant::now());
                        }
                    }
                    KeyEvent::Up(key) => {
                        if pressed.contains_key(&key) {
                            let held = down_at.get(&key).map(|t| t.elapsed()).unwrap_or(MIN_HOLD);
                            if held >= MIN_HOLD {
                                pressed.remove(&key);
                                down_at.remove(&key);
                                emulator.handle_event(Event::Keyup(key));
                                tracing::info!("KEYLOG up {} -> game (held {}ms)", key_name(key), held.as_millis());
                                watch = Some((key_name(key), Instant::now(), false));
                                watch_frames = platform.screen_capture().frame_count();
                            } else if !pending_up.contains(&key) {
                                tracing::info!("KEYLOG up {} deferred (held only {}ms)", key_name(key), held.as_millis());
                                pending_up.push(key); // 够时间了再松开
                            }
                        } else {
                            tracing::info!("KEYLOG up {} ignored (game never saw it pressed)", key_name(key));
                        }
                    }
                }
            }

            // 满了最短按住时间的待松开键，此刻松开
            pending_up.retain(|key| {
                let held = down_at.get(key).map(|t| t.elapsed()).unwrap_or(MIN_HOLD);
                if held >= MIN_HOLD {
                    pressed.remove(key);
                    down_at.remove(key);
                    emulator.handle_event(Event::Keyup(*key));
                    tracing::info!("KEYLOG up {} -> game (deferred release, held {}ms)", key_name(*key), held.as_millis());
                    watch = Some((key_name(*key), Instant::now(), false));
                    watch_frames = platform.screen_capture().frame_count();
                    false
                } else {
                    true
                }
            });

            let now = Instant::now();
            for (key, time) in pressed.iter_mut() {
                if pending_up.contains(key) {
                    continue; // 已经松手的轻点不再连发
                }
                if now.duration_since(*time).as_millis() > 100 {
                    emulator.handle_event(Event::Keyrepeat(*key));
                    *time = now;
                }
            }

            if platform.screen_capture().take_redraw_request() {
                emulator.handle_event(Event::Redraw);
                if let Some(w) = watch.as_mut() {
                    w.2 = true;
                }
            }
            if let Some((name, at, redrawn)) = watch {
                if redrawn {
                    tracing::info!("KEYLOG {} -> screen redrawn {}ms after release", name, at.elapsed().as_millis());
                    watch = None;
                } else if platform.screen_capture().frame_count() > watch_frames {
                    // 游戏没发重绘请求，但自己画了新画面（定时器动画/直接 flush）——不算“没反应”
                    tracing::info!("KEYLOG {} -> game repainted by itself {}ms after release (no redraw request)", name, at.elapsed().as_millis());
                    watch = None;
                } else if at.elapsed() > Duration::from_millis(400) {
                    tracing::info!("KEYLOG {} -> NO screen change within 400ms (no redraw request and no new frame)", name);
                    watch = None;
                }
            }

            emulator.tick()
        }));

        if matches!(step, Ok(Ok(_))) && last_text_scan.elapsed() >= TEXT_SCAN_EVERY {
            scan_text(emulator.as_mut());
            last_text_scan = Instant::now();
        }

        platform.screen_capture().set_speed_percent(platform.speed_percent());
        // 限帧时在 paint 里睡掉的时间不算忙碌时间
        let tick_time = tick_start.elapsed().saturating_sub(platform.screen_capture().take_throttled());
        if tick_time < IDLE_TICK {
            std::thread::sleep(IDLE_SLEEP);
        } else {
            busy += tick_time;
            // 降速时只放慢时钟不够：很多游戏不 sleep，全速连续绘制。把执行本身也按比例拉长
            let speed = platform.speed_percent();
            if speed < 100 && !platform.screen_capture().is_limited() {
                let extra = tick_time.mul_f64((100 - speed) as f64 / speed as f64);
                std::thread::sleep(extra.min(Duration::from_millis(100)));
            }
        }
        let window = load_window.elapsed();
        if window >= Duration::from_secs(1) {
            load.store((busy.as_micros() * 100 / window.as_micros().max(1)).min(100) as u32, Ordering::Relaxed);
            load_window = Instant::now();
            busy = Duration::ZERO;
        }

        match step {
            Ok(Ok(NextTick::Exited)) => {
                // 游戏自己退出：之后不能再 tick
                scan_text(emulator.as_mut());
                platform.request_exit();
                break;
            }
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                *lock_error(&error) = Some(SessionError {
                    kind: ErrorKind::Runtime,
                    message: e.to_string(),
                });
                break;
            }
            Err(payload) => {
                let message = panic_message(payload.as_ref());
                tracing::error!("emulator core panicked: {message}");
                *lock_error(&error) = Some(SessionError {
                    kind: ErrorKind::Runtime,
                    message: format!("core panic: {message}"),
                });
                break;
            }
        }
    }
    // 正常结束（不是崩溃）时最后再扫一遍：把这局最后载入的文案也收进来
    if stop.load(Ordering::SeqCst) {
        scan_text(emulator.as_mut());
    }
}

/// 扫描游戏内存里韩文的间隔
const TEXT_SCAN_EVERY: Duration = Duration::from_secs(8);

/// 把游戏内存里的韩文收进 `translate/scan.txt`（没在记录原文时什么都不做）。出任何问题都不影响游戏。
fn scan_text(emulator: &mut dyn Emulator) {
    if !wipi_translate::memscan::active() {
        return;
    }
    let started = Instant::now();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if emulator.java_heap().is_some() {
            emulator.java_heap().map_or(0, wipi_translate::memscan::scan_java)
        } else {
            emulator.memory().map_or(0, wipi_translate::memscan::scan_guest)
        }
    }));
    match result {
        Ok(0) => {}
        Ok(added) => tracing::info!("memscan: +{added} strings ({}ms)", started.elapsed().as_millis()),
        Err(payload) => tracing::warn!("memscan panicked: {}", panic_message(payload.as_ref())),
    }
}

/// 치트가 값을 찾는 곳: ARM 코어 타이틀의 게스트 메모리, 자바 VM 타이틀의 힙
fn cheat_target(emulator: &mut dyn Emulator) -> Option<Target<'_>> {
    if emulator.java_heap().is_some() {
        return emulator.java_heap().map(Target::Heap);
    }

    emulator.memory().map(Target::Memory)
}

fn run_cheat_jobs(emulator: &mut dyn Emulator, cheats: &mut Cheats, cheat_rx: &Receiver<CheatJob>) {
    while let Ok(job) = cheat_rx.try_recv() {
        if let Some(target) = cheat_target(emulator) {
            job(cheats, target);
        }
    }
}

/// 치트 작업을 에뮬레이터 스레드에서 실행하고 결과를 기다린다. 세션이 없거나 타이틀에 치트 대상이
/// 없으면 None. 검색은 수백 ms가 걸릴 수 있으니 UI 스레드에서 부르지 말 것.
fn with_cheats<R: Send + 'static>(job: impl FnOnce(&mut Cheats, Target) -> R + Send + 'static) -> Option<R> {
    // 기다리는 동안 SESSION을 잡고 있으면 UI 스레드의 프레임 폴링이 막힌다
    let cheat_tx = lock_session().as_ref()?.cheat_tx.clone();
    let (reply_tx, reply_rx) = channel();
    cheat_tx
        .send(Box::new(move |cheats, target| {
            let _ = reply_tx.send(job(cheats, target));
        }))
        .ok()?;

    reply_rx.recv().ok()
}

/// 실행 중인 타이틀이 치트를 지원하는지 (KTF·LGT는 게스트 메모리, SK-VM·J2ME는 자바 힙)
pub fn cheat_supported() -> bool {
    with_cheats(|_, _| ()).is_some()
}

/// 값 검색. `refine`이 false면 새 검색(`width` 1·2·4바이트, 0이면 자동), true면 직전 후보를 좁힌다.
/// 일치 수를 반환한다 — cheat::MAX_CANDIDATES를 넘으면 앞쪽 후보만 보관된 상태다.
pub fn cheat_search(value: u32, width: usize, refine: bool) -> Option<u64> {
    with_cheats(move |cheats, target| {
        if refine {
            cheats.refine(target, value)
        } else {
            cheats.search(target, value, width)
        }
    })
}

/// 검색 후보 앞쪽 `limit`개의 (주소, 폭, 현재 값)
pub fn cheat_results(limit: usize) -> Vec<(u32, usize, u32)> {
    with_cheats(move |cheats, target| cheats.results(target, limit)).unwrap_or_default()
}

pub fn cheat_read(address: u32, width: usize) -> Option<u32> {
    with_cheats(move |cheats, target| cheats.read(target, address, width)).flatten()
}

pub fn cheat_write(address: u32, width: usize, value: u32) -> bool {
    with_cheats(move |cheats, target| cheats.write(target, address, width, value)).unwrap_or(false)
}

/// 값을 쓰고 풀 때까지 고정한다 (매 tick 다시 씀)
pub fn cheat_freeze(address: u32, width: usize, value: u32) -> bool {
    with_cheats(move |cheats, target| cheats.freeze(target, address, width, value)).unwrap_or(false)
}

pub fn cheat_unfreeze(address: u32) {
    with_cheats(move |cheats, _| cheats.unfreeze(address));
}

/// 启用/更新/关闭外部预设作弊脚本（返回值: ok:... / off / miss:... / err:... / unsupported）
pub fn cheat_set_preset(id: String, script: String, enabled: bool) -> String {
    with_cheats(move |cheats, target| cheats.set_preset(target, &id, &script, enabled))
        .unwrap_or_else(|| "unsupported".to_string())
}

/// 单次执行预设作弊脚本
pub fn cheat_run_preset(script: String) -> String {
    with_cheats(move |cheats, target| cheats.run_preset_once(target, &script))
        .unwrap_or_else(|| "unsupported".to_string())
}

/// 关闭所有预设作弊
pub fn cheat_clear_presets() {
    with_cheats(|cheats, _| cheats.clear_presets());
}

/// Asks the scheduler to treat the emulator thread as the one the user is looking at. Without it
/// iOS is free to run the thread on an efficiency core, several times slower than a performance
/// core, and the interpreter has no headroom to give away.
fn raise_thread_priority() {
    #[cfg(target_vendor = "apple")]
    {
        const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
        }
        let result = unsafe { pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0) };
        if result != 0 {
            tracing::warn!("pthread_set_qos_class_self_np failed: {result}");
        }
    }
    #[cfg(target_os = "android")]
    {
        // The nice value Android gives its own display threads (THREAD_PRIORITY_DISPLAY). On Linux
        // `who` 0 with PRIO_PROCESS is the calling thread.
        const PRIO_PROCESS: i32 = 0;
        unsafe extern "C" {
            fn setpriority(which: i32, who: u32, priority: i32) -> i32;
        }
        if unsafe { setpriority(PRIO_PROCESS, 0, -4) } != 0 {
            tracing::warn!("setpriority failed");
        }
    }
}

/// 게임을 로드하고 에뮬레이터 스레드를 시작한다.
/// 단일 세션 앱이므로 이전 세션이 남아 있으면(호스트 정리 누락 등) 오류 대신 정리하고 시작한다.
pub fn start(
    filename: String,
    game_data: Vec<u8>,
    data_dir: PathBuf,
    soundfont_path: Option<PathBuf>,
    screen_mode: ScreenMode,
) -> anyhow::Result<()> {
    let mut session = lock_session();
    if let Some(mut stale) = session.take() {
        tracing::warn!("session already running - stopping stale session before start");
        stale.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = stale.thread.take() {
            let _ = thread.join();
        }
        stale.platform.shutdown_audio();
    }

    crate::aot_cache::set_dir(&data_dir);
    let platform = Arc::new(MobilePlatform::new(data_dir, crate::SCREEN_WIDTH, crate::SCREEN_HEIGHT, soundfont_path));
    let (key_tx, key_rx) = channel();
    let (cheat_tx, cheat_rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let load = Arc::new(AtomicU32::new(0));
    let error = Arc::new(Mutex::new(None));

    let thread = {
        let (platform, stop, paused, load, error) = (platform.clone(), stop.clone(), paused.clone(), load.clone(), error.clone());
        std::thread::Builder::new()
            .name("wie-emulator".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || emulator_thread(platform, filename, game_data, screen_mode, key_rx, cheat_rx, stop, paused, load, error))?
    };

    *session = Some(Session {
        key_tx,
        cheat_tx,
        stop,
        paused,
        load,
        platform,
        error,
        thread: Some(thread),
    });

    Ok(())
}

/// 에뮬레이션 일시정지/재개. 일시정지 중엔 tick이 멈춰 게임 세계가 얼어붙는다.
pub fn set_paused(paused: bool) {
    let session = lock_session();
    if let Some(session) = session.as_ref() {
        session.paused.store(paused, Ordering::SeqCst);
        session.platform.set_paused(paused);
    }
}

/// 볼륨 (0.0~1.0, 0이면 음소거) — PCM(효과음)/MIDI(배경음악) 분리, 호스트 사운드 설정용
pub fn set_volume(pcm: f32, midi: f32) {
    let session = lock_session();
    if let Some(session) = session.as_ref() {
        session.platform.set_volume(pcm, midi);
    }
}

/// 게임 속도 (퍼센트, 100 = 원래 속도). 게임이 보는 시계를 그 배율로 흘린다.
pub fn set_speed(percent: u32) {
    let session = lock_session();
    if let Some(session) = session.as_ref() {
        session.platform.set_speed(percent);
    }
}

/// 帧率上限（0 = 不限）
pub fn set_frame_limit(fps: u32) {
    let session = lock_session();
    if let Some(session) = session.as_ref() {
        session.platform.screen_capture().set_frame_limit(fps);
    }
}

/// 마지막 paint 이후 새 프레임이 있으면 반환한다.
pub fn take_frame() -> Option<CapturedFrame> {
    // 프레임 처리 동안 전역 SESSION 락을 쥐고 있지 않도록 Arc만 복제하고 바로 푼다
    let platform = lock_session().as_ref()?.platform.clone();
    platform.screen_capture().take_frame()
}

/// Frames the title has presented since the session started. The host shows the difference over
/// a second as the frame rate.
pub fn frame_count() -> u64 {
    let session = lock_session();
    session.as_ref().map_or(0, |s| s.platform.screen_capture().frame_count())
}

/// Share of the last second the emulator thread spent running the title, in percent.
pub fn cpu_load() -> u32 {
    let session = lock_session();
    session.as_ref().map_or(0, |s| s.load.load(Ordering::Relaxed))
}

/// 게임이 요청한 보류 중인 진동을 가져온다 (호스트가 실제 진동 하드웨어로 전달).
pub fn take_vibration() -> Option<VibrationRequest> {
    let session = lock_session();
    session.as_ref()?.platform.take_vibration()
}

/// 게임이 문자 입력을 요청했으면 입력 창에 처음 채울 문자열을 가져온다. 호스트는 입력 창을 띄우고
/// 결과를 `answer_text_input`으로 돌려줘야 한다.
pub fn take_text_input_request() -> Option<String> {
    let session = lock_session();
    session.as_ref()?.platform.take_text_input_request()
}

/// 입력 창의 결과를 게임에 돌려준다 (None = 취소).
pub fn answer_text_input(text: Option<String>) {
    let session = lock_session();
    if let Some(session) = session.as_ref() {
        session.platform.answer_text_input(text);
    }
}

/// 게임이 종료를 요청했는지 확인한다 (호스트가 세션을 정리하고 UI를 되돌린다).
pub fn take_exit_requested() -> bool {
    let session = lock_session();
    session.as_ref().is_some_and(|s| s.platform.take_exit_requested())
}

pub fn key_down(key: &str) {
    send_key(key, KeyEvent::Down)
}

pub fn key_up(key: &str) {
    send_key(key, KeyEvent::Up)
}

fn send_key(key: &str, make: fn(KeyCode) -> KeyEvent) {
    let Some(keycode) = parse_key(key) else {
        tracing::warn!("unknown key: {key}");
        return;
    };

    let session = lock_session();
    if let Some(session) = session.as_ref() {
        let _ = session.key_tx.send(make(keycode));
    } else {
        tracing::info!("KEYLOG {key} dropped: no running game session");
    }
}

/// 보류 중인 오류(종류+진단 원문)를 가져오고 지운다.
pub fn take_error() -> Option<SessionError> {
    let session = lock_session();
    session.as_ref().and_then(|s| lock_error(&s.error).take())
}

/// 에뮬레이터 스레드를 정지하고 세션을 정리한다.
pub fn stop() {
    let mut session = lock_session();
    if let Some(mut session) = session.take() {
        session.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = session.thread.take() {
            let _ = thread.join();
        }
        session.platform.shutdown_audio();
    }
}

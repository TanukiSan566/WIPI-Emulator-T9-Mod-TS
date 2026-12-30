//! JNI surface for the Android app (package com.parkjeongseop.wipi, class WipiNative).
//! 실제 세션 로직은 wipi_core::session에 있고 여기는 JNI 변환만 담당한다.

use std::path::PathBuf;

use std::sync::{Arc, OnceLock};

use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JByteArray, JClass, JIntArray, JObject, JObjectArray, JString, JValue},
    sys::{jboolean, jint, jlong, jlongArray, jstring},
};

use wipi_core::{ScreenMode, session};

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeStart(
    mut env: JNIEnv,
    _class: JClass,
    game_data: JByteArray,
    filename: JString,
    data_dir: JString,
    soundfont_path: JString,
    screen_mode: jint,
) -> jboolean {
    tracing::info!("mem: before game start {}", crate::memdiag::line());
    // panic 穿过 extern "system" 会直接 abort 整个进程（SIGABRT）：接住，当作启动失败，原因在日志里（panic 钩子已记录）
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> anyhow::Result<()> {
        let game_data = env.convert_byte_array(&game_data)?;
        let filename: String = env.get_string(&filename)?.into();
        let data_dir: String = env.get_string(&data_dir)?.into();
        let soundfont_path: String = env.get_string(&soundfont_path)?.into();
        let soundfont_path = (!soundfont_path.is_empty()).then(|| PathBuf::from(soundfont_path));

        session::start(
            filename,
            game_data,
            PathBuf::from(data_dir),
            soundfont_path,
            ScreenMode::from_raw(screen_mode as u32),
        )
    }))
    .unwrap_or_else(|_| Err(anyhow::anyhow!("panic inside nativeStart")));

    match result {
        Ok(()) => {
            tracing::info!("mem: game started {}", crate::memdiag::line());
            1
        }
        Err(e) => {
            tracing::error!("nativeStart failed: {e}");
            0
        }
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetLowMemory(_env: JNIEnv, _class: JClass, enabled: jboolean) {
    wipi_core::set_low_memory(enabled != 0);
}

/// Copies the latest frame into `out` as ARGB ints. Returns true when a new
/// frame was written. `out` must hold at least width*height ints (240*320).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeGetFrame(env: JNIEnv, _class: JClass, out: JIntArray) -> jboolean {
    let Some(frame) = session::take_frame() else {
        return 0;
    };

    // 프레임마다 Vec<i32>를 새로 만들지 않고 스레드별 버퍼를 재사용한다
    thread_local! {
        static ARGB: std::cell::RefCell<Vec<i32>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    ARGB.with(|buf| {
        let mut argb = buf.borrow_mut();
        argb.clear();
        argb.extend(frame.pixels.chunks_exact(4).map(|p| i32::from_be_bytes([0xff, p[0], p[1], p[2]])));
        match env.set_int_array_region(&out, 0, &argb) {
            Ok(()) => 1,
            Err(e) => {
                tracing::error!("nativeGetFrame: {e}");
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeKeyDown(mut env: JNIEnv, _class: JClass, key: JString) {
    if let Ok(key) = env.get_string(&key) {
        session::key_down(&String::from(key));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeKeyUp(mut env: JNIEnv, _class: JClass, key: JString) {
    if let Ok(key) = env.get_string(&key) {
        session::key_up(&String::from(key));
    }
}

/// 보류 중인 오류를 가져오고 지운다. 없으면 null.
/// `out_kind[0]`: 0=로드 실패(형식/손상), 1=실행 중 오류(호환성). 반환 문자열은 영어 진단 원문.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeGetError(
    env: JNIEnv,
    _class: JClass,
    out_kind: jni::objects::JIntArray,
) -> jstring {
    match session::take_error() {
        Some(error) => {
            let kind = match error.kind {
                session::ErrorKind::LoadFailed => 0,
                session::ErrorKind::Runtime => 1,
            };
            let _ = env.set_int_array_region(&out_kind, 0, &[kind]);
            env.new_string(error.message).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
        }
        None => std::ptr::null_mut(),
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeStop(_env: JNIEnv, _class: JClass) {
    // 同样不能让 panic 穿出 JNI 边界
    let result = std::panic::catch_unwind(|| {
        wipi_translate::stop();
        session::stop();
    });
    if result.is_err() {
        tracing::error!("panic inside nativeStop (caught)");
    }
    // 这一局的内存还给系统，别压到下一局上（同一进程连续玩很多局）
    crate::memdiag::purge();
    tracing::info!("mem: game stopped {}", crate::memdiag::line());
}

/// 게임이 요청한 보류 중인 진동을 폴링한다. 요청이 있었으면 true를 반환하고
/// `out`(길이 2 이상)에 [duration_ms, intensity(0~100)]를 채운다.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativePollVibrate(
    env: JNIEnv,
    _class: JClass,
    out: jni::objects::JLongArray,
) -> jboolean {
    let Some(request) = session::take_vibration() else {
        return 0;
    };

    let values = [request.duration_ms as i64, request.intensity as i64];
    match env.set_long_array_region(&out, 0, &values) {
        Ok(()) => 1,
        Err(e) => {
            tracing::error!("nativePollVibrate: {e}");
            0
        }
    }
}

/// 게임이 문자 입력을 요청했으면 입력 창에 처음 채울 문자열을, 아니면 null을 반환한다.
/// 결과는 `nativeAnswerTextInput`으로 돌려줘야 한다 (그때까지 요청한 게임 스레드가 기다린다).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativePollTextInput(env: JNIEnv, _class: JClass) -> jstring {
    match session::take_text_input_request() {
        Some(initial) => env.new_string(initial).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()),
        None => std::ptr::null_mut(),
    }
}

/// 입력 창의 결과 (null = 취소)
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeAnswerTextInput(mut env: JNIEnv, _class: JClass, text: JString) {
    let text = if text.is_null() {
        None
    } else {
        env.get_string(&text).ok().map(String::from)
    };
    session::answer_text_input(text);
}

/// 에뮬레이션 일시정지/재개 (백그라운드 auto-pause — tick 루프가 얼어붙음)
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetPaused(_env: JNIEnv, _class: JClass, paused: jboolean) {
    session::set_paused(paused != 0);
}

/// 볼륨 (0.0~1.0, 0이면 음소거) — PCM(효과음)/MIDI(배경음악) 분리, 호스트 사운드 설정
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetVolume(_env: JNIEnv, _class: JClass, pcm: f32, midi: f32) {
    session::set_volume(pcm, midi);
}

/// 게임 속도 (퍼센트, 100 = 원래 속도). 세션 시작 뒤에 호출.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetSpeed(_env: JNIEnv, _class: JClass, percent: jint) {
    session::set_speed(percent.max(0) as u32);
}

/// 帧率上限（0 = 不限）
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetFrameLimit(_env: JNIEnv, _class: JClass, fps: jint) {
    session::set_frame_limit(fps.max(0) as u32);
}

/// 游戏福利离线化（虚拟联网 / 增值服务总开关）
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetVnetEnabled(_env: JNIEnv, _class: JClass, enabled: jboolean) {
    session::set_vnet_enabled(enabled != 0);
}

// 메모리 치트 — ARM 코어로 도는 타이틀(KTF·LGT)만 지원. 모두 에뮬레이터 스레드의 응답을
// 기다리므로 메인 스레드가 아닌 곳에서 호출할 것. 주소·값은 u32 비트 패턴을 Int로 주고받는다.

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatSupported(_env: JNIEnv, _class: JClass) -> jboolean {
    session::cheat_supported() as jboolean
}

/// 값 검색 (refine이면 직전 후보 좁히기). 일치 수, 미지원이면 -1.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatSearch(
    _env: JNIEnv,
    _class: JClass,
    value: jint,
    width: jint,
    refine: jboolean,
) -> jlong {
    session::cheat_search(value as u32, width as usize, refine != 0).map_or(-1, |count| count as jlong)
}

/// 검색 후보 앞쪽 `limit`개. 후보마다 두 원소: (상위 32비트 = 주소, 하위 32비트 = 현재 값), 폭(바이트).
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatResults(env: JNIEnv, _class: JClass, limit: jint) -> jlongArray {
    let results: Vec<jlong> = session::cheat_results(limit.max(0) as usize)
        .into_iter()
        .flat_map(|(address, width, value)| [((address as jlong) << 32) | value as jlong, width as jlong])
        .collect();
    let array = env
        .new_long_array(results.len() as _)
        .and_then(|array| env.set_long_array_region(&array, 0, &results).map(|_| array));

    array.map_or(std::ptr::null_mut(), |array| array.into_raw())
}

/// 주소의 현재 값 (0..=u32::MAX), 읽을 수 없으면 -1
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatRead(_env: JNIEnv, _class: JClass, address: jint, width: jint) -> jlong {
    session::cheat_read(address as u32, width as usize).map_or(-1, |value| value as jlong)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatWrite(
    _env: JNIEnv,
    _class: JClass,
    address: jint,
    width: jint,
    value: jint,
) -> jboolean {
    session::cheat_write(address as u32, width as usize, value as u32) as jboolean
}

/// 값을 쓰고 nativeCheatUnfreeze까지 고정한다 (매 tick 다시 씀)
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatFreeze(
    _env: JNIEnv,
    _class: JClass,
    address: jint,
    width: jint,
    value: jint,
) -> jboolean {
    session::cheat_freeze(address as u32, width as usize, value as u32) as jboolean
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatUnfreeze(_env: JNIEnv, _class: JClass, address: jint) {
    session::cheat_unfreeze(address as u32);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatSetPreset<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    id: JString,
    script: JString,
    enabled: jboolean,
) -> JString<'a> {
    let id = jstr(&mut env, &id);
    let script = jstr(&mut env, &script);
    let msg = session::cheat_set_preset(id, script, enabled != 0);
    to_jstring(&mut env, &msg)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatRunPreset<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    script: JString,
) -> JString<'a> {
    let script = jstr(&mut env, &script);
    let msg = session::cheat_run_preset(script);
    to_jstring(&mut env, &msg)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCheatClearPresets(_env: JNIEnv, _class: JClass) {
    session::cheat_clear_presets();
}

/// Share of the last second the emulator thread spent running the game, 0..100.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeCpuLoad(_env: JNIEnv, _class: JClass) -> jni::sys::jint {
    session::cpu_load() as _
}

/// 게임이 종료를 요청했는지 폴링. true면 호스트가 nativeStop 후 라이브러리로 복귀.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativePollExit(_env: JNIEnv, _class: JClass) -> jboolean {
    session::take_exit_requested() as jboolean
}

/// 게임 패키지에서 표지 아이콘 PNG를 추출 (없으면 null)
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeGameIcon<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    game_data: JByteArray,
) -> jni::sys::jbyteArray {
    extract_blob(&mut env, game_data, |meta| meta.icon_png)
}

/// 게임 패키지에서 게임명 raw 바이트(EUC-KR)를 추출 (없으면 null)
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeGameName<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    game_data: JByteArray,
) -> jni::sys::jbyteArray {
    extract_blob(&mut env, game_data, |meta| meta.name_euckr)
}

/// 게임 패키지가 선언한 화면 크기 `(가로 << 16) | 세로`. 프레임(240×320)과 같거나 선언이 없으면 0 —
/// 호스트는 0이 아닐 때만 게임별 화면 크기 설정을 보여준다.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeGameScreen(env: JNIEnv, _class: JClass, game_data: JByteArray) -> jint {
    env.convert_byte_array(&game_data)
        .ok()
        .and_then(|buf| wipi_core::declared_screen(&buf))
        .map_or(0, |(width, height)| ((width << 16) | height) as jint)
}

fn extract_blob(env: &mut JNIEnv, game_data: JByteArray, pick: fn(wipi_core::GameMetadata) -> Option<Vec<u8>>) -> jni::sys::jbyteArray {
    let result = (|| -> anyhow::Result<Option<jni::sys::jbyteArray>> {
        let buf = env.convert_byte_array(&game_data)?;
        let Some(blob) = pick(wipi_core::extract_metadata(&buf)) else {
            return Ok(None);
        };
        Ok(Some(env.byte_array_from_slice(&blob)?.into_raw()))
    })();

    match result {
        Ok(Some(array)) => array,
        Ok(None) => std::ptr::null_mut(),
        Err(e) => {
            tracing::error!("extract_blob: {e}");
            std::ptr::null_mut()
        }
    }
}

/// Initializes logcat tracing and the ndk-context (required by cpal's AAudio
/// backend). Must be called once with the application Context before nativeStart.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeInit(mut env: JNIEnv, _class: JClass, context: JObject) {
    if let Ok(vm) = env.get_java_vm()
        && let Ok(context_ref) = env.new_global_ref(&context)
    {
        unsafe {
            ndk_context::initialize_android_context(vm.get_java_vm_pointer() as *mut _, context_ref.as_obj().as_raw() as *mut _);
        }
        // 앱 수명 내내 유효해야 하므로 의도적으로 릴리스하지 않음
        std::mem::forget(context_ref);
    }

    use tracing_subscriber::layer::SubscriberExt;
    // TRACE 전체를 logcat으로 보내면 에뮬레이션이 수십 배 느려짐 — INFO 이상만
    let subscriber = tracing_subscriber::registry()
        .with(tracing_subscriber::EnvFilter::new("info"))
        .with({
            use tracing_subscriber::Layer;
            let throttle = crate::log_throttle::Throttle::default();
            paranoid_android::layer("wie").with_filter(tracing_subscriber::filter::dynamic_filter_fn(move |meta, _| throttle.allow(meta)))
        });
    let _ = tracing::subscriber::set_global_default(subscriber);

    std::panic::set_hook(Box::new(|info| {
        tracing::error!("panic: {info}");
    }));

    register_mlkit(&mut env);
}

// ── 번역 ──────────────────────────────────────────────────────────────

static TRANSLATE_FONT: &[u8] = include_bytes!("../../assets/fusion-pixel-zh_hans.ttf");

fn jstr(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

fn to_jstring<'a>(env: &mut JNIEnv<'a>, s: &str) -> JString<'a> {
    env.new_string(s).unwrap_or_default()
}

// ── 기기 안 번역 (Kotlin 브리지 → Google ML Kit / 로컬 Hy-MT 모델) ───────────────────

/// 브리지 클래스 전역 참조. 번역 스레드는 Rust가 만든 스레드라 `FindClass`로 앱 클래스를 못 찾으므로,
/// 앱 스레드(nativeInit 등)에서 미리 찾아 전역 참조로 쥐고 있어야 한다.
static MLKIT_BRIDGE: OnceLock<GlobalRef> = OnceLock::new();
static LOCAL_BRIDGE: OnceLock<GlobalRef> = OnceLock::new();

/// 두 브리지(`MlKitBridge`, `LocalMtBridge`)를 번역 엔진으로 등록한다. 여러 번 불러도 한 번만 등록된다.
fn register_mlkit(env: &mut JNIEnv) {
    register_bridge(env, "com/parkjeongseop/wipi/MlKitBridge", &MLKIT_BRIDGE, |vm| {
        let f: Arc<wipi_translate::NativeFn> = Arc::new(move |texts: &[String], target: &str| call_bridge(&vm, &MLKIT_BRIDGE, "mlkit", texts, target));
        wipi_translate::set_native_translator(Some(f));
    });
    register_bridge(env, "com/parkjeongseop/wipi/LocalMtBridge", &LOCAL_BRIDGE, |vm| {
        let f: Arc<wipi_translate::NativeFn> = Arc::new(move |texts: &[String], target: &str| call_bridge(&vm, &LOCAL_BRIDGE, "local", texts, target));
        wipi_translate::set_local_translator(Some(f));
    });
}

/// 클래스가 없거나(예: R8이 제거) 실패하면 조용히 건너뛴다 — 그러면 다른 엔진만 쓴다.
fn register_bridge(env: &mut JNIEnv, class_name: &str, slot: &'static OnceLock<GlobalRef>, install: impl FnOnce(Arc<JavaVM>)) {
    if slot.get().is_some() {
        return;
    }
    let Ok(vm) = env.get_java_vm() else { return };
    let class = match env.find_class(class_name) {
        Ok(c) => c,
        Err(e) => {
            let _ = env.exception_clear();
            tracing::warn!("{class_name} not found, that on-device engine is disabled: {e}");
            return;
        }
    };
    let Ok(global) = env.new_global_ref(&class) else { return };
    if slot.set(global).is_err() {
        return;
    }
    install(Arc::new(vm));
}

/// 번역 스레드에서 부른다: JVM에 붙어서 `<Bridge>.translate(String[], String): String[]?`를 호출.
/// Kotlin이 null을 돌려주면(언어 팩/모델 준비 중·미지원) `Err` — 스케줄러가 다음 엔진으로 넘어간다.
fn call_bridge(vm: &JavaVM, slot: &OnceLock<GlobalRef>, tag: &str, texts: &[String], target: &str) -> anyhow::Result<Vec<String>> {
    let class = slot.get().ok_or_else(|| anyhow::anyhow!("{tag}: bridge not registered"))?;
    let mut env = vm.attach_current_thread()?;
    let result = (|| -> anyhow::Result<Vec<String>> {
        // SAFETY: `class`(전역 참조)가 이 함수 동안 살아 있고, 다른 곳에서 해제하지 않는다.
        let jclass = unsafe { JClass::from_raw(class.as_obj().as_raw() as jni::sys::jclass) };
        let arr = env.new_object_array(texts.len() as jint, "java/lang/String", JObject::null())?;
        for (i, t) in texts.iter().enumerate() {
            let js = env.new_string(t)?;
            env.set_object_array_element(&arr, i as jint, &js)?;
            env.delete_local_ref(js)?;
        }
        let jtarget = env.new_string(target)?;
        let ret = env.call_static_method(
            &jclass,
            "translate",
            "([Ljava/lang/String;Ljava/lang/String;)[Ljava/lang/String;",
            &[JValue::Object(&arr), JValue::Object(&jtarget)],
        )?;
        let obj = ret.l()?;
        if obj.is_null() {
            anyhow::bail!("{tag}: model/language pack not ready or unsupported language");
        }
        let out_arr = JObjectArray::from(obj);
        let n = env.get_array_length(&out_arr)?;
        let mut out = Vec::with_capacity(n as usize);
        for i in 0..n {
            let e = env.get_object_array_element(&out_arr, i)?;
            let s: String = env.get_string(&JString::from(e))?.into();
            out.push(s);
        }
        Ok(out)
    })();
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
        anyhow::bail!("{tag}: java exception");
    }
    result
}

/// 게임 시작 직후 부른다. cfg_json은 wipi_translate::Config JSON. 실패하면 번역 없이 게임만 돌린다.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateStart(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    cfg_json: JString,
) -> jboolean {
    register_mlkit(&mut env);
    let data_dir = jstr(&mut env, &data_dir);
    let cfg_json = jstr(&mut env, &cfg_json);
    let result = wie_backend::canvas::Font::try_from_static(TRANSLATE_FONT)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .and_then(|font| wipi_translate::start(std::path::Path::new(&data_dir), &cfg_json, font));
    match result {
        Ok(()) => 1,
        Err(e) => {
            tracing::error!("translate start failed: {e}");
            0
        }
    }
}

/// 게임의 원문 파일을 현재 설정(기계 번역 또는 AI)으로 통째 번역. 블로킹 — 백그라운드 스레드에서 부를 것.
/// 반환: "ok:<새로 번역한 수>" 또는 "error:<메시지>"
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateSource<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    cfg_json: JString,
) -> JString<'a> {
    register_mlkit(&mut env);
    let (d, c) = (jstr(&mut env, &data_dir), jstr(&mut env, &cfg_json));
    let msg = match wipi_translate::run_translate_source(std::path::Path::new(&d), &c) {
        Ok(n) => format!("ok:{n}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// [done, total] — 통째 번역 진행률
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateProgress(env: JNIEnv, _class: JClass) -> jni::sys::jlongArray {
    let (done, total) = wipi_translate::job_progress();
    let arr = env.new_long_array(2).unwrap();
    let _ = env.set_long_array_region(&arr, 0, &[done as i64, total as i64]);
    arr.into_raw()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateCancel(_env: JNIEnv, _class: JClass) {
    wipi_translate::job_cancel();
}

/// [기록된 원문 수, 번역된 수]
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateStats(
    mut env: JNIEnv,
    _class: JClass,
    data_dir: JString,
    target: JString,
) -> jni::sys::jlongArray {
    let (d, t) = (jstr(&mut env, &data_dir), jstr(&mut env, &target));
    let (total, done) = wipi_translate::stats(std::path::Path::new(&d), &t);
    let arr = env.new_long_array(2).unwrap();
    let _ = env.set_long_array_region(&arr, 0, &[total as i64, done as i64]);
    arr.into_raw()
}

/// 在线翻译连续失败时返回引擎名（取走一次就清掉），否则 null
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativePollEngineTrouble(env: JNIEnv, _class: JClass) -> jni::sys::jstring {
    match wipi_translate::trouble::take().and_then(|e| env.new_string(e).ok()) {
        Some(s) => s.into_raw(),
        None => std::ptr::null_mut(),
    }
}

/// 번역 저장소를 `translated.<언어>.txt`로 내보낸다. 반환 "ok:<번역된 줄>/<전체 줄>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateExport<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    target: JString,
) -> JString<'a> {
    let (d, t) = (jstr(&mut env, &data_dir), jstr(&mut env, &target));
    let msg = match wipi_translate::offline::export_translated(std::path::Path::new(&d), &t) {
        Ok((done, total)) => format!("ok:{done}/{total}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// 번역 진단 보고서(게임 중이거나 방금 끝난 판): 译文库条目数、游戏画出的文字是否命中。호스트가 로그에 붙인다.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateDiag<'a>(mut env: JNIEnv<'a>, _class: JClass) -> JString<'a> {
    let msg = wipi_translate::diag_report();
    to_jstring(&mut env, &msg)
}

/// 音频诊断报告（最后一局的）：输出流配置、流错误、游戏放过的序列、渲染速度和电平。호스트가 로그에 붙인다.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeAudioDiag<'a>(mut env: JNIEnv<'a>, _class: JClass) -> JString<'a> {
    let msg = wipi_core::platform::audio_diag();
    to_jstring(&mut env, &msg)
}

/// 「测试声音」：不经过游戏，直接用同一条输出通路放三声哔（后台播放，立即返回 "started"）
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTestSound<'a>(mut env: JNIEnv<'a>, _class: JClass) -> JString<'a> {
    let msg = wipi_core::platform::audio_test_tone();
    to_jstring(&mut env, &msg)
}

/// 「导出翻译（排错）」：译文库当前状态 + 可疑条目 + 最近一局的翻译诊断 → 文本文件。반환 "ok:<译文库条数>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeExportDebug<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    target: JString,
    out_path: JString,
) -> JString<'a> {
    let (d, t, o) = (jstr(&mut env, &data_dir), jstr(&mut env, &target), jstr(&mut env, &out_path));
    let msg = match wipi_translate::debug::export_debug(std::path::Path::new(&d), &t, std::path::Path::new(&o), &wipi_translate::diag_report()) {
        Ok(n) => format!("ok:{n}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// 「导出翻译」：与「导出原文」同编号的 `0.0001=译文` 文件（没译文的行留空，可直接用「导入翻译」导回）。
/// 返回 "ok:<有译文的行数>/<编号行总数>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeExportTranslations<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    target: JString,
    out_path: JString,
) -> JString<'a> {
    let (d, t, o) = (jstr(&mut env, &data_dir), jstr(&mut env, &target), jstr(&mut env, &out_path));
    let msg = match wipi_translate::export::export_translations(std::path::Path::new(&d), &t, std::path::Path::new(&o)) {
        Ok((done, total)) => format!("ok:{done}/{total}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// 외부에서 번역한 `translated.<언어>.txt`(원문과 줄 번호 동일)를 가져온다. 반환 "ok:<바뀐 줄>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateImport<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    target: JString,
) -> JString<'a> {
    let (d, t) = (jstr(&mut env, &data_dir), jstr(&mut env, &target));
    let msg = match wipi_translate::offline::import_translated(std::path::Path::new(&d), &t) {
        Ok(n) => format!("ok:{n}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// 번역 저장소 삭제(모든 언어). 원문 기록(source.txt)은 남긴다.
/// 导出带编号的原文（含从游戏包扫描到的韩文）。返回 "ok:<条数>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeExportNumbered<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    game_path: JString,
    out_path: JString,
) -> JString<'a> {
    let (d, g, o) = (jstr(&mut env, &data_dir), jstr(&mut env, &game_path), jstr(&mut env, &out_path));
    let result = std::fs::read(g)
        .map_err(anyhow::Error::from)
        .and_then(|game| wipi_translate::export::export_numbered(std::path::Path::new(&d), &game, std::path::Path::new(&o)));
    let msg = match result {
        Ok(n) => format!("ok:{n}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeRenumber<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    game_path: JString,
    out_path: JString,
) -> JString<'a> {
    let (d, g, o) = (jstr(&mut env, &data_dir), jstr(&mut env, &game_path), jstr(&mut env, &out_path));
    let result = std::fs::read(g)
        .map_err(anyhow::Error::from)
        .and_then(|game| wipi_translate::export::renumber(std::path::Path::new(&d), &game, std::path::Path::new(&o)));
    let msg = match result {
        Ok(n) => format!("ok:{n}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

/// 导入带编号的译文。返回 "ok:<写入>/<认出>" | "error:..."
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeImportNumbered<'a>(
    mut env: JNIEnv<'a>,
    _class: JClass,
    data_dir: JString,
    target: JString,
    in_path: JString,
) -> JString<'a> {
    let (d, t, p) = (jstr(&mut env, &data_dir), jstr(&mut env, &target), jstr(&mut env, &in_path));
    let msg = match wipi_translate::export::import_numbered(std::path::Path::new(&d), &t, std::path::Path::new(&p)) {
        Ok((changed, matched)) => format!("ok:{changed}/{matched}"),
        Err(e) => format!("error:{e}"),
    };
    to_jstring(&mut env, &msg)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeTranslateClear(mut env: JNIEnv, _class: JClass, data_dir: JString) -> jint {
    let d = jstr(&mut env, &data_dir);
    wipi_translate::clear_cache_keep_source(std::path::Path::new(&d)) as jint
}

/// 设置本次启动游戏用的专属规则（Game_translate_profile 里的 _Code.txt 内容，空串 = 不启用）。要在启动游戏前调用。
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_parkjeongseop_wipi_WipiNative_nativeSetGameProfile(mut env: JNIEnv, _class: JClass, text: JString) {
    *wie_backend::canvas::GAME_PROFILE.lock() = jstr(&mut env, &text);
}

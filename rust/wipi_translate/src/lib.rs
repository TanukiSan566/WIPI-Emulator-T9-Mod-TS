//! WIPI 에뮬레이터 번역 기능.
//!
//! - 기계 번역(google·mlkit(기기 안)·local(기기 안 Hy-MT 모델)·deepl·baidu·youdao)과 AI 번역(OpenAI·DeepSeek·OpenAI 호환)은 별개 기능
//! - 게임별 데이터 폴더의 `translate/`: `source.txt`(원문), `<언어>.jsonl`(번역 저장소),
//!   `translated.<언어>.txt`(원문과 줄 번호가 같은 번역 파일)

pub mod cache;
pub mod codes;
mod common;
pub mod config;
pub mod debug;
pub mod diag;
pub mod engine;
pub mod export;
pub mod packed;
pub mod hook;
mod javatext;
pub mod scripted;
pub mod lang;
pub mod lines;
pub mod memscan;
pub mod offline;
pub mod script;
pub mod pieces;
pub mod record;
pub mod review;
pub mod run;
pub mod scan;
pub mod service;
pub mod tidy;
pub mod trouble;

use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use anyhow::Result;
use wie_backend::canvas::{Font, set_text_hook};

pub use config::Config;
pub use engine::{NativeFn, local_available, native_available, set_local_translator, set_native_translator};
pub use offline::Progress;

use hook::TranslateHook;
use record::Recorder;
use service::Service;

static ACTIVE: Mutex<Option<(Arc<Service>, Arc<TranslateHook>)>> = Mutex::new(None);
/// 上一局结束时的诊断报告（`stop()` 之后 Kotlin 还能取到）
static LAST_DIAG: Mutex<String> = Mutex::new(String::new());

/// 当前这一局（或刚结束那一局）的翻译诊断报告
pub fn diag_report() -> String {
    if let Some((_, hook)) = ACTIVE.lock().unwrap().as_ref() {
        return hook.diag_report();
    }
    LAST_DIAG.lock().unwrap().clone()
}

/// 게임 시작 때 부른다.
/// - 실시간 번역을 꺼도 `translate/<언어>.jsonl`에 이미 있는 번역(직접 가져온 번역·이전에 번역된 것)은 그대로 쓴다.
///   꺼지는 것은 "새 번역 요청"뿐이다 (엔진·백그라운드 작업자를 만들지 않으니 네트워크·모델도 쓰지 않는다).
/// - `record_source`가 켜져 있으면 원문도 계속 기록한다.
/// - 번역 꺼짐 + 기록 꺼짐 + 저장된 번역 없음이면 훅을 달지 않는다.
pub fn start(data_dir: &Path, cfg_json: &str, font: Font) -> Result<()> {
    trouble::succeeded(); // 上一个游戏的失败记录不带过来
    stop();
    let cfg = Config::from_json(cfg_json)?;
    wie_backend::canvas::GAME_TEXT_ENABLED.store(cfg.game_text, std::sync::atomic::Ordering::Relaxed);
    let cache = cache::Cache::open(data_dir, &cfg.target);
    if !cfg.enabled && !cfg.record_source && cache.is_empty() {
        return Ok(());
    }
    let engines = if cfg.enabled { Service::engines_for(&cfg) } else { Vec::new() };
    javatext::install();
    let svc = Service::new(cfg.clone(), cache, engines);
    if cfg.enabled {
        svc.spawn_workers();
        if svc.has_online() {
            let todo: Vec<String> = record::read_source(data_dir)
                .into_iter()
                .filter(|s| lang::needs_translation(s, &cfg.target, cfg.translate_latin) && !svc.cache.contains(s))
                .collect();
            if !todo.is_empty() {
                let svc = svc.clone();
                let _ = std::thread::Builder::new().name("translate-backlog".into()).spawn(move || svc.translate_backlog(todo));
            }
        }
    }
    let rec = cfg.record_source.then(|| Recorder::open(data_dir));
    // 记录原文时也扫游戏内存里的韩文（见 memscan），让「导出原文」不只限于画出来过的
    if cfg.record_source {
        memscan::begin(data_dir);
    }
    let hook = Arc::new(TranslateHook::new(svc.clone(), rec, font));
    set_text_hook(Some(hook.clone()));
    *ACTIVE.lock().unwrap() = Some((svc, hook));
    Ok(())
}

/// 게임 종료 때 부른다: 훅을 떼고 보류 중인 원문을 저장한다.
pub fn stop() {
    jvm::set_call_hook(None);
    set_text_hook(None);
    memscan::end();
    if let Some((svc, hook)) = ACTIVE.lock().unwrap().take() {
        *LAST_DIAG.lock().unwrap() = hook.diag_report();
        svc.shutdown();
        if let Some(r) = hook.recorder() {
            r.flush();
        }
    }
}

/// (기록된 원문 수, 번역된 수) — 설정 화면 표시용
pub fn stats(data_dir: &Path, target: &str) -> (usize, usize) {
    let source = record::read_source(data_dir);
    let cache = cache::Cache::open(data_dir, target);
    (source.len(), source.iter().filter(|s| cache.contains(s)).count())
}

static JOB_DONE: AtomicUsize = AtomicUsize::new(0);
static JOB_TOTAL: AtomicUsize = AtomicUsize::new(0);
static JOB_CANCEL: AtomicBool = AtomicBool::new(false);

/// 원문 파일(`source.txt`) 통째 번역 (게임 밖에서). 오래 걸리므로 백그라운드 스레드에서 부른다.
/// 진행 상황은 [`job_progress`], 중단은 [`job_cancel`].
pub fn run_translate_source(data_dir: &Path, cfg_json: &str) -> Result<usize> {
    let cfg = Config::from_json(cfg_json)?;
    JOB_DONE.store(0, Ordering::SeqCst);
    JOB_TOTAL.store(0, Ordering::SeqCst);
    JOB_CANCEL.store(false, Ordering::SeqCst);
    offline::translate_source(data_dir, &cfg, |p| {
        JOB_DONE.store(p.done, Ordering::SeqCst);
        JOB_TOTAL.store(p.total, Ordering::SeqCst);
        !JOB_CANCEL.load(Ordering::SeqCst)
    })
}

pub fn job_progress() -> (usize, usize) {
    (JOB_DONE.load(Ordering::SeqCst), JOB_TOTAL.load(Ordering::SeqCst))
}

pub fn job_cancel() {
    JOB_CANCEL.store(true, Ordering::SeqCst);
}

/// 번역 저장소만 지운다 (원문 기록은 유지). 지운 파일 수.
pub fn clear_cache_keep_source(data_dir: &Path) -> usize {
    cache::clear_all(data_dir)
}

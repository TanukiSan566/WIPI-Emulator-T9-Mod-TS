//! 번역 서비스: 엔진 순서(주 엔진 → 키 없는 대체 엔진), 백그라운드 작업자, 대기 처리, 연속 실패 차단.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Result, bail};

use crate::{
    cache::Cache,
    config::Config,
    engine::{self, Engine},
};

const WORKERS: usize = 3;
const BATCH_ITEMS: usize = 8;
const BATCH_CHARS: usize = 1200;
const FAIL_BACKOFF: Duration = Duration::from_secs(30);
const ENGINE_COOLDOWN: Duration = Duration::from_secs(60);
const BREAKER_THRESHOLD: u32 = 3;

struct Slot {
    done: Mutex<bool>,
    cv: Condvar,
}

#[derive(Default)]
struct Breaker {
    fails: u32,
    open_until: Option<Instant>,
}

pub struct Service {
    pub cfg: Config,
    pub cache: Cache,
    engines: Vec<(Box<dyn Engine>, Mutex<Option<Instant>>)>,
    /// 每个引擎最近一次失败的时间：失败后一段时间内先跳过它，避免每一批都先等一次必然失败的请求
    engine_down: Mutex<HashMap<&'static str, Instant>>,
    pending: Mutex<HashMap<String, Arc<Slot>>>,
    queue: Mutex<VecDeque<String>>,
    queue_cv: Condvar,
    failed: Mutex<HashMap<String, Instant>>,
    breaker: Mutex<Breaker>,
    shutdown: AtomicBool,
}

fn min_interval(engine: &str) -> Duration {
    match engine {
        "baidu" => Duration::from_millis(1100),
        // 谷歌免 Key 接口请求太密会 429：两次请求之间至少隔一点时间
        "google" => Duration::from_millis(350),
        "deepl_free" => Duration::from_millis(800),
        _ => Duration::ZERO,
    }
}

impl Service {
    /// 설정에서 엔진 목록을 만든다: 주 엔진 먼저, `fallback`이면 키 없는 엔진을 뒤에 붙인다.
    pub fn engines_for(cfg: &Config) -> Vec<Box<dyn Engine>> {
        // AI 번역과 기계 번역은 별개 기능: 선택한 쪽이 주 엔진, 실패 시에만 키 없는 기계 번역으로 넘어간다
        let mut names = vec![if cfg.use_ai() { "ai" } else { cfg.engine.as_str() }];
        if cfg.fallback {
            // DeepL 非官方接口不放进自动备用：它会把“请更新版本”之类的提示当成译文返回
            for n in ["google", "microsoft"] {
                if !names.contains(&n) {
                    names.push(n);
                }
            }
        }
        names.into_iter().filter_map(|n| engine::build(n, cfg)).collect()
    }

    pub fn new(cfg: Config, cache: Cache, engines: Vec<Box<dyn Engine>>) -> Arc<Self> {
        Arc::new(Self {
            cfg,
            cache,
            engines: engines.into_iter().map(|e| (e, Mutex::new(None))).collect(),
            engine_down: Mutex::new(HashMap::new()),
            pending: Mutex::new(HashMap::new()),
            queue: Mutex::new(VecDeque::new()),
            queue_cv: Condvar::new(),
            failed: Mutex::new(HashMap::new()),
            breaker: Mutex::new(Breaker::default()),
            shutdown: AtomicBool::new(false),
        })
    }

    /// 백그라운드 작업자를 띄운다 (게임 중 실시간 번역용). 프리스캔만 할 땐 필요 없다.
    pub fn spawn_workers(self: &Arc<Self>) {
        for i in 0..WORKERS {
            let svc = self.clone();
            let _ = std::thread::Builder::new().name(format!("translate-{i}")).spawn(move || svc.worker_loop());
        }
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.queue_cv.notify_all();
    }

    /// 한 묶음을 번역한다. 엔진을 차례로 시도하고 처음 성공한 결과를 돌려준다.
    pub fn translate_many(&self, texts: &[String]) -> Result<Vec<String>> {
        let mut last_err = None;
        let last_index = self.engines.len().saturating_sub(1);
        for (i, (engine, last_call)) in self.engines.iter().enumerate() {
            // 刚失败过的引擎先跳过（最后一个引擎不跳过，保证总有一个可试）
            if i < last_index
                && self.engine_down.lock().unwrap().get(engine.name()).is_some_and(|t| t.elapsed() < ENGINE_COOLDOWN)
            {
                continue;
            }
            let wait = {
                let mut last = last_call.lock().unwrap();
                let wait = last.map(|t| min_interval(engine.name()).saturating_sub(t.elapsed())).unwrap_or_default();
                *last = Some(Instant::now() + wait);
                wait
            };
            if !wait.is_zero() {
                std::thread::sleep(wait);
            }
            match engine.translate(texts, &self.cfg.target) {
                Ok(out) if out.len() == texts.len() && out.iter().zip(texts).any(|(t, o)| crate::cache::is_junk(o, t)) => {
                    tracing::warn!("translate engine {} returned an error page/notice instead of a translation", engine.name());
                    self.engine_down.lock().unwrap().insert(engine.name(), Instant::now());
                    last_err = Some(anyhow::anyhow!("{}: junk result", engine.name()));
                }
                Ok(out) if out.len() == texts.len() => {
                    self.engine_down.lock().unwrap().remove(engine.name());
                    return Ok(out.into_iter().zip(texts).map(|(t, original)| if t.trim().is_empty() { original.clone() } else { t }).collect());
                }
                Ok(_) => last_err = Some(anyhow::anyhow!("{}: result count mismatch", engine.name())),
                Err(e) => {
                    tracing::warn!("translate engine {} failed: {e}", engine.name());
                    self.engine_down.lock().unwrap().insert(engine.name(), Instant::now());
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => bail!("no translation engine available"),
        }
    }

    fn breaker_open(&self) -> bool {
        let b = self.breaker.lock().unwrap();
        b.open_until.is_some_and(|t| Instant::now() < t)
    }

    fn record(&self, ok: bool) {
        let mut b = self.breaker.lock().unwrap();
        if ok {
            b.fails = 0;
            b.open_until = None;
        } else {
            b.fails += 1;
            if b.fails >= BREAKER_THRESHOLD {
                b.open_until = Some(Instant::now() + FAIL_BACKOFF);
                tracing::warn!("translation engines keep failing - pausing live translation for {FAIL_BACKOFF:?}");
            }
        }
    }

    /// 게임 스레드에서 부른다: 번역을 요청하고, `wait_on_miss`면 최대 `wait_ms`까지 기다린다.
    pub fn request(&self, text: &str) -> Option<String> {
        if let Some(t) = self.cache.get(text) {
            return Some(t);
        }
        if self.shutdown.load(Ordering::SeqCst) || self.breaker_open() {
            return None;
        }
        if self.failed.lock().unwrap().get(text).is_some_and(|t| t.elapsed() < FAIL_BACKOFF) {
            return None;
        }
        let slot = {
            let mut pending = self.pending.lock().unwrap();
            match pending.get(text) {
                Some(s) => s.clone(),
                None => {
                    let s = Arc::new(Slot { done: Mutex::new(false), cv: Condvar::new() });
                    pending.insert(text.to_string(), s.clone());
                    self.queue.lock().unwrap().push_back(text.to_string());
                    self.queue_cv.notify_one();
                    s
                }
            }
        };
        if !self.cfg.wait_on_miss {
            return None;
        }
        let guard = slot.done.lock().unwrap();
        let (_guard, _) = slot.cv.wait_timeout_while(guard, Duration::from_millis(self.cfg.wait_ms), |done| !*done).unwrap();
        self.cache.get(text)
    }

    /// 这句现在翻不了（引擎连续失败、刚失败过、已关闭）——此时只能显示原文
    pub fn unavailable(&self, text: &str) -> bool {
        self.shutdown.load(Ordering::SeqCst)
            || self.breaker_open()
            || self.failed.lock().unwrap().get(text).is_some_and(|t| t.elapsed() < FAIL_BACKOFF)
    }

    fn finish(&self, text: &str) {
        if let Some(slot) = self.pending.lock().unwrap().remove(text) {
            *slot.done.lock().unwrap() = true;
            slot.cv.notify_all();
        }
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            let batch = {
                let mut q = self.queue.lock().unwrap();
                while q.is_empty() {
                    if self.shutdown.load(Ordering::SeqCst) {
                        return;
                    }
                    q = self.queue_cv.wait(q).unwrap();
                }
                let mut batch = Vec::new();
                let mut chars = 0;
                while let Some(front) = q.front() {
                    if !batch.is_empty() && (batch.len() >= BATCH_ITEMS || chars + front.chars().count() > BATCH_CHARS) {
                        break;
                    }
                    chars += front.chars().count();
                    batch.push(q.pop_front().unwrap());
                }
                batch
            };
            match self.translate_many(&batch) {
                Ok(out) => {
                    self.record(true);
                    for (original, translated) in batch.iter().zip(out) {
                        self.cache.put(original, &translated);
                        self.finish(original);
                    }
                }
                Err(e) => {
                    tracing::warn!("translation batch failed: {e}");
                    self.record(false);
                    let mut failed = self.failed.lock().unwrap();
                    for original in &batch {
                        failed.insert(original.clone(), Instant::now());
                    }
                    drop(failed);
                    for original in &batch {
                        self.finish(original);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use std::sync::atomic::AtomicUsize;

    use super::*;

    pub struct Fake {
        pub calls: Arc<AtomicUsize>,
        pub fail: bool,
        pub delay_ms: u64,
    }

    impl Engine for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        fn translate(&self, texts: &[String], _target: &str) -> Result<Vec<String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(self.delay_ms));
            if self.fail {
                bail!("boom");
            }
            Ok(texts.iter().map(|t| format!("译:{t}")).collect())
        }
    }

    pub fn tmp_cache(name: &str, target: &str) -> (Cache, std::path::PathBuf) {
        let p = std::env::temp_dir().join(format!("wipi_svc_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        (Cache::open(&p, target), p)
    }

    fn service(name: &str, fail: bool, delay_ms: u64, cfg: Config) -> (Arc<Service>, Arc<AtomicUsize>, std::path::PathBuf) {
        let (cache, dir) = tmp_cache(name, &cfg.target);
        let calls = Arc::new(AtomicUsize::new(0));
        let svc = Service::new(cfg, cache, vec![Box::new(Fake { calls: calls.clone(), fail, delay_ms })]);
        svc.spawn_workers();
        (svc, calls, dir)
    }

    #[test]
    fn miss_waits_then_hits_cache() {
        let (svc, calls, dir) = service("wait", false, 30, Config { wait_on_miss: true, ..Config::default() });
        assert_eq!(svc.request("게임").as_deref(), Some("译:게임"));
        assert_eq!(svc.request("게임").as_deref(), Some("译:게임"));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        svc.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn timeout_returns_none_but_result_arrives_later() {
        let cfg = Config { wait_ms: 20, wait_on_miss: true, ..Config::default() };
        let (svc, _calls, dir) = service("timeout", false, 200, cfg);
        assert_eq!(svc.request("느림"), None);
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(svc.request("느림").as_deref(), Some("译:느림"));
        svc.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn failing_engine_returns_none_and_is_not_retried_immediately() {
        let (svc, calls, dir) = service("fail", true, 0, Config { wait_on_miss: true, ..Config::default() });
        assert_eq!(svc.request("실패"), None);
        assert_eq!(svc.request("실패"), None);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        svc.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }
}

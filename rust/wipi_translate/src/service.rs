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
/// 联网引擎遇到网络错误时，等这么久再试一次，之后才换本地引擎
const ONLINE_RETRY: Duration = Duration::from_secs(2);
const FAIL_BACKOFF: Duration = Duration::from_secs(30);
/// 一般失败（断网、404 等）后，这个引擎先歇一会儿
const ENGINE_COOLDOWN: Duration = Duration::from_secs(20);
/// 被 429 限流后的歇息时间：20s、40s、80s…最多 5 分钟；服务器给了 Retry-After 就取更大的
const RATE_LIMIT_BASE: Duration = Duration::from_secs(20);
const RATE_LIMIT_MAX: Duration = Duration::from_secs(300);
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
    /// 每个引擎最近一次失败的时间和需要歇息多久：这段时间内先跳过它，避免每一批都先等一次必然失败的请求
    engine_down: Mutex<HashMap<&'static str, (Instant, Duration)>>,
    /// 每个引擎连续被限流（429）的次数，用来把歇息时间越拉越长；成功一次就清零
    rate_streak: Mutex<HashMap<&'static str, u32>>,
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
        // 谷歌免 Key 接口请求太密会 429：两次请求之间至少隔一点时间（日志里 350ms 仍然会被限流）
        "google" => Duration::from_millis(700),
        "deepl_free" => Duration::from_millis(800),
        _ => Duration::ZERO,
    }
}

/// 第 `streak` 次连续被限流后该歇多久：20s、40s、80s…封顶 5 分钟；服务器给了 Retry-After 就至少歇那么久
pub fn backoff(streak: u32, retry_after: Option<Duration>) -> Duration {
    let exp = RATE_LIMIT_BASE.saturating_mul(1u32 << streak.saturating_sub(1).min(8));
    exp.min(RATE_LIMIT_MAX).max(retry_after.unwrap_or_default().min(RATE_LIMIT_MAX))
}

impl Service {
    /// 설정에서 엔진 목록을 만든다: 주 엔진 먼저, `fallback`이면 키 없는 엔진을 뒤에 붙인다.
    /// 备用顺序：本机离线（ML Kit，没有限速）→ 谷歌在线。微软免 Key 接口已失效，不再使用。
    pub fn engines_for(cfg: &Config) -> Vec<Box<dyn Engine>> {
        // AI 번역과 기계 번역은 별개 기능: 선택한 쪽이 주 엔진, 실패 시에만 키 없는 기계 번역으로 넘어간다
        let primary = if cfg.use_ai() { "ai" } else { cfg.engine.as_str() };
        // 旧设置里的 microsoft 等同于 google（见 engine::build）
        let primary = if primary == "microsoft" { "google" } else { primary };
        // 在线优先，本地兜底（本地模型优先于 ML Kit）。关掉“自动改用备用翻译”则只用所选引擎
        let mut names = vec![primary];
        if cfg.fallback {
            let offline = matches!(primary, "local" | "mlkit");
            if offline {
                names.insert(0, "google");
            } else if primary != "google" {
                names.push("google");
            }
            // DeepL 非官方接口不放进自动备用：它会把“请更新版本”之类的提示当成译文返回
            if engine::local_available() && !names.contains(&"local") {
                names.push("local");
            }
            if engine::native_available() && !names.contains(&"mlkit") {
                names.push("mlkit");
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
            rate_streak: Mutex::new(HashMap::new()),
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

    /// 이 엔진이 지금 쉬는 중인가 (실패·429 직후)
    fn is_down(&self, name: &'static str) -> bool {
        self.engine_down.lock().unwrap().get(name).is_some_and(|(at, rest)| at.elapsed() < *rest)
    }

    /// 最早有一个引擎醒来还要多久（有引擎没在歇息则为 0；没有引擎则 None）。预翻译任务据此决定等多久再重试。
    pub fn next_wake(&self) -> Option<Duration> {
        let down = self.engine_down.lock().unwrap();
        self.engines
            .iter()
            .map(|(e, _)| down.get(e.name()).map(|(at, rest)| rest.saturating_sub(at.elapsed())).unwrap_or_default())
            .min()
    }

    fn mark_up(&self, name: &'static str) {
        self.engine_down.lock().unwrap().remove(name);
        self.rate_streak.lock().unwrap().remove(name);
    }

    fn mark_down(&self, name: &'static str, err: &anyhow::Error) {
        let rest = match err.downcast_ref::<engine::RateLimited>() {
            Some(rl) => {
                let mut streaks = self.rate_streak.lock().unwrap();
                let n = streaks.entry(name).or_insert(0);
                *n += 1;
                let rest = backoff(*n, rl.retry_after);
                tracing::warn!("translate engine {name} rate-limited (#{n}) - resting {rest:?}");
                rest
            }
            None => ENGINE_COOLDOWN,
        };
        self.engine_down.lock().unwrap().insert(name, (Instant::now(), rest));
    }

    /// 当前会用到的引擎一次最多能收多少（条数, 字符数）
    pub fn batch_hint(&self) -> (usize, usize) {
        let awake = self.engines.iter().find(|(e, _)| !self.is_down(e.name()));
        awake.or(self.engines.first()).map(|(e, _)| e.batch_hint()).unwrap_or((8, 1200))
    }

    pub fn has_online(&self) -> bool {
        self.engines.iter().any(|(e, _)| e.online())
    }

    /// 全部翻完（按引擎的单次上限分几次）
    pub fn translate_many(&self, texts: &[String]) -> Result<Vec<String>> {
        let mut out = Vec::with_capacity(texts.len());
        while out.len() < texts.len() {
            let part = self.translate_prefix(&texts[out.len()..], false)?;
            out.extend(part);
        }
        Ok(out)
    }

    /// 从头翻译尽可能多的句子（不超过所用引擎的单次上限），返回翻好的那一段。
    /// 按顺序尝试引擎；歇息中的跳过，全部在歇息时不发请求直接失败。
    pub fn translate_prefix(&self, texts: &[String], online_only: bool) -> Result<Vec<String>> {
        let mut last_err = None;
        for (engine, last_call) in self.engines.iter() {
            if self.shutdown.load(Ordering::SeqCst) {
                bail!("translation stopped");
            }
            if self.is_down(engine.name()) || (online_only && !engine.online()) {
                continue;
            }
            let (max_items, max_chars) = engine.batch_hint();
            let mut n = 0;
            let mut chars = 0;
            while n < texts.len() && (n == 0 || (n < max_items && chars + texts[n].chars().count() <= max_chars)) {
                chars += texts[n].chars().count();
                n += 1;
            }
            let part = &texts[..n];
            let call = || {
                let wait = {
                    let mut last = last_call.lock().unwrap();
                    let wait = last.map(|t| min_interval(engine.name()).saturating_sub(t.elapsed())).unwrap_or_default();
                    *last = Some(Instant::now() + wait);
                    wait
                };
                if !wait.is_zero() {
                    std::thread::sleep(wait);
                }
                engine.translate(part, &self.cfg.target)
            };
            let mut result = call();
            if let Err(e) = &result
                && engine.online()
                && e.downcast_ref::<engine::RateLimited>().is_none()
            {
                tracing::warn!("translate engine {} failed: {e}; retrying once", engine.name());
                std::thread::sleep(ONLINE_RETRY);
                result = call();
            }
            match result {
                Ok(out) if out.len() == part.len() && out.iter().zip(part).any(|(t, o)| crate::cache::is_junk(o, t)) => {
                    tracing::warn!("translate engine {} returned an error page/notice instead of a translation", engine.name());
                    self.mark_down(engine.name(), &anyhow::anyhow!("junk result"));
                    if engine.online() {
                        crate::trouble::failed(engine.name());
                    }
                    last_err = Some(anyhow::anyhow!("{}: junk result", engine.name()));
                }
                Ok(out) if out.len() == part.len() => {
                    self.mark_up(engine.name());
                    if engine.online() {
                        crate::trouble::succeeded();
                    }
                    return Ok(out.into_iter().zip(part).map(|(t, original)| if t.trim().is_empty() { original.clone() } else { t }).collect());
                }
                Ok(_) => last_err = Some(anyhow::anyhow!("{}: result count mismatch", engine.name())),
                Err(e) => {
                    tracing::warn!("translate engine {} failed: {e}", engine.name());
                    self.mark_down(engine.name(), &e);
                    if engine.online() {
                        crate::trouble::failed(engine.name());
                    }
                    last_err = Some(e);
                }
            }
        }
        match last_err {
            Some(e) => Err(e),
            None => bail!("no translation engine available (all resting after recent failures)"),
        }
    }

    /// 开局后在后台把以前记录过、还没翻的原文用联网引擎大批量补齐（不占用本地模型）
    pub fn translate_backlog(&self, todo: Vec<String>) {
        let mut todo = todo;
        let mut failures = 0;
        while !todo.is_empty() && failures < 5 && !self.shutdown.load(Ordering::SeqCst) {
            todo.retain(|t| !self.cache.contains(t));
            if todo.is_empty() {
                break;
            }
            let rest = match self.translate_prefix(&todo, true) {
                Ok(out) => {
                    failures = 0;
                    for (o, t) in todo.drain(..out.len()).zip(&out) {
                        self.cache.put(&o, t);
                    }
                    Duration::from_secs(2)
                }
                Err(_) => {
                    failures += 1;
                    self.next_wake().unwrap_or_default().max(Duration::from_secs(20))
                }
            };
            let until = Instant::now() + rest;
            while Instant::now() < until && !self.shutdown.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
            }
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
                let (max_items, max_chars) = self.batch_hint();
                let mut batch = Vec::new();
                let mut chars = 0;
                while let Some(front) = q.front() {
                    if !batch.is_empty() && (batch.len() >= max_items || chars + front.chars().count() > max_chars) {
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

    /// 永远返回 429 的引擎
    pub struct RateFake {
        pub calls: Arc<AtomicUsize>,
    }

    impl Engine for RateFake {
        fn name(&self) -> &'static str {
            "ratefake"
        }
        fn translate(&self, _texts: &[String], _target: &str) -> Result<Vec<String>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(anyhow::Error::new(engine::RateLimited { retry_after: None }))
        }
    }

    #[test]
    fn backoff_grows_and_is_capped() {
        assert_eq!(backoff(1, None), Duration::from_secs(20));
        assert_eq!(backoff(2, None), Duration::from_secs(40));
        assert_eq!(backoff(3, None), Duration::from_secs(80));
        assert_eq!(backoff(20, None), Duration::from_secs(300));
        // 服务器说要等 120 秒，就不能比 120 秒短
        assert_eq!(backoff(1, Some(Duration::from_secs(120))), Duration::from_secs(120));
        assert_eq!(backoff(1, Some(Duration::from_secs(9999))), Duration::from_secs(300));
    }

    #[test]
    fn rate_limited_engine_rests_and_is_not_hammered() {
        let calls = Arc::new(AtomicUsize::new(0));
        let (cache, dir) = tmp_cache("ratelimit", "zh-CN");
        let svc = Service::new(Config::default(), cache, vec![Box::new(RateFake { calls: calls.clone() })]);
        let text = vec!["게임".to_string()];
        assert!(svc.translate_many(&text).is_err());
        assert!(svc.translate_many(&text).is_err());
        assert!(svc.translate_many(&text).is_err());
        // 第一次真的请求了；之后都在歇息，没有再打网络
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn falls_through_to_next_engine_and_skips_resting_one() {
        let rate_calls = Arc::new(AtomicUsize::new(0));
        let ok_calls = Arc::new(AtomicUsize::new(0));
        let (cache, dir) = tmp_cache("fallthrough", "zh-CN");
        let engines: Vec<Box<dyn Engine>> = vec![
            Box::new(RateFake { calls: rate_calls.clone() }),
            Box::new(Fake { calls: ok_calls.clone(), fail: false, delay_ms: 0 }),
        ];
        let svc = Service::new(Config::default(), cache, engines);
        let text = vec!["시작".to_string()];
        assert_eq!(svc.translate_many(&text).unwrap(), vec!["译:시작"]);
        assert_eq!(svc.translate_many(&text).unwrap(), vec!["译:시작"]);
        assert_eq!(rate_calls.load(Ordering::SeqCst), 1);
        assert_eq!(ok_calls.load(Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}

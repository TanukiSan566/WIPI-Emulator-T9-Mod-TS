//! 원문 파일 단위 번역. 게임을 돌리지 않고도 `source.txt`를 기계 번역·AI 번역에 통째로 맡기거나,
//! 외부에서 번역한 `translated.<언어>.txt`(줄 번호가 원문과 같은 파일)를 가져와 쓸 수 있다.

use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Result, bail};

use crate::{
    cache::{Cache, cache_dir},
    config::Config,
    engine::Engine,
    lang,
    record::{self, escape, unescape},
    service::Service,
};

pub fn translated_path(data_dir: &Path, target: &str) -> PathBuf {
    cache_dir(data_dir).join(format!("translated.{target}.txt"))
}

/// 현재 번역 저장소 내용을 원문 줄 순서대로 `translated.<언어>.txt`에 쓴다 (아직 없는 줄은 빈 줄).
/// 돌려주는 값: (번역된 줄 수, 전체 줄 수)
pub fn export_translated(data_dir: &Path, target: &str) -> Result<(usize, usize)> {
    let source = record::read_source(data_dir);
    let cache = Cache::open(data_dir, target);
    let mut done = 0;
    let lines: Vec<String> = source
        .iter()
        .map(|o| match cache.get(o) {
            Some(t) => {
                done += 1;
                escape(&t)
            }
            None => String::new(),
        })
        .collect();
    fs::create_dir_all(cache_dir(data_dir))?;
    fs::write(translated_path(data_dir, target), lines.join("\n") + "\n")?;
    Ok((done, source.len()))
}

/// `translated.<언어>.txt`를 읽어 저장소에 넣는다. 줄 수가 원문과 다르면 거부한다.
/// 사람이 고친 번역이 기계 번역을 덮어쓴다. 돌려주는 값: 새로 넣거나 바꾼 줄 수
pub fn import_translated(data_dir: &Path, target: &str) -> Result<usize> {
    let source = record::read_source(data_dir);
    let text = fs::read_to_string(translated_path(data_dir, target))?;
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() != source.len() {
        bail!("translated file has {} lines but source.txt has {}", lines.len(), source.len());
    }
    let cache = Cache::open(data_dir, target);
    let mut changed = 0;
    for (o, t) in source.iter().zip(lines) {
        let t = unescape(t);
        if t.trim().is_empty() || cache.get(o).as_deref() == Some(t.as_str()) {
            continue;
        }
        cache.put(o, &t);
        changed += 1;
    }
    Ok(changed)
}

pub struct Progress {
    pub done: usize,
    pub total: usize,
}

/// 한 묶음이 실패했을 때 최대 몇 번 더 기다렸다 다시 시도할지, 한 번에 얼마나 기다릴지.
/// 引擎被限流（429）或刚失败时会歇一会儿：整份预翻译不能因为一批失败就放弃，等它醒来再试。
const BATCH_RETRIES: usize = 8;
const RETRY_WAIT_MAX: Duration = Duration::from_secs(30);

/// `source.txt`의 아직 번역되지 않은 문장을 설정된 엔진(기계 번역 또는 AI)으로 번역해 저장소에 넣고
/// `translated.<언어>.txt`까지 만든다. `progress`가 `false`를 돌려주면 중단한다.
/// 돌려주는 값: 이번에 새로 번역한 문장 수.
/// 끝내 실패해도 그때까지 번역한 것은 저장소와 `translated.<언어>.txt`에 남긴다.
pub fn translate_source(data_dir: &Path, cfg: &Config, progress: impl FnMut(Progress) -> bool) -> Result<usize> {
    translate_source_with(data_dir, cfg, Service::engines_for(cfg), progress, std::thread::sleep)
}

pub(crate) fn translate_source_with(
    data_dir: &Path,
    cfg: &Config,
    engines: Vec<Box<dyn Engine>>,
    mut progress: impl FnMut(Progress) -> bool,
    mut sleep: impl FnMut(Duration),
) -> Result<usize> {
    let cache = Cache::open(data_dir, &cfg.target);
    if engines.is_empty() {
        bail!("no translation engine available");
    }
    let (max_items, max_chars) = engines[0].batch_hint();
    let svc = Service::new(cfg.clone(), cache, engines);
    let todo: Vec<String> = record::read_source(data_dir)
        .into_iter()
        .filter(|s| lang::needs_translation(s, &cfg.target, cfg.translate_latin) && !svc.cache.contains(s))
        .collect();
    let total = todo.len();
    let mut done = 0;
    let mut i = 0;
    let mut failure = None;
    'batches: while i < todo.len() {
        let mut batch = Vec::new();
        let mut chars = 0;
        while i < todo.len() && (batch.is_empty() || (batch.len() < max_items && chars + todo[i].chars().count() <= max_chars)) {
            chars += todo[i].chars().count();
            batch.push(todo[i].clone());
            i += 1;
        }
        let mut result = None;
        for attempt in 0..=BATCH_RETRIES {
            match svc.translate_many(&batch) {
                Ok(out) => {
                    result = Some(out);
                    break;
                }
                Err(e) => {
                    if attempt == BATCH_RETRIES {
                        failure = Some(e);
                        break 'batches;
                    }
                    tracing::warn!("pre-translation batch failed ({e}); waiting before retry {}/{BATCH_RETRIES}", attempt + 1);
                    // 等引擎醒来；每秒检查一次是否被用户中止
                    let wait = svc.next_wake().unwrap_or(Duration::from_secs(2)).clamp(Duration::from_secs(1), RETRY_WAIT_MAX);
                    let mut waited = Duration::ZERO;
                    while waited < wait {
                        let step = Duration::from_secs(1).min(wait - waited);
                        sleep(step);
                        waited += step;
                        if !progress(Progress { done, total }) {
                            break 'batches;
                        }
                    }
                }
            }
        }
        let Some(out) = result else { break };
        for (o, t) in batch.iter().zip(out) {
            svc.cache.put(o, &t);
        }
        done += batch.len();
        if !progress(Progress { done, total }) {
            break;
        }
    }
    export_translated(data_dir, &cfg.target)?;
    match failure {
        Some(e) => Err(e),
        None => Ok(done),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Recorder;

    #[test]
    fn export_then_edit_then_import() {
        let dir = std::env::temp_dir().join(format!("wipi_off_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            for t in ["게임 시작", "종료\n확인", "계속"] {
                r.record(t);
                r.flush();
            }
            Cache::open(&dir, "zh-CN").put("게임 시작", "开始游戏");
        }
        assert_eq!(export_translated(&dir, "zh-CN").unwrap(), (1, 3));
        // 사용자가 외부에서 나머지를 번역해 파일을 고쳐 둔다
        fs::write(translated_path(&dir, "zh-CN"), "开始游戏\n结束\\n确认\n继续\n").unwrap();
        assert_eq!(import_translated(&dir, "zh-CN").unwrap(), 2);
        assert_eq!(Cache::open(&dir, "zh-CN").get("종료\n확인").as_deref(), Some("结束\n确认"));
        // 줄 수가 틀리면 거부
        fs::write(translated_path(&dir, "zh-CN"), "하나\n").unwrap();
        assert!(import_translated(&dir, "zh-CN").is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    /// 前 N 次返回条数不对（不会让引擎进入歇息）、之后正常的引擎
    struct Flaky {
        bad_left: std::sync::atomic::AtomicUsize,
    }

    impl Engine for Flaky {
        fn name(&self) -> &'static str {
            "flaky"
        }
        fn translate(&self, texts: &[String], _target: &str) -> Result<Vec<String>> {
            use std::sync::atomic::Ordering;
            if self.bad_left.load(Ordering::SeqCst) > 0 {
                self.bad_left.fetch_sub(1, Ordering::SeqCst);
                return Ok(Vec::new());
            }
            Ok(texts.iter().map(|t| format!("译:{t}")).collect())
        }
        fn batch_hint(&self) -> (usize, usize) {
            (2, 1000)
        }
    }

    fn recorded_dir(name: &str, lines: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wipi_off_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let r = Recorder::open(&dir);
        for t in lines {
            r.record(t);
            r.flush();
        }
        dir
    }

    #[test]
    fn pretranslate_retries_a_failed_batch_instead_of_giving_up() {
        let dir = recorded_dir("retry", &["하나", "둘", "셋", "넷"]);
        let engines: Vec<Box<dyn Engine>> = vec![Box::new(Flaky { bad_left: 2.into() })];
        let mut slept = Duration::ZERO;
        let n = translate_source_with(&dir, &Config::default(), engines, |_| true, |d| slept += d).unwrap();
        assert_eq!(n, 4);
        assert!(slept > Duration::ZERO, "should have waited between retries");
        assert_eq!(Cache::open(&dir, "zh-CN").get("셋").as_deref(), Some("译:셋"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn pretranslate_exports_what_it_has_when_it_finally_fails() {
        let dir = recorded_dir("partial", &["하나", "둘", "셋", "넷"]);
        // 引擎一直失败：重试用完后返回错误，但译文文件照常导出，不留半截状态
        let engines: Vec<Box<dyn Engine>> = vec![Box::new(Flaky { bad_left: 1000.into() })];
        let err = translate_source_with(&dir, &Config::default(), engines, |_| true, |_| {});
        assert!(err.is_err());
        assert!(translated_path(&dir, "zh-CN").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}

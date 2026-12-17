//! 원문 파일 단위 번역. 게임을 돌리지 않고도 `source.txt`를 기계 번역·AI 번역에 통째로 맡기거나,
//! 외부에서 번역한 `translated.<언어>.txt`(줄 번호가 원문과 같은 파일)를 가져와 쓸 수 있다.

use std::{fs, path::{Path, PathBuf}};

use anyhow::{Result, bail};

use crate::{
    cache::{Cache, cache_dir},
    config::Config,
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

/// `source.txt`의 아직 번역되지 않은 문장을 설정된 엔진(기계 번역 또는 AI)으로 번역해 저장소에 넣고
/// `translated.<언어>.txt`까지 만든다. `progress`가 `false`를 돌려주면 중단한다.
/// 돌려주는 값: 이번에 새로 번역한 문장 수
pub fn translate_source(data_dir: &Path, cfg: &Config, mut progress: impl FnMut(Progress) -> bool) -> Result<usize> {
    let cache = Cache::open(data_dir, &cfg.target);
    let engines = Service::engines_for(cfg);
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
    while i < todo.len() {
        let mut batch = Vec::new();
        let mut chars = 0;
        while i < todo.len() && (batch.is_empty() || (batch.len() < max_items && chars + todo[i].chars().count() <= max_chars)) {
            chars += todo[i].chars().count();
            batch.push(todo[i].clone());
            i += 1;
        }
        let out = svc.translate_many(&batch)?;
        for (o, t) in batch.iter().zip(out) {
            svc.cache.put(o, &t);
        }
        done += batch.len();
        if !progress(Progress { done, total }) {
            break;
        }
    }
    export_translated(data_dir, &cfg.target)?;
    Ok(done)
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
}

//! 번역 결과 저장소. 게임 데이터 폴더 안의 `translate/<언어>.jsonl`에 한 줄씩 이어 쓴다.
//! 한 번 번역된 문장은 다음부터 네트워크 없이 바로 쓰이고, 사용자가 파일을 직접 고쳐도 된다.

use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Line {
    o: String,
    t: String,
}

pub struct Cache {
    path: PathBuf,
    map: Mutex<HashMap<String, String>>,
    file: Mutex<Option<File>>,
}

/// 译文其实是引擎的错误提示/网页（比如 DeepL 非官方接口的“请更新版本”），不能当译文用
pub fn is_junk(original: &str, translated: &str) -> bool {
    let t = translated.to_lowercase();
    let o = original.to_lowercase();
    (t.contains("deepl") && !o.contains("deepl"))
        || t.contains("<html")
        || t.contains("<!doctype")
        || (t.contains("older version of") && t.contains("continue using"))
}

pub fn cache_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("translate")
}

impl Cache {
    pub fn open(data_dir: &Path, target: &str) -> Self {
        let dir = cache_dir(data_dir);
        let _ = fs::create_dir_all(&dir);
        let path = dir.join(format!("{target}.jsonl"));
        let mut map = HashMap::new();
        if let Ok(file) = File::open(&path) {
            for line in BufReader::new(file).lines().map_while(Result::ok) {
                if let Ok(Line { o, t }) = serde_json::from_str::<Line>(&line) {
                    // 以前被污染的缓存（错误提示当成了译文）读入时直接丢掉，之后重新翻译
                    if is_junk(&o, &t) {
                        map.remove(&o);
                    } else {
                        map.insert(o, t);
                    }
                }
            }
        }
        Self {
            path,
            map: Mutex::new(map),
            file: Mutex::new(None),
        }
    }

    pub fn get(&self, original: &str) -> Option<String> {
        self.map.lock().unwrap().get(original).cloned()
    }

    pub fn contains(&self, original: &str) -> bool {
        self.map.lock().unwrap().contains_key(original)
    }

    /// 全部 (原文, 译文)。折行片段匹配（`pieces`）用它建索引。
    pub fn entries(&self) -> Vec<(String, String)> {
        self.map.lock().unwrap().iter().map(|(o, t)| (o.clone(), t.clone())).collect()
    }

    pub fn len(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn put(&self, original: &str, translated: &str) {
        if is_junk(original, translated) {
            return;
        }
        {
            let mut map = self.map.lock().unwrap();
            if map.get(original).map(String::as_str) == Some(translated) {
                return;
            }
            map.insert(original.to_string(), translated.to_string());
        }
        let line = match serde_json::to_string(&Line {
            o: original.to_string(),
            t: translated.to_string(),
        }) {
            Ok(line) => line,
            Err(_) => return,
        };
        let mut file = self.file.lock().unwrap();
        if file.is_none() {
            *file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        }
        if let Some(f) = file.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// 번역 저장소(`<언어>.jsonl`)를 전부 지운다 (모든 언어). 원문 `source.txt`와 내보낸 `translated.*.txt`는 남긴다.
/// 지운 파일 수를 돌려준다.
pub fn clear_all(data_dir: &Path) -> usize {
    let dir = cache_dir(data_dir);
    let mut n = 0;
    if let Ok(entries) = fs::read_dir(&dir) {
        for e in entries.flatten() {
            if e.path().extension().is_some_and(|x| x == "jsonl") && fs::remove_file(e.path()).is_ok() {
                n += 1;
            }
        }
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("wipi_tr_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn junk_translations_are_rejected_and_dropped() {
        assert!(is_junk("게임 시작", "You're using an older version of DeepL. To continue using it"));
        assert!(!is_junk("게임 시작", "开始游戏"));
        let dir = tmp("junk");
        {
            let c = Cache::open(&dir, "zh-CN");
            c.put("a", "DeepL says no");
            assert!(c.get("a").is_none());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn persists_across_reopen_and_survives_newlines() {
        let dir = tmp("cache");
        {
            let c = Cache::open(&dir, "zh-CN");
            c.put("안녕\n하세요", "你好\n您好");
            c.put("게임", "游戏");
            c.put("게임", "游戏"); // 중복은 한 줄만
        }
        let c = Cache::open(&dir, "zh-CN");
        assert_eq!(c.get("안녕\n하세요").as_deref(), Some("你好\n您好"));
        assert_eq!(c.get("게임").as_deref(), Some("游戏"));
        assert_eq!(c.len(), 2);
        let text = fs::read_to_string(c.path()).unwrap();
        assert_eq!(text.lines().count(), 2);
        // 다른 언어는 따로 저장
        assert!(Cache::open(&dir, "en").is_empty());
        assert_eq!(clear_all(&dir), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}

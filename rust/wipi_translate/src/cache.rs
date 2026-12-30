//! 번역 결과 저장소. 게임 데이터 폴더 안의 `translate/<언어>.jsonl`에 한 줄씩 이어 쓴다.
//! 한 번 번역된 문장은 다음부터 네트워크 없이 바로 쓰이고, 사용자가 파일을 직접 고쳐도 된다.

use std::{
    collections::{HashMap, HashSet},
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
    /// 目标语言。非韩语目标下，译文里还夹着韩文音节的条目当作没有（见 `usable`）
    target: String,
    map: Mutex<HashMap<String, String>>,
    /// 这次运行里 `put` 进来的原文（刚翻出来/刚导入的）：不管译文里有没有韩文都照用，免得引擎结果被丢掉后每帧重新请求
    fresh: Mutex<HashSet<String>>,
    file: Mutex<Option<File>>,
}

/// 译文其实是引擎的错误提示/网页（比如 DeepL 非官方接口的“请更新版本”），不能当译文用
pub fn is_junk(original: &str, translated: &str) -> bool {
    let t = translated.to_lowercase();
    let o = original.to_lowercase();
    // 翻译工具对一串数字/地名列表回的 `None`
    (matches!(t.trim(), "none" | "null" | "nan" | "n/a") && !matches!(o.trim(), "none" | "null" | "nan" | "n/a"))
        || (t.contains("deepl") && !o.contains("deepl"))
        || t.contains("<html")
        || t.contains("<!doctype")
        || (t.contains("older version of") && t.contains("continue using"))
}

/// 排错导出文件 [C] 段每行末尾会加 `   （原文 N 个，译文 M 个）`；把导出文件整个导回来时它会被当成译文的一部分，
/// 在游戏里画成 `(原文 0 个, 译文 1 个)`。读入/写入时把这个尾巴去掉
pub fn strip_debug_marker(t: &str) -> String {
    for open in ["（原文", "(原文"] {
        if let Some(i) = t.rfind(open) {
            let rest = &t[i + open.len()..];
            let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).count();
            let compact: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
            if compact.contains('个') && compact.contains("译文") && digits(&compact) >= 2 && compact.chars().count() <= 20 && (compact.ends_with('）') || compact.ends_with(')')) {
                return t[..i].trim_end().to_string();
            }
        }
    }
    t.to_string()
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
                    let t = strip_debug_marker(&t);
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
            target: target.to_string(),
            map: Mutex::new(map),
            fresh: Mutex::new(HashSet::new()),
            file: Mutex::new(None),
        }
    }

    /// 译文能用吗：目标不是韩语，译文里却还有韩文音节（旧版本导入留在缓存里的“中韩混杂”译文），就不能用。
    /// 这样的条目当作不存在，让整行译文索引/模板去顶替它，而不是把半截韩文画出来。
    /// 这次运行里刚 `put` 的不受影响（见 `fresh`）
    fn usable(&self, original: &str, translated: &str) -> bool {
        self.target.starts_with("ko")
            || !translated.chars().any(|c| ('가'..='힣').contains(&c))
            // 译文就是原文：故意保留原文的行（乱码区、帮助页里不翻的半行）。只有“和原文不同、又混着韩文”的才是脏数据
            || translated == original
            || self.fresh.lock().unwrap().contains(original)
    }

    pub fn get(&self, original: &str) -> Option<String> {
        let found = self.map.lock().unwrap().get(original).filter(|t| self.usable(original, t)).cloned();
        if found.is_some() || !crate::codes::has_colors(original) {
            return found;
        }
        // 游戏画的句子带颜色码，导出/导入用的键不带
        let plain = crate::codes::strip_colors(original);
        self.get(plain.trim())
    }

    pub fn contains(&self, original: &str) -> bool {
        self.map.lock().unwrap().get(original).is_some_and(|t| self.usable(original, t))
    }

    /// 全部 (原文, 译文)（不含混杂韩文的）。折行片段匹配（`pieces`）等用它建索引。
    pub fn entries(&self) -> Vec<(String, String)> {
        self.map.lock().unwrap().iter().filter(|(o, t)| o != t && self.usable(o, t)).map(|(o, t)| (o.clone(), t.clone())).collect()
    }

    pub fn len(&self) -> usize {
        self.map.lock().unwrap().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn put(&self, original: &str, translated: &str) {
        let cleaned = strip_debug_marker(translated);
        let translated = cleaned.as_str();
        if is_junk(original, translated) {
            return;
        }
        self.fresh.lock().unwrap().insert(original.to_string());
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
    fn translations_still_containing_korean_are_ignored_after_reload() {
        let dir = tmp("mixed");
        {
            let c = Cache::open(&dir, "zh-CN");
            c.put("가나", "甲나");
            c.put("다라", "乙丙");
            // 这次运行里刚放进去的照用
            assert_eq!(c.get("가나").as_deref(), Some("甲나"));
        }
        // 下次启动：旧的混杂译文当作没有
        let c = Cache::open(&dir, "zh-CN");
        assert_eq!(c.get("가나"), None);
        assert!(!c.contains("가나"));
        assert_eq!(c.get("다라").as_deref(), Some("乙丙"));
        assert_eq!(c.entries(), vec![("다라".to_string(), "乙丙".to_string())]);
        // 韩语目标不受影响
        {
            Cache::open(&dir, "ko").put("가나", "甲나");
        }
        assert_eq!(Cache::open(&dir, "ko").get("가나").as_deref(), Some("甲나"));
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

#[cfg(test)]
mod marker_tests {
    use super::strip_debug_marker;

    #[test]
    fn leaked_debug_marker_is_removed() {
        assert_eq!(strip_debug_marker("各装备分为五个品质。   （原文 0 个，译文 1 个）"), "各装备分为五个品质。");
        assert_eq!(strip_debug_marker("甲 (原文 3 个, 译文 4 个)"), "甲");
        assert_eq!(strip_debug_marker("普通译文（原文）"), "普通译文（原文）");
        assert_eq!(strip_debug_marker("他说(原文如此)。"), "他说(原文如此)。");
    }
}

#[cfg(test)]
mod usable_tests {
    use super::*;

    fn cache_with(lines: &[(&str, &str)]) -> Cache {
        let dir = std::env::temp_dir().join(format!("wipi_usable_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Cache::open(&dir, "zh-CN"); // 建目录
        let body: String = lines.iter().map(|(o, t)| format!("{}\n", serde_json::json!({"o": o, "t": t}))).collect();
        std::fs::write(cache_dir(&dir).join("zh-CN.jsonl"), body).unwrap();
        Cache::open(&dir, "zh-CN")
    }

    #[test]
    fn kept_original_lines_are_usable_but_mixed_garbage_is_not() {
        // 读文件进来的（不是本次运行刚翻的）
        let c = cache_with(&[("핌핌핌플플", "핌핌핌플플"), ("가나다 라마바", "中文 라마바"), ("안녕하세요", "你好")]);
        assert_eq!(c.get("핌핌핌플플").as_deref(), Some("핌핌핌플플"), "故意保留原文：放行");
        assert_eq!(c.get("가나다 라마바"), None, "和原文不同又混着韩文：脏数据");
        assert_eq!(c.get("안녕하세요").as_deref(), Some("你好"));
        assert!(c.entries().iter().all(|(o, t)| o != t), "原文==译文的行不进折行片段索引");
    }

    #[test]
    fn none_from_the_translator_is_junk() {
        assert!(is_junk("5,10,수로의진입로-3", "None"));
        assert!(!is_junk("None", "None"));
    }
}

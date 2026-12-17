//! 게임 원문 기록. 게임을 돌릴 때 화면에 그려진 한글(등) 문장을 `translate/source.txt`에
//! 한 줄에 하나씩 (개행은 `\n`으로 이스케이프) 중복 없이 모아 둔다.
//! 이 파일은 ① 실시간 번역을 안 쓰고 나중에 AI·기계 번역에 통째로 맡기거나
//! ② 사람이 외부 AI에 넣어 번역해 `translated.<언어>.txt`로 돌려받는 용도로 쓴다.

use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub const SOURCE_FILE: &str = "source.txt";

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') => out.push('\\'),
            Some(o) => {
                out.push('\\');
                out.push(o);
            }
            None => out.push('\\'),
        }
    }
    out
}

pub fn source_path(data_dir: &Path) -> PathBuf {
    crate::cache::cache_dir(data_dir).join(SOURCE_FILE)
}

/// `source.txt`를 읽어 원문 목록(순서 유지)을 돌려준다. 빈 줄도 자리를 지킨다.
pub fn read_source(data_dir: &Path) -> Vec<String> {
    fs::read_to_string(source_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default()
}

struct Inner {
    seen: HashSet<String>,
    file: Option<File>,
    /// 한 글자씩 늘어나는(타자기) 대사는 늘어나는 동안 보류했다가 끝난 뒤 한 번만 기록한다
    pending: Option<String>,
}

pub struct Recorder {
    path: PathBuf,
    inner: Mutex<Inner>,
}

impl Recorder {
    pub fn open(data_dir: &Path) -> Self {
        let path = source_path(data_dir);
        let _ = fs::create_dir_all(path.parent().unwrap());
        let seen = read_source(data_dir).into_iter().collect();
        Self { path, inner: Mutex::new(Inner { seen, file: None, pending: None }) }
    }

    pub fn record(&self, text: &str) {
        let mut g = self.inner.lock().unwrap();
        match g.pending.take() {
            Some(prev) if text.starts_with(&prev) && text != prev => g.pending = Some(text.to_string()),
            Some(prev) => {
                self.commit(&mut g, &prev);
                g.pending = Some(text.to_string());
            }
            None => g.pending = Some(text.to_string()),
        }
    }

    /// 보류 중인 문장을 파일에 쓴다 (게임 종료 시·일정 간격으로 부른다)
    pub fn flush(&self) {
        let mut g = self.inner.lock().unwrap();
        if let Some(p) = g.pending.take() {
            self.commit(&mut g, &p);
        }
    }

    fn commit(&self, g: &mut Inner, text: &str) {
        if text.trim().is_empty() || !g.seen.insert(text.to_string()) {
            return;
        }
        if g.file.is_none() {
            g.file = OpenOptions::new().create(true).append(true).open(&self.path).ok();
        }
        if let Some(f) = g.file.as_mut() {
            let _ = writeln!(f, "{}", escape(text));
        }
    }

    pub fn count(&self) -> usize {
        self.inner.lock().unwrap().seen.len()
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_roundtrip() {
        for s in ["a\nb", "경로\\n", "x\r\ny", "plain"] {
            assert_eq!(unescape(&escape(s)), s);
        }
        assert!(!escape("a\nb").contains('\n'));
    }

    #[test]
    fn records_unique_and_collapses_typewriter_text() {
        let dir = std::env::temp_dir().join(format!("wipi_rec_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            for t in ["안", "안녕", "안녕하", "안녕하세요", "시작", "시작", "안녕하세요", "a\nb"] {
                r.record(t);
            }
            r.flush();
        }
        assert_eq!(read_source(&dir), vec!["안녕하세요", "시작", "a\nb"]);
        // 다시 열어도 중복 없이 이어 쓴다
        let r = Recorder::open(&dir);
        r.record("시작");
        r.record("새 문장");
        r.flush();
        assert_eq!(read_source(&dir).len(), 4);
        let _ = fs::remove_dir_all(&dir);
    }
}

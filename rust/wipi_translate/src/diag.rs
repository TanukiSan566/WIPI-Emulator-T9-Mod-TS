//! 翻译诊断：记下游戏画出的前若干句文字有没有在译文库里命中。
//! 游戏结束后由 Kotlin 取走，写进会话日志（设置里的「翻译诊断日志」开关控制是否写）。
//! 用来查「导入了译文却不生效」：看译文库有多少条、游戏实际画的字符串是什么、是否命中。

use std::{collections::HashSet, sync::Mutex};

use crate::record::escape;

/// 最多记多少句不同的文字（防止日志无限变大）
const MAX_LINES: usize = 1500;
/// 每句最多显示多少个字符
const MAX_CHARS: usize = 400;

struct Inner {
    seen: HashSet<String>,
    lines: Vec<String>,
    hit: usize,
    piece: usize,
    miss: usize,
}

pub struct Diag {
    header: String,
    inner: Mutex<Inner>,
}

impl Diag {
    pub fn new(header: String) -> Self {
        Self { header, inner: Mutex::new(Inner { seen: HashSet::new(), lines: Vec::new(), hit: 0, piece: 0, miss: 0 }) }
    }

    /// `kind`：HIT（译文库命中）/ PIECE（折行片段命中）/ MISS（没有译文，画原文）/ SKIP（整句译文的句尾残片，画空）。同一句只记第一次。
    pub fn note(&self, kind: &'static str, text: &str) {
        let mut g = self.inner.lock().unwrap();
        if !g.seen.insert(text.to_string()) {
            return;
        }
        match kind {
            "HIT" => g.hit += 1,
            "PIECE" => g.piece += 1,
            "SKIP" => {}
            _ => g.miss += 1,
        }
        if g.lines.len() < MAX_LINES {
            let shown: String = escape(text).chars().take(MAX_CHARS).collect();
            g.lines.push(format!("{kind} {shown}"));
        }
    }

    pub fn report(&self) -> String {
        let g = self.inner.lock().unwrap();
        let mut out = format!(
            "{}\ndistinct texts: hit={} piece={} miss={}{}\n",
            self.header,
            g.hit,
            g.piece,
            g.miss,
            if g.seen.len() > MAX_LINES { format!(" (only first {MAX_LINES} listed)") } else { String::new() },
        );
        for l in &g.lines {
            out.push_str(l);
            out.push('\n');
        }
        out
    }
}

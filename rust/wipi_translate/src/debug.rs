//! 「导出翻译（排错）」：把译文库当前的状态写成一个文本文件，方便对照游戏里看到的错位、叠字。
//!
//! 文件分几段，每段回答一个排错问题：
//! - **A** 译文库里的全部 `原文 ⇒ 译文`（游戏画的字是不是和这里的原文一模一样）
//! - **B** 记录过、但还没有译文的原文（画出来仍是韩文的就在这里）
//! - **C** 原文和译文的 `|` 个数不同（游戏按 `|` 逐行画，钩子没法逐行对应，多半错位或叠字，见 lines.rs）
//! - **D** 原文行首带一个控制字符（`7G-9 획득…` 里的 `7`），而译文把它当成了正文（切译文时整体错一位）
//! - **E** 最近一局的翻译诊断（HIT/PIECE/CODE/MISS）

use std::{collections::HashSet, fmt::Write as _, fs, path::Path};

use anyhow::Result;

use crate::{cache::Cache, record};

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

/// 行首控制字符：一个字母/数字紧跟韩文（`n그러니까`），或一个数字紧跟字母（`7G-9`）。
/// 返回该字符之后的正文。
pub fn control_prefix(src: &str) -> Option<(char, &str)> {
    let mut cs = src.chars();
    let first = cs.next()?;
    let second = cs.clone().next()?;
    if !first.is_ascii_alphanumeric() {
        return None;
    }
    let ok = ('가'..='힣').contains(&second) || (first.is_ascii_digit() && second.is_ascii_alphabetic());
    ok.then(|| (first, cs.as_str()))
}

/// 译文把行首控制字符当成了正文
fn prefix_leaked(src: &str, trans: &str) -> bool {
    let Some((c, _)) = control_prefix(src) else { return false };
    let second = src.chars().nth(1).unwrap_or(' ');
    if c.is_ascii_digit() && second.is_ascii_alphabetic() {
        // `7G-9` → 译文里出现 `7G`
        let pair: String = [c, second].iter().collect();
        return trans.contains(&pair);
    }
    // `n그러니까` → 译文以 `n` 开头（数字开头多半是真的数字，如 `3천란드`，不算）
    c.is_ascii_alphabetic() && trans.starts_with(c)
}

/// 译文把行首控制字符当成了正文时，给出「去掉控制字符」的原文和译文（游戏实际画的是不带它的那一段）。
/// `7G-9 획득(…) ⇒ 获得7G-9(…)` → (`G-9 획득(…)`, `获得G-9(…)`)
pub fn strip_leaked_prefix(src: &str, trans: &str) -> Option<(String, String)> {
    if !prefix_leaked(src, trans) {
        return None;
    }
    let (c, rest) = control_prefix(src)?;
    let second = rest.chars().next()?;
    let fixed = if c.is_ascii_digit() && second.is_ascii_alphabetic() {
        let pair: String = [c, second].iter().collect();
        trans.replacen(&pair, &second.to_string(), 1)
    } else {
        trans.strip_prefix(c)?.to_string()
    };
    Some((rest.to_string(), fixed))
}

/// 写出排错文件，返回译文库条数。`diag` 是最近一局的翻译诊断报告（可为空）。
pub fn export_debug(data_dir: &Path, target: &str, out: &Path, diag: &str) -> Result<usize> {
    let cache = Cache::open(data_dir, target);
    let mut entries = cache.entries();
    entries.sort();
    let known: HashSet<&str> = entries.iter().map(|(o, _)| o.as_str()).collect();

    let mut s = String::new();
    let _ = writeln!(s, "# 翻译排错导出（目标语言 {target}）");
    let _ = writeln!(s, "# 行格式：原文 ⇒ 译文。句内换行写成 \\n；`|` 是游戏自己的换行标记。");
    let _ = writeln!(s);

    let _ = writeln!(s, "## [A] 译文库（{} 条）", entries.len());
    for (o, t) in &entries {
        let _ = writeln!(s, "{} ⇒ {}", record::escape(o), record::escape(t));
    }

    let missing: Vec<String> = record::read_source(data_dir).into_iter().filter(|o| has_hangul(o) && !known.contains(o.as_str())).collect();
    let _ = writeln!(s, "\n## [B] 记录过但还没有译文（{} 条）", missing.len());
    for o in &missing {
        let _ = writeln!(s, "{}", record::escape(o));
    }

    let bars: Vec<&(String, String)> = entries.iter().filter(|(o, t)| o.matches('|').count() != t.matches('|').count() && !t.trim().is_empty()).collect();
    let _ = writeln!(s, "\n## [C] 原文和译文的 `|` 个数不同（{} 条）：逐行画的句子会错位或叠字", bars.len());
    for (o, t) in &bars {
        let _ = writeln!(s, "{} ⇒ {}   （原文 {} 个，译文 {} 个）", record::escape(o), record::escape(t), o.matches('|').count(), t.matches('|').count());
    }

    let leaked: Vec<&(String, String)> = entries.iter().filter(|(o, t)| prefix_leaked(o, t)).collect();
    let _ = writeln!(s, "\n## [D] 译文里带了原文行首的控制字符（{} 条）：请把这个字符从译文里删掉", leaked.len());
    for (o, t) in &leaked {
        let _ = writeln!(s, "{} ⇒ {}", record::escape(o), record::escape(t));
    }

    if !diag.trim().is_empty() {
        let _ = writeln!(s, "\n## [E] 最近一局的翻译诊断\n{}", diag.trim_end());
    }

    if let Some(dir) = out.parent() {
        let _ = fs::create_dir_all(dir);
    }
    fs::write(out, s)?;
    Ok(entries.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_control_prefix() {
        assert_eq!(control_prefix("7G-9 획득(*키)"), Some(('7', "G-9 획득(*키)")));
        assert_eq!(control_prefix("n그러니까.."), Some(('n', "그러니까..")));
        assert_eq!(control_prefix("STR: 검의 공격력"), None);
        assert_eq!(control_prefix("3천란드!").map(|x| x.0), Some('3')); // 数字+韩文：可能是控制字符，也可能是真数字
        assert_eq!(control_prefix("곡괭이"), None);
    }

    #[test]
    fn flags_a_leaked_prefix_but_not_real_numbers() {
        assert!(prefix_leaked("7G-9 획득(*키)", "获得7G-9(可用*键切换武器。)"));
        assert!(!prefix_leaked("7G-9 획득(*키)", "获得G-9(可用*键切换武器。)"));
        assert!(prefix_leaked("n그러니까..", "n那么……"));
        // `3천란드` 的 3 是真的数字
        assert!(!prefix_leaked("3천란드!", "3000兰德！"));
    }

    #[test]
    fn strips_a_leaked_prefix_from_both_sides() {
        let (o, t) = strip_leaked_prefix("7G-9 획득(*키)", "获得7G-9(可用*键)").unwrap();
        assert_eq!((o.as_str(), t.as_str()), ("G-9 획득(*키)", "获得G-9(可用*键)"));
        let (o, t) = strip_leaked_prefix("n그러니까..", "n那么……").unwrap();
        assert_eq!((o.as_str(), t.as_str()), ("그러니까..", "那么……"));
        assert!(strip_leaked_prefix("3천란드!", "3000兰德！").is_none());
        assert!(strip_leaked_prefix("7G-9 획득", "获得G-9").is_none());
    }

    #[test]
    fn writes_all_sections() {
        let dir = std::env::temp_dir().join(format!("wipi_debug_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cache = Cache::open(&dir, "zh-CN");
        cache.put("가|나", "甲乙");
        cache.put("7G-9 획득", "获得7G-9");
        cache.put("안녕", "你好");
        drop(cache);
        fs::write(record::source_path(&dir), "안녕\n아직 없음\n").unwrap();
        let out = dir.join("debug.txt");
        let n = export_debug(&dir, "zh-CN", &out, "MISS 아직 없음").unwrap();
        assert_eq!(n, 3);
        let text = fs::read_to_string(&out).unwrap();
        assert!(text.contains("## [A] 译文库（3 条）"));
        assert!(text.contains("## [B] 记录过但还没有译文（1 条）\n아직 없음"));
        assert!(text.contains("`|` 个数不同（1 条）"));
        assert!(text.contains("控制字符（1 条）") && text.contains("7G-9 획득 ⇒ 获得7G-9"));
        assert!(text.contains("## [E]") && text.contains("MISS 아직 없음"));
        let _ = fs::remove_dir_all(&dir);
    }
}

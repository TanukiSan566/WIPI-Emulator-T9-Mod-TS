//! 剧本行的别名：译文库里存的是带控制码的剧本原文
//! （`TA_角色_1_0_$c1앞줄$n뒷줄`），而游戏专属的对话钩子查表前会去掉控制码
//! （`$c1` 删除、`$n` 换成空格），两边对不上，译文就“导入了却不生效”。
//! 这里为每条带 `$c数字` / `$n` 的译文生成一条“游戏实际会查的原文 → 不带控制码的译文”。

use std::collections::HashMap;

/// 去掉 `$c数字`；返回按 `$n` 切开的各段
fn segments(s: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' && chars.peek() == Some(&'n') {
            chars.next();
            out.push(String::new());
        } else if c == '$' && chars.peek() == Some(&'c') {
            chars.next();
            chars.next_if(char::is_ascii_digit);
        } else {
            out.last_mut().unwrap().push(c);
        }
    }
    out
}

/// 原文的拼法要和对话钩子一致：`$n` 换成一个空格（前面已是空格就不加），首尾去空白
fn join_source(parts: &[String]) -> String {
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        if i > 0 && !out.ends_with(' ') {
            out.push(' ');
        }
        out.push_str(p);
    }
    out.trim().to_string()
}

/// 剧本行开头的 `TA_…_` 控制头（第一个 `$c` 之前）游戏不会画出来
pub(crate) fn body(s: &str) -> &str {
    let b = s.as_bytes();
    let header = b.len() > 3 && b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && b[2] == b'_';
    match s.find("$c") {
        Some(i) if header => &s[i..],
        _ => s,
    }
}

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

fn has_script_code(s: &str) -> bool {
    s.contains("$n") || s.as_bytes().windows(3).any(|w| w[0] == b'$' && w[1] == b'c' && w[2].is_ascii_digit())
}

/// 去掉控制头、`$c`、`$n` 后的台词（游戏查表用的写法）；不是剧本行的原样返回
pub(crate) fn plain(s: &str) -> String {
    if has_script_code(s) { join_source(&segments(body(s))) } else { s.to_string() }
}

/// 返回要补进索引的 (原文, 译文)。已有的原文不覆盖。
/// 原文和译文的 `$n` 段数相同时，连续的几段也各生成一条：对话框放不下时，游戏会分页分别来查。
pub fn aliases(entries: &[(String, String)]) -> Vec<(String, String)> {
    let known: HashMap<&str, &str> = entries.iter().map(|(s, t)| (s.as_str(), t.as_str())).collect();
    let mut sorted: Vec<&(String, String)> = entries.iter().filter(|(s, _)| has_script_code(s)).collect();
    sorted.sort();
    let mut whole: HashMap<String, String> = HashMap::new();
    let mut runs: HashMap<String, String> = HashMap::new();
    for (source, translated) in sorted {
        let s = segments(body(source));
        let t = segments(body(translated));
        let key = join_source(&s);
        let value = t.concat().trim().to_string();
        if !has_hangul(&key) || value.is_empty() || has_hangul(&value) {
            continue;
        }
        whole.entry(key).or_insert(value);
        if s.len() != t.len() || s.len() < 2 {
            continue;
        }
        for from in 0..s.len() {
            for to in from + 1..=s.len() {
                let key = join_source(&s[from..to]);
                let value = t[from..to].concat().trim().to_string();
                if to - from < s.len() && has_hangul(&key) && !value.is_empty() && !has_hangul(&value) {
                    runs.entry(key).or_insert(value);
                }
            }
        }
    }
    for (k, v) in runs {
        whole.entry(k).or_insert(v);
    }
    let mut out: Vec<(String, String)> = whole.into_iter().filter(|(k, _)| !known.contains_key(k.as_str())).collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(source: &str, translated: &str) -> HashMap<String, String> {
        aliases(&[(source.into(), translated.into())]).into_iter().collect()
    }

    #[test]
    fn script_line_matches_what_the_dialog_hook_asks_for() {
        let m = map(
            "TA_앉은용병1_1_0_$c1자신들을 $c3마법상단$c1인가 뭔가..$n그렇게 부르던데.",
            "TA_앉은용병1_1_0_$c1他们管自己叫什么$c3魔法商团$c1……$n好像是这么称呼的。",
        );
        assert_eq!(m["자신들을 마법상단인가 뭔가.. 그렇게 부르던데."], "他们管自己叫什么魔法商团……好像是这么称呼的。");
    }

    #[test]
    fn pages_of_a_long_line_are_found_separately() {
        let m = map("$c1앞줄이다$n가운데..$n마지막이야?", "$c1前面，$n中间……$n最后？");
        assert_eq!(m["앞줄이다 가운데.."], "前面，中间……");
        assert_eq!(m["마지막이야?"], "最后？");
    }

    #[test]
    fn space_before_newline_code_is_not_doubled() {
        let m = map("$c1이봐요. $n이건 우리요.", "$c1喂。$n这是我们。");
        assert!(m.contains_key("이봐요. 이건 우리요."));
    }

    #[test]
    fn untranslated_or_plain_lines_add_nothing() {
        assert!(map("$c1안녕", "").is_empty());
        assert!(map("안녕", "你好").is_empty());
    }
}

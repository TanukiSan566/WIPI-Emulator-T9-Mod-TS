//! 带内嵌控制码的句子（`&y` `&0` `&S` …）。
//!
//! 有些游戏的字符串里夹着颜色码，例如 `&yTip&0 DEX(민첩)은 …`：游戏自己解析，遇到 `&y` 换颜色、遇到 `&0` 换回来，
//! 然后分段绘制。钩子看到的 `tail`（从这一段开头到字符串结尾）里还留着后面的控制码，
//! 按比例去切整句译文就会把 `y` `&0` 这类控制码当成文字画出来（Loading 界面的 `yTip&0` 乱码）。
//!
//! 这里把带控制码的（原文, 译文）按控制码切成段，逐段对应：
//! - 游戏画哪一段，就只画译文里同一段，颜色和断点由游戏自己控制，译文里的控制码一个也不会被画出来；
//! - 译文的控制码个数和原文不一样（译者改动了）时，整句译文去掉控制码后在第一段画出，后面各段画空白。
//!
//! 控制码 = `&` 加一个 ASCII 字母或数字。`&` 后面跟韩文/中文（对白行首标记，如 `&그 외에는…`）不是控制码。

use std::collections::HashMap;

/// `&` 后面跟一个 ASCII 字母或数字就是控制码
fn is_code(chars: &[char], i: usize) -> bool {
    chars[i] == '&' && chars.get(i + 1).is_some_and(|c| c.is_ascii_alphanumeric())
}

/// 按控制码切段：`n` 个控制码得到 `n + 1` 段（可能为空）
pub fn split(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = vec![String::new()];
    let mut i = 0;
    while i < chars.len() {
        if is_code(&chars, i) {
            out.push(String::new());
            i += 2;
        } else {
            out.last_mut().unwrap().push(chars[i]);
            i += 1;
        }
    }
    out
}

/// 去掉内嵌颜色码：`\x0cRRGGBB` 换色、`\x08` 换回。夹在中间的颜色码不该让同一句话变成两个键
pub fn strip_colors(s: &str) -> String {
    if !has_colors(s) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\u{8}' => {}
            '\u{c}' => {
                let rest = chars.as_str();
                if rest.len() >= 6 && rest.as_bytes()[..6].iter().all(u8::is_ascii_hexdigit) {
                    chars = rest[6..].chars();
                }
            }
            _ => out.push(c),
        }
    }
    out
}

pub fn has_colors(s: &str) -> bool {
    s.contains(['\u{c}', '\u{8}'])
}

/// 以前内存扫描会丢掉开头的 `\x0c`、留下 `8E93FF대장장이` 这样的残串：去掉这 6 位色值
pub fn strip_color_residue(s: &str) -> &str {
    let b = s.as_bytes();
    let residue = b.len() > 6
        && b[..6].iter().all(|c| c.is_ascii_digit() || (b'A'..=b'F').contains(c))
        && b[..6].iter().any(|c| c.is_ascii_alphabetic())
        && s[6..].chars().next().is_some_and(|c| ('가'..='힣').contains(&c));
    if residue { &s[6..] } else { s }
}

/// 去掉所有控制码
pub fn strip(s: &str) -> String {
    split(s).concat()
}

pub fn has_code(s: &str) -> bool {
    let chars: Vec<char> = s.chars().collect();
    (0..chars.len()).any(|i| is_code(&chars, i))
}

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

#[derive(Debug, PartialEq, Eq)]
pub struct Hit {
    /// 只画这一段的译文
    pub segment: String,
    /// 这一段原文（用来算它占的宽度）
    pub segment_src: String,
    /// 从这一段到句尾所有译文（去掉控制码）：游戏一次画了跨段的文字时用
    pub rest: String,
}

pub struct Coded {
    /// 键：从某一段起到句尾去掉控制码、去掉首尾空白后的原文
    map: HashMap<String, Hit>,
}

impl Coded {
    pub fn new(entries: &[(String, String)]) -> Self {
        let mut map: HashMap<String, Hit> = HashMap::new();
        for (src, trans) in entries {
            if trans.trim().is_empty() || !has_hangul(src) || !has_code(src) {
                continue;
            }
            let ss = split(src);
            let ts = split(trans);
            let aligned = ts.len() == ss.len();
            // 空段（原文以控制码开头时的第 0 段）从不会被画，而且和下一段的键相同，必须跳过，否则会挤掉真正的段
            let first = ss.iter().position(|x| !x.is_empty()).unwrap_or(0);
            for i in 0..ss.len() {
                if ss[i].is_empty() {
                    continue;
                }
                let key = ss[i..].concat().trim().to_string();
                if key.is_empty() || !has_hangul(&key) {
                    continue;
                }
                let rest = if aligned { ts[i..].concat() } else { ts.concat() };
                let hit = if aligned {
                    Hit { segment: ts[i].clone(), segment_src: ss[i].clone(), rest }
                } else if i == first {
                    Hit { segment: ts.concat(), segment_src: ss.concat(), rest }
                } else {
                    Hit { segment: String::new(), segment_src: ss[i].clone(), rest: String::new() }
                };
                map.entry(key).or_insert(hit);
            }
        }
        Self { map }
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// `sentence`：从这一段开头到字符串结尾；`drawn`：这次实际画的那一小段。
    /// 返回 (要画的译文, 原文占位用的文字)。
    pub fn lookup(&self, sentence: &str, drawn: &str) -> Option<(String, String)> {
        if self.map.is_empty() {
            return None;
        }
        let hit = self.map.get(strip(sentence).trim())?;
        if has_code(drawn) {
            // 一次画了跨越控制码的文字：整段译文一次画完
            Some((hit.rest.clone(), strip(drawn)))
        } else {
            Some((hit.segment.clone(), hit.segment_src.clone()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(a: &str, b: &str) -> Vec<(String, String)> {
        vec![(a.to_string(), b.to_string())]
    }

    #[test]
    fn splits_and_strips() {
        assert_eq!(split("&yTip&0 DEX"), vec!["", "Tip", " DEX"]);
        assert_eq!(strip("&S튜토리얼&0"), "튜토리얼");
        // `&` 后面是字母/数字才是控制码；单独的 `&`、或后面跟韩文（对白行首标记）都是普通文字
        assert!(!has_code("A & B"));
        assert!(!has_code("&그 외에는 네가 원하는 일을 하면 된다."));
        assert_eq!(strip("F&g여신의 축복&0을"), "F여신의 축복을");
    }

    #[test]
    fn each_segment_gets_only_its_own_translation() {
        let c = Coded::new(&e("&yTip&0 DEX(민첩)은 총의 공격력을 향상시켜 줍니다.", "&yTip&0 DEX(敏捷)可提升枪械的攻击力。"));
        // 第一段：游戏画 "Tip"，tail 里还带着后面的控制码
        let (t, basis) = c.lookup("Tip&0 DEX(민첩)은 총의 공격력을 향상시켜 줍니다.", "Tip").unwrap();
        assert_eq!((t.as_str(), basis.as_str()), ("Tip", "Tip"));
        // 第二段：游戏画 " DEX(민첩)은…"，tail 从这一段开始
        let (t, _) = c.lookup(" DEX(민첩)은 총의 공격력을 향상시켜 줍니다.", " DEX(민첩)은").unwrap();
        assert_eq!(t, " DEX(敏捷)可提升枪械的攻击力。");
        assert!(!t.contains('&'));
    }

    #[test]
    fn a_draw_spanning_a_code_gets_the_whole_clean_translation() {
        let c = Coded::new(&e("&yTip&0 DEX(민첩)은 올려줍니다.", "&yTip&0 DEX(敏捷)可提升。"));
        let (t, _) = c.lookup("Tip&0 DEX(민첩)은 올려줍니다.", "Tip&0 DEX(민첩)은 올려줍니다.").unwrap();
        assert_eq!(t, "Tip DEX(敏捷)可提升。");
    }

    #[test]
    fn code_count_mismatch_draws_everything_once() {
        let c = Coded::new(&e("&S튜토리얼&0", "教程"));
        let (t, _) = c.lookup("튜토리얼&0", "튜토리얼").unwrap();
        assert_eq!(t, "教程");
    }

    #[test]
    fn menu_item_with_leading_and_trailing_code() {
        // 日志里 `PIECE 도움말&0` 就是这种：游戏画的是 `&S도움말&0` 里的一段
        let c = Coded::new(&e("&S도움말&0", "&S帮助&0"));
        let (t, basis) = c.lookup("도움말&0", "도").unwrap();
        assert_eq!((t.as_str(), basis.as_str()), ("帮助", "도움말"));
        // 译者丢了 &S（旧译文）：整句画一次，也不会漏出控制码
        let c = Coded::new(&e("&S도움말&0", "帮助&0"));
        let (t, _) = c.lookup("도움말&0", "도").unwrap();
        assert_eq!(t, "帮助");
        assert!(!t.contains('&'));
    }

    #[test]
    fn plain_sentences_are_not_touched() {
        let c = Coded::new(&e("&yTip&0 안녕하세요", "&yTip&0 你好"));
        assert!(c.lookup("전혀 다른 문장", "전").is_none());
    }
}

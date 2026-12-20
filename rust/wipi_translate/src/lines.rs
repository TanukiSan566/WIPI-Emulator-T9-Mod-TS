//! 游戏自己的换行标记 `|`。
//!
//! 逐字绘制的游戏把整段对白/说明放在一个字符串里，遇到 `|` 自己换行（`||` 是空一行），然后从下一行的第一个字
//! 重新开始画：对钩子来说那是新的一句，会再单独查一次。所以画某一行的第一个字时，只能替换**这一行**的译文：
//! 如果把整句译文（连同 `|`）一次画出来，译文会被排版折到下面几行，又和下一行自己的译文叠在一起（乱码）。

use std::collections::HashMap;

use crate::codes;

/// `tail`（从当前这个字到字符串结尾）里属于当前这一行的部分，即第一个 `|` 之前；`tail` 里没有 `|` 返回 `None`
pub fn current_line(tail: &str) -> Option<&str> {
    tail.find('|').map(|i| &tail[..i])
}

/// 第一行（第一个 `|` 之前的部分）
pub fn first(s: &str) -> &str {
    s.split('|').next().unwrap_or("")
}

/// 整句有译文时取出它的第一行。译文的 `|` 个数和原文不一样，说明译者改了行数，没法按行对应，返回 `None`
pub fn first_of_translation(src: &str, trans: &str) -> Option<String> {
    (src.matches('|').count() == trans.matches('|').count()).then(|| first(trans).to_string())
}

/// 带 `|` 的译文索引。
///
/// 游戏把整段说明/任务/物品介绍放在一个字符串里（`行1|行2||行3`），每行第一个字都按“从这个字到字符串结尾”查。
/// 译文库里只有整句一条，第 2、3 行查不到。这里把每一条「原文和译文的 `|` 个数相同」的词条按行建索引：
/// - 从第 k 行起到结尾的后缀 → 译文里同样的后缀（第 k 行第一个字查的就是它）；
/// - 单独一行 → 译文里对应的一行（把每行分开画的游戏，如帮助页）。
/// 含控制码（`&y` `&0`）的行不进索引，它们由 codes.rs 按控制码分段处理。
pub struct LineIndex {
    map: HashMap<String, String>,
}

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

impl LineIndex {
    pub fn new(entries: &[(String, String)]) -> Self {
        let mut map: HashMap<String, String> = HashMap::new();
        for (src, trans) in entries {
            if trans.trim().is_empty() || !src.contains('|') || src.matches('|').count() != trans.matches('|').count() {
                continue;
            }
            let sl: Vec<&str> = src.split('|').collect();
            let tl: Vec<&str> = trans.split('|').collect();
            for k in 0..sl.len() {
                let suffix = sl[k..].join("|");
                let tsuffix = tl[k..].join("|");
                if has_hangul(&suffix) && !codes::has_code(&suffix) && !tsuffix.trim().is_empty() {
                    map.entry(suffix.trim().to_string()).or_insert(tsuffix);
                }
                let one = sl[k].trim();
                if has_hangul(one) && !codes::has_code(one) && !tl[k].trim().is_empty() {
                    map.entry(one.to_string()).or_insert_with(|| tl[k].trim().to_string());
                }
            }
        }
        Self { map }
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn get(&self, text: &str) -> Option<String> {
        self.map.get(text.trim()).cloned()
    }
}

/// 要画出去的译文去掉控制码：游戏画的是已替换的文字，控制码画出来就是 `&o` 乱码
pub fn clean(s: &str) -> String {
    codes::strip(s)
}

#[cfg(test)]
mod tests {
    use super::*;


    fn e(a: &str, b: &str) -> Vec<(String, String)> {
        vec![(a.to_string(), b.to_string())]
    }

    #[test]
    fn every_line_of_a_multiline_entry_is_found_from_its_own_first_glyph() {
        let idx = LineIndex::new(&e("레벨업시 2개의 스탯포인트가 주어진다.||STR: 검의 공격력|DEX: 총의 공격력", "升级时获得2点属性点。||STR：剑的攻击力|DEX：枪的攻击力"));
        assert_eq!(idx.get("레벨업시 2개의 스탯포인트가 주어진다.||STR: 검의 공격력|DEX: 총의 공격력").as_deref(), Some("升级时获得2点属性点。||STR：剑的攻击力|DEX：枪的攻击力"));
        let t = idx.get("STR: 검의 공격력|DEX: 총의 공격력").unwrap();
        assert_eq!(first_of_translation("STR: 검의 공격력|DEX: 총의 공격력", &t).as_deref(), Some("STR：剑的攻击力"));
        assert_eq!(idx.get("DEX: 총의 공격력").as_deref(), Some("DEX：枪的攻击力"));
        assert_eq!(idx.get("  STR: 검의 공격력 ").as_deref(), Some("STR：剑的攻击力"));
    }

    #[test]
    fn different_line_counts_or_codes_stay_out_of_the_index() {
        assert!(LineIndex::new(&e("가나|다라", "甲乙丙丁")).is_empty());
        let idx = LineIndex::new(&e("투베크의 &o바론&0에게|&y대화 퀘스트&0", "图贝克的&o巴伦&0|&y对话任务&0"));
        assert!(idx.get("&y대화 퀘스트&0").is_none());
        assert_eq!(clean("图贝克佣兵团的铁匠&o巴伦&0在等你"), "图贝克佣兵团的铁匠巴伦在等你");
    }

    #[test]
    fn only_the_current_line_is_replaced() {
        assert_eq!(current_line("[입단 시험] 퀘스트 완료|경험치 100 획득"), Some("[입단 시험] 퀘스트 완료"));
        assert_eq!(current_line("다음레벨|공격력 180%"), Some("다음레벨"));
        assert_eq!(current_line("경험치 100 획득"), None);
        // `||` 空一行：下一行从第二个 `|` 之后开始，前一行是空的
        assert_eq!(current_line("|다음레벨"), Some(""));
    }

    #[test]
    fn translation_lines_must_line_up() {
        assert_eq!(first_of_translation("가|나", "甲|乙").as_deref(), Some("甲"));
        assert_eq!(first_of_translation("가||나", "甲||乙").as_deref(), Some("甲"));
        // 译者把两行并成一行：不能按行取
        assert_eq!(first_of_translation("가|나", "甲乙"), None);
        // 单行
        assert_eq!(first_of_translation("가나", "甲乙").as_deref(), Some("甲乙"));
    }
}

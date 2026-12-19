//! 游戏自己的换行标记 `|`。
//!
//! 逐字绘制的游戏把整段对白/说明放在一个字符串里，遇到 `|` 自己换行（`||` 是空一行），然后从下一行的第一个字
//! 重新开始画：对钩子来说那是新的一句，会再单独查一次。所以画某一行的第一个字时，只能替换**这一行**的译文：
//! 如果把整句译文（连同 `|`）一次画出来，译文会被排版折到下面几行，又和下一行自己的译文叠在一起（乱码）。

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

#[cfg(test)]
mod tests {
    use super::*;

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

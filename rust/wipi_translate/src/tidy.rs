//! 译文里的“中韩夹杂”整理。
//!
//! 机器翻译/半成品译文常把韩文助词原样留在中文后面（`现金 500韩元의 信息使用费가 收取`）。
//! 导入时把**紧跟在汉字/数字/字母后面、单独成词的韩文助词**去掉或换成对应的中文（의→的、와/과→和），
//! 其余助词删掉让句子读起来通顺。真正的韩文词（`포션`、`완료`…）不动——它们需要重新翻译，由检查脚本列出。

use std::borrow::Cow;

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

fn is_han(c: char) -> bool {
    ('\u{4e00}'..='\u{9fff}').contains(&c)
}

/// 助词 → 替换文字（空串 = 直接删掉）
fn particle(run: &str) -> Option<&'static str> {
    Some(match run {
        "의" => "的",
        "와" | "과" => "和",
        "이" | "가" | "은" | "는" | "을" | "를" | "도" | "에" | "에서" | "에게" | "로" | "으로" | "만" | "까지" | "부터" | "이나" | "나" => "",
        _ => return None,
    })
}

/// 去掉夹在中文里的韩文助词；没有“中文 + 韩文”夹杂时原样返回
pub fn tidy_mixed(text: &str) -> Cow<'_, str> {
    if !(text.chars().any(is_han) && text.chars().any(is_hangul)) {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut changed = false;
    while i < chars.len() {
        if !is_hangul(chars[i]) {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && is_hangul(chars[i]) {
            i += 1;
        }
        let run: String = chars[start..i].iter().collect();
        let attached = start > 0 && (is_han(chars[start - 1]) || chars[start - 1].is_ascii_alphanumeric() || matches!(chars[start - 1], ')' | '）' | ']' | '」' | '%'));
        let ends = i >= chars.len() || !chars[i].is_ascii_alphanumeric() && chars[i] != '%';
        match particle(&run) {
            Some(replacement) if attached && ends => {
                out.push_str(replacement);
                changed = true;
                // 删掉助词后两边都是空格时只留一个
                if replacement.is_empty() && out.ends_with(' ') && chars.get(i) == Some(&' ') {
                    i += 1;
                }
            }
            _ => out.push_str(&run),
        }
    }
    if changed { Cow::Owned(out) } else { Cow::Borrowed(text) }
}

/// 译文里还剩多少个韩文音节（检查用）
pub fn hangul_left(text: &str) -> usize {
    text.chars().filter(|&c| is_hangul(c)).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_after_chinese_are_dropped() {
        assert_eq!(tidy_mixed("现金 500韩元의 信息使用费가 收取. 是否支付?(通话费另计, 自动保存)"), "现金 500韩元的 信息使用费 收取. 是否支付?(通话费另计, 自动保存)");
        assert_eq!(tidy_mixed("5 KOIN이 扣除. 是否支付?"), "5 KOIN 扣除. 是否支付?");
        assert_eq!(tidy_mixed("现金 1000韩元(10 KOIN)이 필요. 请选择支付方式"), "现金 1000韩元(10 KOIN) 필요. 请选择支付方式");
        assert_eq!(tidy_mixed("KOIN不足. www.gpang.com에서 KOIN充值后再使用."), "KOIN不足. www.gpang.com KOIN充值后再使用.");
    }

    #[test]
    fn real_korean_words_stay() {
        assert_eq!(tidy_mixed("소형体力포션 X 5"), "소형体力포션 X 5");
        assert_eq!(tidy_mixed("입단 시험] 任务 완료|经验值 100 획득"), "입단 시험] 任务 완료|经验值 100 획득");
        // 纯中文/纯韩文不动
        assert_eq!(tidy_mixed("你好"), "你好");
        assert_eq!(tidy_mixed("이 곳은 의미가 있다"), "이 곳은 의미가 있다");
        assert_eq!(hangul_left("任务 완료"), 2);
    }

    #[test]
    fn placeholders_and_codes_survive() {
        assert_eq!(tidy_mixed("%d체력을 회복"), "%d体力回复".replace("体力回复", "체력을 회복"));
        assert_eq!(tidy_mixed("需要现金%d元(%d KOIN)이 필요"), "需要现金%d元(%d KOIN) 필요");
    }
}

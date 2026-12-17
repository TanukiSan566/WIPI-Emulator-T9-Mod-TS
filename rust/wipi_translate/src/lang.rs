//! 언어 코드 변환과 "번역이 필요한 문장인가" 판별.

/// (코드, 표시 이름)
pub const LANGUAGES: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("ru", "Русский"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("pt", "Português"),
    ("it", "Italiano"),
    ("vi", "Tiếng Việt"),
    ("th", "ไทย"),
    ("id", "Bahasa Indonesia"),
    ("ar", "العربية"),
    ("tr", "Türkçe"),
];

/// 사람이 읽는 영어 언어 이름 (AI 프롬프트용)
pub fn english_name(code: &str) -> &'static str {
    match code {
        "zh-CN" => "Simplified Chinese",
        "zh-TW" => "Traditional Chinese",
        "en" => "English",
        "ja" => "Japanese",
        "ko" => "Korean",
        "ru" => "Russian",
        "es" => "Spanish",
        "fr" => "French",
        "de" => "German",
        "pt" => "Portuguese",
        "it" => "Italian",
        "vi" => "Vietnamese",
        "th" => "Thai",
        "id" => "Indonesian",
        "ar" => "Arabic",
        "tr" => "Turkish",
        _ => "English",
    }
}

pub fn google(code: &str) -> &str {
    code
}

pub fn microsoft(code: &str) -> &str {
    match code {
        "zh-CN" => "zh-Hans",
        "zh-TW" => "zh-Hant",
        "pt" => "pt",
        other => other,
    }
}

pub fn deepl(code: &str) -> &'static str {
    match code {
        "zh-CN" | "zh-TW" => "ZH",
        "en" => "EN-US",
        "ja" => "JA",
        "ko" => "KO",
        "ru" => "RU",
        "es" => "ES",
        "fr" => "FR",
        "de" => "DE",
        "pt" => "PT-BR",
        "it" => "IT",
        "id" => "ID",
        "tr" => "TR",
        "ar" => "AR",
        _ => "EN-US",
    }
}

/// DeepL 비공식 JSON-RPC는 접미사 없는 코드를 쓴다
pub fn deepl_rpc(code: &str) -> &'static str {
    match deepl(code) {
        "EN-US" => "EN",
        "PT-BR" => "PT",
        other => other,
    }
}

pub fn baidu(code: &str) -> &'static str {
    match code {
        "zh-CN" => "zh",
        "zh-TW" => "cht",
        "en" => "en",
        "ja" => "jp",
        "ko" => "kor",
        "ru" => "ru",
        "es" => "spa",
        "fr" => "fra",
        "de" => "de",
        "pt" => "pt",
        "it" => "it",
        "vi" => "vie",
        "th" => "th",
        "ar" => "ara",
        _ => "en",
    }
}

pub fn youdao(code: &str) -> &'static str {
    match code {
        "zh-CN" => "zh-CHS",
        "zh-TW" => "zh-CHT",
        "en" => "en",
        "ja" => "ja",
        "ko" => "ko",
        "ru" => "ru",
        "es" => "es",
        "fr" => "fr",
        "de" => "de",
        "pt" => "pt",
        "it" => "it",
        "vi" => "vi",
        "th" => "th",
        "id" => "id",
        "ar" => "ar",
        _ => "en",
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Hangul,
    Kana,
    Han,
    Cyrillic,
    Latin,
    Other,
}

fn script_of(c: char) -> Option<Script> {
    let u = c as u32;
    Some(match u {
        0xAC00..=0xD7A3 | 0x1100..=0x11FF | 0x3130..=0x318F => Script::Hangul,
        0x3040..=0x30FF | 0x31F0..=0x31FF => Script::Kana,
        0x4E00..=0x9FFF | 0x3400..=0x4DBF => Script::Han,
        0x0400..=0x04FF => Script::Cyrillic,
        0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F => Script::Latin,
        0x0E00..=0x0E7F | 0x0600..=0x06FF => Script::Other,
        _ => return None,
    })
}

fn target_accepts(target: &str, s: Script) -> bool {
    match target {
        "zh-CN" | "zh-TW" => matches!(s, Script::Han),
        "ja" => matches!(s, Script::Han | Script::Kana),
        "ko" => matches!(s, Script::Hangul),
        "ru" => matches!(s, Script::Cyrillic),
        "th" | "ar" => matches!(s, Script::Other),
        _ => matches!(s, Script::Latin),
    }
}

/// 이 문장을 번역해야 하는가. 목표 언어의 문자만 있거나, 숫자·기호뿐이면 건너뛴다.
/// 영어 등 라틴 문자는 `translate_latin`이 켜졌을 때만 외국어로 취급한다.
pub fn needs_translation(text: &str, target: &str, translate_latin: bool) -> bool {
    let mut foreign = 0usize;
    let mut latin_letters = 0usize;
    for c in text.chars() {
        let Some(s) = script_of(c) else { continue };
        if s == Script::Latin && !target_accepts(target, Script::Latin) {
            latin_letters += 1;
            continue;
        }
        if !target_accepts(target, s) {
            // 목표가 한자를 쓰는 언어가 아닌데 가나가 섞인 한자는 일본어로 본다 — 어쨌든 외국어
            foreign += 1;
        }
    }
    if foreign > 0 {
        return true;
    }
    translate_latin && latin_letters >= 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn korean_needs_translation_for_every_target() {
        for (code, _) in LANGUAGES {
            if *code == "ko" {
                continue;
            }
            assert!(needs_translation("게임 시작", code, false), "{code}");
        }
    }

    #[test]
    fn target_script_is_left_alone() {
        assert!(!needs_translation("开始游戏", "zh-CN", false));
        assert!(!needs_translation("게임", "ko", false));
        assert!(!needs_translation("Привет", "ru", false));
        assert!(needs_translation("ゲーム", "zh-CN", false));
        assert!(!needs_translation("ゲーム", "ja", false));
    }

    #[test]
    fn numbers_and_symbols_are_skipped() {
        assert!(!needs_translation("1234 / 5678", "zh-CN", false));
        assert!(!needs_translation("★ ■ ▶ 100%", "en", false));
        assert!(!needs_translation("", "en", false));
    }

    #[test]
    fn latin_only_when_enabled() {
        assert!(!needs_translation("Start Game", "zh-CN", false));
        assert!(needs_translation("Start Game", "zh-CN", true));
        assert!(!needs_translation("Start Game", "en", true));
        assert!(needs_translation("Start Game", "ru", true));
    }
}

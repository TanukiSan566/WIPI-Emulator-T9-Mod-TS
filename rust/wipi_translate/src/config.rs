//! 호스트(UI)가 JSON으로 넘겨주는 번역 설정.

use serde::Deserialize;

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// 번역 사용 여부
    pub enabled: bool,
    /// 목표 언어 코드 (zh-CN, zh-TW, en, ja, ko, ru, es, fr, de, pt, it, vi, th, id, ar, tr)
    pub target: String,
    /// 번역 방식: "machine"(기계 번역) | "ai"(AI 번역). 두 기능은 설정도 따로 쓴다.
    pub translator: String,
    /// 기계 번역 엔진: mlkit(기기 안, Android) | local(기기 안 Hy-MT 모델, Android) | google | deepl_free | deepl | baidu | youdao  (microsoft는 폐지 — google로 취급)
    pub engine: String,
    /// 주 엔진이 실패하면 키가 필요 없는 다른 엔진으로 넘어간다
    pub fallback: bool,
    /// 처음 보는 문장은 번역이 끝날 때까지 게임을 잠깐 멈추고 기다린다 (원문이 비치지 않게)
    pub wait_on_miss: bool,
    /// 기다리는 최대 시간(ms)
    pub wait_ms: u64,
    /// 영어(라틴 문자) 문장도 번역할지
    pub translate_latin: bool,

    pub baidu_appid: String,
    pub baidu_key: String,
    pub youdao_appkey: String,
    pub youdao_secret: String,
    pub deepl_key: String,
    /// AI 제공자: openai | deepseek | custom(OpenAI 호환 주소 직접 입력)
    pub ai_provider: String,
    pub openai_key: String,
    /// 비어 있으면 gpt-4o-mini
    pub openai_model: String,
    pub deepseek_key: String,
    /// 비어 있으면 deepseek-chat
    pub deepseek_model: String,
    /// custom 제공자: OpenAI 호환 API 주소 (예: http://host:11434/v1)
    pub ai_base: String,
    pub ai_key: String,
    pub ai_model: String,
    /// 비어 있으면 기본 프롬프트 ({lang} = 목표 언어 이름)
    pub ai_prompt: String,
    /// 게임 원문을 `source.txt`에 기록할지
    pub record_source: bool,
    /// 程序替换翻译：对自带字库画字的游戏（专用适配）是否启用替换
    pub game_text: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            enabled: true,
            target: "zh-CN".into(),
            translator: "machine".into(),
            engine: "google".into(),
            fallback: true,
            wait_on_miss: false,
            wait_ms: 1200,
            translate_latin: false,
            baidu_appid: String::new(),
            baidu_key: String::new(),
            youdao_appkey: String::new(),
            youdao_secret: String::new(),
            deepl_key: String::new(),
            ai_provider: "deepseek".into(),
            openai_key: String::new(),
            openai_model: String::new(),
            deepseek_key: String::new(),
            deepseek_model: String::new(),
            record_source: true,
            game_text: true,
            ai_base: String::new(),
            ai_key: String::new(),
            ai_model: String::new(),
            ai_prompt: String::new(),
        }
    }
}

/// AI 호출에 실제로 쓰는 접속 정보
#[derive(Clone, Debug, PartialEq)]
pub struct AiEndpoint {
    pub base: String,
    pub key: String,
    pub model: String,
}

impl Config {
    /// 선택한 제공자에 맞는 주소·키·모델 (비어 있는 값은 제공자 기본값)
    pub fn ai_endpoint(&self) -> AiEndpoint {
        let pick = |v: &str, d: &str| if v.trim().is_empty() { d.to_string() } else { v.trim().to_string() };
        match self.ai_provider.as_str() {
            "openai" => AiEndpoint { base: "https://api.openai.com/v1".into(), key: self.openai_key.trim().into(), model: pick(&self.openai_model, "gpt-4o-mini") },
            "custom" => AiEndpoint { base: self.ai_base.trim().trim_end_matches('/').into(), key: self.ai_key.trim().into(), model: self.ai_model.trim().into() },
            _ => AiEndpoint { base: "https://api.deepseek.com".into(), key: self.deepseek_key.trim().into(), model: pick(&self.deepseek_model, "deepseek-chat") },
        }
    }

    pub fn use_ai(&self) -> bool {
        self.translator == "ai"
    }

    pub fn from_json(json: &str) -> anyhow::Result<Self> {
        Ok(serde_json::from_str(json)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_json_uses_defaults() {
        let c = Config::from_json(r#"{"target":"ru","engine":"baidu","wait_ms":500}"#).unwrap();
        assert_eq!(c.target, "ru");
        assert_eq!(c.engine, "baidu");
        assert_eq!(c.wait_ms, 500);
        assert!(c.enabled && c.fallback && !c.wait_on_miss);
        assert!(!c.use_ai());
    }

    #[test]
    fn ai_providers_resolve_endpoints() {
        let c = Config::from_json(r#"{"translator":"ai","ai_provider":"deepseek","deepseek_key":" sk-d "}"#).unwrap();
        let e = c.ai_endpoint();
        assert!(c.use_ai());
        assert_eq!((e.base.as_str(), e.key.as_str(), e.model.as_str()), ("https://api.deepseek.com", "sk-d", "deepseek-chat"));
        let o = Config::from_json(r#"{"ai_provider":"openai","openai_key":"k","openai_model":"gpt-4.1"}"#).unwrap().ai_endpoint();
        assert_eq!((o.base.as_str(), o.model.as_str()), ("https://api.openai.com/v1", "gpt-4.1"));
        let u = Config::from_json(r#"{"ai_provider":"custom","ai_base":"http://x/v1/","ai_model":"m"}"#).unwrap().ai_endpoint();
        assert_eq!(u.base, "http://x/v1");
    }
}

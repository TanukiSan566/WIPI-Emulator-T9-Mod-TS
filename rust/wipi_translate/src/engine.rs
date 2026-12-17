//! 번역 엔진들. 모두 `Engine::translate`로 문장 묶음을 한 번에 번역한다.
//!
//! 키가 필요 없는 엔진(google·deepl_free)은 공식 문서가 없는 공개 주소를 쓰므로
//! 막히거나 바뀔 수 있다 — 그래서 실패하면 다른 엔진으로 자동 전환한다 (`service`).

use std::{
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{config::Config, lang};

pub trait Engine: Send + Sync {
    fn name(&self) -> &'static str;
    /// `texts`를 `target`(zh-CN 같은 우리 코드)으로 번역. 결과 길이는 입력과 같아야 한다.
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>>;
    /// 联网引擎：网络出错时等一下再试一次
    fn online(&self) -> bool {
        false
    }
    /// 키 없이 쓸 수 있는가 (자동 전환 후보)
    fn keyless(&self) -> bool {
        false
    }
    /// 한 번에 보낼 (최대 문장 수, 최대 글자 수)
    fn batch_hint(&self) -> (usize, usize) {
        (8, 1200)
    }
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(5))
        .timeout(Duration::from_secs(12))
        .user_agent("Mozilla/5.0 (Linux; Android 13) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Mobile Safari/537.36")
        .build()
}

/// HTTP 429: 서버가 "너무 자주 요청했다"고 했다. `retry_after`는 서버가 알려 준 대기 시간(있으면).
/// 스케줄러(`service`)가 이 오류를 보면 그 엔진을 잠시 쉬게 하고, 쉬는 시간을 점점 늘린다.
#[derive(Debug)]
pub struct RateLimited {
    pub retry_after: Option<Duration>,
}

impl std::fmt::Display for RateLimited {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.retry_after {
            Some(d) => write!(f, "HTTP 429 (retry after {}s)", d.as_secs()),
            None => write!(f, "HTTP 429"),
        }
    }
}

impl std::error::Error for RateLimited {}

fn http_err(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::Status(429, resp) => {
            let retry_after = resp.header("retry-after").and_then(|v| v.trim().parse::<u64>().ok()).map(Duration::from_secs);
            anyhow::Error::new(RateLimited { retry_after })
        }
        ureq::Error::Status(code, resp) => {
            let body = resp.into_string().unwrap_or_default();
            anyhow!("HTTP {code}: {}", body.chars().take(160).collect::<String>())
        }
        other => anyhow!("network: {other}"),
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", url_encode(k), url_encode(v))).collect::<Vec<_>>().join("&")
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn salt() -> String {
    format!("{}", now_ms() % 1_000_000_007)
}

/// 개행이 들어 있는 문장은 한 줄로 묶을 수 없으므로 개별 처리한다.
fn batchable(texts: &[String]) -> bool {
    texts.iter().all(|t| !t.contains('\n') && !t.contains('\r'))
}

// ───────────────────────── Google (키 없음) ─────────────────────────

pub struct Google {
    agent: ureq::Agent,
}

impl Google {
    pub fn new() -> Self {
        Self { agent: agent() }
    }

    pub fn parse(body: &str) -> Result<String> {
        let v: Value = serde_json::from_str(body).context("google: not json")?;
        let segments = v.get(0).and_then(Value::as_array).ok_or_else(|| anyhow!("google: unexpected shape"))?;
        let mut out = String::new();
        for seg in segments {
            if let Some(t) = seg.get(0).and_then(Value::as_str) {
                out.push_str(t);
            }
        }
        if out.is_empty() {
            bail!("google: empty result");
        }
        Ok(out)
    }

    fn one(&self, text: &str, target: &str) -> Result<String> {
        let url = format!("https://translate.googleapis.com/translate_a/single?client=gtx&sl=auto&tl={}&dt=t", url_encode(lang::google(target)));
        let body = self
            .agent
            .post(&url)
            .set("Content-Type", "application/x-www-form-urlencoded")
            .send_string(&form(&[("q", text)]))
            .map_err(http_err)?
            .into_string()?;
        Self::parse(&body)
    }
}

impl Engine for Google {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "google"
    }
    fn keyless(&self) -> bool {
        true
    }
    /// 一次尽量多发：接口单次约 5000 字符
    fn batch_hint(&self) -> (usize, usize) {
        (200, 4500)
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        google_batch(texts, &mut |joined| self.one(joined, target), Duration::from_millis(700))
    }
}

/// 把多句（含句内换行）按行拼成一个请求，再按行数拆回去。
/// 行数对不上时对半拆开重发，而不是一下子退回逐句请求（那样会立刻 429）。
fn google_batch(texts: &[String], send: &mut dyn FnMut(&str) -> Result<String>, pause: Duration) -> Result<Vec<String>> {
    if texts.len() == 1 {
        return Ok(vec![send(&texts[0])?]);
    }
    let counts: Vec<usize> = texts.iter().map(|t| t.split('\n').count()).collect();
    let joined = texts.join("\n").replace('\r', "");
    let out = send(&joined)?;
    let lines: Vec<&str> = out.trim_end_matches(['\n', '\r']).split('\n').map(|l| l.trim_end_matches('\r')).collect();
    if lines.len() == counts.iter().sum::<usize>() {
        let mut rest = &lines[..];
        return Ok(counts
            .iter()
            .map(|&n| {
                let (head, tail) = rest.split_at(n);
                rest = tail;
                head.join("\n")
            })
            .collect());
    }
    let (left, right) = texts.split_at(texts.len() / 2);
    std::thread::sleep(pause);
    let mut result = google_batch(left, send, pause)?;
    std::thread::sleep(pause);
    result.extend(google_batch(right, send, pause)?);
    Ok(result)
}

#[cfg(test)]
mod google_batch_tests {
    use super::*;

    fn texts() -> Vec<String> {
        vec!["a".into(), "b\nc".into(), "d".into()]
    }

    #[test]
    fn sends_everything_at_once_and_splits_back() {
        let mut calls = 0;
        let out = google_batch(&texts(), &mut |s| { calls += 1; Ok(s.to_uppercase()) }, Duration::ZERO).unwrap();
        assert_eq!(out, vec!["A", "B\nC", "D"]);
        assert_eq!(calls, 1);
    }

    #[test]
    fn halves_when_line_count_is_wrong() {
        let out = google_batch(&texts(), &mut |s| Ok(if s.starts_with("a\n") { "merged".into() } else { s.to_uppercase() }), Duration::ZERO).unwrap();
        assert_eq!(out, vec!["a".to_uppercase(), "B\nC".into(), "D".into()]);
    }
}

// ───────────────────────── DeepL 비공식 (키 없음, 자주 막힘) ─────────────────────────

pub struct DeeplFree {
    agent: ureq::Agent,
}

impl DeeplFree {
    pub fn new() -> Self {
        Self { agent: agent() }
    }

    /// DeepL 웹 클라이언트가 보내는 요청 본문 (timestamp·공백 규칙 포함)
    pub fn build_body(text: &str, target: &str, id: u64, now_ms: u128) -> String {
        let i_count = text.chars().filter(|c| *c == 'i').count() as u128;
        let ts = if i_count == 0 {
            now_ms
        } else {
            let n = i_count + 1;
            now_ms - now_ms % n + n
        };
        let body = json!({
            "jsonrpc": "2.0",
            "method": "LMT_handle_texts",
            "params": {
                "splitting": "newlines",
                "lang": { "source_lang_user_selected": "auto", "target_lang": lang::deepl_rpc(target) },
                "texts": [{ "text": text, "requestAlternatives": 0 }],
                "timestamp": ts as u64,
            },
            "id": id,
        })
        .to_string();
        if (id + 5) % 29 == 0 || (id + 3) % 13 == 0 {
            body.replacen("\"method\":\"", "\"method\" : \"", 1)
        } else {
            body.replacen("\"method\":\"", "\"method\": \"", 1)
        }
    }

    pub fn parse(body: &str) -> Result<String> {
        let v: Value = serde_json::from_str(body).context("deepl_free: not json")?;
        if let Some(err) = v.get("error") {
            bail!("deepl_free: {err}");
        }
        v.pointer("/result/texts/0/text")
            .and_then(Value::as_str)
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("deepl_free: empty result"))
    }
}

impl Engine for DeeplFree {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "deepl_free"
    }
    fn keyless(&self) -> bool {
        true
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        texts
            .iter()
            .map(|t| {
                let id = 8_300_000 + (now_ms() % 90_000) as u64;
                let body = Self::build_body(t, target, id, now_ms());
                let resp = self
                    .agent
                    .post("https://www2.deepl.com/jsonrpc")
                    .set("Content-Type", "application/json")
                    .set("Accept", "*/*")
                    .set("x-app-os-name", "iOS")
                    .set("x-app-os-version", "16.3.0")
                    .set("x-app-device", "iPhone13,2")
                    .set("x-app-build", "510265")
                    .set("x-app-version", "2.9.1")
                    .set("User-Agent", "DeepL-iOS/2.9.1 iOS 16.3.0 (iPhone13,2)")
                    .send_string(&body)
                    .map_err(http_err)?
                    .into_string()?;
                Self::parse(&resp)
            })
            .collect()
    }
}

// ───────────────────────── DeepL 공식 API (키) ─────────────────────────

pub struct Deepl {
    agent: ureq::Agent,
    key: String,
}

impl Deepl {
    pub fn new(key: &str) -> Self {
        Self { agent: agent(), key: key.trim().to_string() }
    }

    pub fn endpoint(key: &str) -> &'static str {
        if key.ends_with(":fx") { "https://api-free.deepl.com/v2/translate" } else { "https://api.deepl.com/v2/translate" }
    }

    pub fn parse(body: &str, expected: usize) -> Result<Vec<String>> {
        let v: Value = serde_json::from_str(body).context("deepl: not json")?;
        let arr = v.get("translations").and_then(Value::as_array).ok_or_else(|| anyhow!("deepl: {}", body.chars().take(120).collect::<String>()))?;
        let out: Vec<String> = arr.iter().map(|t| t.get("text").and_then(Value::as_str).unwrap_or("").to_string()).collect();
        if out.len() != expected {
            bail!("deepl: bad result");
        }
        Ok(out)
    }
}

impl Engine for Deepl {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "deepl"
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        if self.key.is_empty() {
            bail!("deepl: API key not set");
        }
        let mut pairs: Vec<(&str, &str)> = texts.iter().map(|t| ("text", t.as_str())).collect();
        pairs.push(("target_lang", lang::deepl(target)));
        let body = self
            .agent
            .post(Self::endpoint(&self.key))
            .set("Authorization", &format!("DeepL-Auth-Key {}", self.key))
            .set("Content-Type", "application/x-www-form-urlencoded")
            .send_string(&form(&pairs))
            .map_err(http_err)?
            .into_string()?;
        Self::parse(&body, texts.len())
    }
}

// ───────────────────────── 바이두 (키) ─────────────────────────

pub struct Baidu {
    agent: ureq::Agent,
    appid: String,
    key: String,
}

impl Baidu {
    pub fn new(appid: &str, key: &str) -> Self {
        Self { agent: agent(), appid: appid.trim().into(), key: key.trim().into() }
    }

    pub fn sign(appid: &str, q: &str, salt: &str, key: &str) -> String {
        format!("{:x}", md5::compute(format!("{appid}{q}{salt}{key}")))
    }

    pub fn parse(body: &str) -> Result<Vec<String>> {
        let v: Value = serde_json::from_str(body).context("baidu: not json")?;
        if let Some(code) = v.get("error_code") {
            bail!("baidu: error {code} {}", v.get("error_msg").and_then(Value::as_str).unwrap_or(""));
        }
        let arr = v.get("trans_result").and_then(Value::as_array).ok_or_else(|| anyhow!("baidu: no result"))?;
        Ok(arr.iter().map(|t| t.get("dst").and_then(Value::as_str).unwrap_or("").to_string()).collect())
    }

    fn call(&self, q: &str, target: &str) -> Result<Vec<String>> {
        let salt = salt();
        let sign = Self::sign(&self.appid, q, &salt, &self.key);
        let body = self
            .agent
            .post("https://fanyi-api.baidu.com/api/trans/vip/translate")
            .set("Content-Type", "application/x-www-form-urlencoded")
            .send_string(&form(&[("q", q), ("from", "auto"), ("to", lang::baidu(target)), ("appid", &self.appid), ("salt", &salt), ("sign", &sign)]))
            .map_err(http_err)?
            .into_string()?;
        Self::parse(&body)
    }
}

impl Engine for Baidu {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "baidu"
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        if self.appid.is_empty() || self.key.is_empty() {
            bail!("baidu: appid/key not set");
        }
        // 바이두는 줄바꿈으로 여러 문장을 한 번에 받는다 (표준 요금제는 초당 1건이라 묶는 편이 낫다)
        if texts.len() > 1 && batchable(texts) {
            if let Ok(out) = self.call(&texts.join("\n"), target)
                && out.len() == texts.len()
            {
                return Ok(out);
            }
        }
        let mut result = Vec::new();
        for t in texts {
            let out = self.call(t, target)?;
            result.push(out.join("\n"));
        }
        Ok(result)
    }
}

// ───────────────────────── 유다오 (키) ─────────────────────────

pub struct Youdao {
    agent: ureq::Agent,
    app_key: String,
    secret: String,
}

impl Youdao {
    pub fn new(app_key: &str, secret: &str) -> Self {
        Self { agent: agent(), app_key: app_key.trim().into(), secret: secret.trim().into() }
    }

    fn truncate(q: &str) -> String {
        let chars: Vec<char> = q.chars().collect();
        if chars.len() <= 20 {
            q.to_string()
        } else {
            format!("{}{}{}", chars[..10].iter().collect::<String>(), chars.len(), chars[chars.len() - 10..].iter().collect::<String>())
        }
    }

    pub fn sign(app_key: &str, q: &str, salt: &str, curtime: &str, secret: &str) -> String {
        let input = format!("{app_key}{}{salt}{curtime}{secret}", Self::truncate(q));
        Sha256::digest(input.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
    }

    pub fn parse(body: &str) -> Result<String> {
        let v: Value = serde_json::from_str(body).context("youdao: not json")?;
        let code = v.get("errorCode").and_then(Value::as_str).unwrap_or("?");
        if code != "0" {
            bail!("youdao: errorCode {code}");
        }
        let arr = v.get("translation").and_then(Value::as_array).ok_or_else(|| anyhow!("youdao: no translation"))?;
        Ok(arr.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"))
    }
}

impl Engine for Youdao {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "youdao"
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        if self.app_key.is_empty() || self.secret.is_empty() {
            bail!("youdao: appKey/secret not set");
        }
        texts
            .iter()
            .map(|q| {
                let salt = salt();
                let curtime = (now_ms() / 1000).to_string();
                let sign = Self::sign(&self.app_key, q, &salt, &curtime, &self.secret);
                let body = self
                    .agent
                    .post("https://openapi.youdao.com/api")
                    .set("Content-Type", "application/x-www-form-urlencoded")
                    .send_string(&form(&[
                        ("q", q),
                        ("from", "auto"),
                        ("to", lang::youdao(target)),
                        ("appKey", &self.app_key),
                        ("salt", &salt),
                        ("sign", &sign),
                        ("signType", "v3"),
                        ("curtime", &curtime),
                    ]))
                    .map_err(http_err)?
                    .into_string()?;
                Self::parse(&body)
            })
            .collect()
    }
}

// ───────────────────────── AI (OpenAI 호환 API) ─────────────────────────

pub struct Ai {
    agent: ureq::Agent,
    base: String,
    key: String,
    model: String,
    prompt: String,
}

impl Ai {
    pub fn new(cfg: &Config) -> Self {
        let ep = cfg.ai_endpoint();
        Self {
            agent: ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(8)).timeout(Duration::from_secs(90)).build(),
            base: ep.base,
            key: ep.key,
            model: ep.model,
            prompt: cfg.ai_prompt.trim().to_string(),
        }
    }

    pub fn system_prompt(custom: &str, target: &str) -> String {
        let name = lang::english_name(target);
        let base = if custom.is_empty() {
            format!(
                "You are a professional video-game localizer translating text from old Korean feature-phone games into {name}. \
                 Translate naturally and concisely (screen space is tiny). Keep numbers, symbols, %d/%s/{{0}} placeholders, and line breaks unchanged. \
                 Keep proper nouns consistent. Do not explain anything."
            )
        } else {
            custom.replace("{lang}", name)
        };
        format!("{base}\nThe user sends a JSON array of strings. Reply with ONLY a JSON array of the same length containing the translations in the same order.")
    }

    /// 모델 답변에서 JSON 문자열 배열을 꺼낸다 (코드 펜스·앞뒤 설명 허용)
    pub fn parse_array(content: &str, expected: usize) -> Result<Vec<String>> {
        let start = content.find('[').ok_or_else(|| anyhow!("ai: no json array"))?;
        let end = content.rfind(']').ok_or_else(|| anyhow!("ai: no json array end"))?;
        let v: Value = serde_json::from_str(&content[start..=end]).context("ai: bad json array")?;
        let arr = v.as_array().ok_or_else(|| anyhow!("ai: not an array"))?;
        let out: Vec<String> = arr.iter().map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).collect();
        if out.len() != expected {
            bail!("ai: expected {expected} items, got {}", out.len());
        }
        Ok(out)
    }
}

impl Engine for Ai {
    fn online(&self) -> bool {
        true
    }
    fn name(&self) -> &'static str {
        "ai"
    }
    fn batch_hint(&self) -> (usize, usize) {
        (40, 3000)
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        if self.base.is_empty() || self.model.is_empty() {
            bail!("ai: base url / model not set");
        }
        if self.key.is_empty() && self.base.contains("api.") {
            bail!("ai: API key not set");
        }
        let body = json!({
            "model": self.model,
            "temperature": 0.2,
            "messages": [
                { "role": "system", "content": Self::system_prompt(&self.prompt, target) },
                { "role": "user", "content": serde_json::to_string(texts)? },
            ],
        });
        let mut req = self.agent.post(&format!("{}/chat/completions", self.base)).set("Content-Type", "application/json");
        if !self.key.is_empty() {
            req = req.set("Authorization", &format!("Bearer {}", self.key));
        }
        let resp = req.send_string(&body.to_string()).map_err(http_err)?.into_string()?;
        let v: Value = serde_json::from_str(&resp).context("ai: not json")?;
        let content = v.pointer("/choices/0/message/content").and_then(Value::as_str).ok_or_else(|| anyhow!("ai: {}", resp.chars().take(160).collect::<String>()))?;
        Self::parse_array(content, texts.len())
    }
}

// ───────────────────────── 기기 안 번역 (Android ML Kit 등, 키·네트워크 불필요) ─────────────────────────

/// 호스트(Android 앱)가 등록하는 기기 안 번역 함수: (문장들, 목표 언어 코드) → 같은 길이의 번역.
/// 실패하면 `Err` — 그러면 스케줄러가 다음 엔진으로 넘어간다.
pub type NativeFn = dyn Fn(&[String], &str) -> Result<Vec<String>> + Send + Sync;

static NATIVE: Mutex<Option<Arc<NativeFn>>> = Mutex::new(None);

/// 기기 안 번역 함수를 등록한다 (`None`이면 해제). 게임을 시작하기 전에 호스트가 부른다.
pub fn set_native_translator(f: Option<Arc<NativeFn>>) {
    *NATIVE.lock().unwrap() = f;
}

pub fn native_available() -> bool {
    NATIVE.lock().unwrap().is_some()
}

pub struct Native;

impl Engine for Native {
    fn name(&self) -> &'static str {
        "mlkit"
    }
    fn keyless(&self) -> bool {
        true
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        let f = NATIVE.lock().unwrap().clone().ok_or_else(|| anyhow!("mlkit: not available on this platform"))?;
        let out = f(texts, target)?;
        if out.len() != texts.len() {
            bail!("mlkit: expected {} results, got {}", texts.len(), out.len());
        }
        Ok(out)
    }
}

// ───────────────────────── 기기 안 로컬 모델 번역 (llama.cpp + Hy-MT, 키·네트워크 불필요) ─────────────────────────

static LOCAL: Mutex<Option<Arc<NativeFn>>> = Mutex::new(None);

/// 로컬 모델 번역 함수를 등록한다 (`None`이면 해제). 모델을 메모리에 올리고 내리는 일은 호스트가 맡는다.
pub fn set_local_translator(f: Option<Arc<NativeFn>>) {
    *LOCAL.lock().unwrap() = f;
}

pub fn local_available() -> bool {
    LOCAL.lock().unwrap().is_some()
}

/// 로컬 모델은 한 문장씩 생성하므로 한 번에 적게 보낸다 (게임 중 지연을 줄이고, 실패해도 잃는 게 적다)
pub struct Local;

impl Engine for Local {
    fn name(&self) -> &'static str {
        "local"
    }
    fn keyless(&self) -> bool {
        true
    }
    fn batch_hint(&self) -> (usize, usize) {
        (6, 600)
    }
    fn translate(&self, texts: &[String], target: &str) -> Result<Vec<String>> {
        let f = LOCAL.lock().unwrap().clone().ok_or_else(|| anyhow!("local: not available on this platform"))?;
        let out = f(texts, target)?;
        if out.len() != texts.len() {
            bail!("local: expected {} results, got {}", texts.len(), out.len());
        }
        Ok(out)
    }
}

/// 설정에 맞는 엔진 하나를 만든다
pub fn build(name: &str, cfg: &Config) -> Option<Box<dyn Engine>> {
    Some(match name {
        "mlkit" => Box::new(Native),
        "local" => Box::new(Local),
        // 微软免 Key 接口（edge.microsoft.com/translate/auth）已经 404：旧设置里选了微软的，改用谷歌
        "google" | "microsoft" => Box::new(Google::new()),
        "deepl_free" => Box::new(DeeplFree::new()),
        "deepl" => Box::new(Deepl::new(&cfg.deepl_key)),
        "baidu" => Box::new(Baidu::new(&cfg.baidu_appid, &cfg.baidu_key)),
        "youdao" => Box::new(Youdao::new(&cfg.youdao_appkey, &cfg.youdao_secret)),
        "ai" => Box::new(Ai::new(cfg)),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_engine_uses_registered_function() {
        // 未注册 → 出错（调度器会换下一个引擎）
        set_local_translator(None);
        assert!(!local_available());
        assert!(Local.translate(&["하나".to_string()], "zh-CN").is_err());
        // 注册后按顺序返回；长度不符视为失败
        set_local_translator(Some(Arc::new(|t: &[String], target: &str| Ok(t.iter().map(|x| format!("{target}:{x}")).collect()))));
        assert!(local_available());
        let out = Local.translate(&["하나".to_string(), "둘".to_string()], "zh-CN").unwrap();
        assert_eq!(out, vec!["zh-CN:하나".to_string(), "zh-CN:둘".to_string()]);
        set_local_translator(Some(Arc::new(|_t: &[String], _target: &str| Ok(vec![]))));
        assert!(Local.translate(&["하나".to_string()], "zh-CN").is_err());
        set_local_translator(None);
        assert!(build("local", &Config::default()).is_some());
    }

    #[test]
    fn google_parse_joins_segments() {
        let body = r#"[[["你好，","안녕하세요, ",null,null,10],["世界","세계",null,null,10]],null,"ko"]"#;
        assert_eq!(Google::parse(body).unwrap(), "你好，世界");
        assert!(Google::parse("[]").is_err());
    }

    #[test]
    fn url_encoding_handles_korean() {
        assert_eq!(url_encode("a b&가"), "a%20b%26%EA%B0%80");
    }

    #[test]
    fn deepl_free_body_rules() {
        let b = DeeplFree::build_body("시작 in", "zh-CN", 8_300_001, 1_700_000_000_123);
        assert!(b.contains("\"target_lang\":\"ZH\""));
        // i가 1개 → timestamp는 2의 배수로 올림
        assert!(b.contains("\"timestamp\":1700000000124"));
        assert!(b.contains("\"method\": \"") || b.contains("\"method\" : \""));
        let r = DeeplFree::parse(r#"{"jsonrpc":"2.0","id":1,"result":{"texts":[{"text":"开始"}],"lang":"KO"}}"#).unwrap();
        assert_eq!(r, "开始");
        assert!(DeeplFree::parse(r#"{"error":{"code":1042912,"message":"Too many requests"}}"#).is_err());
    }

    #[test]
    fn deepl_endpoint_and_parse() {
        assert!(Deepl::endpoint("abc:fx").contains("api-free"));
        assert!(!Deepl::endpoint("abc").contains("api-free"));
        assert_eq!(Deepl::parse(r#"{"translations":[{"text":"a"},{"text":"b"}]}"#, 2).unwrap(), vec!["a", "b"]);
    }

    #[test]
    fn baidu_sign_matches_reference() {
        // 공식 문서 예시: appid=2015063000000001, q=apple, salt=1435660288, key=12345678
        assert_eq!(Baidu::sign("2015063000000001", "apple", "1435660288", "12345678"), "f89f9594663708c1605f3d736d01d2d4");
        let r = Baidu::parse(r#"{"from":"en","to":"zh","trans_result":[{"src":"apple","dst":"苹果"}]}"#).unwrap();
        assert_eq!(r, vec!["苹果"]);
        assert!(Baidu::parse(r#"{"error_code":"54003","error_msg":"Invalid Access Limit"}"#).is_err());
    }

    #[test]
    fn youdao_truncate_and_parse() {
        assert_eq!(Youdao::truncate("short"), "short");
        assert_eq!(Youdao::truncate("abcdefghijklmnopqrstuvwxyz"), "abcdefghij26qrstuvwxyz");
        assert_eq!(Youdao::parse(r#"{"errorCode":"0","translation":["你好"]}"#).unwrap(), "你好");
        assert!(Youdao::parse(r#"{"errorCode":"108"}"#).is_err());
        assert_eq!(Youdao::sign("k", "q", "s", "1", "sec").len(), 64);
    }

    #[test]
    fn ai_parse_tolerates_fences_and_prose() {
        let reply = "Sure!\n```json\n[\"开始游戏\", \"退出\"]\n```";
        assert_eq!(Ai::parse_array(reply, 2).unwrap(), vec!["开始游戏", "退出"]);
        assert!(Ai::parse_array(reply, 3).is_err());
        assert!(Ai::system_prompt("", "ru").contains("Russian"));
        assert!(Ai::system_prompt("Translate to {lang} pirate style", "en").contains("English pirate"));
    }
}

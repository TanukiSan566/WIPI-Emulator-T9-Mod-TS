//! wie `draw_text`에 꽂히는 번역 훅: 원문 기록 → 저장소 조회 → 없으면 번역 요청.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use wie_backend::canvas::{Font, TextHook};

use crate::{lang, record::Recorder, service::Service};

struct State {
    last: String,
    stable: u32,
    last_flush: Instant,
}

pub struct TranslateHook {
    svc: Arc<Service>,
    rec: Option<Recorder>,
    font: Font,
    state: Mutex<State>,
}

impl TranslateHook {
    pub fn new(svc: Arc<Service>, rec: Option<Recorder>, font: Font) -> Self {
        Self { svc, rec, font, state: Mutex::new(State { last: String::new(), stable: 0, last_flush: Instant::now() }) }
    }

    pub fn recorder(&self) -> Option<&Recorder> {
        self.rec.as_ref()
    }

    /// 한 글자씩 늘어나는 중이면 `true` — 끝날 때까지 번역을 요청하지 않는다
    fn streaming(&self, text: &str) -> bool {
        let mut st = self.state.lock().unwrap();
        if st.last_flush.elapsed() > Duration::from_secs(3) {
            st.last_flush = Instant::now();
            if let Some(r) = &self.rec {
                r.flush();
            }
        }
        if text == st.last {
            st.stable = st.stable.saturating_add(1);
        } else if !st.last.is_empty() && text.starts_with(&st.last) {
            st.last = text.to_string();
            st.stable = 0;
        } else {
            st.last = text.to_string();
            st.stable = 2; // 새 문장은 바로 번역 (이어 붙는 중이면 다음 프레임에 늘어난다)
        }
        st.stable < 2
    }
}

impl TextHook for TranslateHook {
    fn translate(&self, text: &str) -> Option<String> {
        let cfg = &self.svc.cfg;
        if !lang::needs_translation(text, &cfg.target, cfg.translate_latin) {
            return None;
        }
        // 원문 기록은 실시간 번역을 꺼 두어도 계속한다 (나중에 통째로 번역하려고)
        if let Some(r) = &self.rec {
            r.record(text);
        }
        if !cfg.enabled {
            return None;
        }
        if let Some(t) = self.svc.cache.get(text) {
            return Some(t);
        }
        // 翻译还没到时画空白而不是韩文原文（译文一到就替换）；只有确实翻不了（断网/引擎失败）才回退显示原文
        if self.svc.unavailable(text) {
            return None;
        }
        if self.streaming(text) {
            return Some(String::new());
        }
        match self.svc.request(text) {
            Some(t) => Some(t),
            None if self.svc.unavailable(text) => None,
            None => Some(String::new()),
        }
    }

    fn replacement_font(&self) -> Option<Font> {
        Some(self.font.clone())
    }
}

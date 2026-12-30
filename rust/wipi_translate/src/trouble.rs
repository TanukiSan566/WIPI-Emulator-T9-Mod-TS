//! 在线翻译连续失败时记一笔，界面取走后提醒玩家换引擎。

use std::sync::Mutex;

/// 连续失败几次才算「连不上」（偶尔一次超时不提醒）
const LIMIT: u32 = 2;

static STATE: Mutex<(u32, Option<&'static str>)> = Mutex::new((0, None));

pub fn failed(engine: &'static str) {
    let mut s = STATE.lock().unwrap();
    s.0 = s.0.saturating_add(1);
    if s.0 >= LIMIT {
        s.1 = Some(engine);
    }
}

pub fn succeeded() {
    *STATE.lock().unwrap() = (0, None);
}

/// 取走待提醒的引擎名；换游戏时也调用它并重置计数
pub fn take() -> Option<&'static str> {
    STATE.lock().unwrap().1.take()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reports_only_after_repeated_failures() {
        super::succeeded();
        super::failed("google");
        assert_eq!(super::take(), None);
        super::failed("google");
        assert_eq!(super::take(), Some("google"));
        assert_eq!(super::take(), None);
        super::succeeded();
    }
}

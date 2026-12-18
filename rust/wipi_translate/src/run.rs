//! 逐字绘制的句子跟踪。
//!
//! 有些游戏自己排版：把整句放在内存缓冲里，每帧一个字一个字地调用绘制（指针每次后移一个字）。
//! 钩子每次只看到一个字，永远查不到按整句导入的译文。模拟器核心现在会把“从这个字起到字符串结尾”
//! （`tail`）一并交给钩子。这里判断当前这个字是**一句的开头**还是**上一个字的延续**：
//!
//! - 开头：用 `tail`（整句）去查译文，查到就在这个位置把整句译文一次画出；
//! - 延续（`tail` 正好是上一个字的 `tail` 去掉那个字）：整句已经画过了，这个字不再画；
//!   没有译文的句子则照原样一个字一个字画。

/// 当前这个字在一句话里的位置
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cls {
    /// 一句的开头（或者无法判断，当作开头）
    Start,
    /// 上一个字的延续；`replaced` = 这一句的开头已经画了整句译文
    Cont { replaced: bool },
}

#[derive(Default)]
pub struct RunTracker {
    /// 期待的下一个 `tail`
    expect: Option<String>,
    replaced: bool,
    /// 上一次调用及其结果。同一个字在一次绘制里可能被模拟器调用两次（带像素运算的游戏），这时不能推进状态
    last: Option<(String, String, Cls)>,
}

impl RunTracker {
    pub fn classify(&mut self, glyph: &str, tail: &str) -> Cls {
        if let Some((g, t, cls)) = &self.last
            && g == glyph
            && t == tail
        {
            return match cls {
                Cls::Cont { .. } => Cls::Cont { replaced: self.replaced },
                Cls::Start => Cls::Start,
            };
        }
        let cls = if self.expect.as_deref() == Some(tail) { Cls::Cont { replaced: self.replaced } } else { Cls::Start };
        self.expect = tail.strip_prefix(glyph).map(str::to_string);
        self.last = Some((glyph.to_string(), tail.to_string(), cls));
        if cls == Cls::Start {
            self.replaced = false;
        }
        cls
    }

    /// 开头那个字处理完后调用：这一句是不是已经整句替换了
    pub fn set_replaced(&mut self, replaced: bool) {
        self.replaced = replaced;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_by_glyph_run_is_one_sentence() {
        let mut t = RunTracker::default();
        let s = "이.. 이곳은..!!";
        let chars: Vec<char> = s.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            let tail: String = chars[i..].iter().collect();
            let glyph = c.to_string();
            let cls = t.classify(&glyph, &tail);
            if i == 0 {
                assert_eq!(cls, Cls::Start);
                t.set_replaced(true);
            } else {
                assert_eq!(cls, Cls::Cont { replaced: true }, "glyph {i}");
            }
            // 同一个字被调用两次（像素运算的游戏）：结果不变，状态不推进
            assert_eq!(t.classify(&glyph, &tail), cls);
        }
        // 下一帧又从头开始
        assert_eq!(t.classify("이", s), Cls::Start);
    }

    #[test]
    fn untranslated_run_stays_untranslated() {
        let mut t = RunTracker::default();
        assert_eq!(t.classify("가", "가나다"), Cls::Start);
        t.set_replaced(false);
        assert_eq!(t.classify("나", "나다"), Cls::Cont { replaced: false });
        assert_eq!(t.classify("다", "다"), Cls::Cont { replaced: false });
    }

    #[test]
    fn typewriter_prefixes_restart_each_time() {
        let mut t = RunTracker::default();
        assert_eq!(t.classify("가", "가나다"), Cls::Start);
        t.set_replaced(true);
        assert_eq!(t.classify("가나", "가나다"), Cls::Start);
    }
}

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

/// 游戏折行时会跳过行尾的空格/换行再画下一行的第一个字：`tail` 比期待的少了开头的几个空白字符，仍是同一句
fn skips_blank(expect: &str, tail: &str) -> bool {
    match expect.strip_suffix(tail) {
        Some(skipped) => !tail.is_empty() && !skipped.is_empty() && skipped.chars().count() <= 3 && skipped.chars().all(|c| c.is_whitespace() || c.is_control()),
        None => false,
    }
}

#[derive(Default)]
pub struct RunTracker {
    /// 期待的下一个 `tail`
    expect: Option<String>,
    replaced: bool,
    /// 上一次调用及其结果。同一个字在一次绘制里可能被模拟器调用两次（带像素运算的游戏），这时不能推进状态
    last: Option<(String, String, Cls)>,
    /// 当前这一串（一页对白）开头的 `tail`，和到目前为止画了多少个字（不含空白）
    start_tail: Option<String>,
    count: usize,
    /// 刚结束的一串：(开头的 `tail`, 画了多少个字)。游戏一页画了多少字，就是这一页的容量
    finished: Option<(String, usize)>,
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
        let continues = self.expect.as_deref().is_some_and(|expect| expect == tail || skips_blank(expect, tail));
        let cls = if continues { Cls::Cont { replaced: self.replaced } } else { Cls::Start };
        if cls == Cls::Start {
            if let Some(start) = self.start_tail.take() {
                self.finished = Some((start, self.count));
            }
            self.start_tail = Some(tail.to_string());
            self.count = 0;
        }
        self.count += glyph.chars().filter(|c| !c.is_whitespace()).count();
        self.expect = tail.strip_prefix(glyph).map(str::to_string);
        self.last = Some((glyph.to_string(), tail.to_string(), cls));
        if cls == Cls::Start {
            self.replaced = false;
        }
        cls
    }

    /// 取走刚结束的一串：(开头的 `tail`, 一共画了多少个字)
    pub fn take_finished(&mut self) -> Option<(String, usize)> {
        self.finished.take()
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
    fn a_skipped_blank_at_a_row_break_does_not_start_a_new_sentence() {
        let mut t = RunTracker::default();
        assert_eq!(t.classify("가", "가 나다"), Cls::Start);
        t.set_replaced(true);
        // the game wraps after "가": the space is skipped, the next row starts at "나"
        assert_eq!(t.classify("나", "나다"), Cls::Cont { replaced: true });
        // but a real jump (other text) is a new sentence
        assert_eq!(t.classify("라", "라마"), Cls::Start);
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

    #[test]
    fn finished_run_reports_how_many_glyphs_a_page_drew() {
        let mut t = RunTracker::default();
        let s = "하나 둘 셋 넷 다섯";
        let chars: Vec<char> = s.chars().collect();
        // 一页：把前 7 个字（含空格）画完，然后游戏翻页，下一页从剩余部分开始
        for i in 0..7 {
            let tail: String = chars[i..].iter().collect();
            t.classify(&chars[i].to_string(), &tail);
        }
        assert!(t.take_finished().is_none());
        // 翻页：中间总有别的文字（名牌、状态栏）被画出来，所以下一页的开头一定被当作新的一句
        assert_eq!(t.classify("名", "名"), Cls::Start);
        let (start, count) = t.take_finished().expect("finished");
        assert_eq!(start, s);
        assert_eq!(count, chars[..7].iter().filter(|c| !c.is_whitespace()).count());
    }
}

//! wie `draw_text`에 꽂히는 번역 훅: 원문 기록 → 저장소 조회 → 없으면 번역 요청.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use wie_backend::canvas::{Font, RunAction, TextHook};

use crate::{
    codes::{self, Coded},
    diag::Diag,
    lang, lines,
    pieces::Pieces,
    record::Recorder,
    scripted,
    run::{Cls, RunTracker},
    service::Service,
};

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
    /// 已有译文的索引：折行的一行、`/` 分段的整页文字、带数字的模板。也用来认出“正在逐字打出的对白”，打完前先留空，不闪韩文
    pieces: Pieces,
    /// 带 `|` 的译文按行建的索引（见 lines.rs）
    lineidx: lines::LineIndex,
    /// 带内嵌控制码（`&y` `&0`）的句子：按控制码分段对应译文（见 codes.rs）
    coded: Coded,
    /// 带 `$c1` `$n` 的剧本行去掉控制码后的原文 -> 译文（见 scripted.rs）
    scripted: HashMap<String, String>,
    /// 诊断：游戏画出的文字有没有命中译文库（见 diag.rs）
    diag: Diag,
    /// 逐字绘制的游戏：当前这个字是一句的开头还是延续（见 run.rs）
    run: Mutex<RunTracker>,
    /// 多页对白每页放得下多少个字（从游戏自己的翻页学到）
    pager: Mutex<Pager>,
    /// 带 `|` 的说明页：当前这一行开头的 `tail`、是否已替换、上一次调用的时间。游戏每折一行都会把行首当作新句子再问一次，
    /// 这些“行中间的新开头”必须画空（整行译文已在行首画完），否则每折一行就在上面叠一层译文
    line: Mutex<Option<(String, bool)>>,
    /// 上一次 `translate_run` 的时间（同一帧里连着画的各个字相隔很近）
    last_call: Mutex<Instant>,
}

/// 上一个游戏/上一次学到的页容量：同一台机器上的游戏对白框大小相近，新游戏第一页就不用等翻页才知道
static LAST_CAP: AtomicUsize = AtomicUsize::new(0);

/// 还没学到页容量时的估计值（去空白后的韩文字数）
const DEFAULT_CAP: usize = 26;

/// 学“一页放得下多少个韩文字”，两条路：
/// - 翻页：对白翻页后，新一页开头的剩余原文是上一页开头剩余原文的后缀，两者长度之差就是上一页的字数。
///   逐帧重画同一页时剩余原文不变，不会误判；
/// - 画页：游戏每帧一个字一个字地画这一页，数它画了几个字（同一页连续两次数出一样才采信，逐字打出时每帧都在变，不采信）。
#[derive(Default)]
struct Pager {
    last: Vec<char>,
    cap: usize,
    /// 页开头剩余原文 -> 上一次数出的字数
    seen: HashMap<String, (usize, bool)>,
}

impl Pager {
    fn set(&mut self, page: usize) {
        // 帮助页一行约 14 字、对白一页约 30 字：差得多说明换了场景，直接采用新值，不要平均出一个哪边都不对的数
        self.cap = if self.cap == 0 || page.abs_diff(self.cap) * 3 > self.cap { page } else { (self.cap * 3 + page + 2) / 4 };
        LAST_CAP.store(self.cap, Ordering::Relaxed);
    }

    /// 目前学到的页容量（这个游戏还没学到时用上一次学到的，都没有是 0）
    fn cap(&self) -> usize {
        if self.cap > 0 {
            return self.cap;
        }
        match LAST_CAP.load(Ordering::Relaxed) {
            // 开机后第一段多页对白：谁也没翻过页、没数过字，页容量未知。
            // 以前返回 0 = 当成单页，整句译文塞进第一页被对话框裁掉。先用带头像对白框的典型容量估一个，
            // 翻过一页后马上被学到的真实值取代
            0 => DEFAULT_CAP,
            c => c,
        }
    }

    /// 记下这一页开头的剩余原文（去空白），返回目前学到的页容量
    fn observe(&mut self, tail: &[char]) -> usize {
        if tail != self.last.as_slice() {
            if self.last.len() > tail.len() && self.last.ends_with(tail) {
                let page = self.last.len() - tail.len();
                if (6..=400).contains(&page) {
                    self.set(page);
                }
            }
            self.last = tail.to_vec();
        }
        self.cap()
    }

    /// 游戏刚画完一页：`tail` 是这一页开头的剩余原文（去空白），`count` 是这一页画了多少个字，`n` 是 `tail` 的字数
    fn learn_run(&mut self, tail: String, count: usize, n: usize) {
        if self.seen.len() > 256 {
            self.seen.clear();
        }
        let confirmed = matches!(self.seen.get(&tail), Some(&(c, _)) if c == count);
        self.seen.insert(tail, (count, confirmed));
        // 后面还有页的，画了几个字就是页容量
        if confirmed && (6..=400).contains(&count) && n > count + 4 {
            self.set(count);
        }
    }

    /// 这一页游戏实际画了多少个字（连续两次数出一样才算数）
    fn exact(&self, tail: &str) -> Option<usize> {
        self.seen.get(tail).and_then(|&(c, ok)| ok.then_some(c))
    }
}

impl TranslateHook {
    pub fn new(svc: Arc<Service>, rec: Option<Recorder>, font: Font) -> Self {
        let mut entries = svc.cache.entries();
        let aliases = scripted::aliases(&entries);
        entries.extend(aliases.iter().cloned());
        let scripted = aliases.into_iter().collect();
        let pieces = Pieces::new(&entries);
        let coded = Coded::new(&entries);
        let lineidx = lines::LineIndex::new(&entries);
        let diag = Diag::new(format!(
            "cache_entries={} target={} enabled={} record_source={}",
            svc.cache.len(),
            svc.cfg.target,
            svc.cfg.enabled,
            rec.is_some()
        ));
        Self { svc, rec, font, state: Mutex::new(State { last: String::new(), stable: 0, last_flush: Instant::now() }), pieces, lineidx, coded, scripted, diag, run: Mutex::new(RunTracker::default()), pager: Mutex::new(Pager::default()), line: Mutex::new(None), last_call: Mutex::new(Instant::now()) }
    }

    pub fn diag_report(&self) -> String {
        self.diag.report()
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
        // 有些游戏把结尾的 \0 也算进长度，不去掉会和原文库对不上
        self.translate_text(text.trim_end_matches('\0'))
    }

    fn translate_run(&self, glyph: &str, tail: &str) -> Option<RunAction> {
        let (glyph, tail) = (glyph.trim_end_matches('\0'), tail.trim_end_matches('\0'));
        let gap = {
            let mut last = self.last_call.lock().unwrap();
            let gap = last.elapsed();
            *last = Instant::now();
            gap
        };
        let cfg = &self.svc.cfg;
        let sentence = tail.trim();
        let needs = lang::needs_translation(sentence, &cfg.target, cfg.translate_latin);
        // 先判断是不是已替换句子的延续：句尾只剩标点（`.` `..` `?` `!!`）的尾巴不含外文，
        // 以前在这里直接放行，结果原文标点被画在译文后面。
        let (cls, finished) = {
            let mut run = self.run.lock().unwrap();
            let cls = run.classify(glyph, tail);
            (cls, run.take_finished())
        };
        if let Some((start, count)) = finished {
            self.learn_page(&start, count);
        }
        match cls {
            // 整句已经在开头那个字的位置画完了，后面的字（含句尾标点）不再画
            Cls::Cont { replaced: true } => Some(RunAction::Replace { text: String::new(), basis: String::new() }),
            _ if !needs => None,
            Cls::Cont { replaced: false } => Some(RunAction::Keep),
            Cls::Start => {
                // 游戏在 `|` 处自己换行：只替换当前这一行，下一行从它的第一个字起作为新的一句再查（见 lines.rs）
                if let Some(act) = self.midline(sentence, gap) {
                    self.diag.note("ROW", sentence);
                    return Some(act);
                }
                if let Some(line) = lines::current_line(tail) {
                    let act = self.run_line(sentence, glyph, line);
                    let replaced = matches!(act, Some(RunAction::Replace { .. }));
                    *self.line.lock().unwrap() = Some((sentence.to_string(), replaced));
                    return act;
                }
                // 带控制码的句子：只画游戏正在画的这一段对应的译文
                if let Some((text, basis)) = self.coded.lookup(sentence, glyph) {
                    self.diag.note("CODE", sentence);
                    self.run.lock().unwrap().set_replaced(true);
                    return Some(RunAction::Replace { text, basis });
                }
                // 多页对白：这一页只画属于这一页的那段译文（整句一次画出来会超出对话框被裁掉，后面几页只剩碎片）
                let squeezed: Vec<char> = sentence.chars().filter(|c| !c.is_whitespace()).collect();
                let (cap, exact) = {
                    let mut pager = self.pager.lock().unwrap();
                    let cap = pager.observe(&squeezed);
                    (cap, pager.exact(&squeezed.iter().collect::<String>()))
                };
                if let Some(text) = self.pieces.page(sentence, cap, exact) {
                    self.diag.note("PIECE", sentence);
                    self.run.lock().unwrap().set_replaced(true);
                    let basis: String = sentence.chars().filter(|c| !c.is_whitespace()).take(exact.unwrap_or(cap).max(1)).collect();
                    return Some(RunAction::Replace { text, basis });
                }
                let found = self.translate_text(sentence);
                self.run.lock().unwrap().set_replaced(found.is_some());
                Some(match found {
                    Some(text) => RunAction::Replace { text, basis: tail.to_string() },
                    None => RunAction::Keep,
                })
            }
        }
    }

    fn replacement_font(&self) -> Option<Font> {
        Some(self.font.clone())
    }
}

impl TranslateHook {
    /// `sentence` 是不是刚处理过的那一行的“行中间”：它是那一行开头 `tail` 的真后缀、中间没有 `|`（没换行）、
    /// 而且紧跟着上一次调用（同一帧里连着画的各行；翻页要隔一帧以上，不会被误吞）
    fn midline(&self, sentence: &str, gap: Duration) -> Option<RunAction> {
        let st = self.line.lock().unwrap();
        let (start, replaced) = st.as_ref()?;
        let fresh = gap < Duration::from_millis(50);
        let skipped = start.len().checked_sub(sentence.len()).filter(|&n| n > 0 && start.ends_with(sentence)).map(|n| &start[..n]);
        // 中间隔着颜色码（`&o` `&0`）说明是游戏换色后的新一段：每一段要自己查自己的译文（codes.rs），不能当成折行吞掉
        let is_mid = fresh && skipped.is_some_and(|p| !p.contains('|') && !codes::has_code(p) && p.chars().count() <= 120);
        if !is_mid {
            return None;
        }
        // 这一行开头已经整行替换了（或没译）：这个折行开头同样处理，而且要告诉 RunTracker，
        // 否则这一行后面的字会被当成“没替换”原样画出韩文（任务栏里橙色的韩文）
        self.run.lock().unwrap().set_replaced(*replaced);
        let act = if *replaced { RunAction::Replace { text: String::new(), basis: String::new() } } else { RunAction::Keep };
        Some(act)
    }

    /// 游戏刚画完一页对白（`start` 是这一页开头起到句尾的原文，`count` 是这一页画了几个字）：记下页的字数、学页容量。
    /// `|` 分行的说明不算（每行单独画）
    fn learn_page(&self, start: &str, count: usize) {
        if start.contains('|') || count == 0 || !self.pieces.ends_known(start) {
            return;
        }
        let squeezed: String = start.chars().filter(|c| !c.is_whitespace()).collect();
        let n = squeezed.chars().count();
        self.pager.lock().unwrap().learn_run(squeezed, count, n);
    }

    /// `%s` 模板用：按名称查译文
    fn name_lookup(&self, name: &str) -> Option<String> {
        self.svc.cache.get(name).filter(|t| !t.is_empty())
    }

    /// 带 `|` 的整句在某一行的第一个字上：给出这一行（第一个 `|` 之前）的译文。
    /// `sentence`：从这个字到字符串结尾；`line`：其中属于当前这一行的原文（可能带控制码）。
    fn run_line(&self, sentence: &str, glyph: &str, line: &str) -> Option<RunAction> {
        let cfg = &self.svc.cfg;
        let plain = codes::strip(line);
        let plain = plain.trim();
        // 这一行自己带控制码（`&o巴伦&0`）时不能取整句译文的第一行：它连同控制码一起画出来会显示成 `&o` 乱码，
        // 而游戏换色后的每一段还会再来查一次、再画一遍（叠在一起）。带控制码的行一律按控制码分段取（codes.rs）
        let line_has_code = codes::has_code(line);
        let whole = if line_has_code { None } else { self.svc.cache.get(sentence).or_else(|| self.lineidx.get(sentence)) };
        let found: Option<(String, String)> = if !lang::needs_translation(plain, &cfg.target, cfg.translate_latin) {
            // 这一行没有外文（数字、空行）：照原样画
            None
        } else if let Some(t) = whole.and_then(|w| lines::first_of_translation(sentence, &w)) {
            // 整句（或从这一行起的后半句）有译文，而且译文也是同样的行数：取它的第一行
            self.diag.note("HIT", sentence);
            Some((lines::clean(&t), plain.to_string()))
        } else if let Some((t, basis)) = self.coded.lookup(sentence, glyph) {
            self.diag.note("CODE", sentence);
            Some((lines::clean(lines::first(&t)), lines::first(&basis).to_string()))
        } else if let Some(t) = self.lineidx.get(plain) {
            self.diag.note("LINE", plain);
            Some((lines::clean(&t), plain.to_string()))
        } else {
            // 这一行单独查（带数字的模板、`名称 X 数量`、带控制码的词都在里面）
            self.translate_text(plain).map(|t| (lines::clean(&t), plain.to_string()))
        };
        self.run.lock().unwrap().set_replaced(found.is_some());
        Some(match found {
            Some((text, basis)) => RunAction::Replace { text, basis },
            None => RunAction::Keep,
        })
    }

    /// `[任务名]` / `Lv.1 任务名`：名称查译文，外面的部分原样保留
    fn decorated(&self, text: &str) -> Option<String> {
        if let Some(name) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            return self.name_lookup(name).map(|t| format!("[{t}]"));
        }
        let (level, name) = text.strip_prefix("Lv.")?.split_once(' ')?;
        if level.is_empty() || !level.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        self.name_lookup(name).map(|t| format!("Lv.{level} {t}"))
    }

    /// `名称 X 数量` / `名称 数量`
    fn compound(&self, text: &str) -> Option<String> {
        let cs: Vec<char> = text.trim().chars().collect();
        let mut end = cs.len();
        while end > 0 && cs[end - 1].is_ascii_digit() {
            end -= 1;
        }
        if end == 0 || end == cs.len() {
            return None;
        }
        let num: String = cs[end..].iter().collect();
        let head: String = cs[..end].iter().collect();
        let head = head.trim_end();
        let (name, times) = match head.strip_suffix(['X', 'x', '×']) {
            Some(n) => (n.trim_end(), true),
            None => (head, false),
        };
        if !name.chars().any(|c| ('가'..='힣').contains(&c)) {
            return None;
        }
        let t = self.svc.cache.get(name).filter(|t| !t.is_empty())?;
        Some(if times { format!("{t} X {num}") } else { format!("{t} {num}") })
    }

    /// 一段文字（整句）的译文；没有就 `None`（画原文）
    fn translate_text(&self, text: &str) -> Option<String> {
        let cfg = &self.svc.cfg;
        if !lang::needs_translation(text, &cfg.target, cfg.translate_latin) {
            // 句尾被折到下一行的符号残片（`.` `!!` `~`）：属于上一行译文的后半
            return self.pieces.tail(text);
        }
        // 원문 기록은 실시간 번역을 꺼 두어도 계속한다 (나중에 통째로 번역하려고)
        if let Some(r) = &self.rec {
            r.record(text);
        }
        // 已有的译文（导入的、以前翻过的）不管实时翻译开没开都要用；实时翻译只决定“没有译文时要不要去请求”
        if let Some(t) = self.svc.cache.get(text) {
            self.diag.note("HIT", text);
            return Some(t);
        }
        // 游戏画的字首尾带补位空格（`진행중 `），译文库里的键不带
        if let Some(t) = padded(text, |k| self.svc.cache.get(k)) {
            self.diag.note("HIT", text);
            return Some(t);
        }
        // 剧本行：译文库里带控制码，游戏查的是去掉控制码后的文字
        if let Some(t) = self.scripted.get(text) {
            self.diag.note("HIT", text);
            return Some(t.clone());
        }
        // 带 `|` 的整段译文里的某一行（帮助页等把每行分开画的游戏）
        if let Some(t) = self.lineidx.get(text) {
            self.diag.note("LINE", text);
            return Some(t);
        }
        // 带控制码的句子（整句或其中一段）
        if let Some((t, _)) = self.coded.lookup(text, text) {
            self.diag.note("CODE", text);
            return Some(t);
        }
        // 游戏把控制码留在了这一段的前后（`월드맵&0`），而译文库里存的是不带控制码的词（`월드맵`）
        if codes::has_code(text) {
            let plain = codes::strip(text);
            if let Some(t) = self.svc.cache.get(plain.trim()).filter(|t| !t.is_empty()) {
                self.diag.note("CODE", text);
                return Some(codes::strip(&t));
            }
            // 去掉控制码后再按模板/折行片段找（`필요레벨 1&0` → `필요레벨 %d`）
            if let Some(t) = self.pieces.resolve_with(plain.trim(), &|n| self.name_lookup(n)) {
                self.diag.note("PIECE", text);
                return Some(codes::strip(&t));
            }
        }
        // 游戏自己折行后的一行：取整句译文里对应的那一段
        if let Some(t) = self.pieces.resolve_with(text, &|n| self.name_lookup(n)) {
            self.diag.note("PIECE", text);
            return Some(t);
        }
        // 游戏在名称后面拼了数量（`소형체력포션 X 5`、`교복바지 1`）：名称查译文，数量原样接上
        if let Some(t) = self.compound(text).or_else(|| self.decorated(text)) {
            self.diag.note("PIECE", text);
            return Some(t);
        }
        // 句尾被游戏折到下一行的韩文残片：整句译文里已经包含它，画空
        if self.pieces.is_suffix_of_known(text) {
            self.diag.note("SKIP", text);
            return Some(String::new());
        }
        self.diag.note("MISS", text);
        if !cfg.enabled {
            // 没有译文：画原文。唯一的例外是逐字打出的对白（上一帧的延长、且是某条译文原文的前半段），打完之前先留空
            return (self.streaming(text) && self.pieces.is_proper_prefix(text)).then(String::new);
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
}

/// 去掉首尾空格后查译文。开头的空格补回去（游戏靠它缩进）；结尾的不补，否则译文会因为这点宽度被折成两行。
/// 本来就没有首尾空格时返回 None
fn padded(text: &str, get: impl Fn(&str) -> Option<String>) -> Option<String> {
    let core = text.trim_matches(' ');
    if core.len() == text.len() || core.is_empty() {
        return None;
    }
    let found = get(core).filter(|t| !t.is_empty())?;
    let head = &text[..text.len() - text.trim_start_matches(' ').len()];
    Some(format!("{head}{found}"))
}

#[cfg(test)]
mod padded_tests {
    use super::padded;

    fn get(key: &str) -> Option<String> {
        (key == "진행중").then(|| "进行中".to_string())
    }

    #[test]
    fn keeps_indent_and_drops_trailing_padding() {
        assert_eq!(padded("진행중 ", get).as_deref(), Some("进行中"));
        assert_eq!(padded("  진행중", get).as_deref(), Some("  进行中"));
    }

    #[test]
    fn leaves_other_text_alone() {
        assert_eq!(padded("진행중", get), None);
        assert_eq!(padded("   ", get), None);
        assert_eq!(padded("완료 ", get), None);
    }
}

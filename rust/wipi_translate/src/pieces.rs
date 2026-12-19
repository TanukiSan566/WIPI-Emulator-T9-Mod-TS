//! 折行片段匹配。
//!
//! 游戏按屏幕宽度把一句话折成几行，每行单独调用 `draw_text`，所以钩子看到的是“半句话”，
//! 查不到按整句导入的译文（只会显示韩文，或者只显示半句译文）。这里把已有的 (原文, 译文) 建成索引：
//!
//! - 一行原文如果是某条原文的一段（忽略空白），就取译文里**同一比例位置**的那一段来画。
//!   整句的各行首尾相接，所以几行拼起来正好是完整译文，一个字不多不少，而且每一帧结果都一样；
//! - 很短的行（`다.`）单独无法认定，只有紧跟在同一句的上一行之后才算；
//! - 折行恰好把句尾的符号残片（`.` `!!` `~`）单独折到下一行时，它们本身不需要翻译，
//!   但属于上一行译文的后半，由 [`Pieces::tail`] 接上，不然译文最后几个字会丢；
//! - 用 `/` 分段的整页文字（帮助页）按段拆开，段首的控制字符（`^` `@` `b`）去掉；
//! - 带数字的句子（`레벨 3`）按“数字换成占位符”的模板匹配。

use std::{collections::HashMap, sync::Mutex};

/// 不靠上一行也能认定的最短长度（不含空白的字符数）
const MIN_FREE: usize = 4;
/// 记住最近几句的“上一行画到哪”
const RECENT: usize = 8;
/// 译文切分点向标点靠拢的最大距离（字）
const SNAP: usize = 2;
/// 缓存的最大条目数
const MEMO_MAX: usize = 4096;

struct Seg {
    /// 原文，去掉空白
    src: Vec<char>,
    /// 译文
    trans: Vec<char>,
}

struct Template {
    /// 译文，数字处换成了占位
    parts: Vec<String>,
    count: usize,
}

#[derive(Default)]
struct State {
    /// (句号, 上一行画到原文的第几个字)，最近的在前
    recent: Vec<(usize, usize)>,
    /// 同一个片段的候选位置缓存
    memo: HashMap<String, Vec<(usize, usize)>>,
}

pub struct Pieces {
    segs: Vec<Seg>,
    /// 去掉空白后的原文，排序（用来判断“正在逐字打出的对白”）
    sorted: Vec<String>,
    templates: HashMap<String, Template>,
    /// `%d` 模板：(原文各段, 译文各段)，原文已去空白
    printf: Vec<(Vec<String>, Vec<String>)>,
    /// 菜单单项（整词精确匹配）：去空白的原文 -> 译文
    items: HashMap<String, String>,
    state: Mutex<State>,
}

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('가'..='힣').contains(&c))
}

fn squeeze(s: &str) -> Vec<char> {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 帮助页每段开头的控制字符：`^` `@`，以及后面不是字母数字的 `b`
fn strip_marker(part: &str) -> &str {
    let mut cs = part.chars();
    match cs.next() {
        Some('^' | '@') => cs.as_str(),
        Some('b') if cs.clone().next().is_some_and(|c| !c.is_ascii_alphanumeric()) => cs.as_str(),
        _ => part,
    }
}

fn is_clause_end(c: char) -> bool {
    matches!(c, '，' | '。' | '！' | '？' | '、' | '；' | '：' | '…' | '~' | '～' | '）' | '”' | ',' | '.' | '!' | '?' | ';' | ':' | ')')
}

/// 数字串 → 占位后的字符串，以及依次取出的数字
fn digits_to_hash(s: &str) -> (String, Vec<String>) {
    let (mut out, mut nums, mut cur) = (String::new(), Vec::new(), String::new());
    for c in s.chars() {
        if c.is_ascii_digit() {
            cur.push(c);
        } else {
            if !cur.is_empty() {
                out.push('#');
                nums.push(std::mem::take(&mut cur));
            }
            out.push(c);
        }
    }
    if !cur.is_empty() {
        out.push('#');
        nums.push(cur);
    }
    (out, nums)
}

impl Pieces {
    pub fn new(entries: &[(String, String)]) -> Self {
        let mut segs = Vec::new();
        let mut templates = HashMap::new();
        let mut printf: Vec<(Vec<String>, Vec<String>)> = Vec::new();
        let mut items: HashMap<String, String> = HashMap::new();
        let mut add = |src: &str, trans: &str| {
            if trans.trim().is_empty() || !has_hangul(src) {
                return;
            }
            let sq = squeeze(src);
            if sq.is_empty() {
                return;
            }
            let (key, nums) = digits_to_hash(src);
            if !nums.is_empty() {
                let (tkey, tnums) = digits_to_hash(trans);
                if tnums.len() == nums.len() {
                    templates.insert(key.chars().filter(|c| !c.is_whitespace()).collect::<String>(), Template { parts: tkey.split('#').map(String::from).collect(), count: nums.len() });
                }
            }
            segs.push(Seg { src: sq, trans: trans.chars().collect() });
        };
        for (o, t) in entries {
            if o.contains("%d") && t.contains("%d") && o.matches("%d").count() == t.matches("%d").count() {
                let sq: String = o.chars().filter(|c| !c.is_whitespace()).collect();
                printf.push((sq.split("%d").map(String::from).collect(), t.split("%d").map(String::from).collect()));
            }
            // 菜单项：游戏把 `사용하기,버리기,0 등록` 一项一项分开画
            let (op, tp): (Vec<&str>, Vec<&str>) = (o.split(',').collect(), t.split(',').collect());
            if op.len() > 1 && op.len() == tp.len() && op.iter().all(|x| x.chars().count() <= 16 && !x.contains(['.', '?', '!'])) {
                for (po, pt) in op.iter().zip(&tp) {
                    if has_hangul(po) && !pt.trim().is_empty() {
                        items.entry(squeeze(po).iter().collect()).or_insert_with(|| pt.trim().to_string());
                    }
                }
            }
            if o.contains('/') && t.contains('/') && o.split('/').count() == t.split('/').count() && o.split('/').count() > 2 {
                for (po, pt) in o.split('/').zip(t.split('/')) {
                    add(strip_marker(po), strip_marker(pt));
                }
            } else {
                add(o, t);
            }
        }
        let mut sorted: Vec<String> = segs.iter().map(|s| s.src.iter().collect()).collect();
        sorted.sort();
        sorted.dedup();
        Self { segs, sorted, templates, printf, items, state: Mutex::new(State::default()) }
    }

    /// 切分点：原文第 `x` 个字对应译文的哪里
    fn cut(seg: &Seg, x: usize) -> usize {
        let (s, t) = (seg.src.len(), seg.trans.len());
        if x == 0 {
            return 0;
        }
        if x >= s {
            return t;
        }
        let c = (x * t + s / 2) / s;
        if c == 0 || c >= t {
            return c;
        }
        if is_clause_end(seg.trans[c - 1]) {
            return c;
        }
        for d in 1..=SNAP {
            if c + d <= t && is_clause_end(seg.trans[c + d - 1]) {
                return c + d;
            }
            if c > d && is_clause_end(seg.trans[c - d - 1]) {
                return c - d;
            }
        }
        c
    }

    fn slice(&self, si: usize, p: usize, n: usize) -> String {
        let seg = &self.segs[si];
        let a = Self::cut(seg, p);
        let b = Self::cut(seg, p + n).max(a);
        seg.trans[a..b].iter().collect()
    }

    fn candidates(&self, st: &mut State, key: &str, tc: &[char]) -> Vec<(usize, usize)> {
        if let Some(v) = st.memo.get(key) {
            return v.clone();
        }
        let mut v = Vec::new();
        for (si, seg) in self.segs.iter().enumerate() {
            if seg.src.len() < tc.len() {
                continue;
            }
            for p in 0..=seg.src.len() - tc.len() {
                if seg.src[p..p + tc.len()] == *tc {
                    v.push((si, p));
                }
            }
        }
        if st.memo.len() >= MEMO_MAX {
            st.memo.clear();
        }
        st.memo.insert(key.to_string(), v.clone());
        v
    }

    fn remember(st: &mut State, si: usize, end: usize) {
        st.recent.retain(|&(s, _)| s != si);
        st.recent.insert(0, (si, end));
        st.recent.truncate(RECENT);
    }

    /// 某句译文的一段（含数字模板）。认不出返回 `None`。
    pub fn resolve(&self, text: &str) -> Option<String> {
        let tc = squeeze(text);
        let n = tc.len();
        if n == 0 {
            return None;
        }
        let key: String = tc.iter().collect();
        if let Some(t) = self.items.get(&key) {
            return Some(t.clone());
        }
        let mut st = self.state.lock().unwrap();
        let cands = self.candidates(&mut st, &key, &tc);
        // ① 紧跟在最近某句的上一行之后
        let follow = cands.iter().find(|&&(si, p)| st.recent.iter().any(|&(rs, end)| rs == si && end == p)).copied();
        // ② 够长、而且只出现在一个位置
        // （同一句在两处出现、切出来的译文一样，也算唯一）
        let hit = follow.or_else(|| {
            let first = *cands.first()?;
            let want = self.slice(first.0, first.1, n);
            (n >= MIN_FREE && cands.iter().all(|&(si, p)| self.slice(si, p, n) == want)).then_some(first)
        });
        // （一句里同一段话出现两次：这一行是从句首开始的那一次）
        let hit = hit.or_else(|| {
            let mut starts = cands.iter().filter(|&&(_, p)| p == 0);
            let one = *starts.next()?;
            (n >= MIN_FREE && starts.next().is_none()).then_some(one)
        });
        if let Some((si, p)) = hit {
            Self::remember(&mut st, si, p + n);
            return Some(self.slice(si, p, n));
        }
        drop(st);
        self.with_number(text).or_else(|| self.with_printf(text))
    }

    /// 带 `%d` 的句子：数字原样填回译文模板
    fn with_printf(&self, text: &str) -> Option<String> {
        let sq: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        'outer: for (sp, tp) in &self.printf {
            let Some(mut rest) = sq.strip_prefix(sp[0].as_str()) else { continue };
            let mut out = tp[0].clone();
            for i in 1..sp.len() {
                let n = rest.chars().take_while(|c| c.is_ascii_digit()).count();
                if n == 0 {
                    continue 'outer;
                }
                out.push_str(&rest[..n]);
                match rest[n..].strip_prefix(sp[i].as_str()) {
                    Some(r) => rest = r,
                    None => continue 'outer,
                }
                out.push_str(&tp[i]);
            }
            if rest.is_empty() {
                return Some(out);
            }
        }
        None
    }

    /// 被折到下一行的不含韩文的残片（句尾的 `.` `!!` `~`，或一串数字、英文）：紧接在上一行之后时，给出译文里对应的那一段
    pub fn tail(&self, text: &str) -> Option<String> {
        let tc = squeeze(text);
        let n = tc.len();
        if n == 0 || n > 32 || has_hangul(text) {
            return None;
        }
        let mut st = self.state.lock().unwrap();
        let (si, p) = st.recent.iter().find_map(|&(si, end)| {
            let src = &self.segs[si].src;
            (end + n <= src.len() && src[end..end + n] == tc[..]).then_some((si, end))
        })?;
        Self::remember(&mut st, si, p + n);
        Some(self.slice(si, p, n))
    }

    fn with_number(&self, text: &str) -> Option<String> {
        let (key, nums) = digits_to_hash(text);
        if nums.is_empty() {
            return None;
        }
        let key: String = key.chars().filter(|c| !c.is_whitespace()).collect();
        let t = self.templates.get(&key)?;
        if t.count != nums.len() {
            return None;
        }
        let mut out = String::new();
        for (i, part) in t.parts.iter().enumerate() {
            out.push_str(part);
            if let Some(n) = nums.get(i) {
                out.push_str(n);
            }
        }
        Some(out)
    }

    /// `text` 是某句原文的真前缀吗（对白还在逐字打出）
    pub fn is_proper_prefix(&self, text: &str) -> bool {
        let key: String = squeeze(text).into_iter().collect();
        if key.is_empty() {
            return false;
        }
        let i = self.sorted.partition_point(|k| k.as_str() < key.as_str());
        self.sorted[i..].iter().take_while(|k| k.starts_with(&key)).any(|k| k.len() > key.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pieces(pairs: &[(&str, &str)]) -> Pieces {
        Pieces::new(&pairs.iter().map(|(o, t)| (o.to_string(), t.to_string())).collect::<Vec<_>>())
    }

    /// 按每行 `w` 个字折行（和游戏一样，折行处的空格留在下一行开头）
    fn wrap(s: &str, w: usize) -> Vec<String> {
        let cs: Vec<char> = s.chars().collect();
        cs.chunks(w).map(|c| c.iter().collect()).collect()
    }

    fn draw(p: &Pieces, line: &str) -> String {
        if has_hangul(line) { p.resolve(line).unwrap_or_else(|| line.to_string()) } else { p.tail(line).unwrap_or_else(|| line.to_string()) }
    }

    const O: &str = "안녕~~~? 너... 내 미모에 반했구나~? 너무 자주 보러 오진 마~ 나... 눈 높거든~ 너무 끈질기면 내 핵 주먹 맛을 보여 줄꺼야~";
    const T: &str = "嗨~~~？你……是被我的美貌迷住了吧~别老盯着我哦~我……眼光可是很高的~要是死缠烂打，我就让你尝尝我铁拳的厉害~";

    #[test]
    fn wrapped_lines_cover_the_whole_translation_every_frame() {
        let p = pieces(&[(O, T)]);
        for w in [12, 15, 17, 20, 25] {
            let lines = wrap(O, w);
            for _ in 0..3 {
                let got: String = lines.iter().map(|l| draw(&p, l)).collect();
                assert_eq!(got.replace(' ', ""), T.replace(' ', ""), "width {w}");
            }
        }
    }

    #[test]
    fn symbol_tail_is_joined_to_previous_line() {
        let o = "놀라운 저효율깡통로봇!!! 아무리 전기를 먹어도 나는 아직 배가 고프다!!!";
        let t = "惊人的低能效铁皮罐头机器人！！！吃再多电，我还是饿得慌！！";
        let p = pieces(&[(o, t)]);
        let lines = ["놀라운 저효율깡통로봇!!! 아무리 전", "기를 먹어도 나는 아직 배가 고프다!", "!!"];
        let got: String = lines.iter().map(|l| draw(&p, l)).collect();
        assert_eq!(got, t);
    }

    #[test]
    fn short_tail_follows_the_previous_piece_only() {
        let p = pieces(&[("서버에 저장된 자신의 플레이 정보를 세이브 슬롯에 저장합니다. 게임패치 직후 사용해 주십시오.", "将服务器保存的游玩信息载入存档槽。请在游戏打补丁后使用。")]);
        assert_eq!(p.resolve("다."), None); // 单独的短行认不出
        assert!(p.resolve("서버에 저장된 자신의 플레이 정").is_some());
    }

    #[test]
    fn slash_separated_blob_is_split_and_markers_removed() {
        let p = pieces(&[("조작법/^좌우이동 : 4,6 키/b기본콤보/^1. 콤보 펀치 : 5, 5, 5", "操作说明/^左右移动：4、6 键/b基础连招/^1. 连击拳：5、5、5")]);
        assert_eq!(p.resolve("기본콤보").as_deref(), Some("基础连招"));
        assert_eq!(p.resolve("좌우이동 : 4,6 키").as_deref(), Some("左右移动：4、6 键"));
    }

    #[test]
    fn numbers_and_templates() {
        let p = pieces(&[("남은 포인트 3", "剩余点数 3"), ("레벨 업 포인트", "升级点数")]);
        assert_eq!(p.resolve("남은 포인트 15").as_deref(), Some("剩余点数 15"));
        assert_eq!(p.resolve("레벨"), None);
    }

    #[test]
    fn menu_items_and_printf_templates() {
        let p = pieces(&[("사용하기,버리기,0 등록,# 등록", "使用,丢弃,0 登记,# 登记"), ("현금 %d원(%d KOIN)이 필요합니다.", "需要现金%d元(%d KOIN)。")]);
        assert_eq!(p.resolve("버리기").as_deref(), Some("丢弃"));
        assert_eq!(p.resolve("0 등록").as_deref(), Some("0 登记"));
        assert_eq!(p.resolve("현금 200원(2 KOIN)이 필요합니다.").as_deref(), Some("需要现金200元(2 KOIN)。"));
    }

    #[test]
    fn prefix_for_streaming_dialogue() {
        let p = pieces(&[("안녕하세요 용사님", "你好，勇士")]);
        assert!(p.is_proper_prefix("안녕"));
        assert!(!p.is_proper_prefix("안녕하세요 용사님"));
        assert!(!p.is_proper_prefix("창고"));
    }
}

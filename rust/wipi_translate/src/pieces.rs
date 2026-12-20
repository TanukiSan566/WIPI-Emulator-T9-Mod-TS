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
const SNAP: usize = 3;
/// 切分点落在数字/英文串中间、或下一页会以标点开头时，向两侧找合法切分点的最大距离（字）
const SAFE_REACH: usize = 8;
/// 缓存的最大条目数
const MEMO_MAX: usize = 4096;

struct Seg {
    /// 原文，去掉空白
    src: Vec<char>,
    /// 译文
    trans: Vec<char>,
}

/// 模板里的一个记号
#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Lit(String),
    /// `%d`：一个整数（可带负号）
    Num,
    /// `%s`：一个已有译文的名称（用译文库精确查）
    Name,
}

/// `선택 %s X %d` → [Lit, Name, Lit, Num]。`squeeze`：原文一侧去掉空白（对白折行、对齐空格都不影响匹配）
fn parse_pattern(s: &str, squeeze_lit: bool) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut lit = String::new();
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '%' && matches!(cs.get(i + 1), Some('d' | 's')) {
            if !lit.is_empty() {
                out.push(Tok::Lit(std::mem::take(&mut lit)));
            }
            out.push(if cs[i + 1] == 'd' { Tok::Num } else { Tok::Name });
            i += 2;
        } else {
            if !(squeeze_lit && cs[i].is_whitespace()) {
                lit.push(cs[i]);
            }
            i += 1;
        }
    }
    if !lit.is_empty() {
        out.push(Tok::Lit(lit));
    }
    out
}

fn kinds(toks: &[Tok]) -> Vec<bool> {
    toks.iter().filter_map(|t| match t {
        Tok::Lit(_) => None,
        Tok::Num => Some(true),
        Tok::Name => Some(false),
    }).collect()
}

fn skip_ws(text: &[char], mut pos: usize) -> usize {
    while pos < text.len() && text[pos].is_whitespace() {
        pos += 1;
    }
    pos
}

/// 按记号匹配 `text`（原文里的空白可有可无）。成功时返回每个占位符取到的内容（数字原样、名称已换成译文）
fn match_pattern(toks: &[Tok], text: &[char], pos: usize, names: &dyn Fn(&str) -> Option<String>, caps: &mut Vec<String>) -> bool {
    let Some((tok, rest)) = toks.split_first() else {
        return skip_ws(text, pos) == text.len();
    };
    match tok {
        Tok::Lit(lit) => {
            let mut p = pos;
            for c in lit.chars() {
                p = skip_ws(text, p);
                if text.get(p) != Some(&c) {
                    return false;
                }
                p += 1;
            }
            match_pattern(rest, text, p, names, caps)
        }
        Tok::Num => {
            let mut p = skip_ws(text, pos);
            let begin = p;
            if text.get(p) == Some(&'-') {
                p += 1;
            }
            let digits = p;
            while p < text.len() && text[p].is_ascii_digit() {
                p += 1;
            }
            if p == digits {
                return false;
            }
            caps.push(text[begin..p].iter().collect());
            if match_pattern(rest, text, p, names, caps) {
                return true;
            }
            caps.pop();
            false
        }
        Tok::Name => {
            let begin = skip_ws(text, pos);
            // 名称至少 1 个字；从短到长试，后面的记号对得上、而且这个名称有译文才算
            for end in begin + 1..=text.len() {
                let name: String = text[begin..end].iter().collect();
                let name = name.trim();
                if name.is_empty() {
                    continue;
                }
                let Some(t) = names(name).filter(|t| !t.is_empty()) else { continue };
                caps.push(t);
                if match_pattern(rest, text, end, names, caps) {
                    return true;
                }
                caps.pop();
            }
            false
        }
    }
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
    /// 多页对白：句号 -> (这一页从原文第几个字开始, 这一页译文的起止下标)。
    /// 下一页从上一页译文结束的地方接着分，所以相邻页首尾相接：不重复、不漏字；同一页逐帧重画结果不变
    chains: HashMap<usize, (usize, usize, usize, bool)>,
}

/// 剩下的原文比一页多出不到这么多字，就当作最后一页（页长是估计值，有出入）
const PAGE_SLACK: usize = 4;

pub struct Pieces {
    segs: Vec<Seg>,
    /// 去掉空白后的原文，排序（用来判断“正在逐字打出的对白”）
    sorted: Vec<String>,
    templates: HashMap<String, Template>,
    /// `%d`（数字）/ `%s`（已有译文的名称）模板：(原文, 译文)
    printf: Vec<(Vec<Tok>, Vec<Tok>)>,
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

/// 不能出现在一页开头的标点（右括号、句读）
fn is_closing(c: char) -> bool {
    is_clause_end(c) || matches!(c, '」' | '』' | '》' | '】' | ']' | '"' | '’' | '”')
}

/// 不能出现在一页末尾的标点（左括号、引号）
fn is_opening(c: char) -> bool {
    matches!(c, '（' | '(' | '“' | '‘' | '「' | '『' | '《' | '【' | '[')
}

/// 数字、英文字母和 `% & #`（`130%`、`HP`、`%d`、`&o`）连成的串不能被切开
fn is_tok(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '%' | '&' | '#')
}

/// `tr[c-1]` 和 `tr[c]` 之间不能断开吗（`0 < c < len`）
fn bad_boundary(tr: &[char], c: usize) -> bool {
    if c == 0 || c >= tr.len() {
        return false;
    }
    let (l, r) = (tr[c - 1], tr[c]);
    if is_tok(l) && is_tok(r) {
        return true;
    }
    // `1.5`、`10:30`、`1,000`
    if l.is_ascii_digit() && matches!(r, '.' | ':' | ',') && tr.get(c + 1).is_some_and(|n| n.is_ascii_digit()) {
        return true;
    }
    if matches!(l, '.' | ':' | ',') && r.is_ascii_digit() && c >= 2 && tr[c - 2].is_ascii_digit() {
        return true;
    }
    is_closing(r) || is_opening(l)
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
        let mut printf: Vec<(Vec<Tok>, Vec<Tok>)> = Vec::new();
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
            if o.contains('%') && t.contains('%') {
                let (po, pt) = (parse_pattern(o, true), parse_pattern(t, false));
                // 只有占位符的模板（`%d`、`%s %d`）什么都能吞，至少要有一段固定文字
                if !kinds(&po).is_empty() && kinds(&po) == kinds(&pt) && po.iter().any(|t| matches!(t, Tok::Lit(_))) {
                    printf.push((po, pt));
                }
            }
            // 译文把原文行首的控制字符（`7G-9 획득…` 里的 `7`）当成了正文：游戏实际画的是不带它的那一段，
            // 再登记一份去掉控制字符的版本，否则按比例切译文时整体错一位
            if let Some((ro, rt)) = crate::debug::strip_leaked_prefix(o, t) {
                add(&ro, &rt);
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

    /// 切分点：原文第 `x` 个字对应译文的哪里。
    /// 先按比例估一个位置，再向标点靠拢；无论如何不会切在数字/英文/`%d` 中间，也不会让下一页以标点开头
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
        Self::snap(&seg.trans, c, SNAP)
    }

    /// 把估计的切分点 `c` 挪到一个合适的位置（`0 < c < len`）：优先靠近的句读，其次是最近的合法位置
    fn snap(tr: &[char], c: usize, reach: usize) -> usize {
        let t = tr.len();
        if c == 0 || c >= t {
            return c.min(t);
        }
        let clause = |c: usize| c > 0 && c < t && is_clause_end(tr[c - 1]) && !bad_boundary(tr, c);
        if clause(c) {
            return c;
        }
        for d in 1..=reach {
            if c + d <= t && clause(c + d) {
                return c + d;
            }
            if c > d && clause(c - d) {
                return c - d;
            }
        }
        if !bad_boundary(tr, c) {
            return c;
        }
        for d in 1..=SAFE_REACH {
            if c + d < t && !bad_boundary(tr, c + d) {
                return c + d;
            }
            if c > d && !bad_boundary(tr, c - d) {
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
        self.resolve_with(text, &|_| None)
    }

    /// 同 [`Pieces::resolve`]；`names` 给 `%s` 模板用：按名称查译文（译文库精确匹配）
    pub fn resolve_with(&self, text: &str, names: &dyn Fn(&str) -> Option<String>) -> Option<String> {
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
        // ③ 同一段话在好几条原文里都有（扫描/内存记录会把同一页记成几个互相重叠的版本，译文各不相同）：
        //    够长时挑“切出来的译文里韩文最少、其次所在的原文最短（段落比整页准）”的那一条，总比整行显示韩文强
        let hit = hit.or_else(|| {
            if n < MIN_FREE * 3 {
                return None;
            }
            cands
                .iter()
                .min_by_key(|&&(si, p)| (self.slice(si, p, n).chars().filter(|c| ('가'..='힣').contains(c)).count(), self.segs[si].src.len()))
                .copied()
        });
        if let Some((si, p)) = hit {
            Self::remember(&mut st, si, p + n);
            return Some(self.slice(si, p, n));
        }
        drop(st);
        self.with_number(text).or_else(|| self.with_printf(text, names))
    }

    /// 带 `%d` / `%s` 的模板：数字原样填回，名称换成它的译文
    fn with_printf(&self, text: &str, names: &dyn Fn(&str) -> Option<String>) -> Option<String> {
        let tc: Vec<char> = text.trim().chars().collect();
        for (src, trans) in &self.printf {
            let mut caps = Vec::new();
            if !match_pattern(src, &tc, 0, names, &mut caps) {
                continue;
            }
            let mut it = caps.into_iter();
            let mut out = String::new();
            for tok in trans {
                match tok {
                    Tok::Lit(l) => out.push_str(l),
                    Tok::Num | Tok::Name => out.push_str(&it.next()?),
                }
            }
            return Some(out);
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

    /// 条目开头的“泄漏字符”个数：内存扫描常把长度字节/控制字符（`U` `q` `I` `K돟` `0#'3`）连在一句话前面记下来，
    /// 游戏实际画的是不带它的那一段。只认第一个韩文字之前、不超过 4 个的非韩文字符
    fn lead_junk(src: &[char]) -> usize {
        match src.iter().position(|c| ('가'..='힣').contains(c)) {
            Some(k) if k <= 4 => k,
            _ => 0,
        }
    }

    fn hangul_in(trans: &[char]) -> usize {
        trans.iter().filter(|c| ('가'..='힣').contains(*c)).count()
    }

    /// 多页对白：从所有“这一页起到句尾正好是其原文后缀”的条目里挑**同一条**。
    /// 以前取第一个：同一句在译文库里常有好几个版本（带泄漏前缀的、合并了相邻几句的、只翻了片段的），
    /// 第 1 页和第 2 页会各挑到不同的条目——第 1 页因为前缀错位丢了开头的字，后面几页因为找不到上一页的记录，
    /// 被当成“只有一页”返回空，游戏就退回去画韩文或重复前一页。现在：
    /// ① 已经在翻的那一句（有上一页记录、且这一页在它后面）优先，保证每一页取自同一条译文；
    /// ② 否则取原文最贴近这一页开头的（不多出前缀）、译文里韩文最少、原文最短的那一条
    fn pick_page_candidate(&self, st: &mut State, key: &str, tc: &[char]) -> Option<(usize, usize)> {
        let n = tc.len();
        let cands: Vec<(usize, usize)> = self.candidates(st, key, tc).into_iter().filter(|&(si, p)| p + n == self.segs[si].src.len()).collect();
        if cands.is_empty() {
            return None;
        }
        let rank = |&(si, p): &(usize, usize)| {
            let seg = &self.segs[si];
            let lead = Self::lead_junk(&seg.src);
            // 这一页离句首有多远（泄漏前缀不算）
            let off = if p <= lead { 0 } else { p - lead };
            (off, Self::hangul_in(&seg.trans), seg.src.len(), si)
        };
        let following = cands
            .iter()
            .filter(|&&(si, p)| matches!(st.chains.get(&si), Some(&(cp, ..)) if cp <= p))
            .min_by_key(|&&c| {
                let (si, p) = c;
                let cp = st.chains.get(&si).map_or(0, |v| v.0);
                (p - cp, rank(&c))
            })
            .copied();
        following.or_else(|| cands.iter().min_by_key(|c| rank(c)).copied())
    }

    /// 多页对白（带头像的气泡）：原文还剩 `text` 没显示，游戏一页放得下大约 `cap` 个字（去空白后的韩文字数）。
    /// `exact`：这一页游戏**实际画了**多少个字（数出来且确认过的才给）；有它就能准确判断是不是最后一页、后面还有几页。
    /// 给出**这一页**对应的那一段译文。`text` 必须是某句已有译文的原文的后缀（整句也算）。
    ///
    /// 译文不是按“韩文位置的比例”各切各的（那样相邻两页的切分点对不上，会重复或漏字，也会切在数字中间），
    /// 而是**链式分配**：这一页从上一页译文结束的地方开始，拿走“剩余译文 ÷ 剩余页数”那么多（在句读处收尾，
    /// 不切开数字/英文串）；最后一页拿走全部余下的译文。同一页逐帧重画时结果不变。
    /// 单页句子、还没学到页容量且没有上一页记录时返回 `None`，由调用方走原来的整段/折行路径。
    pub fn page(&self, text: &str, cap: usize, exact: Option<usize>) -> Option<String> {
        let tc = squeeze(text);
        let n = tc.len();
        if n == 0 {
            return None;
        }
        let key: String = tc.iter().collect();
        let mut st = self.state.lock().unwrap();
        let (si, p) = self.pick_page_candidate(&mut st, &key, &tc)?;
        let seg = &self.segs[si];
        let t = seg.trans.len();
        // 句首落在泄漏前缀里（`q자신의…` 的 `q`）：这一页就是整句的开头
        let p = if p > 0 && p <= Self::lead_junk(&seg.src) { 0 } else { p };
        let prev = st.chains.get(&si).copied();
        // 同一页重画（只有这一页刚数出准确字数、之前是估的时候才重新分）
        let same = matches!(prev, Some((cp, ..)) if cp == p);
        if let Some((_, a, b, had_exact)) = prev
            && same
            && (had_exact || exact.is_none())
        {
            return Some(seg.trans[a..b].iter().collect());
        }
        let size = exact.unwrap_or(cap);
        let last = size == 0 || n <= size + if exact.is_some() { 0 } else { PAGE_SLACK };
        if last && prev.is_none() {
            return None;
        }
        let a = match prev {
            Some((_, a, ..)) if same => a,
            // 接着上一页往下分；中间跳过了几页（直接翻过去）时按比例补上
            Some((cp, _, pb, _)) if p > cp => {
                if cap > 0 && p - cp > cap * 8 / 5 {
                    Self::cut(seg, p).max(pb)
                } else {
                    pb
                }
            }
            // 新的一轮（`p == 0` 重新读这句话）或中途才开始看到
            _ => Self::cut(seg, p),
        }
        .min(t);
        let b = if last {
            t
        } else {
            let per_page = if cap > 0 { cap } else { size };
            let pages_left = match exact {
                Some(c0) => 1 + (n - c0).div_ceil(per_page),
                None => n.div_ceil(per_page),
            }
            .max(2);
            let rem = t - a;
            let share = ((rem + pages_left / 2) / pages_left).max(rem.min(2));
            let target = (a + share).min(t);
            // 尽量在句读处断页（范围放宽到半页）；但一页的译文不能比游戏原来这一页的字数还多，放不下
            let mut b = Self::snap(&seg.trans, target, SNAP.max(share / 2)).max(a);
            if b - a > per_page.max(share) {
                b = Self::snap(&seg.trans, target, SNAP).max(a);
            }
            // 这一页之后只剩标点或不足 2 个字：并进这一页，免得下一页只画一个句号
            if seg.trans[b..].iter().filter(|c| !is_clause_end(**c) && !c.is_whitespace()).count() < 2 {
                b = t;
            }
            b
        };
        st.chains.insert(si, (p, a, b, exact.is_some()));
        Some(seg.trans[a..b].iter().collect())
    }

    /// `text` 是不是某句已有译文的原文的后缀（含整句）：多页对白的“这一页起到句尾”
    pub fn ends_known(&self, text: &str) -> bool {
        let tc = squeeze(text);
        let n = tc.len();
        if n == 0 {
            return false;
        }
        let key: String = tc.iter().collect();
        let mut st = self.state.lock().unwrap();
        self.candidates(&mut st, &key, &tc).iter().any(|&(si, p)| p + n == self.segs[si].src.len())
    }

    /// `text` 是某句已有译文的原文的真后缀吗（句尾被游戏折到下一行的韩文残片：`수 있다.`、`시켜준다.`）。
    /// 它的意思已经包含在整句译文里，画出来只会多出一截韩文：调用方应当画空。
    /// 太短（不足 3 个字或不足 2 个韩文）的不算，免得吞掉正常的短词
    pub fn is_suffix_of_known(&self, text: &str) -> bool {
        let tc = squeeze(text);
        let n = tc.len();
        if n < 3 || tc.iter().filter(|c| ('가'..='힣').contains(*c)).count() < 2 {
            return false;
        }
        let key: String = tc.iter().collect();
        let mut st = self.state.lock().unwrap();
        self.candidates(&mut st, &key, &tc).iter().any(|&(si, p)| p > 0 && p + n == self.segs[si].src.len())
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
    fn leftover_sentence_endings_are_recognised() {
        let p = pieces(&[("이 무기는 사정거리가 길지만 연사력이 낮은 단점이 있다.", "这把武器射程很远，但射速较低。")]);
        assert!(p.is_suffix_of_known("단점이 있다."));
        assert!(p.is_suffix_of_known("낮은 단점이 있다."));
        // 整句本身、太短的（不足 3 个字）、不在句尾的都不算
        assert!(!p.is_suffix_of_known("이 무기는 사정거리가 길지만 연사력이 낮은 단점이 있다."));
        assert!(p.is_suffix_of_known("있다."));
        assert!(!p.is_suffix_of_known("다."));
        assert!(!p.is_suffix_of_known("사정거리가 길지만"));
        assert!(!p.is_suffix_of_known("게임 시작"));
    }

    #[test]
    fn templates_with_numbers_and_known_names() {
        let p = pieces(&[
            ("공격력 %d%", "攻击力 %d%"),
            ("힘 %d증가", "力量增加%d"),
            ("화속성 저항력 %d%증가", "火属性抗性增加%d%"),
            ("필요레벨 %d", "需要等级 %d"),
            ("보유: %d KOIN", "持有：%d KOIN"),
            ("차감: %d KOIN", "扣除：%d KOIN"),
            ("%s Lv%d 필요", "需要 %s Lv%d"),
            ("%d KOIN이 차감됩니다. 결제하시겠습니까?(통화료 별도, 자동저장)", "将扣除 %d KOIN。确定支付吗？(另收通话费，自动保存)"),
        ]);
        let names = |n: &str| match n {
            "제로커터" => Some("零式切割".to_string()),
            "락타샤컷 스타일" => Some("拉克塔莎发型".to_string()),
            _ => None,
        };
        let r = |t: &str| p.resolve_with(t, &names);
        assert_eq!(r("공격력 180%").as_deref(), Some("攻击力 180%"));
        assert_eq!(r("힘 3증가").as_deref(), Some("力量增加3"));
        assert_eq!(r("화속성 저항력 2%증가").as_deref(), Some("火属性抗性增加2%"));
        assert_eq!(r("필요레벨 10").as_deref(), Some("需要等级 10"));
        // 负数、对齐用的空格
        assert_eq!(r("보유: -31073 KOIN").as_deref(), Some("持有：-31073 KOIN"));
        assert_eq!(r("차감:     5 KOIN").as_deref(), Some("扣除：5 KOIN"));
        assert_eq!(r("10 KOIN이 차감됩니다. 결제하시겠습니까?(통화료 별도, 자동저장)").as_deref(), Some("将扣除 10 KOIN。确定支付吗？(另收通话费，自动保存)"));
        // 名称有译文才算；名称里可以有空格
        assert_eq!(r("제로커터 Lv3 필요").as_deref(), Some("需要 零式切割 Lv3"));
        assert_eq!(r("모르는스킬 Lv3 필요"), None);
        // 不相干的句子不会被模板吞掉
        assert_eq!(r("공격력이 올라간다"), None);
        // 没给名称查询时，%s 模板不生效，数字模板照常
        assert_eq!(p.resolve("제로커터 Lv3 필요"), None);
        assert_eq!(p.resolve("공격력 150%").as_deref(), Some("攻击力 150%"));
        let q = pieces(&[("%s X %d", "%s X %d")]);
        let n = |n: &str| (n == "락타샤컷 스타일").then(|| "拉克塔莎发型".to_string());
        assert_eq!(q.resolve_with("락타샤컷 스타일 X 1", &n).as_deref(), Some("拉克塔莎发型 X 1"));
    }

    #[test]
    fn leaked_control_prefix_does_not_shift_the_slice() {
        // 译文把行首的控制字符 `7` 翻进了正文；游戏画的是不带 `7` 的那一整行
        let p = pieces(&[("7G-9 획득(*키를 이용하여 무기를 체인지 할 수 있습니다.)", "获得7G-9(可用*键切换武器。)")]);
        assert_eq!(p.resolve("G-9 획득(*키를 이용하여 무기를 체인지 할 수 있습니다.)").as_deref(), Some("获得G-9(可用*键切换武器。)"));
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

    #[test]
    fn duplicated_page_versions_still_resolve_a_long_row() {
        let e = |o: &str, t: &str| (o.to_string(), t.to_string());
        let p = Pieces::new(&[
            e("좌측상단에는 현재 전투중인 데몬의 체력과 레벨, 이름, 속성이 표시된다.", "左上角显示当前战斗中恶魔的体力、等级、名字、属性。"),
            e("게임화면설명 좌측상단에는 현재 전투중인 데몬의 체력과 레벨, 이름, 속성이 표시된다. 좌측하단에는 버프", "游戏画面说明 左上角显示当前战斗中恶魔的 体력과 等级, 名字, 属性이 표시된다. 左下角是增益"),
        ]);
        let r = p.resolve("좌측상단에는 현재 전투중인 데몬의 체력과 레벨, 이름, 속성이 표시된다.").unwrap();
        assert!(!r.chars().any(|c| ('가'..='힣').contains(&c)), "{r}");
    }

    /// 模拟游戏翻页：每页取 `size(k)` 个非空字符，返回每页的剩余原文
    fn game_pages(ko: &str, size: impl Fn(usize) -> usize) -> Vec<String> {
        let cs: Vec<char> = ko.chars().collect();
        let (mut out, mut i, mut k) = (Vec::new(), 0usize, 0usize);
        while i < cs.len() {
            out.push(cs[i..].iter().collect::<String>());
            let (mut cnt, want) = (0, size(k));
            while i < cs.len() && cnt < want {
                if !cs[i].is_whitespace() {
                    cnt += 1;
                }
                i += 1;
            }
            while i < cs.len() && cs[i].is_whitespace() {
                i += 1;
            }
            k += 1;
        }
        out
    }

    const SAMPLES: &[(&str, &str)] = &[
        (
            "또 화속성은 수속성에 공격을 하면70%의 피해를 주고 공격을 당하면 130%의 피해를 받지만 뇌속성에 공격을 하면 130%의 피해를 주고 공격을 당하면 70%의 피해를 받아.",
            "火属性攻击水属性造成70%伤害，被攻击承受130%伤害；但攻击雷属性造成130%伤害，被攻击承受70%伤害。",
        ),
        (
            "그러면 뇌속성은 수속성에 공격을 하면 130%의 피해를 주고 공격을 받을 때는 70%의 피해만 받겠네? 다만 화속성에 공격을 하면 70%의 피해를 주고 공격을 당하면 130%의 피해를 받지만 말이야.",
            "那么雷属性攻击水属性造成130%伤害，被攻击时只承受70%伤害对吧？不过攻击火属性造成70%伤害，被攻击承受130%伤害哦。",
        ),
        (
            "사용법은 (9) 키를 오래 누르고 있으면 기가 모이는데 기가 다 모일 때 9번 키를 떼면 머신건을 쏴. 그리고 MP 1.5배의 데미지를 줄 수 있으니까 꼭 써 봐.",
            "用法是长按(9)键聚气，聚满时松开9号键就会发射机关枪。而且能造成MP的1.5倍伤害，一定要试试。",
        ),
    ];

    /// 翻页：各页拼起来正好是完整译文（不重复、不漏字），页首不是标点，不切开数字，同一页重画结果不变
    #[test]
    fn pages_tile_the_translation_without_gaps_or_splits() {
        for (ko, zh) in SAMPLES {
            for cap in [14usize, 20, 27, 33] {
                for seed in 0..8usize {
                    let p = pieces(&[(ko, zh)]);
                    let pages = game_pages(ko, |k| (cap + (k * 7 + seed * 3) % 5).saturating_sub(2).max(6));
                    let mut joined = String::new();
                    for tail in &pages {
                        let got = p.page(tail, cap, None).or_else(|| (!joined.is_empty() || pages.len() == 1).then(|| zh.to_string()).filter(|_| pages.len() == 1));
                        if let Some(g) = got {
                            assert_eq!(p.page(tail, cap, None).unwrap_or_else(|| g.clone()), g, "redraw changed the page");
                            joined.push_str(&g);
                        }
                    }
                    if pages.len() > 1 {
                        assert_eq!(&joined, zh, "cap {cap} seed {seed}");
                    }
                    // 边界检查：把每页的译文按顺序切开看
                    let chars: Vec<char> = zh.chars().collect();
                    let mut at = 0;
                    let q = pieces(&[(ko, zh)]);
                    for tail in &pages {
                        if let Some(g) = q.page(tail, cap, None) {
                            at += g.chars().count();
                            if at > 0 && at < chars.len() {
                                assert!(!bad_boundary(&chars, at), "cap {cap} seed {seed}: split inside token at {at}: {zh}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// 同一句在译文库里有好几个版本（带泄漏前缀、合并了前后句）：每一页都取同一条，第 1 页不丢字、后面的页不空
    #[test]
    fn pages_follow_one_entry_when_library_has_several_versions() {
        let ko = "당신이 사라지고 나니까 우리.. 아니 당신을 추종했던 우리의 민족은 탈라가론 녀석들에게 짓밟혔죠.";
        let zh = "你消失之后，我们..不，曾追随你的我们一族，就被塔拉加隆的家伙们践踏了。";
        let p = pieces(&[
            (&format!("U{ko}"), zh),
            (&format!("{ko} 그래서 지금은 이렇게 숨어 지내고 있습니다."), "你消失之后，我们..不，曾追随你的我们一族，就被塔拉加隆的家伙们践踏了。所以现在才这样隐居度日。"),
            (ko, zh),
            ("민족은 탈라가론 녀석들에게 짓밟혔죠.", "我们一族被践踏了。"),
        ]);
        let pages = game_pages(ko, |_| 16);
        assert!(pages.len() >= 3);
        let mut joined = String::new();
        for tail in &pages {
            joined.push_str(&p.page(tail, 16, None).expect("every page of a known sentence has a slice"));
        }
        assert_eq!(joined, zh);
    }

    /// 只剩标点的页不应出现（`。` `，` 单独占一页）
    #[test]
    fn no_page_is_only_punctuation() {
        for (ko, zh) in SAMPLES {
            let p = pieces(&[(ko, zh)]);
            let mut joined = String::new();
            for tail in game_pages(ko, |_| 27) {
                // 游戏这一页实际画了几个字（钩子数出来的）
                let exact = squeeze(&tail).len().min(27);
                let g = p.page(&tail, 27, Some(exact)).unwrap_or_else(|| zh.to_string());
                assert!(g.chars().any(|c| !is_closing(c) && !c.is_whitespace()), "{g:?}");
                joined.push_str(&g);
            }
            assert_eq!(&joined, zh);
        }
    }

    #[test]
    fn cut_never_splits_numbers_or_starts_with_punctuation() {
        let zh: Vec<char> = "造成130%伤害，并回复1.5倍的HP；%d次。".chars().collect();
        for c in 1..zh.len() {
            let s = Pieces::snap(&zh, c, SNAP);
            assert!(s == c || !bad_boundary(&zh, s) || bad_boundary(&zh, c), "{c}->{s}");
            if s > 0 && s < zh.len() && bad_boundary(&zh, c) {
                assert!(!bad_boundary(&zh, s), "{c}->{s} still bad");
            }
        }
    }
}

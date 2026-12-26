//! 从二进制数据（游戏包里的文件、运行中的内存）里找韩文字符串。
//!
//! 以前的扫描只认「至少 2 个常用字」的片段，并且直接丢掉含 `|` 的句子，所以：
//! - 单字/极短的小文案（`예`、`확인`、`OK예`）整个被漏掉；
//! - 游戏自己用 `|` 当换行的句子（`보유: 0 KOIN|차감: 5 KOIN`）整句被漏掉；
//! - 压缩过的资源（zlib/gzip/raw deflate）完全没扫。
//!
//! 现在：短文案只在「前后都是分隔符」时才认（避免把二进制误判成字）；`|` 不再是丢弃理由；
//! UTF-8（`readUTF` 一类资源）也扫；遇到 zlib/gzip/deflate 流就解开再扫。

use std::{
    collections::HashSet,
    io::{Cursor, Read},
};

use encoding_rs::EUC_KR;

/// 扫描模式。`Static` 用于游戏包里的文件（结构清晰，短文案也认）；`Memory` 用于运行中的内存
/// （到处是未清零的碎片，只认明显成句的）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Static,
    Memory,
}

pub fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// 常用音节（按本项目手头 400 多个游戏包里的句子统计的前 600 个，覆盖约 99% 的用字）。
/// 二进制误解出来的“韩文”在 2350 个音节里近似均匀分布，落在这张表里的只有四分之一左右。
const FREQUENT: &str = "\
    가각간갈감갑갔강같개거걱건걸검겁것게겠겨격견결겼경계고곡곤골곳공과관광괜괴교구국군굴궁권귀그극근글금급기긴길김까깐깨꺼께\
    꼬꼭꽃꾸꿈끌끝끼나난날남났내낸낼냐냥너넌널넘네녀년녕노놀놈농높놓누눈눌뉴느는늘능늦니닌님다단달담답당대더덕던덤데도독돈돌\
    동돼됐되된될됩두둘둠뒤드득든듣들듯등디딘따땅때떠떤떨떻또뛰뜨뜻라락란람랍랑래랜랭량러런럴럼럽렇레렌려력련렸령례로록론롤롯\
    뢰료루류륙률르른를름리릭린릴림립링마막만많말맙맛망맞맡매맨맵맹머먹먼멀멋메멘멜며면멸명몇모목몬몰몸못무문물뭐뭔뭘미민믿밀\
    바박밖반받발방배백버번벌범법베벤벨벽변별병보복본볼봉봐봤부북분불붉붙브블비빈빌빛빠빨뿐쁜사산살삼상새색생샤서석선설섬성세\
    셔션셨소속손솔송쇠수숙순술숨숲쉬쉽슈스슨슬습승시식신실싫심십싶싸써쓰쓸씀씨씩아악안않알암앗았앞애액야약양얘어억언얻얼엄업\
    없엇었에엔엘여역연열염였영예오옥온올옷와완왔왕왜왠외요용우운울움웃웅워원월위유육으은을음응의이인일잃임입있잊자작잔잖잘잠\
    잡장재쟁저적전절점접정젖제젠져졌조족존좀종좋좌죄죠주죽준줄중줘즈즐즘증지직진질집짓짜짝째쩌쪽찌차착찬찮참창찾채책처천철청\
    체쳐초촌총최추축출충취츠층치친칠침카칸칼캐커케켜코쿠퀘크큰클큼키킨킬킹타탁탄탈태택터턴테텐템토톤통퇴투트특튼틀티팀파판팔\
    패퍼페편평폐포폭표푸풀품풍프플피필하학한할함합핫항해했행향허헌험헤혀현협형호혹혼홍화확환활황회획효후훈휴흐흑흠흥희히힌힘\
    ";

/// 足够长、带空格的整句：游戏常在里面放 `^` `$2` `{` 之类的控制码，不能因此整句丢掉
fn is_long_sentence(s: &str) -> bool {
    s.contains(' ') && s.chars().filter(|&c| is_hangul(c)).count() >= 8
}

/// 内存里的字符串缓冲区被反复使用：短句盖在文件名上又没写结尾 0，就拼出 `전투yubi_snr.scdp.pzd`。
/// 从文件名那一串（字母数字和 `_ . - /`）开头处截掉，后面的也是上一次的残留。
pub fn strip_file_residue(s: &str) -> &str {
    const EXT: [&str; 12] = [".pzd", ".pzx", ".scd", ".tis", ".dat", ".bin", ".bmp", ".png", ".gif", ".mid", ".mmf", ".wav"];
    let is_name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '/');
    let mut start = None;
    for (i, c) in s.char_indices().chain(std::iter::once((s.len(), ' '))) {
        if is_name(c) && i < s.len() {
            start.get_or_insert(i);
        } else if let Some(a) = start.take() {
            let run = s[a..i].to_ascii_lowercase();
            if EXT.iter().any(|e| run.contains(e)) {
                return s[..a].trim_end();
            }
        }
    }
    s
}

/// 整句后面粘了一个乱字（`…없습니다.쬀`）：去掉，否则干净的那句会被当成它的“半句话”滤掉
pub fn trim_stray_tail(s: &str) -> &str {
    // 句末标点后粘了一个字母或 빛/終（`…하오.x`、`응, 여기.빛`）：是下一条记录的首字节
    let mut end = s.chars().rev();
    if let (Some(last), Some('.' | '?' | '!')) = (end.next(), end.next())
        && (last.is_ascii_alphabetic() || matches!(last, '빛' | '終'))
    {
        let body = &s[..s.len() - last.len_utf8()];
        // 标点前必须是韩文，避免误伤 `ver.A`、网址之类
        if body.trim_end_matches(['.', '?', '!']).chars().next_back().is_some_and(is_hangul) {
            return body;
        }
    }
    // 韩文 + 句末标点 + 汉字（`…있었던 걸까?荏`、`…철문이다.鋌2`）：汉字是下一条记录编号的字节
    let is_hanja = |c: char| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}');
    let mut body = s.chars();
    let mut last = body.next_back();
    if last.is_some_and(|c| c.is_ascii_graphic()) {
        last = body.next_back();
    }
    let body = body.as_str();
    if last.is_some_and(is_hanja)
        && body.ends_with(['.', '?', '!'])
        && body.trim_end_matches(['.', '?', '!']).chars().next_back().is_some_and(is_hangul)
    {
        return body;
    }
    let mut tail = s.chars().rev();
    if let (Some(last), Some('.' | '?' | '!')) = (tail.next(), tail.next())
        && is_hangul(last)
        && !crate::common::COMMON.contains(last)
        && s.chars().filter(|&c| is_hangul(c)).count() >= 8
    {
        return &s[..s.len() - last.len_utf8()];
    }
    s
}

/// 游戏包里按结构读出来的字符串（偏移表、长度前缀、class 常量）：可信，不当乱码处理
pub fn structured_strings(game: &[u8]) -> HashSet<String> {
    let mut out = Vec::new();
    structured_entry(game, 0, &mut out);
    out.into_iter().collect()
}

fn structured_entry(data: &[u8], depth: u8, out: &mut Vec<String>) {
    if depth < 3 && data[..data.len().min(512)].windows(4).any(|w| w == b"PK\x03\x04") {
        if let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(data)) {
            for i in 0..zip.len() {
                let Ok(file) = zip.by_index(i) else { continue };
                let mut buf = Vec::new();
                if file.take(16 << 20).read_to_end(&mut buf).is_ok() {
                    structured_entry(&buf, depth + 1, out);
                }
            }
            return;
        }
    }
    if let Some(parts) = offset_table(data).or_else(|| bare_offset_table(data)) {
        out.extend(parts);
        return;
    }
    if scan_class(data, out) {
        return;
    }
    id_records(data, out);
    scan_prefixed(data, out);
    // “1 字节长度 + 文字”的串：按 NUL 切开逐段认
    for run in data.split(|&b| b < 4) {
        if let Some(parts) = length_chain(run) {
            out.extend(parts);
        }
    }
    if depth < 3 {
        for view in inflated_views(data) {
            structured_entry(&view, depth + 1, out);
        }
    }
}

/// 很短（韩文 1~3 个字）又含真实文案里见不到的音节：多半是数值字节误解出来的
pub fn is_suspect_short(s: &str) -> bool {
    let h: Vec<char> = s.chars().filter(|&c| is_hangul(c)).collect();
    (1..=3).contains(&h.len()) && h.iter().any(|&c| !crate::common::COMMON.contains(c))
}

/// 长片段里常用字太少：是把图片/音效数据解成了字
fn mostly_rare(s: &str) -> bool {
    let (mut total, mut common) = (0, 0);
    for c in s.chars().filter(|&c| is_hangul(c)) {
        total += 1;
        common += usize::from(FREQUENT.contains(c));
    }
    total >= 4 && common * 2 < total
}

/// 像不像人话。挡掉二进制误识别的乱码（`혜륜A릭`、`딕뇌$`），但不再因为带 `|` `@` `^` 就否决。
pub fn looks_like_text(s: &str) -> bool {
    let cs: Vec<char> = s.chars().collect();
    if !cs.iter().any(|&c| is_hangul(c)) {
        return false;
    }
    if cs.iter().any(|&c| c == '\u{fffd}' || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))) || mostly_rare(s) {
        return false;
    }
    if is_long_sentence(s) {
        return true;
    }
    if cs.iter().any(|c| matches!(c, '`' | '\\' | '$' | '{' | '}')) {
        return false;
    }
    // 韩文 - 单个英文字母/符号 - 韩文，夹在中间的，基本是乱码；真句子里英文前后会有空格或数字
    !cs.windows(3).any(|w| is_hangul(w[0]) && (w[1].is_ascii_alphabetic() || matches!(w[1], '?' | '_' | '*' | '+' | '=' | '@' | '^' | '~')) && is_hangul(w[2]))
}

/// 扫描 CP949(EUC-KR) 字符串。`complete` 为 false 表示 `data` 只是更大缓冲区的一截：
/// 在末尾被截断的片段会被丢掉（留给包含它的完整扫描），免得导出半句话。
pub fn scan_euckr(data: &[u8], mode: Mode, complete: bool, out: &mut Vec<String>) {
    let n = data.len();
    let mut start = 0;
    let mut i = 0;
    let (mut common, mut rare) = (0usize, 0usize);
    while i < n {
        let b = data[i];
        if (0x20..0x7f).contains(&b) || b == b'\n' || b == b'\r' {
            i += 1;
            continue;
        }
        if (0x81..=0xfe).contains(&b) && i + 1 < n {
            let t = data[i + 1];
            let (ch, _, bad) = EUC_KR.decode(&data[i..i + 2]);
            if !bad && ch.chars().count() == 1 {
                let c = ch.chars().next().unwrap();
                if (0xb0..=0xc8).contains(&b) && t >= 0xa1 {
                    common += 1;
                } else if is_hangul(c) || !((0xa1..=0xac).contains(&b) && t >= 0xa1) {
                    rare += 1;
                }
                i += 2;
                continue;
            }
        }
        flush_euckr(data, start, i, common, rare, mode, complete, out);
        (common, rare) = (0, 0);
        i += 1;
        start = i;
    }
    flush_euckr(data, start, n, common, rare, mode, complete, out);
}

/// 整段都是干净的 CP949 文字（含韩文、没有控制字符）
fn exact_text(bytes: &[u8]) -> Option<String> {
    let (text, _, bad) = EUC_KR.decode(bytes);
    let ok = !bad && text.chars().any(is_hangul) && !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r'));
    ok.then(|| text.into_owned())
}

/// “1 字节长度 + 文字”首尾相接的一串：必须正好用完整段才算数，免得把句中的空格当成长度
fn length_chain(run: &[u8]) -> Option<Vec<String>> {
    (0..run.len().min(4)).find_map(|start| {
        let (mut at, mut parts) = (start, Vec::new());
        while at < run.len() {
            let len = run[at] as usize;
            if len < 4 {
                return None;
            }
            parts.push(exact_text(run.get(at + 1..at + 1 + len)?)?);
            at += 1 + len;
        }
        // 随机二进制里“长度正好对上”的单段很常见：至少两段，或一段足够长，而且每段都要像文字
        let solid = parts.len() >= 2 || parts.first().is_some_and(|p| p.chars().filter(|&c| is_hangul(c)).count() >= 4);
        (solid && parts.iter().all(|p| prefixed_ok(p) && looks_like_text(p))).then_some(parts)
    })
}

/// `[u16 编号][u16 字节数][CP949 文字]` 首尾相接、编号逐条加一或减一（白岛的 `.pak`）。
/// 不按字节数切的话，下一条的编号会被读成句尾的汉字。至少连续 3 条才认。
/// 返回认出来的区间，里面带韩文的句子放进 `out`。
fn id_records(data: &[u8], out: &mut Vec<String>) -> Vec<(usize, usize)> {
    let word = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let record = |at: usize| -> Option<(u16, usize, std::borrow::Cow<'_, str>)> {
        let (id, len) = (word(at)?, word(at + 2)? as usize);
        if !(1..=MAX_PREFIXED).contains(&len) {
            return None;
        }
        let (text, _, bad) = EUC_KR.decode(data.get(at + 4..at + 4 + len)?);
        let ok = !bad && !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r'));
        ok.then_some((id, at + 4 + len, text))
    };
    let mut spans = Vec::new();
    let mut i = 0;
    while i + 4 <= data.len() {
        let Some((mut id, mut end, text)) = record(i) else {
            i += 1;
            continue;
        };
        let mut texts = vec![text];
        let mut step = None;
        while let Some((next, next_end, next_text)) = record(end) {
            let diff = next.wrapping_sub(id);
            if !(diff == 1 || diff == u16::MAX) || step.is_some_and(|s| s != diff) {
                break;
            }
            (step, id, end) = (Some(diff), next, next_end);
            texts.push(next_text);
        }
        let korean = texts.iter().filter(|t| t.chars().any(is_hangul)).count();
        if texts.len() >= 3 && korean >= 2 {
            out.extend(texts.iter().filter(|t| t.chars().any(is_hangul)).map(|t| t.trim().to_string()));
            spans.push((i, end));
            i = end;
        } else {
            i += 1;
        }
    }
    spans
}

/// 文本表：u16 条数 n，接着 n+1 个递增的 u16 偏移（第一个紧跟在表后面），每两个偏移之间是一句
fn offset_table(data: &[u8]) -> Option<Vec<String>> {
    let word = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let n = word(0).filter(|&n| (1..=4000).contains(&n))?;
    let offsets = (0..=n).map(|i| word(2 + 2 * i)).collect::<Option<Vec<_>>>()?;
    if offsets[0] != 4 + 2 * n || offsets.windows(2).any(|w| w[0] > w[1]) || offsets[n] > data.len() {
        return None;
    }
    let parts: Vec<String> = offsets.windows(2).filter_map(|w| exact_text(data[w[0]..w[1]].strip_suffix(&[0]).unwrap_or(&data[w[0]..w[1]]))).collect();
    (parts.len() * 2 >= n).then_some(parts)
}

#[allow(clippy::too_many_arguments)]
fn flush_euckr(data: &[u8], from: usize, to: usize, common: usize, rare: usize, mode: Mode, complete: bool, out: &mut Vec<String>) {
    if common == 0 || from >= to {
        return;
    }
    if to >= data.len() && !complete {
        return;
    }
    if mode == Mode::Static {
        let run = &data[from..to];
        if let Some(parts) = length_chain(run) {
            out.extend(parts);
            return;
        }
        // 定长记录里的名字（武将、装备…）：前面是数值字节，后面用 NUL 结束
        if from > 0 && data[from - 1] < 0x20 && data.get(to) == Some(&0) && common >= 2 && rare == 0 && run.len() <= 16 {
            if let Some(name) = exact_text(run).filter(|t| t.chars().all(|c| is_hangul(c) || c == ' ')) {
                out.push(name);
                return;
            }
        }
    }
    // 独立字符串的边界：前面是 NUL（或「长度字节 + 前一个字符串的 NUL」/ 数据开头），后面是控制字符/NUL/数据结尾。
    // 随机的二进制里偶然凑出 2~3 个常用字并不罕见（每 8MB 上千处），所以短的片段必须满足边界；够长（≥4 字）才不看边界。
    let left_ok = from == 0 || data[from - 1] == 0 || (data[from - 1] < 0x20 && (from < 2 || data[from - 2] == 0));
    let right_ctrl = to >= data.len() || data[to] < 0x20;
    let right_nul = to >= data.len() || data[to] == 0;
    let clean = rare * 10 <= common;
    let strong = clean && (common >= 4 || (common >= 2 && left_ok && right_ctrl));
    let single = mode == Mode::Static && common == 1 && rare == 0 && left_ok && right_nul && to - from <= 40;
    if !(strong || single) {
        return;
    }
    let (text, _, bad) = EUC_KR.decode(&data[from..to]);
    let text = text.trim();
    if !bad && !text.is_empty() && looks_like_text(text) {
        out.push(text.to_string());
    }
}

/// UTF-8（含 Java `readUTF` 的修改版 UTF-8）里的韩文。只认「音节 + ASCII 可见字符」，随机数据几乎不会凑出来。
pub fn scan_utf8(data: &[u8], out: &mut Vec<String>) {
    let n = data.len();
    let mut i = 0;
    let mut start = 0;
    let mut hangul = 0usize;
    let mut text = String::new();
    let flush = |start: usize, i: usize, hangul: usize, text: &mut String, out: &mut Vec<String>| {
        let left_ok = start == 0 || data[start - 1] == 0 || (data[start - 1] < 0x20 && (start < 2 || data[start - 2] == 0));
        let right_ctrl = i >= n || data[i] < 0x20;
        let right_nul = i >= n || data[i] == 0;
        let t = text.trim();
        let ok = hangul >= 4 || (hangul >= 2 && left_ok && right_ctrl) || (hangul == 1 && left_ok && right_nul && t.len() <= 40);
        if ok && looks_like_text(t) {
            out.push(t.to_string());
        }
        text.clear();
    };
    while i < n {
        let b = data[i];
        if (0x20..0x7f).contains(&b) || b == b'\n' || b == b'\r' {
            text.push(b as char);
            i += 1;
            continue;
        }
        if (0xea..=0xed).contains(&b) && i + 2 < n && (0x80..=0xbf).contains(&data[i + 1]) && (0x80..=0xbf).contains(&data[i + 2]) {
            let code = (u32::from(b & 0x0f) << 12) | (u32::from(data[i + 1] & 0x3f) << 6) | u32::from(data[i + 2] & 0x3f);
            if let Some(c) = char::from_u32(code).filter(|c| is_hangul(*c)) {
                text.push(c);
                hangul += 1;
                i += 3;
                continue;
            }
        }
        flush(start, i, hangul, &mut text, out);
        hangul = 0;
        i += 1;
        start = i;
    }
    flush(start, n, hangul, &mut text, out);
}

/// Java class 文件：从常量池取带韩文的 UTF-8 字符串。不是合法 class 时返回 false。
pub fn scan_class(data: &[u8], out: &mut Vec<String>) -> bool {
    let u16at = |p: usize| data.get(p..p + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize);
    if !data.starts_with(&[0xca, 0xfe, 0xba, 0xbe]) {
        return false;
    }
    let Some(count) = u16at(8) else { return false };
    let mut p = 10;
    let mut i = 1;
    while i < count {
        let Some(&tag) = data.get(p) else { return false };
        p += 1;
        match tag {
            1 => {
                let Some(len) = u16at(p) else { return false };
                let Some(bytes) = data.get(p + 2..p + 2 + len) else { return false };
                match std::str::from_utf8(bytes) {
                    Ok(s) if s.chars().any(is_hangul) => out.push(s.to_string()),
                    Ok(_) => {}
                    Err(_) => scan_euckr(bytes, Mode::Static, true, out),
                }
                p += 2 + len;
            }
            7 | 8 | 16 | 19 | 20 => p += 2,
            15 => p += 3,
            3 | 4 | 9 | 10 | 11 | 12 | 17 | 18 => p += 4,
            5 | 6 => {
                p += 8;
                i += 1;
            }
            _ => return false,
        }
        i += 1;
    }
    true
}

/// 游戏文字里会出现的字符（不含汉字：随机数据太容易凑出来）
fn is_text_char(c: char) -> bool {
    is_hangul(c)
        || matches!(c, ' '..='~' | '\n' | '\r' | '\t' | 'ㄱ'..='ㅣ' | '\u{a1}'..='\u{ff}' | '\u{2010}'..='\u{203e}' | '\u{2190}'..='\u{27bf}' | '\u{3000}'..='\u{303f}' | '！'..='～')
}

/// KS X 1001 的常用区音节（真实文案几乎只用这 2350 个，随机数据凑出的 UTF-16 韩文大多不在里面）
fn is_ks_syllable(c: char) -> bool {
    let mut buf = [0u8; 4];
    let (bytes, _, bad) = EUC_KR.encode(c.encode_utf8(&mut buf));
    !bad && bytes.len() == 2 && (0xb0..=0xc8).contains(&bytes[0]) && bytes[1] >= 0xa1
}

/// 长度和内容都对得上时认为是一条完整字符串：有韩文、没有异常字符、生僻音节不超过十分之一
fn prefixed_ok(text: &str) -> bool {
    let (mut hangul, mut odd) = (0usize, 0usize);
    for c in text.chars() {
        if !is_text_char(c) {
            return false;
        }
        if is_hangul(c) {
            hangul += 1;
            odd += usize::from(!is_ks_syllable(c));
        }
    }
    // 很短的命中很容易是代码/数值字节错位凑出来的：只认常用字 + ASCII
    let plain = || text.chars().all(|c| is_hangul(c) || c.is_ascii());
    hangul > 0 && odd * 10 <= hangul && (hangul >= 4 || (!mostly_unusual(text) && plain()))
}

fn mostly_unusual(s: &str) -> bool {
    let (mut total, mut common) = (0, 0);
    for c in s.chars().filter(|&c| is_hangul(c)) {
        total += 1;
        common += usize::from(FREQUENT.contains(c));
    }
    common * 2 < total
}

const MAX_PREFIXED: usize = 2000;

/// 带长度前缀的字符串表：
/// - `u16(小端) 字数 + UTF-16LE`：KTF/LGT 的 Java 写法游戏把字符串常量这样编进 `client.bin` / `binary.mod`；
/// - `u16(大端) 字节数 + UTF-8`：`DataOutputStream.writeUTF` 写的语言资源。
///
/// 返回认出来的区间，调用方把它们屏蔽掉，免得同一段字节又被当成 CP949 扫出乱码。
fn scan_prefixed(data: &[u8], out: &mut Vec<String>) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    while i + 4 <= data.len() {
        let pair = [data[i], data[i + 1]];
        let mut found = None;
        let units = u16::from_le_bytes(pair) as usize;
        if (1..=MAX_PREFIXED).contains(&units)
            && let Some(bytes) = data.get(i + 2..i + 2 + units * 2)
        {
            let mut text = String::new();
            let all = bytes.chunks_exact(2).all(|b| {
                char::from_u32(u32::from(u16::from_le_bytes([b[0], b[1]]))).filter(|&c| is_text_char(c)).map(|c| text.push(c)).is_some()
            });
            if all && prefixed_ok(&text) {
                found = Some((i + 2 + units * 2, text));
            }
        }
        if found.is_none() {
            let len = u16::from_be_bytes(pair) as usize;
            if (3..=MAX_PREFIXED * 3).contains(&len)
                && let Some(Ok(text)) = data.get(i + 2..i + 2 + len).map(std::str::from_utf8)
                && prefixed_ok(text)
            {
                found = Some((i + 2 + len, text.to_string()));
            }
        }
        match found {
            // 韩文不到 3 个字的命中有可能是错位凑出来的：收下，但不跳过、不屏蔽后面的字节
            Some((end, text)) => {
                let long = text.chars().filter(|&c| is_hangul(c)).count() >= 3;
                if !text.trim().is_empty() {
                    out.push(text.trim().to_string());
                }
                if long {
                    spans.push((i, end));
                    i = end;
                } else {
                    i += 1;
                }
            }
            None => i += 1,
        }
    }
    spans
}

/// 把认出来的区间填成 0xff（任何扫描都会在这里断开）
fn masked(data: &[u8], spans: &[(usize, usize)]) -> Vec<u8> {
    let mut copy = data.to_vec();
    for &(a, b) in spans {
        copy[a..b].fill(0xff);
    }
    copy
}

/// 没有长度前缀的 UTF-16LE（内存里的 Java char 数组）。两种对齐各扫一遍。
fn scan_utf16_runs(data: &[u8], out: &mut Vec<String>) {
    for offset in 0..2 {
        let mut text = String::new();
        let units = data.get(offset..).unwrap_or_default().chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]));
        for unit in units.chain(std::iter::once(0)) {
            match char::from_u32(u32::from(unit)).filter(|&c| is_text_char(c) && (!is_hangul(c) || is_ks_syllable(c))) {
                Some(c) => text.push(c),
                None => {
                    let t = text.trim();
                    if t.chars().filter(|&c| is_hangul(c)).count() >= 2 && !mostly_unusual(t) && looks_like_text(t) {
                        out.push(t.to_string());
                    }
                    text.clear();
                }
            }
        }
    }
}

/// 运行中的游戏内存：长度前缀表、CP949、UTF-16（Java 写法的 KTF/LGT 游戏只用 UTF-16）
pub fn scan_memory(data: &[u8], out: &mut Vec<String>) {
    let spans = scan_prefixed(data, out);
    let rest = masked(data, &spans);
    let mut loose = Vec::new();
    scan_euckr(&rest, Mode::Memory, true, &mut loose);
    scan_utf16_runs(&rest, &mut loose);
    // 内存里到处是碎片：没有长度可对的一两个字，只要含生僻音节就不要
    loose.retain(|s| {
        let mut hangul = s.chars().filter(|&c| is_hangul(c));
        hangul.clone().count() >= 3 || hangul.all(|c| FREQUENT.contains(c))
    });
    // 内存里常驻着 jar 本身：文字后面紧跟下一个 zip 记录头时去掉粘上的 "PK"
    for s in &mut loose {
        if let Some(head) = s.strip_suffix("PK").filter(|h| !h.ends_with(|c: char| c.is_ascii_alphabetic())) {
            *s = head.trim_end().to_string();
        }
    }
    out.append(&mut loose);
}

/// 不带条数的偏移表：开头就是一串递增的 u16 偏移，第一个偏移正好是表长
fn bare_offset_table(data: &[u8]) -> Option<Vec<String>> {
    let word = |at: usize| data.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize);
    let first = word(0).filter(|&f| (8..=8000).contains(&f) && f % 2 == 0 && f < data.len())?;
    let mut offsets = (0..first / 2).map(|i| word(2 * i)).collect::<Option<Vec<_>>>()?;
    if offsets.windows(2).any(|w| w[0] > w[1]) || offsets.last().is_none_or(|&l| l > data.len()) {
        return None;
    }
    offsets.push(data.len());
    let parts: Vec<String> = offsets.windows(2).filter_map(|w| exact_text(data[w[0]..w[1]].strip_suffix(&[0]).unwrap_or(&data[w[0]..w[1]]))).collect();
    (parts.len() * 2 >= first / 2).then_some(parts)
}

const INFLATE_LIMIT: u64 = 32 << 20;

fn read_all(reader: impl Read) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    // 数据在流中间损坏时前半段仍然有用，所以忽略错误、只看读到了多少
    let _ = reader.take(INFLATE_LIMIT).read_to_end(&mut buf);
    (buf.len() >= 16).then_some(buf)
}

/// 数据里藏的压缩流（gzip；任意位置的 zlib；其余试几个常见的头长度按 raw deflate 解）。
pub fn inflated_views(data: &[u8]) -> Vec<Vec<u8>> {
    use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
    let mut views = Vec::new();
    if data.starts_with(&[0x1f, 0x8b]) {
        views.extend(read_all(GzDecoder::new(data)));
    }
    let mut budget = 400usize;
    for i in 0..data.len().saturating_sub(2) {
        if budget == 0 {
            break;
        }
        if data[i] == 0x78 && matches!(data[i + 1], 0x01 | 0x5e | 0x9c | 0xda) {
            budget -= 1;
            views.extend(read_all(ZlibDecoder::new(&data[i..])));
        }
    }
    if views.is_empty() && data.len() > 32 {
        for off in [0usize, 1, 2, 3, 4, 6, 8, 10, 12, 16, 20, 24, 32] {
            views.extend(read_all(DeflateDecoder::new(&data[off..])));
        }
    }
    views
}

pub fn scan_entry(data: &[u8], depth: u8, out: &mut Vec<String>) {
    // 有的平台（如 SKT）在 jar 前面加了自己的文件头，所以在开头一小段里找 zip 标志
    if depth < 3 && data[..data.len().min(512)].windows(4).any(|w| w == b"PK\x03\x04") {
        if let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(data)) {
            for i in 0..zip.len() {
                let Ok(file) = zip.by_index(i) else { continue };
                let mut buf = Vec::new();
                if file.take(16 << 20).read_to_end(&mut buf).is_ok() {
                    scan_entry(&buf, depth + 1, out);
                }
            }
            return;
        }
    }
    if let Some(parts) = offset_table(data).or_else(|| bare_offset_table(data)) {
        out.extend(parts);
        return;
    }
    if scan_class(data, out) {
        return;
    }
    let records = id_records(data, out);
    let unrecorded = masked(data, &records);
    let spans = scan_prefixed(&unrecorded, out);
    let rest = masked(&unrecorded, &spans);
    scan_euckr(&rest, Mode::Static, true, out);
    scan_utf8(&rest, out);
    if depth < 3 {
        for view in inflated_views(data) {
            scan_entry(&view, depth + 1, out);
        }
    }
}

/// 游戏包里能读到的韩文（含压缩流里的）。自定义加密/打包格式读不到——那部分靠运行时内存扫描补上。
pub fn game_strings(game: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    scan_entry(game, 0, &mut out);
    let mut seen = HashSet::new();
    out.retain(|s| seen.insert(s.clone()));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn euc(s: &str) -> Vec<u8> {
        EUC_KR.encode(s).0.into_owned()
    }

    fn found(data: &[u8], mode: Mode) -> Vec<String> {
        let mut out = Vec::new();
        scan_euckr(data, mode, true, &mut out);
        out
    }

    #[test]
    fn short_standalone_words_are_found_in_game_files() {
        let mut data = vec![0u8, 1, 2, 0];
        for w in ["예", "확인", "OK예", "아니오"] {
            data.push((euc(w).len() + 1) as u8 & 0x1f); // 长度字节（控制字符）
            data.extend(euc(w));
            data.push(0);
        }
        let got = found(&data, Mode::Static);
        for w in ["예", "확인", "OK예", "아니오"] {
            assert!(got.iter().any(|g| g == w), "{w} missing from {got:?}");
        }
    }

    #[test]
    fn short_fragments_inside_binary_are_not_trusted() {
        // 前后不是分隔符：不认单字
        let mut data = vec![0xffu8, 0x41, 0x42];
        data.extend(euc("예"));
        data.extend([0x43, 0x44, 0xff]);
        assert!(found(&data, Mode::Static).is_empty());
        // 内存模式连独立的单字也不认
        let mut mem = vec![0u8];
        mem.extend(euc("예"));
        mem.push(0);
        assert!(found(&mem, Mode::Memory).is_empty());
    }

    #[test]
    fn sentences_with_the_game_newline_marker_are_kept() {
        let s = "보유: 30 KOIN|   차감:     5 KOIN|   (100원 = 1 KOIN)||KOIN이 부족합니다.";
        let mut data = vec![0u8, 3];
        data.extend(euc(s));
        data.push(0);
        assert_eq!(found(&data, Mode::Static), vec![s.to_string()]);
        assert_eq!(found(&data, Mode::Memory), vec![s.to_string()]);
    }

    #[test]
    fn a_cut_off_tail_is_dropped_unless_the_buffer_is_complete() {
        let mut data = vec![0u8];
        data.extend(euc("안녕하세요 반갑습니다"));
        let mut out = Vec::new();
        scan_euckr(&data, Mode::Memory, false, &mut out);
        assert!(out.is_empty());
        scan_euckr(&data, Mode::Memory, true, &mut out);
        assert_eq!(out, vec!["안녕하세요 반갑습니다".to_string()]);
    }

    #[test]
    fn utf8_resources_are_scanned() {
        let mut data = vec![0u8, 0x20];
        data.extend("게임 시작".as_bytes());
        data.push(0);
        data.extend("예".as_bytes());
        data.push(0);
        let mut out = Vec::new();
        scan_utf8(&data, &mut out);
        assert_eq!(out, vec!["게임 시작".to_string(), "예".to_string()]);
    }

    #[test]
    fn compressed_streams_are_opened() {
        use flate2::{Compression, write::{DeflateEncoder, ZlibEncoder}};
        use std::io::Write;
        let text = euc("조작법: 좌우이동 4,6 키\0스킬 포인트가 초기화 된다\0");
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&text).unwrap();
        let mut packed = vec![9u8, 9, 9, 9, 1, 2, 3];
        packed.extend(z.finish().unwrap());
        let got = game_strings(&packed);
        assert!(got.contains(&"조작법: 좌우이동 4,6 키".to_string()), "{got:?}");
        assert!(got.contains(&"스킬 포인트가 초기화 된다".to_string()), "{got:?}");

        // raw deflate，前面有 8 字节自定义头
        let mut d = DeflateEncoder::new(Vec::new(), Compression::default());
        d.write_all(&text).unwrap();
        let mut packed = vec![0x41u8, 0x42, 0x43, 0x44, 0, 0, 0, 0];
        packed.extend(d.finish().unwrap());
        let got = game_strings(&packed);
        assert!(got.contains(&"스킬 포인트가 초기화 된다".to_string()), "{got:?}");
    }

    fn utf16_prefixed(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().collect();
        let mut b = (units.len() as u16).to_le_bytes().to_vec();
        b.extend(units.iter().flat_map(|u| u.to_le_bytes()));
        b
    }

    #[test]
    fn java_string_constants_in_native_binaries_are_split_exactly() {
        let lines = ["공해와 건강", "[도시 등록 실패]", "예", "|$2어머니!!! 정신차리세요.\n좌^우 이동"];
        let mut data = vec![0x70u8, 0xb5, 0x04]; // 代码字节，奇数对齐
        for s in lines {
            data.extend(utf16_prefixed(s));
        }
        data.extend([0x47, 0xf0, 0x00, 0xbd]);
        assert_eq!(game_strings(&data), lines.to_vec());
    }

    #[test]
    fn write_utf_language_files_are_split_exactly() {
        let lines = ["연결하시겠습니까?", "1.[키 설명]^좌 : 좌 이동^우 : 우 이동"];
        let mut data = Vec::new();
        for s in lines {
            data.extend((s.len() as u16).to_be_bytes());
            data.extend(s.as_bytes());
        }
        assert_eq!(game_strings(&data), lines.to_vec());
    }

    #[test]
    fn memory_scan_reads_utf16_char_arrays() {
        let mut data = vec![0u8; 8];
        data.extend("스킬 포인트가 부족합니다".encode_utf16().flat_map(u16::to_le_bytes));
        data.extend([0u8; 8]);
        let mut out = Vec::new();
        scan_memory(&data, &mut out);
        assert!(out.iter().any(|s| s == "스킬 포인트가 부족합니다"), "{out:?}");
    }

    #[test]
    fn id_length_records_are_split_exactly() {
        let mut data = vec![0u8; 3];
        for (i, text) in ["문은 열리지 않는다.", "네?", "이상한 문이다."].iter().enumerate() {
            let bytes = euc(text);
            data.extend((0xfbfd - i as u16).to_le_bytes());
            data.extend((bytes.len() as u16).to_le_bytes());
            data.extend(bytes);
        }
        data.extend(0xfbfau16.to_le_bytes());
        let mut got = Vec::new();
        scan_entry(&data, 0, &mut got);
        assert_eq!(got, ["문은 열리지 않는다.", "네?", "이상한 문이다."]);
    }

    #[test]
    fn offset_table_without_a_count() {
        let parts = ["세율이 너무 높습니다.", "공해와 건강", "시작", "종료"];
        let mut at = parts.len() * 2;
        let mut data = Vec::new();
        for p in parts {
            data.extend((at as u16).to_le_bytes());
            at += euc(p).len();
        }
        for p in parts {
            data.extend(euc(p));
        }
        assert_eq!(game_strings(&data), parts.to_vec());
    }

    #[test]
    fn noise_filter_keeps_pipes_but_not_garbage() {
        for good in ["게임 시작", "차감: 5 KOIN|(100원 = 1 KOIN)", "조작법/^좌우이동 : 4,6 키/b기본콤보", "Tip&0 마을에서 메뉴키를 누르면"] {
            assert!(looks_like_text(good), "{good}");
        }
        for bad in ["혜륜A릭", "딕뇌$", "`굿o굿?", "빛뇜?릭", "혜@륜"] {
            assert!(!looks_like_text(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod perf {
    use super::*;

    /// 8MB 伪随机数据 + 夹着的真文案：既要找得到，也不能慢到拖垮导出/运行中的扫描
    #[test]
    fn scanning_random_binary_is_fast_and_quiet() {
        let mut x = 0x1234_5678_9abc_def0u64;
        let mut data: Vec<u8> = (0..8 << 20)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        let text = EUC_KR.encode("정말로 이 게임을 끝내시겠습니까?").0.into_owned();
        data[4_000_000..4_000_000 + text.len()].copy_from_slice(&text);
        data[3_999_999] = 0;
        data[4_000_000 + text.len()] = 0;
        let t = std::time::Instant::now();
        let got = game_strings(&data);
        let ms = t.elapsed().as_millis();
        eprintln!("scan 8MB: {ms} ms, {} strings", got.len());
        for s in got.iter().take(25) {
            eprintln!("  {s:?}");
        }
        let (mut e, mut u) = (Vec::new(), Vec::new());
        scan_euckr(&data, Mode::Static, true, &mut e);
        scan_utf8(&data, &mut u);
        eprintln!("euckr static {} utf8 {} inflated {}", e.len(), u.len(), inflated_views(&data).len());
        assert!(got.iter().any(|s| s == "정말로 이 게임을 끝내시겠습니까?"));
        assert!(got.len() < 80, "too noisy: {}", got.len());
        assert!(ms < 20_000, "too slow: {ms} ms");
    }
}

#[cfg(test)]
mod tail_tests {
    use super::trim_stray_tail as t;

    #[test]
    fn single_stray_letter_after_korean_punctuation_is_removed() {
        assert_eq!(t("후후. 항복하시지.v"), "후후. 항복하시지.");
        assert_eq!(t("이것은 무엇이지???G"), "이것은 무엇이지???");
        assert_eq!(t("응, 여기.빛"), "응, 여기.");
        assert_eq!(t("ver.A"), "ver.A");
        assert_eq!(t("3.x"), "3.x");
        assert_eq!(t("파일.cd"), "파일.cd");
        assert_eq!(t("눈부신 빛"), "눈부신 빛");
        assert_eq!(t("무슨 일이 있었던 걸까?荏"), "무슨 일이 있었던 걸까?");
        assert_eq!(t("어울리지 않는 철문이다.鋌2"), "어울리지 않는 철문이다.");
        assert_eq!(t("필살기 天"), "필살기 天");
        assert_eq!(t("No.中"), "No.中");
    }
}

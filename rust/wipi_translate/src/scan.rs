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

/// 像不像人话。挡掉二进制误识别的乱码（`혜륜A릭`、`딕뇌$`），但不再因为带 `|` `@` `^` 就否决。
pub fn looks_like_text(s: &str) -> bool {
    let cs: Vec<char> = s.chars().collect();
    if !cs.iter().any(|&c| is_hangul(c)) {
        return false;
    }
    if cs.iter().any(|c| matches!(c, '`' | '\\' | '$' | '{' | '}' | '\u{fffd}') || (c.is_control() && !matches!(c, '\n' | '\r' | '\t'))) {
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

#[allow(clippy::too_many_arguments)]
fn flush_euckr(data: &[u8], from: usize, to: usize, common: usize, rare: usize, mode: Mode, complete: bool, out: &mut Vec<String>) {
    if common == 0 || from >= to {
        return;
    }
    if to >= data.len() && !complete {
        return;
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
    if data.starts_with(b"PK\x03\x04") && depth < 3 {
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
    if scan_class(data, out) {
        return;
    }
    scan_euckr(data, Mode::Static, true, out);
    scan_utf8(data, out);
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

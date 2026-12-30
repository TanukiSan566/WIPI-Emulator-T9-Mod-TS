//! 按结构读游戏资源里的文字：标准 `.lzma` 压缩的剧情/数据表、定长记录表、TAB 任务表、原生程序里的 C 字符串。
//! 通用扫描解不开标准 LZMA，整份剧情和数据表都会漏掉；按结构读出来的串可信，不需要猜是不是乱码。

use std::{
    collections::HashSet,
    io::{Cursor, Read},
};

use encoding_rs::EUC_KR;

use crate::{codes, scan};

const MAX_PLAIN: u64 = 8 << 20;
const MAX_ENTRY: u64 = 32 << 20;
const MAX_QUOTED: usize = 600;

/// 原生程序里读出这么多 C 字符串，说明它的文字都是 NUL 结尾的，通用扫描多读出来的是机器码
const NATIVE_ENOUGH: usize = 100;

#[derive(Default)]
pub struct Packed {
    /// 按结构读出的全部韩文（已去掉颜色码），按文件顺序、去重
    pub strings: Vec<String>,
    /// 通用扫描从原生程序的机器码里硬解出来的串：只进“可疑”文件
    pub native_noise: HashSet<String>,
}

pub fn read(game: &[u8]) -> Packed {
    let mut p = Packed::default();
    walk("", game, 0, &mut p);
    let mut seen = HashSet::new();
    p.strings.retain(|s| seen.insert(s.clone()));
    p.native_noise.retain(|s| !seen.contains(s));
    p
}

fn walk(name: &str, data: &[u8], depth: u8, found: &mut Packed) {
    if depth < 3 && data.starts_with(b"PK\x03\x04") {
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(data)) else { return };
        for i in 0..zip.len() {
            let Ok(file) = zip.by_index(i) else { continue };
            let name = file.name().to_string();
            let mut buf = Vec::new();
            if file.take(MAX_ENTRY).read_to_end(&mut buf).is_ok() {
                walk(&name, &buf, depth + 1, found);
            }
        }
        return;
    }
    let file = name.rsplit('/').next().unwrap_or(name);
    let out = &mut found.strings;
    if file == "binary.mod" || file.starts_with("client.bin") {
        let before = out.len();
        c_strings(data, out);
        if out.len() - before >= NATIVE_ENOUGH {
            let mut loose = Vec::new();
            scan::scan_entry(data, 3, &mut loose);
            found.native_noise.extend(loose.iter().map(|s| codes::strip_colors(s).trim().to_string()));
        }
    } else if file.to_ascii_lowercase().ends_with(".dwmb") {
        // 地图数据：里面没有文字，解开后的地块编号会凑出大量假“韩文”
    } else if let Some(plain) = lzma_alone(data) {
        if quoted(&plain, out) < 5 {
            let mut part = Vec::new();
            if !table(&plain, &mut part) {
                chunks(&plain, &mut part);
            }
            keep_if_text(part, out);
        }
    } else {
        let mut part = Vec::new();
        if table(data, &mut part) {
            keep_if_text(part, out);
        } else {
            tab_rows(data, out);
        }
    }
}

/// 地图、动画这类二进制数据解开后也会碰巧凑出“韩文”：整个文件大半不像话就全丢
fn keep_if_text(part: Vec<String>, out: &mut Vec<String>) {
    let good = part
        .iter()
        .filter(|s| {
            let hangul: Vec<char> = s.chars().filter(|&c| scan::is_hangul(c)).collect();
            hangul.len() >= 2 && hangul.iter().all(|&c| scan::is_ks_syllable(c)) && scan::looks_like_text(s)
        })
        .count();
    if good * 10 >= part.len() * 6 {
        out.extend(part);
    }
}

/// 标准 `.lzma` 文件：属性 0x5d、4 字节字典大小、8 字节原长
pub(crate) fn lzma_alone(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 18 || data[0] != 0x5d || data[13] != 0 {
        return None;
    }
    let dict = u32::from_le_bytes(data[1..5].try_into().ok()?);
    let len = u64::from_le_bytes(data[5..13].try_into().ok()?);
    if !(1 << 12..=1 << 24).contains(&dict) || (len != u64::MAX && len > MAX_PLAIN) {
        return None;
    }
    let mut out = Vec::new();
    let options = lzma_rs::decompress::Options { memlimit: Some(32 << 20), ..Default::default() };
    lzma_rs::lzma_decompress_with_options(&mut Cursor::new(data), &mut out, &options).ok()?;
    Some(out)
}

/// 一段字节正好是一句文字时返回它（去颜色码、首尾空白）。单个音节不算（多半是码表）
fn text(bytes: &[u8]) -> Option<String> {
    let (s, _, bad) = EUC_KR.decode(bytes);
    if bad {
        return None;
    }
    let s = codes::strip_colors(&s);
    let s = s.trim();
    let ok = s.chars().any(scan::is_hangul) && s.chars().count() >= 2 && !s.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'));
    ok.then(|| s.to_string())
}

/// 事件脚本：台词夹在一对半角引号里。返回读到几句
fn quoted(data: &[u8], out: &mut Vec<String>) -> usize {
    let mut found = 0;
    let mut at = 0;
    while let Some(open) = data[at..].iter().position(|&b| b == b'"').map(|p| at + p) {
        let tail = &data[open + 1..data.len().min(open + 1 + MAX_QUOTED)];
        let close = tail.iter().position(|&b| b == b'"');
        match close.and_then(|c| text(&tail[..c]).map(|s| (c, s))) {
            Some((c, s)) => {
                out.push(s);
                found += 1;
                at = open + c + 2;
            }
            None => at = open + 1,
        }
    }
    found
}

/// NUL / 其它控制字节分开的串；开头粘着一个二进制字节时去掉它
fn chunks(data: &[u8], out: &mut Vec<String>) {
    for part in data.split(|&b| b < 0x20 && !matches!(b, b'\n' | b'\r' | b'\t' | 0x08 | 0x0c)) {
        if let Some(s) = text(part).or_else(|| part.get(1..).and_then(text)) {
            let s = without_field_bytes(&s);
            if !number_bytes(s) {
                out.push(s.to_string());
            }
        }
    }
}

/// 名字前面粘着的数值字节常解成汉字（`2俓로즈해적단`）：切到最后一个汉字之后
fn without_field_bytes(s: &str) -> &str {
    let cut = s.char_indices().take(3).filter(|&(_, c)| ('\u{4e00}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{faff}').contains(&c)).last();
    cut.map_or(s, |(i, c)| &s[i + c.len_utf8()..])
}

/// 只有一个韩文、又带 `#@/!` 之类符号的短串是记录里的数值，不是文字（`쟂#`、`랶/`）
fn number_bytes(s: &str) -> bool {
    s.chars().count() <= 4 && s.chars().filter(|&c| scan::is_hangul(c)).count() < 2 && s.chars().any(|c| "#@/!&$*=<>\\^`{}|~".contains(c))
        || s.chars().filter(|&c| scan::is_hangul(c)).count() == 0
}

/// `75포`、`%d위`：数字或占位符加一个量词
fn counter(s: &str) -> bool {
    let rest = s.strip_prefix("%d").unwrap_or_else(|| s.trim_start_matches(|c: char| c.is_ascii_digit()));
    let mut cs = rest.chars();
    rest.len() < s.len() && matches!((cs.next(), cs.next()), (Some(c), None) if scan::is_ks_syllable(c))
}

/// 定长记录表：首字节是记录长度，后面整数条记录。不像这种表返回 false
fn table(data: &[u8], out: &mut Vec<String>) -> bool {
    let Some((&stride, body)) = data.split_first() else { return false };
    let stride = stride as usize;
    if stride < 12 || body.len() < stride * 2 || body.len() % stride != 0 {
        return false;
    }
    let records: Vec<&[u8]> = body.chunks(stride).collect();
    // 文字字段用 0 补齐：大部分记录里应该有 0
    if records.iter().filter(|r| r.contains(&0)).count() * 10 < records.len() * 8 {
        return false;
    }
    // 第 0 列逐条加一：是编号，不是名字的一部分
    let steps = records.windows(2).filter(|w| w[1][0] == w[0][0].wrapping_add(1)).count();
    let skip = usize::from(steps * 10 >= (records.len() - 1) * 7);
    let before = out.len();
    for r in records {
        chunks(&r[skip..], out);
    }
    out.len() > before
}

/// TAB 分列的任务表：游戏按格取用，整行不会原样画出来
fn tab_rows(data: &[u8], out: &mut Vec<String>) {
    if data.contains(&0) || data.iter().filter(|&&b| b == b'\t').count() < 5 {
        return;
    }
    for cell in data.split(|&b| b == b'\t').flat_map(|c| c.split(|&b| b == b'\r')) {
        if let Some(s) = text(cell) {
            out.push(s);
        }
    }
}

/// 原生程序里的 C 字符串。机器码容易碰巧解出生僻字，所以要求至少两个韩文、且都是常用音节表里的
fn c_strings(data: &[u8], out: &mut Vec<String>) {
    for part in data.split(|&b| b == 0) {
        let Some(s) = text(part) else { continue };
        let hangul: Vec<char> = s.chars().filter(|&c| scan::is_hangul(c)).collect();
        if counter(&s) || (hangul.len() >= 2 && hangul.iter().all(|&c| scan::is_ks_syllable(c)) && scan::looks_like_text(&s)) {
            out.push(s);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn euc(s: &str) -> Vec<u8> {
        EUC_KR.encode(s).0.into_owned()
    }

    #[test]
    fn reads_quoted_lines_from_standard_lzma() {
        let mut plain = Vec::new();
        for line in ["어디서 말장난이야!!!", "그게 뭐죠?", "무슨 일이야?", "알겠습니다.", "\u{c}00FF00총독님\u{8}의 허가서"] {
            plain.extend([1, 4, 0x1b, b'd', b'"']);
            plain.extend(euc(line));
            plain.push(b'"');
        }
        let mut packed = Vec::new();
        lzma_rs::lzma_compress(&mut Cursor::new(&plain), &mut packed).unwrap();
        // 库写出的字典大小和原长标记与游戏用的一样能读
        assert_eq!(packed[0], 0x5d);
        let got = read(&packed).strings;
        assert!(got.contains(&"어디서 말장난이야!!!".to_string()), "{got:?}");
        assert!(got.contains(&"총독님의 허가서".to_string()), "{got:?}");
    }

    #[test]
    fn reads_fixed_tables_and_tab_rows() {
        let mut data = vec![24u8];
        for (id, name) in ["촌장", "대장장이", "주점주인"].iter().enumerate() {
            let mut rec = vec![b'a' + id as u8];
            rec.extend(euc(name));
            rec.resize(24, 0);
            data.extend(rec);
        }
        assert_eq!(read(&data).strings, ["촌장", "대장장이", "주점주인"]);
        let rows = euc("임무_1\tA\tB\t항구\t대화하자.\r\n임무_2\tA\tB\t마을\t돌아오자.\r\n");
        assert_eq!(read(&rows).strings, ["임무_1", "항구", "대화하자.", "임무_2", "마을", "돌아오자."]);
    }
}

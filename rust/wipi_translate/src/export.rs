//! 带编号的原文导出 / 译文导入。格式每行 `0.0001=原文`（句内换行写成 `\n`）。
//! 编号记在 `translate/export_index.txt`（第 N 行 = 编号 N），只追加不重排，所以多次导出编号不变。
//! 原文来源：① 玩游戏时记录的 source.txt ② 直接从游戏包里扫描出的韩文。

use std::{
    collections::HashSet,
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use encoding_rs::EUC_KR;

use crate::{
    cache::{Cache, cache_dir},
    record::{self, escape, unescape},
};

fn index_path(data_dir: &Path) -> PathBuf {
    cache_dir(data_dir).join("export_index.txt")
}

fn is_hangul(c: char) -> bool {
    ('가'..='힣').contains(&c)
}

/// 扫描任意二进制里的 CP949(EUC-KR) 字符串。只认常用 2350 字为主的片段，避免把随机字节当韩文。
fn scan_euckr(data: &[u8], out: &mut Vec<String>) {
    let mut start = 0;
    let mut i = 0;
    let (mut common, mut rare) = (0usize, 0usize);
    let flush = |from: usize, to: usize, common: usize, rare: usize, out: &mut Vec<String>| {
        if common >= 2 && rare * 10 <= common {
            let (text, _, bad) = EUC_KR.decode(&data[from..to]);
            let text = text.trim();
            if !bad && !text.is_empty() && !text.contains('|') {
                out.push(text.to_string());
            }
        }
    };
    while i < data.len() {
        let b = data[i];
        if (0x20..0x7f).contains(&b) || b == b'\n' || b == b'\r' {
            i += 1;
            continue;
        }
        if (0x81..=0xfe).contains(&b) && i + 1 < data.len() {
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
        flush(start, i, common, rare, out);
        (common, rare) = (0, 0);
        i += 1;
        start = i;
    }
    flush(start, data.len(), common, rare, out);
}

/// Java class 文件：从常量池取带韩文的 UTF-8 字符串。不是合法 class 时返回 false。
fn scan_class(data: &[u8], out: &mut Vec<String>) -> bool {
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
                    Err(_) => scan_euckr(bytes, out),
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

fn scan_entry(data: &[u8], depth: u8, out: &mut Vec<String>) {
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
    if !scan_class(data, out) {
        scan_euckr(data, out);
    }
}

/// 游戏包里能直接读到的韩文（压缩/加密过的自定义资源读不到）
pub fn game_strings(game: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    scan_entry(game, 0, &mut out);
    let mut seen = HashSet::new();
    out.retain(|s| seen.insert(s.clone()));
    out
}

/// 扫描出来的文字里夹着不少二进制误识别的乱码（图片、数据表）。这里把明显不是人话的挡掉，省得白白去翻译
fn looks_like_text(s: &str) -> bool {
    if s.chars().any(|c| matches!(c, '`' | '\\' | '$' | '|' | '{' | '}' | '@' | '^')) && !s.contains('/') {
        return false;
    }
    let cs: Vec<char> = s.chars().collect();
    // 韩文 - 单个英文字母/符号 - 韩文，夹在中间的，基本是乱码（“혜륜A릭”）；真句子里英文前后会有空格或数字
    !cs.windows(3).any(|w| is_hangul(w[0]) && (w[1].is_ascii_alphabetic() || matches!(w[1], '?' | '_' | '*' | '+' | '=')) && is_hangul(w[2]))
}

/// `export_index.txt` 里已列出的全部原文（先 `export_numbered` 才有），只留像人话的韩文句子。整篇翻译用。
pub fn indexed_sentences(data_dir: &Path) -> Vec<String> {
    fs::read_to_string(index_path(data_dir))
        .map(|t| t.lines().map(unescape).filter(|s| s.chars().any(is_hangul) && looks_like_text(s)).collect())
        .unwrap_or_default()
}

/// 写出 `0.NNNN=原文` 文件。返回总条数。
pub fn export_numbered(data_dir: &Path, game: &[u8], out_path: &Path) -> Result<usize> {
    let mut index: Vec<String> = fs::read_to_string(index_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    let mut seen: HashSet<String> = index.iter().cloned().collect();
    for s in record::read_source(data_dir).into_iter().chain(game_strings(game)) {
        if s.chars().any(is_hangul) && seen.insert(s.clone()) {
            index.push(s);
        }
    }
    if index.is_empty() {
        bail!("no Korean text found");
    }
    fs::create_dir_all(cache_dir(data_dir))?;
    let lines: Vec<String> = index.iter().map(|s| escape(s)).collect();
    fs::write(index_path(data_dir), lines.join("\n") + "\n")?;
    let numbered: String = lines.iter().enumerate().map(|(i, s)| format!("0.{:04}={s}\n", i + 1)).collect();
    fs::write(out_path, numbered)?;
    Ok(index.len())
}

/// 解析一行 `0.0001=译文`。机器翻译常把符号换成全角或插入空格，这些都认。
fn parse_line(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start_matches(['\u{feff}', ' ', '\t']);
    let rest = rest.strip_prefix('0').or_else(|| rest.strip_prefix('０'))?.trim_start();
    let rest = rest.strip_prefix(['.', '．', '。'])?;
    let sep = rest.find(['=', '＝'])?;
    let digits: String = rest[..sep]
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| if ('０'..='９').contains(&c) { char::from(b'0' + (c as u32 - '０' as u32) as u8) } else { c })
        .collect();
    let id = digits.parse().ok()?;
    let value = &rest[sep..];
    Some((id, &value[value.chars().next()?.len_utf8()..]))
}

/// 译者常把长度字节当成标点抄进译文：ASCII 的 `(`、`!` 被换成全角的 `（`、`！`。算同一个字符
fn same_prefix(p: char, t: &str) -> Option<usize> {
    let first = t.chars().next()?;
    let full = ('!'..='~').contains(&p).then(|| char::from_u32(p as u32 - '!' as u32 + '！' as u32)).flatten();
    (first == p || Some(first) == full).then_some(first.len_utf8())
}

/// 补充词条：`@原文=译文`。游戏有时把一句话拆成几段分别画（单字名牌、页尾的“예”“아니오”、拼出来的任务提示），
/// 这些片段不在导出的编号里，用这种整行写出原文的形式补进译文库。原文里的换行写 `\n`。
fn parse_glossary(line: &str) -> Option<(String, &str)> {
    let rest = line.trim_start_matches(['\u{feff}', ' ', '\t']).strip_prefix(['@', '＠'])?;
    // 原文里本身带 `=` 时写成 `\=`（如 `(100원 \= 1 KOIN)`）；分隔符是第一个没有被转义的 `=`
    let mut prev_backslash = false;
    let sep = rest.char_indices().find(|&(_, c)| {
        let hit = matches!(c, '=' | '＝') && !prev_backslash;
        prev_backslash = c == '\\' && !prev_backslash;
        hit
    })?.0;
    let key = unescape(rest[..sep].trim_matches([' ', '\t'])).replace("\\=", "=");
    let value = &rest[sep..];
    let value = &value[value.chars().next()?.len_utf8()..];
    (!key.is_empty()).then_some((key, value))
}

/// 译文写成 `<空>` / `[空]` / `（空）` 表示这一句不显示任何字
fn is_hide_marker(t: &str) -> bool {
    matches!(t.trim(), "<空>" | "<empty>" | "[空]" | "【空】" | "（空）" | "(空)")
}

/// 游戏包里每个字符串前有 1 字节长度（含结尾的 0）。长度落在可见 ASCII 范围（32–126，也就是较长的句子）时，
/// 扫描会把它当成文字的一部分，导出成 `!당신..`、`*위대한..`；但游戏画出来的不带这个字符，译文就对不上。
/// 只在“首字符 ASCII、后面紧跟韩文，且首字符编码 == 后面部分的 EUC-KR 字节数 + 1”时才认定是长度字节。
fn strip_len_prefix(s: &str) -> Option<&str> {
    let mut it = s.chars();
    let first = it.next()?;
    let rest = it.as_str();
    if !first.is_ascii() || first.is_ascii_whitespace() || !rest.chars().next().is_some_and(is_hangul) {
        return None;
    }
    let (bytes, _, _) = EUC_KR.encode(rest);
    (first as usize == bytes.len() + 1).then_some(rest)
}

/// 导入带编号的译文（可以只含一部分、顺序可打乱）。返回 (写入条数, 认出的条数)。
pub fn import_numbered(data_dir: &Path, target: &str, path: &Path) -> Result<(usize, usize)> {
    let index: Vec<String> = fs::read_to_string(index_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    if index.is_empty() {
        bail!("export the source text of this game first");
    }
    let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
    let cache = Cache::open(data_dir, target);
    let (mut changed, mut matched) = (0, 0);
    for (id, value) in text.lines().filter_map(parse_line) {
        let Some(original) = id.checked_sub(1).and_then(|i| index.get(i)) else { continue };
        matched += 1;
        let t = unescape(&value.replace("＼n", "\\n").replace("\\ n", "\\n"));
        let t = t.trim_end_matches('\r');
        // `<空>`：这一行原文是上一行折下来的后半截，译文已并入上一行，这里要“不显示”，而不是“还没翻译”
        let hide = is_hide_marker(t);
        if !hide && (t.trim().is_empty() || t == original) {
            continue;
        }
        // 译者常把长度字节当成标点抄进译文开头（`*不过比起上次…`）：游戏画的原文不带它，译文也不该带，否则画面上多一个杂符
        let t = match (original.chars().next(), strip_len_prefix(original)) {
            (Some(p), Some(_)) => same_prefix(p, t).map_or(t, |n| &t[n..]),
            _ => t,
        };
        let value = if hide { "" } else { t };
        // 原文前面可能多出 1 个“长度字节”（见 strip_len_prefix）：游戏画的是不带它的，所以两种写法都存
        let mut wrote = false;
        for key in std::iter::once(original.as_str()).chain(strip_len_prefix(original)) {
            if cache.get(key).as_deref() != Some(value) {
                cache.put(key, value);
                wrote = true;
            }
        }
        if wrote {
            changed += 1;
        }
    }
    // 补充词条（见 parse_glossary）：原文直接写在行里，不需要编号
    for (key, value) in text.lines().filter_map(parse_glossary) {
        let t = unescape(&value.replace("＼n", "\\n").replace("\\ n", "\\n"));
        let t = t.trim_end_matches('\r');
        let value = if is_hide_marker(t) { "" } else { t };
        if value.is_empty() && !is_hide_marker(t) {
            continue;
        }
        matched += 1;
        if cache.get(&key).as_deref() != Some(value) {
            cache.put(&key, value);
            changed += 1;
        }
    }
    if matched == 0 {
        bail!("no line like 0.0001=text found in this file");
    }
    Ok((changed, matched))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Recorder;

    fn zip_with(name: &str, data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        w.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn length_prefix_is_detected() {
        assert_eq!(strip_len_prefix("!당신.. 꿈에 대해 궁금하지 않나요"), Some("당신.. 꿈에 대해 궁금하지 않나요"));
        assert_eq!(strip_len_prefix("도대체 뭐가 어떻게 된거야?!"), None);
        assert_eq!(strip_len_prefix("HP 소량 회복"), None);
    }

    #[test]
    fn translator_copied_length_prefix_is_dropped() {
        let dir = std::env::temp_dir().join(format!("wipi_pre_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let body = "당신.. 꿈에 대해 궁금하지 않나요";
        let prefix = char::from((EUC_KR.encode(body).0.len() + 1) as u8);
        let original = format!("{prefix}{body}");
        {
            let r = Recorder::open(&dir);
            r.record(&original);
            r.record("게임 시작");
        }
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("out.txt");
        assert_eq!(export_numbered(&dir, &game, &out).unwrap(), 2);
        // 译者把前缀字符抄进了译文（`!你..`）：存进去的两种键都不应带它；本来就以同一字符开头的正常译文不受影响
        fs::write(&out, format!("0.0001={prefix}你..难道不好奇梦的事吗\n0.0002=开始游戏\n")).unwrap();
        assert_eq!(import_numbered(&dir, "zh-CN", &out).unwrap().1, 2);
        let cache = Cache::open(&dir, "zh-CN");
        assert_eq!(cache.get(&original).as_deref(), Some("你..难道不好奇梦的事吗"));
        assert_eq!(cache.get(body).as_deref(), Some("你..难道不好奇梦的事吗"));
        // 没有前缀的原文：译文开头不动
        assert_eq!(cache.get("게임 시작").as_deref(), Some("开始游戏"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn full_width_copy_of_the_length_prefix_is_dropped() {
        let dir = std::env::temp_dir().join(format!("wipi_fw_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let body = "그렇게 기가 세면 시집가기는 힘들다고요.";
        let prefix = char::from((EUC_KR.encode(body).0.len() + 1) as u8);
        {
            let r = Recorder::open(&dir);
            r.record(&format!("{prefix}{body}"));
        }
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("out.txt");
        export_numbered(&dir, &game, &out).unwrap();
        // `(` 被抄成全角 `（`
        fs::write(&out, "0.0001=（这么强势，可是很难嫁出去的哦。\n").unwrap();
        import_numbered(&dir, "zh-CN", &out).unwrap();
        assert_eq!(Cache::open(&dir, "zh-CN").get(body).as_deref(), Some("这么强势，可是很难嫁出去的哦。"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn glossary_key_may_contain_escaped_equals() {
        let (k, v) = parse_glossary("@(100원 \\= 1 KOIN)||KOIN이 부족합니다.=(100元 = 1 KOIN)||KOIN不足。").unwrap();
        assert_eq!(k, "(100원 = 1 KOIN)||KOIN이 부족합니다.");
        assert_eq!(v, "(100元 = 1 KOIN)||KOIN不足。");
        let (k, v) = parse_glossary("@건=姜").unwrap();
        assert_eq!((k.as_str(), v), ("건", "姜"));
    }

    #[test]
    fn glossary_lines_need_no_number() {
        let dir = std::env::temp_dir().join(format!("wipi_gl_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            r.record("게임 시작");
        }
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("out.txt");
        export_numbered(&dir, &game, &out).unwrap();
        fs::write(&out, "0.0001=开始游戏\n@건=姜\n＠ 예 ＝是\n@요.=<空>\n@빈칸=\n@줄\\n바꿈=第一行\\n第二行\n").unwrap();
        assert_eq!(import_numbered(&dir, "zh-CN", &out).unwrap(), (5, 5));
        let cache = Cache::open(&dir, "zh-CN");
        assert_eq!(cache.get("건").as_deref(), Some("姜"));
        assert_eq!(cache.get("예").as_deref(), Some("是"));
        assert_eq!(cache.get("요.").as_deref(), Some(""));
        assert_eq!(cache.get("빈칸"), None);
        assert_eq!(cache.get("줄\n바꿈").as_deref(), Some("第一行\n第二行"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_noise_is_filtered_before_full_translation() {
        for good in ["게임 시작", "HP 소량 회복", "활력 드링크(소)", "3D로 펼쳐지는", "조작법/^좌우이동 : 4,6 키/b기본콤보"] {
            assert!(looks_like_text(good), "{good}");
        }
        for bad in ["혜륜A릭", "딕뇌$", "`굿o굿?", "빛뇜?릭"] {
            assert!(!looks_like_text(bad), "{bad}");
        }
        let dir = std::env::temp_dir().join(format!("wipi_idx_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        fs::write(index_path(&dir), "게임 시작\n딕뇌$\nOK\n").unwrap();
        assert_eq!(indexed_sentences(&dir), vec!["게임 시작".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_is_stable_and_import_tolerates_translator_noise() {
        let dir = std::env::temp_dir().join(format!("wipi_num_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            r.record("종료\n확인");
        }
        let mut bin = vec![0u8, 1, 2];
        bin.extend_from_slice(&EUC_KR.encode("게임 시작").0);
        bin.push(0);
        let game = zip_with("inner.jar", &zip_with("data.bin", &bin));
        let out = dir.join("out.txt");
        assert_eq!(export_numbered(&dir, &game, &out).unwrap(), 2);
        assert_eq!(fs::read_to_string(&out).unwrap(), "0.0001=종료\\n확인\n0.0002=게임 시작\n");
        assert_eq!(export_numbered(&dir, &game, &out).unwrap(), 2);
        fs::write(&out, "\u{feff}0. 0002 ＝开始游戏\nnoise\n0.0001=结束\\n确认\n0.9999=x\n").unwrap();
        assert_eq!(import_numbered(&dir, "zh-CN", &out).unwrap(), (2, 2));
        let cache = Cache::open(&dir, "zh-CN");
        assert_eq!(cache.get("종료\n확인").as_deref(), Some("结束\n确认"));
        assert_eq!(cache.get("게임 시작").as_deref(), Some("开始游戏"));
        let _ = fs::remove_dir_all(&dir);
    }
}

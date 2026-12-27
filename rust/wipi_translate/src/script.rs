//! 剧本文件里的台词：有些游戏（如 아니마）把剧本压成 LZMA 存在资源包里
//! （4 字节小端原长 + 不带文件头的 LZMA1 流，lc=lp=pb=0），普通扫描读不到，
//! 只能玩到哪里、画出哪句才认得哪句。这里直接解开，一次取出全部台词。

use std::{
    collections::HashSet,
    io::{Cursor, Read, Write},
};

use crate::scripted;

const MAX_SCRIPT: usize = 1 << 20;
const MAX_DEPTH: u8 = 3;

/// 游戏包里全部剧本台词和说话人名，按文件顺序、去重。
/// 台词带 `$n` 时保留控制码（导入后整句和分页都能匹配），否则给去掉控制码的写法。
pub fn script_strings(game: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    walk(game, 0, &mut |text| {
        for line in text.lines() {
            let found: Vec<String> = if let Some((speaker, body)) = spoken(line) {
                let text = if body.contains("$n") { body.to_string() } else { scripted::plain(body) };
                vec![speaker.to_string(), text]
            } else if let Some(body) = line.strip_prefix("MO_").or_else(|| line.strip_prefix("PO_")) {
                // 旁白、弹窗：`@` 是换行，画的时候一行一行查
                body.split('@').map(|s| s.trim().to_string()).collect()
            } else {
                continue;
            };
            for s in found {
                if s.chars().any(crate::scan::is_hangul) && seen.insert(s.clone()) {
                    out.push(s);
                }
            }
        }
    });
    out
}

/// `TA_说话人_数字_数字_台词`（`TM_` 同）→ (说话人, 台词)
fn spoken(line: &str) -> Option<(&str, &str)> {
    let p: Vec<&str> = line.splitn(5, '_').collect();
    (p.len() == 5 && matches!(p[0], "TA" | "TM")).then(|| (p[1], p[4]))
}

fn walk(data: &[u8], depth: u8, found: &mut impl FnMut(&str)) {
    if depth < MAX_DEPTH && data.starts_with(b"PK") {
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(data)) else { return };
        let mut names: Vec<String> = zip.file_names().map(str::to_string).collect();
        names.sort();
        for name in names {
            let mut buf = Vec::new();
            let ok = zip.by_name(&name).is_ok_and(|f| f.take(32 << 20).read_to_end(&mut buf).is_ok());
            if ok {
                walk(&buf, depth + 1, found);
            }
        }
    } else if let Some(plain) = unpack(data) {
        let (text, _, bad) = encoding_rs::EUC_KR.decode(&plain);
        if !bad && !text.contains('\0') {
            found(&text);
        }
    }
}

/// 解开剧本压缩；不是这种格式（或大得不像剧本）返回 None
fn unpack(data: &[u8]) -> Option<Vec<u8>> {
    let len = u32::from_le_bytes(data.get(..4)?.try_into().ok()?) as usize;
    // LZMA 流的第一个字节固定是 0
    if len == 0 || len > MAX_SCRIPT || data.get(4) != Some(&0) {
        return None;
    }
    // 补上标准 .lzma 文件头：属性字节 0、字典 1MB、原长
    let mut header = vec![0u8];
    header.extend((MAX_SCRIPT as u32).to_le_bytes());
    header.extend((len as u64).to_le_bytes());
    let mut input = Cursor::new(header).chain(&data[4..]);
    let mut out = Limited(Vec::with_capacity(len));
    lzma_rs::lzma_decompress(&mut std::io::BufReader::new(&mut input), &mut out).ok()?;
    (out.0.len() == len).then_some(out.0)
}

/// 坏数据不许无限吐字节
struct Limited(Vec<u8>);

impl Write for Limited {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.0.len() + buf.len() > MAX_SCRIPT {
            return Err(std::io::Error::other("too big"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// 按游戏的格式压的一小段剧本（原长 + 不带文件头的 LZMA1，lc=lp=pb=0）
    const PACKED: &[u8] = &[0x7a, 0x00, 0x00, 0x00, 0x00, 0x11, 0x92, 0x5a, 0x48, 0xe9, 0xf9, 0xf3, 0x52, 0xd0, 0x97, 0x21, 0x1a, 0xd1, 0xcb, 0xb0, 0x9c, 0x45, 0x88, 0x09, 0x73, 0x46, 0x7a, 0xe8, 0xfb, 0x87, 0x14, 0x3b, 0x42, 0x0c, 0xc7, 0x9e, 0xd0, 0xe3, 0xf2, 0x83, 0xb0, 0x72, 0xb9, 0x31, 0xfc, 0x00, 0x6c, 0x78, 0x27, 0xc6, 0x10, 0x38, 0xaa, 0x2b, 0x95, 0xcf, 0x17, 0x81, 0xe2, 0x3f, 0x02, 0xd6, 0x4d, 0x91, 0xd2, 0x80, 0x4c, 0x82, 0x67, 0xaa, 0xb5, 0xb3, 0xcc, 0xf5, 0x91, 0xbc, 0xb9, 0x07, 0xaf, 0xad, 0x08, 0xee, 0x52, 0x4b, 0x5d, 0x45, 0x65, 0x37, 0xef, 0x4c, 0x1a, 0xb3, 0xe3, 0x88, 0xf7, 0xa8, 0x28, 0xe5, 0xe3, 0xc6, 0x1f, 0x27, 0xf3, 0x7a, 0xaf, 0x44, 0x97, 0xf0, 0x34, 0x5a, 0xd7, 0xb5, 0x30, 0x92, 0x1a, 0x50, 0x53, 0xb7, 0x30, 0x47, 0xff, 0xab, 0xf1, 0x00, 0x00];

    #[test]
    fn lines_are_read_from_compressed_scripts_inside_a_zip() {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("a.bin", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(PACKED).unwrap();
        let got = script_strings(&zip.finish().unwrap().into_inner());
        assert_eq!(got, ["로크", "뭐야.. 무슨일이지?", "벨틴스", "$c1기다렸다.$n인간이여.", "신들의 세계", "아켈론"]);
        assert!(unpack(b"\xff\xff\xff\xff\0garbage").is_none());
    }
}

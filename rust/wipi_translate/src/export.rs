//! 带编号的原文导出 / 译文导入。格式每行 `0.0001=原文`（句内换行写成 `\n`）。
//! 编号记在 `translate/export_index.txt`（第 N 行 = 编号 N），只追加不重排，所以多次导出编号不变。
//! 原文来源：① 玩游戏时记录的 source.txt ② 直接从游戏包里扫描出的韩文。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{Result, bail};
use encoding_rs::EUC_KR;

use crate::{
    cache::{Cache, cache_dir},
    codes,
    record::{self, escape, unescape},
};

fn index_path(data_dir: &Path) -> PathBuf {
    cache_dir(data_dir).join("export_index.txt")
}

use crate::scan::{self, is_hangul, looks_like_text};

/// 清单里已经过时的条目（`export_numbered` 时写）
fn stale_path(data_dir: &Path) -> PathBuf {
    cache_dir(data_dir).join("export_stale.txt")
}

/// 游戏包里能直接读到的韩文（含压缩流里的；自定义加密的资源读不到，靠运行时内存扫描补）
pub fn game_strings(game: &[u8]) -> Vec<String> {
    scan::game_strings(game)
}

/// `export_index.txt` 里已列出的全部原文（先 `export_numbered` 才有），只留像人话的韩文句子。整篇翻译用。
pub fn indexed_sentences(data_dir: &Path) -> Vec<String> {
    fs::read_to_string(index_path(data_dir))
        .map(|t| t.lines().map(unescape).filter(|s| s.chars().any(is_hangul) && looks_like_text(s)).collect())
        .unwrap_or_default()
}

/// 一次导出里各来源新增了多少条（写日志用）
#[derive(Default, Debug, Clone, Copy)]
pub struct ExportStats {
    pub total: usize,
    pub recorded: usize,
    pub game: usize,
    pub memory: usize,
}

/// 游戏逐字画字时记下的单个音节（`대` `기` `화`…）不是文案：游戏包/内存里没有同样的独立字符串时不导出
fn is_glyph_noise(s: &str) -> bool {
    let mut cs = s.chars();
    matches!((cs.next(), cs.next()), (Some(c), None) if is_hangul(c))
}

/// 内存里的填充字节硬解出来的“韩文”（同一两个字重复几万次）：不是文案
fn is_filler(s: &str) -> bool {
    let hangul = s.chars().filter(|&c| is_hangul(c));
    hangul.clone().count() >= 30 && hangul.collect::<HashSet<char>>().len() <= 2
}

/// 写出 `0.NNNN=原文` 文件。返回总条数。
pub fn export_numbered(data_dir: &Path, game: &[u8], out_path: &Path) -> Result<usize> {
    export_numbered_stats(data_dir, game, out_path).map(|s| s.total)
}

/// 同 [`export_numbered`]，另外返回各来源的新增数。原文来源：
/// ① 玩游戏时画出来的字（`source.txt`）② 游戏包里扫描到的 ③ 玩游戏时从内存里扫描到的（`scan.txt`，见 `memscan`）。
pub fn export_numbered_stats(data_dir: &Path, game: &[u8], out_path: &Path) -> Result<ExportStats> {
    let mut index: Vec<String> = fs::read_to_string(index_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    let mut seen: HashSet<String> = index.iter().cloned().collect();
    let recorded = record::read_source(data_dir);
    // 游戏包/内存里的字符串前面常带 1 字节长度；游戏画出来的不带它，所以新条目存不带的（orig 用来认旧编号里带前缀的老条目）
    let strip = |list: Vec<String>| -> Vec<(String, String)> {
        list.into_iter().map(|s| { let n = scan::trim_stray_tail(strip_len_prefix(&s).unwrap_or(&s)).to_string(); (s, n) }).collect()
    };
    // 颜色码去掉、旧的色值残串还原：同一句话只留一个键
    let plain = |list: Vec<String>| -> Vec<String> { list.iter().map(|s| codes::strip_color_residue(codes::strip_colors(s).trim()).to_string()).collect() };
    let recorded = plain(recorded);
    let crate::packed::Packed { strings: packed, native_noise } = crate::packed::read(game);
    let known: HashSet<&str> = packed.iter().map(String::as_str).collect();
    let joined = packed.join("\u{0}");
    // 结构读取已经有的文字，通用扫描读出的半截句子、多粘了一个编号字节的写法都是重复
    let is_copy = |s: &str| {
        let tail = s.get(1..).filter(|_| s.starts_with(|c: char| c.is_ascii_graphic()));
        // 颜色码被吃掉一半剩下的色值（`FF38E유배지…`）
        let shade = s.trim_start_matches(|c: char| c.is_ascii_hexdigit());
        !known.contains(s) && ((shade.len() < s.len() && (known.contains(shade) || (s.len() - shade.len() >= 2 && shade.contains("->")))) || tail.is_some_and(|t| known.contains(t)) || (s.chars().count() >= 6 && joined.contains(s.trim_end_matches(['\n', '\'']))))
    };
    // 通用扫描会把任务表整行读成一句：各格都已按结构读出来时不要这一行
    let is_row = |s: &str| s.contains('\t') && s.split('\t').any(|c| known.contains(c.trim()));
    let mut from_game = strip(plain(game_strings(game)));
    from_game.retain(|(_, n)| !is_row(n) && !is_copy(n));
    let from_memory = strip(plain(crate::memscan::read_scan(data_dir)));

    let scanned: HashSet<&str> = from_game.iter().chain(from_memory.iter()).map(|(_, n)| n.as_str()).collect();
    // 内存里常有“还没打完的半句话”（逐字打出的对白缓冲区）：是别的更长原文的开头时不要
    let mut all: Vec<&str> = recorded.iter().map(String::as_str).chain(from_game.iter().chain(from_memory.iter()).map(|(_, n)| n.as_str())).filter(|s| s.chars().any(is_hangul)).collect();
    all.sort_unstable();
    all.dedup();
    let is_proper_prefix = |s: &str| {
        let pos = all.partition_point(|x| *x <= s);
        all.get(pos).is_some_and(|next| next.starts_with(s))
    };

    let mut stats = ExportStats::default();
    let mut live: HashSet<String> = HashSet::new();
    // 剧本台词按结构读出来，不用猜是不是乱码，排在新条目最前面
    for s in crate::script::script_strings(game) {
        live.insert(s.clone());
        if seen.insert(s.clone()) {
            index.push(s);
            stats.game += 1;
        }
    }
    for s in &packed {
        live.insert(s.clone());
        if seen.insert(s.clone()) {
            index.push(s.clone());
            stats.game += 1;
        }
    }
    for s in &recorded {
        if s.chars().any(is_hangul) && !is_filler(s) && !(is_glyph_noise(s) && !scanned.contains(s.as_str())) {
            live.insert(s.clone());
            if seen.insert(s.clone()) {
                index.push(s.clone());
                stats.recorded += 1;
            }
        }
    }
    // 很短又含生僻字、游戏没画过、也不是按结构读出来的：不编号，另写“可疑”文件
    let mut trusted: HashSet<String> = scan::structured_strings(game);
    let stripped: Vec<String> = trusted.iter().filter_map(|s| strip_len_prefix(s).map(str::to_string)).collect();
    trusted.extend(stripped);
    trusted.extend(recorded.iter().cloned());
    trusted.extend(packed.iter().cloned());
    let mut suspects: Vec<String> = Vec::new();
    // 台词和数据表已经按结构读全的游戏：通用扫描多读出的不足两个韩文的短串基本是图片、动画里的乱码
    let well_structured = packed.len() >= 1000;
    for (list, is_memory) in [(&from_game, false), (&from_memory, true)] {
        for (orig, key) in list {
            if !key.chars().any(is_hangul) || is_filler(key) || live.contains(orig) || (is_memory && is_proper_prefix(key)) {
                continue;
            }
            let fragment = well_structured && !is_memory && !trusted.contains(key) && key.chars().filter(|&c| is_hangul(c)).count() < 2
                // `75포`、`%d위` 这类数量词是真文字
                && !key.starts_with("%d") && !key.trim_start_matches(|c: char| c.is_ascii_digit()).chars().eq(key.chars().filter(|&c| is_hangul(c)));
            if fragment || (scan::is_suspect_short(key) && !trusted.contains(key) && !trusted.contains(orig)) || ((scan::is_noise(key) || (!is_memory && native_noise.contains(key))) && !recorded.contains(key)) {
                suspects.push(key.clone());
                continue;
            }
            live.insert(key.clone());
            if seen.insert(key.clone()) {
                index.push(key.clone());
                if is_memory {
                    stats.memory += 1;
                } else {
                    stats.game += 1;
                }
            }
        }
    }
    if index.is_empty() {
        bail!("no Korean text found");
    }
    fs::create_dir_all(cache_dir(data_dir))?;
    let lines: Vec<String> = index.iter().map(|s| escape(s)).collect();
    fs::write(index_path(data_dir), lines.join("\n") + "\n")?;
    // 旧版留下的条目保留编号（旧的编号译文还能对上号），只是不再写进导出文件
    let stale: HashSet<&String> = index.iter().filter(|s| !live.contains(*s)).collect();
    let stale_text: String = stale.iter().map(|s| escape(s) + "\n").collect();
    fs::write(stale_path(data_dir), stale_text)?;
    let numbered: String = lines
        .iter()
        .zip(&index)
        .enumerate()
        .filter(|(_, (_, s))| !is_filler(s) && !stale.contains(s))
        .map(|(i, (line, _))| format!("0.{:04}={line}\n", i + 1))
        .collect();
    fs::write(out_path, numbered)?;
    write_suspects(out_path, suspects)?;
    stats.total = index.len() - stale.len();
    tracing::info!("export: {} lines (new: recorded {}, game files {}, memory {})", stats.total, stats.recorded, stats.game, stats.memory);
    Ok(stats)
}

/// 可疑短串的文件：和导出文件放在一起，`X.export.txt` → `X.export.可疑.txt`
pub fn suspect_path(out_path: &Path) -> std::path::PathBuf {
    out_path.with_extension("可疑.txt")
}

/// 每行 `@原文=`：确认是真文字的，在 `=` 后填译文就能直接「导入翻译」（空着的会被忽略）
fn write_suspects(out_path: &Path, mut list: Vec<String>) -> Result<()> {
    let path = suspect_path(out_path);
    list.sort();
    list.dedup();
    if list.is_empty() {
        let _ = fs::remove_file(path);
        return Ok(());
    }
    let mut s = String::from("# 疑似乱码的短串，不进编号。确认是真文字的在 = 后面填译文，直接「导入翻译」即可。\n");
    for t in list {
        s.push_str(&format!("@{}=\n", escape(&t).replace('=', "\\=")));
    }
    fs::write(path, s)?;
    Ok(())
}

/// 「重新编号」：丢掉旧的编号清单重新导出（旧清单留作 export_index.bak）。
/// 译文按原文存在译文库里，不受编号影响；**旧编号的译文文件要先导入、再停用**（调用方负责）。
/// 导出失败时恢复旧清单。
pub fn renumber(data_dir: &Path, game: &[u8], out_path: &Path) -> Result<usize> {
    let index = index_path(data_dir);
    let backup = index.with_extension("bak");
    let had = index.exists();
    if had {
        fs::rename(&index, &backup)?;
    }
    let result = export_numbered(data_dir, game, out_path);
    if result.is_err() && had {
        fs::rename(&backup, &index)?;
    }
    result
}

/// 写出和导出原文同编号的译文文件：`0.0001=译文`（没有译文的行留空），可以直接用「导入翻译」导回，
/// 也可以交给别人/AI 接着翻。译文库里不在编号里的词条（折行片段、拼出来的提示、手写的补充）写成 `@原文=译文`。
/// 返回 (有译文的编号行数, 编号行总数)。
pub fn export_translations(data_dir: &Path, target: &str, out_path: &Path) -> Result<(usize, usize)> {
    let index: Vec<String> = fs::read_to_string(index_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    let cache = Cache::open(data_dir, target);
    let mut entries = cache.entries();
    entries.sort();
    let mut s = String::new();
    s.push_str(&format!("# 译文（{target}）。格式 @原文=译文，按韩文原文匹配，和编号无关；= 右边空着 = 还没翻译；<空> = 这句不显示。\n"));
    s.push_str("# 可直接用「导入翻译」导回；只翻一部分、改顺序、删行都可以，不要改 = 左边的内容。\n");
    let mut listed: HashSet<&str> = HashSet::new();
    let mut done = 0;
    let stale: HashSet<String> = fs::read_to_string(stale_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    let mut total = 0;
    for original in &index {
        listed.insert(original.as_str());
        // 过时条目里翻过译文的照样写出，不丢用户的翻译
        if is_filler(original) || (stale.contains(original) && cache.get(original).is_none()) {
            continue;
        }
        total += 1;
        // 游戏画出来的字不带“长度字节”，键也不带（导入时会把带长度字节的那条一起改）
        let key = strip_len_prefix(original).unwrap_or(original);
        // 带控制码的剧本行：以前按去掉控制码的写法翻过的，沿用那条
        let found = cache.get(original).or_else(|| cache.get(key)).or_else(|| cache.get(&crate::scripted::plain(key)));
        let value = match found {
            Some(t) if t.is_empty() => "<空>".to_string(),
            Some(t) if t != *original && t != key => {
                done += 1;
                escape(&t)
            }
            _ => String::new(),
        };
        s.push_str(&format!("@{}={value}\n", escape(key).replace('=', "\\=")));
    }
    for (o, t) in &entries {
        if listed.contains(o.as_str()) || strip_len_prefix(o).is_some_and(|r| listed.contains(r)) {
            continue;
        }
        if !o.chars().any(is_hangul) || (!t.is_empty() && t == o) {
            continue;
        }
        let value = if t.is_empty() { "<空>".to_string() } else { escape(t) };
        s.push_str(&format!("@{}={value}\n", escape(o).replace('=', "\\=")));
    }
    if let Some(dir) = out_path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    fs::write(out_path, s)?;
    let current: Vec<String> = index.iter().filter(|s| !stale.contains(*s)).cloned().collect();
    crate::review::write(&cache, &record::read_source(data_dir), &current, out_path)?;
    Ok((done, total))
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
    let mut rest = line.trim_start_matches(['\u{feff}', ' ', '\t']);
    // 游戏专属译文文件（Game_translate_profile）在行首带序号：`S0001@原文=译文`
    if let Some(r) = rest.strip_prefix('S') {
        rest = r.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    let rest = rest.strip_prefix(['@', '＠'])?;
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
pub(crate) fn strip_len_prefix(s: &str) -> Option<&str> {
    let mut it = s.chars();
    let first = it.next()?;
    let rest = it.as_str();
    if !first.is_ascii() || first.is_ascii_whitespace() || !rest.chars().next().is_some_and(is_hangul) {
        return None;
    }
    let (bytes, _, _) = EUC_KR.encode(rest);
    (first as usize == bytes.len() + 1).then_some(rest)
}

/// 编号行贴错行时，原文里的数字、`%d` 在译文里会大面积对不上。超过阈值就整份拒绝，一个字也不写进译文库。
/// 只能查出成片的错位：带数字的行少于 [`MIN_BAD`] 的小文件、不带数字的错行查不出来。
fn check_alignment(index: &[String], text: &str) -> Result<()> {
    const MIN_BAD: usize = 10;
    let (mut checked, mut bad) = (0, 0);
    for (id, value) in text.lines().filter_map(parse_line) {
        let Some(original) = id.checked_sub(1).and_then(|i| index.get(i)) else { continue };
        let original = strip_len_prefix(original).unwrap_or(original);
        let t = unescape(value);
        let t = t.trim();
        if t.is_empty() || t == original.trim() || is_hide_marker(t) {
            continue;
        }
        let plain = crate::scripted::plain(original);
        if !plain.chars().any(|c| c.is_ascii_digit() || c == '%') {
            continue;
        }
        checked += 1;
        if crate::review::problem(original, t).is_some() {
            bad += 1;
        }
    }
    if bad >= MIN_BAD && bad * 100 >= checked * MAX_BAD_PERCENT {
        bail!("译文和原文错位（带数字的 {checked} 行里有 {bad} 行对不上），整份没有导入。请改用 @原文=译文 格式");
    }
    Ok(())
}

const MAX_BAD_PERCENT: usize = 20;

/// 导入带编号的译文（可以只含一部分、顺序可打乱）。返回 (写入条数, 认出的条数)。
pub fn import_numbered(data_dir: &Path, target: &str, path: &Path) -> Result<(usize, usize)> {
    let index: Vec<String> = fs::read_to_string(index_path(data_dir)).map(|t| t.lines().map(unescape).collect()).unwrap_or_default();
    let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
    // `@原文=译文` 自带原文，不需要编号清单；只有编号行（`0.0001=`）才必须先导出过原文
    if index.is_empty() && (text.lines().any(|l| parse_line(l).is_some()) || !text.lines().any(|l| parse_glossary(l).is_some())) {
        bail!("export the source text of this game first");
    }
    check_alignment(&index, &text)?;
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
        // 剧本行的 `TA_角色_…` 控制头被原样抄进译文时去掉：里面的韩文角色名会让整条译文被当成“混着韩文”而不用
        let t = if crate::scripted::body(original).len() < original.len() { crate::scripted::body(t) } else { t };
        // 中文里夹着的韩文助词（`信息使用费가`）去掉
        let tidy = crate::tidy::tidy_mixed(t);
        let t: &str = &tidy;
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
        let t = if crate::scripted::body(&key).len() < key.len() { crate::scripted::body(t) } else { t };
        let tidy = crate::tidy::tidy_mixed(t);
        let t: &str = &tidy;
        let value = if is_hide_marker(t) { "" } else { t };
        if value.is_empty() && !is_hide_marker(t) {
            continue;
        }
        matched += 1;
        // 编号清单里带“长度字节”的同一句也一起改，否则导出的编号行还是旧译文，再导入又盖回去
        // 游戏切行常在句尾留空格，而上面的解析会裁掉两端空格：按编号清单补回原样的键
        let prefixed = index.iter().filter(|o| **o != key && strip_len_prefix(o).unwrap_or(o).trim() == key.trim());
        let mut wrote = false;
        for k in std::iter::once(key.as_str()).chain(prefixed.map(String::as_str)) {
            if cache.get(k).as_deref() != Some(value) {
                cache.put(k, value);
                wrote = true;
            }
        }
        if wrote {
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
    use std::io::Cursor;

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
    fn script_line_imported_by_number_is_usable_by_the_dialog_hook() {
        let dir = std::env::temp_dir().join(format!("wipi_script_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        fs::write(index_path(&dir), "TA_앉은용병1_1_0_$c1여기 동쪽 출구$n바깥이던데.\n").unwrap();
        let file = dir.join("in.txt");
        fs::write(&file, "0.0001=TA_앉은용병1_1_0_$c1就在东边出口$n外面。\n").unwrap();
        import_numbered(&dir, "zh-CN", &file).unwrap();
        let aliases = crate::scripted::aliases(&Cache::open(&dir, "zh-CN").entries());
        assert_eq!(aliases[..], [
            ("바깥이던데.".to_string(), "外面。".to_string()),
            ("여기 동쪽 출구".to_string(), "就在东边出口".to_string()),
            ("여기 동쪽 출구 바깥이던데.".to_string(), "就在东边出口外面。".to_string()),
        ]);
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
    fn glossary_key_keeps_working_when_the_original_ends_with_a_space() {
        let dir = std::env::temp_dir().join(format!("wipi_trail_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        fs::write(index_path(&dir), "동쪽에 찾아와 있는 신기한 \n").unwrap();
        let file = dir.join("in.txt");
        fs::write(&file, "@동쪽에 찾아와 있는 신기한 =来到东边的神奇\n").unwrap();
        import_numbered(&dir, "zh-CN", &file).unwrap();
        assert_eq!(Cache::open(&dir, "zh-CN").get("동쪽에 찾아와 있는 신기한 ").as_deref(), Some("来到东边的神奇"));
        let _ = fs::remove_dir_all(&dir);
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
        for good in ["게임 시작", "HP 소량 회복", "활력 드링크(소)", "3D로 펼쳐지는", "조작법/^좌우이동 : 4,6 키/b기본콤보", "차감: 5 KOIN|(100원 = 1 KOIN)"] {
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

    #[test]
    fn export_merges_memory_scan_and_drops_noise() {
        let dir = std::env::temp_dir().join(format!("wipi_mem_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            // 逐字画字留下的单个音节：不是文案
            for t in ["대", "기", "예", "게임 시작"] {
                r.record(t);
            }
        }
        let body = "당신.. 꿈에 대해 궁금하지 않나요";
        let prefix = char::from((EUC_KR.encode(body).0.len() + 1) as u8);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        // 内存里扫到：带长度字节的整句、没打完的半句、已有的、真正的新句子
        fs::write(
            crate::memscan::scan_path(&dir),
            format!("{prefix}{body}\n당신.. 꿈에 대\n게임 시작\n도움말 페이지 3 입니다|다음 줄\n예\n"),
        )
        .unwrap();
        // 游戏包里有独立的“예”：这个单字是真文案
        let mut bin = vec![0u8, 2];
        bin.extend(EUC_KR.encode("예").0.iter());
        bin.push(0);
        let game = zip_with("inner.jar", &zip_with("data.bin", &bin));
        let out = dir.join("out.txt");
        let stats = export_numbered_stats(&dir, &game, &out).unwrap();
        let index: Vec<String> = fs::read_to_string(index_path(&dir)).unwrap().lines().map(unescape).collect();
        assert_eq!(index, vec!["예".to_string(), "게임 시작".to_string(), body.to_string(), "도움말 페이지 3 입니다|다음 줄".to_string()]);
        assert_eq!((stats.total, stats.recorded, stats.game, stats.memory), (4, 2, 0, 2));
        // 再导一次：编号不变，也没有新增
        assert_eq!(export_numbered_stats(&dir, &game, &out).unwrap().total, 4);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn translations_export_round_trips_through_import() {
        let dir = std::env::temp_dir().join(format!("wipi_tx_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        {
            let r = Recorder::open(&dir);
            r.record("종료\n확인");
            r.record("게임 시작");
            r.record("아직 안 번역");
        }
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("out.txt");
        export_numbered(&dir, &game, &out).unwrap();
        {
            let cache = Cache::open(&dir, "zh-CN");
            cache.put("종료\n확인", "结束\n确认");
            cache.put("게임 시작", "开始游戏");
            cache.put("건", "姜"); // 不在编号里的补充词条
            cache.put("(100원 = 1 KOIN)||KOIN이 부족합니다.", "(100元 = 1 KOIN)||KOIN不足。");
            cache.put("요.", ""); // 不显示
        }
        let tx = dir.join("tx.txt");
        assert_eq!(export_translations(&dir, "zh-CN", &tx).unwrap(), (2, 3));
        let text = fs::read_to_string(&tx).unwrap();
        assert!(text.contains("@종료\\n확인=结束\\n确认\n@게임 시작=开始游戏\n@아직 안 번역=\n"), "{text}");
        assert!(!text.contains("0.0001="));
        assert!(text.contains("@건=姜\n") && text.contains("@요.=<空>\n"));
        assert!(text.contains("@(100원 \\= 1 KOIN)||KOIN이 부족합니다.=(100元 = 1 KOIN)||KOIN不足。\n"));
        // 导回另一个空白的游戏数据目录：同样的译文库
        let other = std::env::temp_dir().join(format!("wipi_tx2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&other);
        fs::create_dir_all(cache_dir(&other)).unwrap();
        fs::copy(index_path(&dir), index_path(&other)).unwrap();
        assert_eq!(import_numbered(&other, "zh-CN", &tx).unwrap().0, 5);
        let c = Cache::open(&other, "zh-CN");
        assert_eq!(c.get("종료\n확인").as_deref(), Some("结束\n确认"));
        assert_eq!(c.get("(100원 = 1 KOIN)||KOIN이 부족합니다.").as_deref(), Some("(100元 = 1 KOIN)||KOIN不足。"));
        assert_eq!(c.get("요.").as_deref(), Some(""));
        assert_eq!(c.get("아직 안 번역"), None);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&other);
    }

    #[test]
    fn misaligned_numbered_file_is_rejected_without_writing() {
        let dir = std::env::temp_dir().join(format!("wipi_shift_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        let originals: Vec<String> = (1..=30).map(|i| format!("공격력 {i} 증가")).collect();
        fs::write(index_path(&dir), originals.join("\n")).unwrap();
        let file = dir.join("in.txt");
        let numbered = |shift: usize| (1..=30).map(|i| format!("0.{i:04}=攻击力提高{}\n", i + shift)).collect::<String>();
        fs::write(&file, numbered(40) + "@게임=游戏\n").unwrap();
        assert!(import_numbered(&dir, "zh-CN", &file).is_err());
        assert!(Cache::open(&dir, "zh-CN").is_empty());
        fs::write(&file, numbered(0)).unwrap();
        assert_eq!(import_numbered(&dir, "zh-CN", &file).unwrap(), (30, 30));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn short_rare_strings_go_to_the_suspect_file_but_names_stay() {
        let dir = std::env::temp_dir().join(format!("wipi_sus_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        {
            let r = Recorder::open(&dir);
            r.record("굘"); // 游戏画过的字串即使生僻也不算乱码
            r.record("쭌쭌"); 
        }
        fs::write(crate::memscan::scan_path(&dir), "도겸\n행낭\n1캣\nK쭌킁\ny땁N\n전투yubi_snr.scdp.pzd\n주공께는 하늘도 찌를 듯한 의기가 있습니다.\n주공께는 하늘도 찌를 듯한 의기가 있습니다.쬀\n42.pzxn_body_0.pzdzdd황숙지원합니다.\n").unwrap();
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("g.export.txt");
        export_numbered(&dir, &game, &out).unwrap();
        let text = fs::read_to_string(&out).unwrap();
        for good in ["=도겸\n", "=행낭\n", "=전투\n", "=쭌쭌\n", "의기가 있습니다.\n"] {
            assert!(text.contains(good), "{good} {text}");
        }
        assert!(!text.contains("pzd") && !text.contains('캣') && !text.contains('땁') && !text.contains("황숙") && !text.contains('쬀'), "{text}");
        let sus = fs::read_to_string(dir.join("g.export.可疑.txt")).unwrap();
        assert!(sus.contains("@1캣=\n") && sus.contains("@K쭌킁=\n") && sus.contains("@y땁N=\n"), "{sus}");
        // 填了译文的可疑行能直接导入
        fs::write(&out, "@1캣=猫\n@K쭌킁=\n").unwrap();
        assert_eq!(import_numbered(&dir, "zh-CN", &out).unwrap(), (1, 1));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn filler_runs_are_not_exported() {
        assert!(is_filler(&"뻣".repeat(5000)));
        assert!(!is_filler("하하하하하하! 정말 재미있구나."));
        assert!(!is_filler("새하얀 안개로 뒤덮여 신비한 분위기를 자아내는 섬 백도. 험한 해로로 외지인의 발길이 끊긴 뒤"));
    }

    #[test]
    fn renumber_drops_old_noise_and_keeps_translations() {
        let dir = std::env::temp_dir().join(format!("wipi_renum_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(cache_dir(&dir)).unwrap();
        fs::write(index_path(&dir), "1캣\n게임 시작\n").unwrap();
        {
            let r = Recorder::open(&dir);
            r.record("게임 시작");
        }
        let game = zip_with("inner.jar", &zip_with("data.bin", &[0u8, 1, 2]));
        let out = dir.join("out.txt");
        fs::write(&out, "0.0002=开始游戏\n").unwrap();
        import_numbered(&dir, "zh-CN", &out).unwrap();
        assert_eq!(renumber(&dir, &game, &out).unwrap(), 1);
        assert_eq!(fs::read_to_string(&out).unwrap(), "0.0001=게임 시작\n");
        let tx = dir.join("tx.txt");
        assert_eq!(export_translations(&dir, "zh-CN", &tx).unwrap(), (1, 1));
        assert!(fs::read_to_string(&tx).unwrap().contains("@게임 시작=开始游戏"));
        assert!(index_path(&dir).with_extension("bak").exists());
        // 导不出任何东西时旧清单要还在
        let empty = std::env::temp_dir().join(format!("wipi_renum2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&empty);
        fs::create_dir_all(cache_dir(&empty)).unwrap();
        fs::write(index_path(&empty), "OK\n").unwrap();
        assert!(renumber(&empty, &game, &out).is_err());
        assert_eq!(fs::read_to_string(index_path(&empty)).unwrap(), "OK\n");
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&empty);
    }

    #[test]
    fn glossary_only_file_imports_without_numbered_index() {
        let dir = std::env::temp_dir().join(format!("wipi_glossary_only_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("in.txt");
        std::fs::write(&file, "# 注释\n@제프=杰夫\n@예=是\n").unwrap();
        assert_eq!(super::import_numbered(&dir, "zh-CN", &file).unwrap().0, 2);
        std::fs::write(&file, "0.0001=杰夫\n@예=是\n").unwrap();
        let empty = dir.join("none");
        assert!(super::import_numbered(&empty, "zh-CN", &file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

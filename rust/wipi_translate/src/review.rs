//! 给译者（人或另一个 AI）的两份清单，导出译文时一起写在旁边，填好后都能直接导入：
//! - `X.待翻译.txt`：`@原文=`，还没有译文的句子；游戏里画出来过的排在前面。剧本行只给台词，不带控制码。
//! - `X.待复查.txt`：`@原文=现译文`，能用机械规则看出不对的（数字丢了、`%d` 对不上）。
//!
//! 只按原文做键，不用编号，译者就不会把译文填错行。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::Result;

use crate::{
    cache::Cache,
    record::escape,
    scan::{is_hangul, is_noise, is_suspect_short, looks_like_text},
    scripted,
};

pub fn todo_path(out_path: &Path) -> PathBuf {
    out_path.with_extension("待翻译.txt")
}

pub fn check_path(out_path: &Path) -> PathBuf {
    out_path.with_extension("待复查.txt")
}

/// `%d` `%s` `%02d` 这类占位符，按出现顺序
fn placeholders(s: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            continue;
        }
        while chars.next_if(char::is_ascii_digit).is_some() {}
        if let Some(k) = chars.next_if(|k| matches!(k, 'd' | 's' | 'i' | 'u' | 'c')) {
            out.push(k);
        }
    }
    out
}

/// 原文里的数字在译文里找不到（阿拉伯、全角、中文数字都算）
fn lost_digit(original: &str, translated: &str) -> bool {
    const HAN: [&str; 10] = ["零〇", "一壹首单", "二两双贰", "三叁", "四肆", "五伍", "六陆", "七柒", "八捌", "九玖"];
    original.chars().filter_map(|c| c.to_digit(10)).any(|d| {
        !translated.chars().any(|c| {
            c.to_digit(10) == Some(d)
                || u32::from(c).checked_sub(u32::from('０')) == Some(d)
                || HAN[d as usize].contains(c)
                || (d == 0 && "十百千万".contains(c))
                || (d == 1 && c == '十') // 10 → 十
                || (translated.contains('折') && (d == 0 || HAN[10 - d as usize].contains(c))) // 30% 할인 → 七折
        })
    })
}

/// 一条原文里真正会画出来的台词：`TA_角色_1_0_台词` 只取台词；整块剧本逐行取；
/// `CR_` `DE_` 这类指令和 ID 一个字也不给译者
fn spoken(raw: &str) -> Vec<String> {
    let block = raw.contains('\n') && raw.lines().any(|l| header(l).is_some());
    let lines: Vec<&str> = if block { raw.lines().filter(|l| header(l).is_some()).collect() } else { vec![raw] };
    lines
        .into_iter()
        .filter_map(|l| match header(l) {
            Some((kind, text)) => kind.starts_with('T').then(|| scripted::plain(text)),
            None if is_command(l) => None,
            None => Some(scripted::plain(l)),
        })
        .collect()
}

/// `XX_名字_数字_数字_正文` → (`XX`, 正文)
fn header(s: &str) -> Option<(&str, &str)> {
    let p: Vec<&str> = s.splitn(5, '_').collect();
    let number = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    (p.len() == 5 && is_command(s) && number(p[2]) && number(p[3])).then(|| (p[0], p[4]))
}

fn is_command(s: &str) -> bool {
    let b = s.as_bytes();
    s.starts_with('#') || (b.len() > 3 && b[0].is_ascii_uppercase() && b[1].is_ascii_uppercase() && b[2] == b'_')
}

/// 至少两个韩文字，且不是音效/动画的资源配置串
fn wordy(s: &str) -> bool {
    s.chars().filter(|&c| is_hangul(c)).count() >= 2 && looks_like_text(s) && !s.contains(",ST:") && !s.contains(",CD:")
}

/// 只在游戏包/内存里扫到的字串要更严：必须是带空格的句子。
/// 不带空格的绝大多数是乱码；里面的真单词等游戏画出来时会进第一组
fn readable(s: &str) -> bool {
    // 带欧洲字母、单个韩文字母的是二进制硬解出来的
    let garbled = s.chars().any(|c| ('\u{80}'..='\u{24f}').contains(&c) || ('\u{3130}'..='\u{318f}').contains(&c));
    wordy(s) && s.chars().filter(|&c| is_hangul(c)).count() >= 4 && s.trim().contains(' ') && !garbled && !is_noise(s) && !is_suspect_short(s)
}

/// 能机械判断出的问题
pub fn problem(original: &str, translated: &str) -> Option<&'static str> {
    let (o, t) = (scripted::plain(original), scripted::plain(translated));
    if placeholders(&o) != placeholders(&t) {
        Some("占位符 %d/%s 对不上")
    } else if lost_digit(&o, &t) {
        Some("原文里的数字在译文里没有，可能贴错行")
    } else {
        None
    }
}

fn line(key: &str, value: &str) -> String {
    format!("@{}={value}\n", escape(key).replace('=', "\\="))
}

fn write_or_remove(path: &Path, header: &str, body: String) -> Result<()> {
    if body.is_empty() {
        let _ = fs::remove_file(path);
    } else {
        fs::write(path, format!("{header}{body}"))?;
    }
    Ok(())
}

/// `drawn`：游戏画出来过的原文；`index`：编号清单。返回 (待翻译条数, 待复查条数)。
pub(crate) fn write(cache: &Cache, drawn: &[String], index: &[String], out_path: &Path) -> Result<(usize, usize)> {
    let entries = cache.entries();
    let aliases: HashSet<String> = scripted::aliases(&entries).into_iter().map(|(o, _)| o).collect();
    let lookup = |s: &str| cache.get(s).or_else(|| crate::export::strip_len_prefix(s).and_then(|r| cache.get(r)));
    let covered = |raw: &str, key: &str| lookup(raw).is_some() || lookup(key).is_some() || aliases.contains(key);

    let mut seen = HashSet::new();
    let mut todo: [Vec<String>; 2] = Default::default();
    for (group, list) in [drawn, index].into_iter().enumerate() {
        for raw in list {
            let stripped = crate::export::strip_len_prefix(raw).unwrap_or(raw);
            for key in spoken(stripped) {
                // 画出来过的不用猜是不是乱码；只扫到没见过的要过滤
                let wanted = if group == 0 { wordy(&key) } else { readable(&key) };
                if wanted && !covered(raw, &key) && seen.insert(key.clone()) {
                    todo[group].push(key);
                }
            }
        }
    }
    let todo_count = todo[0].len() + todo[1].len();
    let todo = todo.map(|list| list.iter().map(|k| line(k, "")).collect::<String>());
    let mut body = String::new();
    for (title, part) in ["# ── 游戏里画出来过（优先）──\n", "# ── 扫到的句子，可能还没演到 ──\n"].into_iter().zip(&todo) {
        if !part.is_empty() {
            body.push_str(title);
            body.push_str(part);
        }
    }
    write_or_remove(
        &todo_path(out_path),
        "# 待翻译。只在 = 后面填中文，= 左边一个字都不要改，不要加 $c1、$n。看不懂的乱码留空。\n",
        body,
    )?;

    let mut wrong: Vec<&(String, String)> = entries.iter().filter(|(o, t)| !t.is_empty() && problem(o, t).is_some()).collect();
    wrong.sort();
    let mut listed = HashSet::new();
    let mut body = String::new();
    let mut check_count = 0;
    for (o, t) in wrong {
        let mut keys = spoken(crate::export::strip_len_prefix(o).unwrap_or(o));
        // 整块剧本里哪一行错了判断不出来，跳过
        if keys.len() != 1 {
            continue;
        }
        let key = keys.remove(0);
        let key = key.trim().to_string();
        if wordy(&key) && listed.insert(key.clone()) {
            body.push_str(&format!("# {}\n", problem(o, t).unwrap_or_default()));
            body.push_str(&line(&key, &escape(&scripted::plain(t))));
            check_count += 1;
        }
    }
    write_or_remove(
        &check_path(out_path),
        "# 待复查。对照 = 左边的韩文，只改 = 右边错的；本来就对的保持原样。不是所有错译都能被查出来。\n",
        body,
    )?;
    Ok((todo_count, check_count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mechanical_problems() {
        assert!(problem("근력 8", "灵魂之物").is_some());
        assert!(problem("%d골드", "金币").is_some());
        assert!(problem("근력 8", "力量 8").is_none());
        assert!(problem("1단계", "第一阶段").is_none());
        assert!(problem("$c1안녕$n친구", "你好朋友").is_none());
        assert!(problem("50% 확률", "50% 几率").is_none());
    }

    #[test]
    fn only_spoken_lines_reach_the_translator() {
        assert_eq!(spoken("TA_용병단원2_1_0_교대시간은 아직"), ["교대시간은 아직"]);
        assert!(spoken("CR_용병단원_45_26_LEFT").is_empty());
        assert_eq!(spoken("#CN_59\r\nTA_용병_1_0_배고프다구..\r\nCE\r\n"), ["배고프다구.."]);
        assert!(!wordy("다."));
        assert!(!wordy(",ST:예 - 사격음,CD:20110221"));
        assert!(!readable("혓혓갈갈"));
        assert!(problem("30% 할인까지", "最多打七折").is_none());
        assert!(problem("10송이면 돼", "十朵就行").is_none());
    }

    #[test]
    fn lists_are_keyed_by_source_and_import_back() {
        let dir = std::env::temp_dir().join(format!("wipi_review_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(crate::cache::cache_dir(&dir)).unwrap();
        fs::write(crate::cache::cache_dir(&dir).join("export_index.txt"), "TA_병사_1_0_$c1여기는 동쪽$n출구야.\n근력 8\n게임 시작\n").unwrap();
        let cache = Cache::open(&dir, "zh-CN");
        cache.put("근력 8", "灵魂之物");
        cache.put("게임 시작", "开始游戏");
        let out = dir.join("out.txt");
        let index: Vec<String> = ["TA_병사_1_0_$c1여기는 동쪽$n출구야.", "근력 8", "게임 시작"].map(String::from).to_vec();
        assert_eq!(write(&cache, &[], &index, &out).unwrap(), (1, 1));
        let todo = fs::read_to_string(todo_path(&out)).unwrap();
        assert!(todo.contains("@여기는 동쪽 출구야.=\n"), "{todo}");
        let filled = todo.replace("출구야.=", "출구야.=这里是东出口。");
        let check = fs::read_to_string(check_path(&out)).unwrap().replace("灵魂之物", "力量 8");
        fs::write(&out, filled + &check).unwrap();
        crate::export::import_numbered(&dir, "zh-CN", &out).unwrap();
        let cache = Cache::open(&dir, "zh-CN");
        assert_eq!(write(&cache, &[], &index, &out).unwrap(), (0, 0));
        assert!(!todo_path(&out).exists() && !check_path(&out).exists());
        let _ = fs::remove_dir_all(&dir);
    }
}

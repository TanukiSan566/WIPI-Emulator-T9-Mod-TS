//! 游戏专属文字替换：规则来自 Game_translate_profile/<游戏>/<游戏>_Code.txt，这里不写死任何游戏。
//! 三种规则：[draw] 整句画字函数（改字面量池里的函数指针）、[dialog] 逐字打字的对话函数（整段接管）、
//! [line] Thumb 里“画一行”的调用点。所有 check 指纹都对得上才会改游戏内存。

use alloc::{collections::BTreeMap, string::String, sync::Arc, vec::Vec};
use core::sync::atomic::{AtomicU32, Ordering};
use spin::Mutex;

use encoding_rs::EUC_KR;

use jvm::Jvm;
use wipi_types::wipic::WIPICIndirectPtr;
use wie_backend::System;
use wie_backend::canvas::{Color, Font, GAME_PROFILE, GAME_TEXT_ENABLED, hook_translation, string_width};
use wie_core_arm::{ArmCore, EmulatedFunction, ResultWriter, SvcId};
use wie_util::{ByteRead, ByteWrite, Result, read_generic};

use super::wipi_c::{
    context::LgtWIPICContext,
    graphics::{draw_replacement_at, draw_replacement_row},
};

const DRAW_CATEGORY: u32 = 0x30;
const LINE_CATEGORY: u32 = 0x48;
const DIALOG_CATEGORY: u32 = 0x60;
/// 每种规则最多几段
const MAX_RULES: u32 = 16;

static LOGGED: AtomicU32 = AtomicU32::new(0);

/// 一段 `key = value`
#[derive(Default)]
struct Section {
    kind: String,
    values: Vec<(String, String)>,
}

fn number(s: &str) -> Option<u32> {
    let s = s.trim();
    match s.strip_prefix("0x") {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => s.parse().ok(),
    }
}

impl Section {
    fn text(&self, key: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }
    fn get(&self, key: &str) -> Option<u32> {
        self.text(key).and_then(number)
    }
    fn or(&self, key: &str, default: u32) -> u32 {
        self.get(key).unwrap_or(default)
    }
    fn list(&self, key: &str) -> Vec<u32> {
        self.text(key).map(|v| v.split(',').filter_map(number).collect()).unwrap_or_default()
    }
}

/// 第一个元素是文件开头的全局段
fn parse(text: &str) -> Vec<Section> {
    let mut sections = alloc::vec![Section::default()];
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}').split('#').next().unwrap_or("").trim();
        if let Some(kind) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push(Section { kind: kind.trim().into(), values: Vec::new() });
        } else if let Some((key, value)) = line.split_once('=')
            && let Some(section) = sections.last_mut()
        {
            section.values.push((key.trim().into(), value.trim().into()));
        }
    }
    sections
}

/// `check = 地址: 字节 字节 ...`。没有任何 check 的文件视为无效，避免改坏别的游戏
fn matches(core: &ArmCore, global: &Section) -> bool {
    let mut checked = 0;
    for (_, value) in global.values.iter().filter(|(k, _)| k == "check") {
        let Some((address, bytes)) = value.split_once(':') else { return false };
        let Some(address) = number(address) else { return false };
        for (i, expected) in bytes.split_whitespace().enumerate() {
            let mut byte = [0; 1];
            if core.read_bytes(address.wrapping_add(i as u32), &mut byte).is_err() || u8::from_str_radix(expected, 16) != Ok(byte[0]) {
                return false;
            }
            checked += 1;
        }
    }
    checked >= 4
}

/// Thumb 函数在字面量池里存的是「地址 + 1」。规则里写成偶数地址时，扫描范围里找不到原值就改用带 1 的值，
/// 否则一处都替换不到，整个游戏不翻译
fn thumb_bit(core: &ArmCore, own: &mut Section) -> Result<()> {
    let Some(function) = own.get("function").filter(|f| f & 1 == 0) else { return Ok(()) };
    let range: Vec<u32> = own.text("scan").map(|v| v.split('-').filter_map(number).collect()).unwrap_or_default();
    let [start, end] = range[..] else { return Ok(()) };
    let (mut even, mut odd) = (false, false);
    let mut address = start;
    while address < end && end - address >= 4 {
        let value: u32 = read_generic(core, address)?;
        even |= value == function;
        odd |= value == function | 1;
        address += 4;
    }
    if !even && odd {
        for (key, value) in own.values.iter_mut() {
            if key == "function" {
                *value = alloc::format!("{:#x}", function | 1);
            }
        }
    }
    Ok(())
}

struct Rule {
    global: Arc<Section>,
    own: Section,
}

type Context = (System, Jvm, Arc<Rule>);

pub fn install(core: &mut ArmCore, system: &System, jvm: &Jvm) -> Result<()> {
    let text = GAME_PROFILE.lock().clone();
    if text.is_empty() {
        return Ok(());
    }
    let mut sections = parse(&text).into_iter();
    let global = Arc::new(sections.next().unwrap_or_default());
    if !matches(core, &global) {
        tracing::warn!("GAMETEXT profile: check 指纹与游戏不符（或没有 check），未启用");
        return Ok(());
    }

    let (mut draws, mut dialogs, mut lines) = (0, 0, 0);
    for mut own in sections {
        if own.kind == "draw" {
            thumb_bit(core, &mut own)?;
        }
        let rule = Arc::new(Rule { global: global.clone(), own });
        let context = (system.clone(), jvm.clone(), rule.clone());
        let own = &rule.own;
        let Some(function) = own.get("function") else {
            tracing::warn!("GAMETEXT profile: [{}] 缺少 function", own.kind);
            continue;
        };
        match own.kind.as_str() {
            "draw" if draws < MAX_RULES => {
                core.register_svc_handler(DRAW_CATEGORY + draws, handle_draw, &context)?;
                let stub = core.make_svc_stub(DRAW_CATEGORY + draws, 0u32)?;
                let range: Vec<u32> = own.text("scan").map(|v| v.split('-').filter_map(number).collect()).unwrap_or_default();
                let skip = own.list("skip");
                let mut patched = 0;
                if let [start, end] = range[..] {
                    let mut address = start;
                    while address < end && end - address >= 4 {
                        let value: u32 = read_generic(core, address)?;
                        if value == function && !skip.contains(&address) {
                            core.write_bytes(address, &stub.to_le_bytes())?;
                            patched += 1;
                        }
                        address += 4;
                    }
                }
                tracing::info!("GAMETEXT profile [draw] {function:#x}: {patched} literals");
                draws += 1;
            }
            "dialog" if dialogs < MAX_RULES => {
                core.register_svc_handler(DIALOG_CATEGORY + dialogs, handle_dialog, &context)?;
                let stub = core.make_svc_stub(DIALOG_CATEGORY + dialogs, 0u32)?;
                let mut patched = 0;
                for literal in own.list("callers") {
                    let value: u32 = read_generic(core, literal)?;
                    if value == function {
                        core.write_bytes(literal, &stub.to_le_bytes())?;
                        patched += 1;
                    }
                }
                tracing::info!("GAMETEXT profile [dialog] {function:#x}: {patched} literals");
                dialogs += 1;
            }
            "line" if lines < MAX_RULES => {
                let Some(call_site) = own.get("call_site") else { continue };
                core.register_svc_handler(LINE_CATEGORY + lines, handle_line, &context)?;
                // svc #n; nop（替换一条 4 字节的 Thumb bl）
                core.write_bytes(call_site, &[(LINE_CATEGORY + lines) as u8, 0xdf, 0xc0, 0x46])?;
                tracing::info!("GAMETEXT profile [line] {call_site:#x}");
                lines += 1;
            }
            kind => tracing::warn!("GAMETEXT profile: 不认识的段 [{kind}]"),
        }
    }
    Ok(())
}

/// 读游戏字符串。encoding = cp949（默认）或 utf16
fn read_text(core: &ArmCore, address: u32, utf16: bool) -> Result<(String, u32)> {
    if utf16 {
        let mut units = Vec::new();
        for i in 0..1024 {
            let mut unit = [0; 2];
            core.read_bytes(address + i * 2, &mut unit)?;
            if unit == [0, 0] {
                break;
            }
            units.push(u16::from_le_bytes(unit));
        }
        Ok((String::from_utf16_lossy(&units), units.len() as u32))
    } else {
        let mut bytes = Vec::new();
        for i in 0..1024 {
            let mut byte = [0; 1];
            core.read_bytes(address + i, &mut byte)?;
            if byte[0] == 0 {
                break;
            }
            bytes.push(byte[0]);
        }
        // 按字节推进的打字机会把韩文切掉半个字：去掉末尾解不出来的部分
        let text = EUC_KR.decode(&bytes).0.trim_end_matches('\u{fffd}').into();
        Ok((text, bytes.len() as u32))
    }
}

fn is_utf16(rule: &Section) -> bool {
    rule.text("encoding") == Some("utf16")
}

/// 打字机：同一坐标上文字停住多久才算打完
const SETTLE_MS: u64 = 250;
/// 每个画字坐标上最近一次的原文和它出现的时间
static TYPING: Mutex<BTreeMap<(i32, i32), (String, u64, bool)>> = Mutex::new(BTreeMap::new());

/// 这段文字是不是还在逐字打出。刚换的内容要停住 [`SETTLE_MS`] 才显示；
/// `known`（整句正好有译文）且不是在上一段后面接着长出来的，立刻显示
fn still_typing(position: (i32, i32), text: &str, now: u64, known: bool) -> bool {
    let mut seen = TYPING.lock();
    if seen.len() > 512 {
        seen.clear();
    }
    let entry = seen.entry(position).or_insert_with(|| (String::new(), 0, false));
    if entry.0 != text {
        let growing = !entry.0.is_empty() && text.starts_with(entry.0.as_str());
        *entry = (text.into(), now, !known || growing);
    } else if entry.2 && now.saturating_sub(entry.1) >= SETTLE_MS {
        entry.2 = false;
    }
    entry.2
}

fn lookup(text: &str) -> Option<(String, Font)> {
    if text.is_empty() || !GAME_TEXT_ENABLED.load(Ordering::Relaxed) {
        return None;
    }
    let found = hook_translation(text);
    if LOGGED.fetch_add(1, Ordering::Relaxed) < 200 {
        tracing::info!("GAMETEXT profile hit={} text={text}", found.is_some());
    }
    match found {
        Some((translated, Some(font))) => Some((translated, font)),
        _ => None,
    }
}

fn color(rgb: u32) -> Color {
    Color {
        a: 0xff,
        r: (rgb >> 16) as u8,
        g: (rgb >> 8) as u8,
        b: rgb as u8,
    }
}

/// 全局段里的屏幕描述：返回（宽, 高, 后备缓冲）
fn screen(core: &ArmCore, global: &Section, context: u32) -> Result<Option<(i32, i32, u32)>> {
    let base = global.or("screen", 0);
    if base == 0 {
        return Ok(None);
    }
    let width: i32 = read_generic(core, base + global.or("screen_width", 8))?;
    let height: i32 = read_generic(core, base + global.or("screen_height", 0xc))?;
    let buffers = global.list("screen_buffers");
    let mut index = 0;
    if let Some(flag) = global.get("buffer_flag") {
        let mut byte = [0; 1];
        core.read_bytes(context + flag, &mut byte)?;
        index = (byte[0] == 1) as usize;
    }
    let Some(&offset) = buffers.get(index).or_else(|| buffers.first()) else { return Ok(None) };
    let buffer: u32 = read_generic(core, base + offset)?;
    let valid = (1..=1024).contains(&width) && (1..=1024).contains(&height) && buffer != 0;
    Ok(valid.then_some((width, height, buffer)))
}

struct Jump(u32);

impl ResultWriter<Jump> for Jump {
    fn write(self, core: &mut ArmCore, _: u32) -> Result<()> {
        core.set_next_pc(self.0)
    }
}

async fn handle_draw(core: &mut ArmCore, context: &mut Context, _: SvcId) -> Result<Jump> {
    EmulatedFunction::call(&draw_text, core, context).await
}

async fn draw_text(core: &mut ArmCore, (system, jvm, rule): &mut Context, _: u32, _: u32) -> Result<Jump> {
    let (_, lr) = core.read_pc_lr()?;
    let own = &rule.own;
    let original_function = Jump(own.or("function", 0));
    let address = core.read_param(own.or("text_param", 1) as usize)?;
    if address == 0 {
        return Ok(original_function);
    }
    let (original, _) = read_text(core, address, is_utf16(own))?;
    let found = lookup(&original);
    // typewriter = 1：这个函数每帧画一次“目前打出来的部分”。打完之前什么都不画，免得闪韩文和半句译文
    if own.or("typewriter", 0) == 1
        && GAME_TEXT_ENABLED.load(Ordering::Relaxed)
        && original.chars().any(|c| ('가'..='힣').contains(&c))
    {
        let position = (
            core.read_param(own.or("x_param", 2) as usize)? as i32,
            core.read_param(own.or("y_param", 3) as usize)? as i32,
        );
        if still_typing(position, &original, system.platform().now().raw(), found.is_some()) {
            return Ok(Jump(lr));
        }
    }
    let Some((translated, font)) = found else {
        return Ok(original_function);
    };
    let translated = strip_color_controls(&translated);

    let ctx = core.read_param(own.or("context_param", 0) as usize)?;
    let Some((width, _, buffer)) = screen(core, &rule.global, ctx)? else {
        tracing::warn!("GAMETEXT profile: screen 设置不对");
        return Ok(original_function);
    };
    let x = core.read_param(own.or("x_param", 2) as usize)? as i32;
    let y = core.read_param(own.or("y_param", 3) as usize)? as i32;
    let flags = match own.get("align_param") {
        Some(i) => core.read_param(i as usize)?,
        None => 0,
    };
    // color_params = R, G, B 三个参数的序号；color_param = 单个 0xRRGGBB 参数
    let channels = <[u32; 3]>::try_from(own.list("color_params"));
    // color565 = 游戏存当前颜色（RGB565）的内存地址，优先于其它颜色设置
    let rgb = match (channels, own.get("color_param")) {
        _ if own.get("color565").is_some() => {
            let v = read_generic::<u32, _>(core, own.or("color565", 0))? & 0xffff;
            let (r, g, b) = (v >> 11, (v >> 5) & 0x3f, v & 0x1f);
            (((r << 3) | (r >> 2)) << 16) | (((g << 2) | (g >> 4)) << 8) | (b << 3) | (b >> 2)
        }
        (Ok([r, g, b]), _) => {
            let mut channel = |i: u32| core.read_param(i as usize).map(|v| v & 0xff);
            (channel(r)? << 16) | (channel(g)? << 8) | channel(b)?
        }
        (_, Some(i)) => core.read_param(i as usize)?,
        // color_globals = 游戏存当前颜色 R, G, B 的三个内存地址
        _ => match <[u32; 3]>::try_from(own.list("color_globals")) {
            Ok([r, g, b]) => {
                let channel = |a: u32| read_generic::<u32, _>(core, a).map(|v| v & 0xff);
                (channel(r)? << 16) | (channel(g)? << 8) | channel(b)?
            }
            Err(_) => own.or("color", 0xffffff),
        },
    };

    let mut size = rule.global.or("font_size", 11) as f32;
    let mut text_width = string_width(&font, &translated, size);
    // 原文大约占的宽度（韩文 11、半角 6 像素）：译文超出时缩小字号；短句至少给 120 像素
    let original_width: u32 = original.chars().map(|c| if c.is_ascii() { 6 } else { 11 }).sum();
    let limit = (original_width.max(120) as f32).min(width as f32);
    // width_param：原函数会按这个宽度折行，译文也照样折行而不是缩小字号
    let wrap_width = match own.get("width_param") {
        Some(i) => core.read_param(i as usize)? as i32,
        None => 0,
    };
    // 框内文字（有 center_param 的规则）只超出框宽一点时缩小字号，避免折出一两个孤字
    if own.get("center_param").is_some() && (24..=width).contains(&wrap_width) {
        let longest = translated.split('\n').map(|l| string_width(&font, l, size)).fold(0.0, f32::max);
        // 短标签（`[前置技能]`）折开会从词中间断开，允许缩得更多一点；长句照旧折行
        let label = translated.chars().count() <= 8 && !translated.contains([' ', '\n']);
        let reach = if label { 1.5 } else { 1.3 };
        if longest > wrap_width as f32 && longest <= wrap_width as f32 * reach {
            size = (size * wrap_width as f32 / longest * 0.98).max(8.0);
        }
    }
    // rows_param / start_param：分页对话框（一页几行、从原文第几行画起）。要和 width_param 一起用
    let paged = match (own.get("rows_param"), own.get("start_param")) {
        (Some(rows), Some(start)) => Some((
            (core.read_param(rows as usize)? as i32).clamp(1, 40) as usize,
            (core.read_param(start as usize)? as i32).clamp(0, 10_000) as usize,
        )),
        _ => None,
    };
    // 原文开头的换行是版面的一部分（任务框靠它把首行让出标题栏），查译文时会被裁掉，这里补回来
    let translated = if (24..=width).contains(&wrap_width) {
        keep_leading_newlines(&original, translated)
    } else {
        translated
    };
    let lines = if (24..=width).contains(&wrap_width) {
        let mut lines = wrap(&font, &translated, wrap_width as f32, size);
        if let Some((rows, start)) = paged {
            let pages = original_rows(&original, wrap_width).div_ceil(rows).max(1);
            while lines.len() > pages * rows && size > 8.0 {
                size -= 1.0;
                lines = wrap(&font, &translated, wrap_width as f32, size);
            }
            lines = page_of(lines, rows, start / rows, pages);
        }
        text_width = lines.iter().map(|l| string_width(&font, l, size)).fold(0.0, f32::max);
        lines
    } else if text_width > limit {
        size = (size * limit / text_width).max(8.0);
        text_width = string_width(&font, &translated, size);
        alloc::vec![translated]
    } else {
        alloc::vec![translated]
    };
    // center_param：这个参数等于 1 时，原函数在 [x, x + width_param] 里逐行居中
    let center_in_box = match own.get("center_param") {
        Some(i) => (24..=width).contains(&wrap_width) && core.read_param(i as usize)? == 1,
        None => false,
    };
    let text_width = text_width as i32;
    let has = |key: &str| flags & own.or(key, 0) != 0;
    let mut left = x;
    if has("align_center") {
        left -= text_width / 2;
    } else if has("align_right") {
        left -= text_width;
    }
    left = left.min(width - text_width).max(0);
    let mut top = y;
    if has("align_vcenter") {
        top -= size as i32 / 2;
    } else if has("align_bottom") {
        top -= size as i32;
    }

    // origin_x_globals / origin_y_globals = 游戏画字时额外加在坐标上的偏移（各地址里的值相加）。
    // 边界限制按游戏自己的坐标算完之后再平移
    let offset = |key: &str| -> Result<i32> {
        let mut sum = 0i32;
        for address in own.list(key) {
            sum = sum.wrapping_add(read_generic::<i32, _>(core, address)?);
        }
        Ok(sum)
    };
    let shift_x = offset("origin_x_globals")?;
    left += shift_x;
    top += offset("origin_y_globals")?;

    let mut wipic = LgtWIPICContext::new(core.clone(), system.clone(), jvm.clone());
    let mut line_height = own.or("line_height", size as u32 + 3) as i32;
    if let Some(i) = own.get("line_height_param") {
        let value = core.read_param(i as usize)? as i32;
        if (8..=64).contains(&value) {
            line_height = value;
        }
    }
    for (i, line) in lines.into_iter().enumerate() {
        let left = if center_in_box {
            (x + (wrap_width - string_width(&font, &line, size) as i32) / 2).max(0) + shift_x
        } else {
            left
        };
        let line_top = top + i as i32 * line_height;
        let drawn = draw_replacement_at(&mut wipic, WIPICIndirectPtr(buffer), font.clone(), line, left, line_top, color(rgb), size).await;
        if let Err(error) = drawn {
            // 每帧都会走到这里，只记一次
            static WARNED: AtomicU32 = AtomicU32::new(0);
            if WARNED.fetch_add(1, Ordering::Relaxed) == 0 {
                tracing::warn!("GAMETEXT profile: 画不到 screen_buffers 指向的缓冲区，改画原文：{error}");
            }
            return Ok(original_function);
        }
    }

    Ok(Jump(lr))
}

async fn handle_dialog(core: &mut ArmCore, context: &mut Context, _: SvcId) -> Result<Jump> {
    EmulatedFunction::call(&draw_dialog, core, context).await
}

/// 去掉控制码（换行码、颜色码＋1 位数字），返回（纯文本, 第一个颜色编号）
fn strip_codes(text: &str, newline: &str, color_code: &str) -> (String, Option<u32>) {
    let mut out = String::new();
    let mut first = None;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if !newline.is_empty() && rest.starts_with(newline) {
            rest = &rest[newline.len()..];
            if !out.ends_with(' ') {
                out.push(' ');
            }
        } else if !color_code.is_empty() && rest.starts_with(color_code) {
            let mut tail = rest[color_code.len()..].chars();
            first = first.or(tail.next().and_then(|d| d.to_digit(10)));
            rest = tail.as_str();
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    (String::from(out.trim()), first)
}

/// 按对话框宽度折行。行尾放不下的标点留在本行
/// 去掉译文里的颜色控制码（\x0c + 6 位十六进制、\x08）：整句用一种颜色画，不能把它们画出来
fn strip_color_controls(text: &str) -> String {
    let mut out = String::new();
    let mut skip = 0;
    for c in text.chars() {
        if skip > 0 && c.is_ascii_hexdigit() {
            skip -= 1;
            continue;
        }
        skip = 0;
        match c {
            '\x0c' => skip = 6,
            '\x08' => {}
            _ => out.push(c),
        }
    }
    out
}

/// 让译文开头的换行数和原文一致（原文开头可能夹着颜色控制码）
fn keep_leading_newlines(original: &str, translated: String) -> String {
    let wanted = strip_color_controls(original).chars().take_while(|&c| c == '\n').count();
    let have = translated.chars().take_while(|&c| c == '\n').count();
    let mut out = "\n".repeat(wanted.saturating_sub(have));
    out.push_str(&translated);
    out
}

/// 原文在 width 像素里大约占几行。字宽故意取小一点：页数估多了，译文末尾会永远翻不到
fn original_rows(text: &str, width: i32) -> usize {
    text.split('\n')
        .map(|l| {
            let w: i32 = l.chars().map(|c| if c.is_ascii() { 5 } else { 11 }).sum();
            (w as usize).div_ceil(width.max(1) as usize).max(1)
        })
        .sum()
}

/// 把折好行的译文摊到原文的 `pages` 页里，取第 `page` 页。
/// 最后一页收下剩余的全部行；原文页数比译文多时重复最后一段，不出现空白页
fn page_of(mut lines: Vec<String>, rows: usize, page: usize, pages: usize) -> Vec<String> {
    if lines.is_empty() {
        return lines;
    }
    let per_page = lines.len().div_ceil(pages.max(1)).clamp(1, rows.max(1));
    let last = (lines.len() - 1) / per_page;
    // 游戏翻到了估计之外的页：按最后一页处理
    let page = page.min(pages.saturating_sub(1));
    let from = page.min(last) * per_page;
    let mut rest = lines.split_off(from);
    if page + 1 < pages {
        rest.truncate(per_page);
    }
    rest
}

fn wrap(font: &Font, text: &str, width: f32, size: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for c in text.chars() {
        if c == '\n' {
            lines.push(core::mem::take(&mut line));
            continue;
        }
        line.push(c);
        if string_width(font, &line, size) > width && line.chars().count() > 1 && !"，。！？、：；）”’…,.!?)".contains(c) {
            line.pop();
            lines.push(core::mem::take(&mut line));
            if c != ' ' {
                line.push(c);
            }
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

async fn draw_dialog(core: &mut ArmCore, (system, jvm, rule): &mut Context, state: u32, _: u32) -> Result<Jump> {
    let (_, lr) = core.read_pc_lr()?;
    let own = &rule.own;
    let original_function = Jump(own.or("function", 0));
    let address = core.read_param(own.or("text_param", 1) as usize)?;
    if address == 0 {
        return Ok(original_function);
    }
    let (raw, _) = read_text(core, address, is_utf16(own))?;
    let (original, code) = strip_codes(&raw, own.text("newline_code").unwrap_or(""), own.text("color_code").unwrap_or(""));
    let Some((translated, font)) = lookup(&original) else {
        return Ok(original_function);
    };

    let short = |v: u32| v as u16 as i16 as i32;
    let x = short(core.read_param(own.or("x_param", 2) as usize)?);
    let y = short(core.read_param(own.or("y_param", 3) as usize)?);
    let width = short(core.read_param(own.or("width_param", 4) as usize)?);
    let line_height = short(core.read_param(own.or("line_height_param", 5) as usize)?).clamp(10, 40);
    let Some((_, _, buffer)) = screen(core, &rule.global, own.or("context", 0))? else {
        return Ok(original_function);
    };
    if width < 24 {
        return Ok(original_function);
    }

    let palette: Vec<u32> = own
        .text("colors")
        .map(|v| v.split(',').filter_map(|c| u32::from_str_radix(c.trim(), 16).ok()).collect())
        .unwrap_or_default();
    let rgb = match code.and_then(|c| palette.get(c as usize)) {
        Some(&c) => c,
        None => match own.get("state_color") {
            Some(offset) => read_generic(core, state + offset)?,
            None => 0xffffff,
        },
    };

    // 游戏原来这一页占几行就尽量压在几行里（最少 3 行），放不下再缩字号
    let rows = (original.chars().map(|c| if c.is_ascii() { 6 } else { 12 }).sum::<i32>() / width + 1).max(3) as usize;
    let mut size = rule.global.or("font_size", 11) as f32;
    let mut lines = wrap(&font, &translated, width as f32, size);
    while lines.len() > rows && size > 8.0 {
        size -= 1.0;
        lines = wrap(&font, &translated, width as f32, size);
    }

    let mut wipic = LgtWIPICContext::new(core.clone(), system.clone(), jvm.clone());
    let count = lines.len();
    let last_width = lines.last().map_or(0, |l| string_width(&font, l, size) as i32);
    for (i, line) in lines.into_iter().enumerate() {
        let top = y + i as i32 * line_height;
        draw_replacement_at(&mut wipic, WIPICIndirectPtr(buffer), font.clone(), line, x, top, color(rgb), size).await?;
    }

    // 和原函数画完整句时一样：置“打字完成”标志、记下光标停在哪
    if let Some(offset) = own.get("done_flag") {
        core.write_bytes(state + offset, &[1])?;
    }
    if let Some(offset) = own.get("cursor_row") {
        core.write_bytes(state + offset, &(count.saturating_sub(1).min(2) as u16).to_le_bytes())?;
    }
    if let Some(offset) = own.get("cursor_column") {
        let column = (last_width.min(width) / own.or("column_width", 6).max(1) as i32) as u16;
        core.write_bytes(state + offset, &column.to_le_bytes())?;
    }

    Ok(Jump(lr))
}

struct Return {
    value: u32,
    next: u32,
}

impl ResultWriter<Return> for Return {
    fn write(self, core: &mut ArmCore, _: u32) -> Result<()> {
        core.write_return_value(&[self.value])?;
        core.set_next_pc(self.next | 1)
    }
}

// 返回值必须是 Return：若返回 ()，框架会把 PC 改回旧的 LR
async fn handle_line(core: &mut ArmCore, context: &mut Context, _: SvcId) -> Result<Return> {
    EmulatedFunction::call(&draw_line, core, context).await
}

/// 去掉颜色控制码（前缀＋1 个字符）和换行
fn plain(text: &str, color_prefix: Option<char>) -> Vec<char> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if Some(c) == color_prefix {
            chars.next();
        } else if c != '\n' && c != '\r' {
            out.push(c);
        }
    }
    out
}

/// 每句话的换行进度：原文里每一行的起点 -> 译文里对应的起点
static ROWS: Mutex<(String, BTreeMap<u32, usize>)> = Mutex::new((String::new(), BTreeMap::new()));

/// 原文从 `start` 画到 `next` 的这一行，应该显示译文的哪一段
#[allow(clippy::too_many_arguments)]
fn next_row(original: &str, chars: &[char], font: &Font, start: u32, next: u32, last: bool, width: f32, size: f32) -> String {
    let mut rows = ROWS.lock();
    if rows.0 != original {
        rows.0 = original.into();
        rows.1.clear();
    }
    let from = if start == 0 { 0 } else { rows.1.get(&start).copied().unwrap_or(chars.len()) };
    let mut to = from;
    let mut row = String::new();
    while to < chars.len() {
        row.push(chars[to]);
        let punctuation = "，。！？、：；…”）》".contains(chars[to]);
        if !last && !punctuation && string_width(font, &row, size) > width {
            row.pop();
            break;
        }
        to += 1;
    }
    rows.1.insert(next, to);
    row
}

/// 原函数参数固定为 (text, end, start, x, y, width)，返回下一行起点
async fn draw_line(core: &mut ArmCore, (system, jvm, rule): &mut Context, text: u32, end: u32) -> Result<Return> {
    let (next, _) = core.read_pc_lr()?;
    let own = &rule.own;
    let function = own.or("function", 0) | 1;
    let start = core.read_param(2)?;
    let x = core.read_param(3)?;
    let y = core.read_param(4)?;
    let width = core.read_param(5)?;

    let (original, length) = read_text(core, text, is_utf16(own))?;
    let found = lookup(&original);

    // 有译文时原函数画到屏幕外（保留游戏自己的换行/翻页进度）
    let offscreen = own.or("offscreen", 2000);
    let draw_y = if found.is_some() { y.wrapping_add(offscreen) } else { y };
    let value: u32 = core.run_function(function, &[text, end, start, x, draw_y, width]).await?;

    if let Some((translated, font)) = found {
        let size = rule.global.or("font_size", 11) as f32;
        let chars = plain(&translated, own.text("color_prefix").and_then(|s| s.chars().next()));
        let row = next_row(&original, &chars, &font, start, value, value >= length, width as f32, size);
        if !row.is_empty() {
            let origin_x: i32 = read_generic(core, own.or("origin_x", 0))?;
            let origin_y: i32 = read_generic(core, own.or("origin_y", 0))?;
            let framebuffer: u32 = read_generic(core, own.or("framebuffer", 0))?;
            let mut wipic = LgtWIPICContext::new(core.clone(), system.clone(), jvm.clone());
            draw_replacement_row(
                &mut wipic,
                WIPICIndirectPtr(framebuffer),
                own.or("graphics_context", 0),
                Some(font),
                row,
                origin_x + x as i32,
                origin_y + y as i32,
                width as i32,
            )
            .await?;
        }
    }

    Ok(Return { value, next })
}

#[cfg(test)]
mod tests {
    use alloc::{string::String, vec::Vec};

    use super::{original_rows, page_of};

    fn lines(n: usize) -> Vec<String> {
        (0..n).map(|i| alloc::format!("{i}")).collect()
    }

    #[test]
    fn single_page_keeps_everything() {
        assert_eq!(page_of(lines(3), 10, 0, 1), lines(3));
        assert_eq!(page_of(lines(14), 10, 0, 1), lines(14));
    }

    #[test]
    fn split_evenly_and_never_blank() {
        assert_eq!(page_of(lines(5), 3, 0, 2), ["0", "1", "2"]);
        assert_eq!(page_of(lines(5), 3, 1, 2), ["3", "4"]);
        // 译文很短、原文两页：第二页重复，不留空框
        assert_eq!(page_of(lines(1), 3, 1, 2), ["0"]);
        // 游戏翻到了估计之外的页
        assert_eq!(page_of(lines(5), 3, 7, 2), ["3", "4"]);
    }

    #[test]
    fn every_line_is_reachable() {
        for total in 1..40 {
            for pages in 1..6 {
                let mut seen: Vec<String> = (0..pages).flat_map(|p| page_of(lines(total), 4, p, pages)).collect();
                // 原文页数多于译文时会重复最后一段（不相邻），所以按“第一次出现”去重
                let mut first = Vec::new();
                seen.retain(|l| !first.contains(l) && { first.push(l.clone()); true });
                assert_eq!(seen, lines(total), "total={total} pages={pages}");
            }
        }
    }

    #[test]
    fn row_estimate() {
        assert_eq!(original_rows("가나다라", 44), 1);
        assert_eq!(original_rows("가나다라마", 44), 2);
        assert_eq!(original_rows("가\n\n나", 44), 3);
    }
}

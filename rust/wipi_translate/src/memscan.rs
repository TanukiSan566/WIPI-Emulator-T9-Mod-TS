//! 游戏运行时扫描内存里的韩文，补全「导出原文」。
//!
//! 游戏包里的文案经常是压缩/加密/自定义打包的，静态扫描读不到；但游戏要显示它就必须先把它解出来放进内存。
//! 所以玩游戏时每隔几秒把游戏内存扫一遍（ARM 内核的游戏扫内存；Java 虚拟机的游戏扫堆里的 char 数组），
//! 新发现的字符串追加进 `translate/scan.txt`（每行一句，换行写成 `\n`，不重复）。「导出原文」会把它并进编号里。
//! 没显示过的文案只要游戏已经把它载入内存（多数游戏开局或进入场景时就整表载入），也就扫得到。

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use wie_backend::{GuestMemory, HeapSlot, JavaHeap};

use crate::{
    cache::cache_dir,
    record::{escape, unescape},
    scan::{self, is_hangul, looks_like_text},
};

pub const SCAN_FILE: &str = "scan.txt";

pub fn scan_path(data_dir: &Path) -> PathBuf {
    cache_dir(data_dir).join(SCAN_FILE)
}

/// `scan.txt` 里的全部字符串（按发现顺序）
pub fn read_scan(data_dir: &Path) -> Vec<String> {
    // 旧版本写进去的文件名残留在这里一并去掉
    fs::read_to_string(scan_path(data_dir)).map(|t| t.lines().filter_map(|l| clean(&unescape(l))).collect()).unwrap_or_default()
}

/// 去掉文件名残留；剩下的已经没有韩文就整条不要
fn clean(s: &str) -> Option<String> {
    let t = scan::trim_stray_tail(scan::strip_file_residue(s));
    t.chars().any(is_hangul).then(|| t.to_string())
}

struct State {
    generation: u64,
    path: PathBuf,
    seen: HashSet<String>,
    file: Option<File>,
    /// 上次扫过的内存块的指纹：没变化的块不再扫
    range_hash: HashMap<(u32, u32), u64>,
    buf: Vec<u8>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// 一局开始时调用
pub fn begin(data_dir: &Path) {
    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    let path = scan_path(data_dir);
    let _ = fs::create_dir_all(path.parent().unwrap());
    let seen = read_scan(data_dir).into_iter().collect();
    *STATE.lock().unwrap() = Some(State { generation, path, seen, file: None, range_hash: HashMap::new(), buf: Vec::new() });
}

/// 一局结束时调用
pub fn end() {
    GENERATION.fetch_add(1, Ordering::SeqCst);
    *STATE.lock().unwrap() = None;
}

pub fn active() -> bool {
    STATE.lock().unwrap().is_some()
}

/// 扫描期间不占着全局锁（扫一遍要几十毫秒，`end()` 不该等它）：把状态取出来，扫完再放回——除非这期间一局已经结束。
fn with_state(job: impl FnOnce(&mut State) -> Vec<String>) -> usize {
    let Some(mut st) = STATE.lock().unwrap().take() else { return 0 };
    let found = job(&mut st);
    let added = commit(&mut st, found);
    let mut guard = STATE.lock().unwrap();
    if guard.is_none() && st.generation == GENERATION.load(Ordering::SeqCst) {
        *guard = Some(st);
    }
    added
}

fn commit(st: &mut State, found: Vec<String>) -> usize {
    let mut added = 0;
    for s in found {
        let Some(s) = clean(&s) else { continue };
        if st.seen.contains(&s) {
            continue;
        }
        if st.file.is_none() {
            st.file = OpenOptions::new().create(true).append(true).open(&st.path).ok();
        }
        let Some(f) = st.file.as_mut() else { break };
        if writeln!(f, "{}", escape(&s)).is_ok() {
            st.seen.insert(s);
            added += 1;
        }
    }
    if let Some(f) = st.file.as_mut() {
        let _ = f.flush();
    }
    added
}

fn fingerprint(buf: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for chunk in buf.chunks(8) {
        let mut w = [0u8; 8];
        w[..chunk.len()].copy_from_slice(chunk);
        h = (h ^ u64::from_le_bytes(w)).wrapping_mul(0x0100_0000_01b3).rotate_left(5);
    }
    h
}

/// ARM 内核游戏（KTF/LGT）：扫游戏自己的数据（载入的映像和它申请的堆块）。返回新增条数。
pub fn scan_guest(memory: &mut dyn GuestMemory) -> usize {
    with_state(|st| {
        let Ok(ranges) = memory.data_ranges() else { return Vec::new() };
        if st.range_hash.len() > 20_000 {
            st.range_hash.clear();
        }
        let mut found = Vec::new();
        let mut total = 0usize;
        for range in ranges {
            let len = range.end.saturating_sub(range.start) as usize;
            if len < 4 || len > (48 << 20) || total + len > (96 << 20) {
                continue;
            }
            st.buf.clear();
            st.buf.resize(len, 0);
            let Ok(n) = memory.read_bytes(range.start, &mut st.buf) else { continue };
            st.buf.truncate(n);
            total += len;
            let h = fingerprint(&st.buf);
            if st.range_hash.insert((range.start, range.end), h) == Some(h) {
                continue;
            }
            scan::scan_memory(&st.buf, &mut found);
        }
        found
    })
}

/// Java 虚拟机游戏（SK-VM/J2ME）：堆里的 char 数组按下标连起来就是字符串。
pub fn scan_java(heap: &dyn JavaHeap) -> usize {
    with_state(|_| {
        let mut objects: HashMap<usize, Vec<(u32, u16)>> = HashMap::new();
        let mut count = 0usize;
        let _ = heap.visit_integers(&mut |slot, descriptor, value| {
            if descriptor != b'C' || count >= 4_000_000 {
                return;
            }
            if let HeapSlot::Object { identity, index } = slot {
                objects.entry(identity).or_default().push((index, value as u16));
                count += 1;
            }
        });
        let mut found = Vec::new();
        for chars in objects.values_mut() {
            if chars.len() < 2 && chars.first().is_none_or(|c| !is_hangul(char::from_u32(u32::from(c.1)).unwrap_or(' '))) {
                continue;
            }
            chars.sort_unstable();
            found.extend(java_runs(chars.iter().map(|c| c.1)));
        }
        found
    })
}

/// 一个 char 数组里的字符串：遇到 0 或不是文字的字符就断开。整个数组都是文字时，单字（`예`）也算。
fn java_runs(units: impl Iterator<Item = u16>) -> Vec<String> {
    let mut out = Vec::new();
    let mut text = String::new();
    let mut hangul = 0usize;
    let mut total = 0usize;
    let mut runs = 0usize;
    let flush = |text: &mut String, hangul: &mut usize, out: &mut Vec<String>, whole: bool| {
        let t = text.trim();
        if (*hangul >= 2 || (*hangul == 1 && whole && t.chars().count() <= 40)) && looks_like_text(t) {
            out.push(t.to_string());
        }
        text.clear();
        *hangul = 0;
    };
    for u in units {
        total += 1;
        let c = char::from_u32(u32::from(u)).unwrap_or('\u{0}');
        if is_hangul(c) || (0x20..0x7f).contains(&u32::from(u)) || c == '\n' {
            text.push(c);
            if is_hangul(c) {
                hangul += 1;
            }
        } else {
            flush(&mut text, &mut hangul, &mut out, false);
            runs += 1;
        }
    }
    flush(&mut text, &mut hangul, &mut out, runs == 0 && total > 0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use encoding_rs::EUC_KR;
    use wie_backend::{GuestMemory, HeapSlot, JavaHeap};
    use wie_util::{ByteRead, ByteWrite, Result};

    struct Ram(Vec<u8>, Vec<std::ops::Range<u32>>);
    impl ByteRead for Ram {
        fn read_bytes(&self, address: u32, result: &mut [u8]) -> Result<usize> {
            let a = address as usize;
            let n = result.len().min(self.0.len().saturating_sub(a));
            result[..n].copy_from_slice(&self.0[a..a + n]);
            Ok(n)
        }
    }
    impl ByteWrite for Ram {
        fn write_bytes(&mut self, _: u32, _: &[u8]) -> Result<()> {
            Ok(())
        }
    }
    impl GuestMemory for Ram {
        fn data_ranges(&self) -> Result<Vec<std::ops::Range<u32>>> {
            Ok(self.1.clone())
        }
    }

    struct Heap(Vec<(usize, Vec<u16>)>);
    impl JavaHeap for Heap {
        fn visit_integers(&self, visit: &mut dyn FnMut(HeapSlot, u8, i64)) -> Result<()> {
            for (identity, units) in &self.0 {
                for (i, u) in units.iter().enumerate() {
                    visit(HeapSlot::Object { identity: *identity, index: i as u32 }, b'C', i64::from(*u));
                }
            }
            Ok(())
        }
        fn get_integers(&self, slots: &[HeapSlot]) -> Result<Vec<Option<i64>>> {
            Ok(vec![None; slots.len()])
        }
        fn put_integer(&self, _: &HeapSlot, _: i64) -> Result<bool> {
            Ok(false)
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wipi_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn guest_memory_scan_collects_new_strings_once() {
        let dir = temp("memscan");
        begin(&dir);
        let mut data = vec![0u8; 16];
        for s in ["도움말 화면입니다 확인", "KOIN이 부족합니다."] {
            data.extend(EUC_KR.encode(s).0.iter());
            data.push(0);
        }
        let len = data.len() as u32;
        let mut ram = Ram(data, vec![0..len]);
        assert_eq!(scan_guest(&mut ram), 2);
        // 内容没变：不再扫，也不重复写
        assert_eq!(scan_guest(&mut ram), 0);
        // 内容变了：只追加新的
        ram.0.extend(EUC_KR.encode("새로 나타난 문장입니다").0.iter());
        ram.0.push(0);
        ram.1 = vec![0..ram.0.len() as u32];
        assert_eq!(scan_guest(&mut ram), 1);
        end();
        assert_eq!(read_scan(&dir), vec!["도움말 화면입니다 확인".to_string(), "KOIN이 부족합니다.".to_string(), "새로 나타난 문장입니다".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn java_char_arrays_become_strings() {
        let dir = temp("jscan");
        begin(&dir);
        let enc = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let mut buf = enc("게임 시작");
        buf.extend([0, 0, 0]); // StringBuffer 的空余
        let heap = Heap(vec![(1, buf), (2, enc("예")), (3, enc("abc")), (4, vec![0x41, 0xac00, 0x01, 0x43, 0x44])]);
        assert_eq!(scan_java(&heap), 2);
        end();
        let mut got = read_scan(&dir);
        got.sort();
        assert_eq!(got, vec!["게임 시작".to_string(), "예".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_written_when_no_game_is_running() {
        end();
        let mut ram = Ram(vec![0; 8], vec![0..8]);
        assert_eq!(scan_guest(&mut ram), 0);
        assert!(!active());
    }
}

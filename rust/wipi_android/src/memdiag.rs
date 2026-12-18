//! 内存诊断：同一个进程会连续玩很多局游戏（日志里两次 SIGABRT 崩溃时进程 RSS 已经 0.7～1.1 GB），
//! 每局开始/结束时把进程内存写进日志，下次出问题能看到是哪一局之后涨起来的；
//! 结束后再让分配器（Android 的 Scudo）把空闲页还给系统，避免上一局的内存压到下一局。

/// `VmRSS=…MB VmHWM=…MB threads=…`；读不到就返回空串
pub fn line() -> String {
    let Ok(text) = std::fs::read_to_string("/proc/self/status") else {
        return String::new();
    };
    parse_status(&text)
}

fn parse_status(text: &str) -> String {
    let field = |name: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(name))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
    };
    let rss = field("VmRSS:").map(|kb| kb / 1024);
    let hwm = field("VmHWM:").map(|kb| kb / 1024);
    let threads = field("Threads:");
    match (rss, hwm, threads) {
        (Some(r), Some(h), Some(t)) => format!("VmRSS={r}MB VmHWM={h}MB threads={t}"),
        _ => String::new(),
    }
}

/// 把分配器里的空闲内存还给系统（bionic 的 `mallopt(M_PURGE)`，API 34 起还有 `M_PURGE_ALL`）。
/// 用 dlsym 找函数：找不到或参数不被支持时什么都不做。
#[cfg(target_os = "android")]
pub fn purge() {
    use std::ffi::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }
    const M_PURGE: c_int = -101;
    const M_PURGE_ALL: c_int = -104;
    unsafe {
        let f = dlsym(std::ptr::null_mut(), c"mallopt".as_ptr());
        if f.is_null() {
            return;
        }
        let mallopt: unsafe extern "C" fn(c_int, c_int) -> c_int = std::mem::transmute(f);
        mallopt(M_PURGE, 0);
        mallopt(M_PURGE_ALL, 0);
    }
}

#[cfg(not(target_os = "android"))]
pub fn purge() {}

#[cfg(test)]
mod tests {
    use super::parse_status;

    #[test]
    fn parses_proc_status() {
        let s = "Name:\twipi\nVmHWM:\t 1123936 kB\nVmRSS:\t  681356 kB\nThreads:\t42\n";
        assert_eq!(parse_status(s), "VmRSS=665MB VmHWM=1097MB threads=42");
        assert_eq!(parse_status("nothing useful"), "");
    }
}

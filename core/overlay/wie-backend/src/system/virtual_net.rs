use alloc::{
    collections::VecDeque,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, Ordering};

use hashbrown::HashMap;
use spin::{Mutex, RwLock};

#[derive(Clone, Debug)]
pub enum VnetAction {
    Reply(Vec<u8>),
    Eof,
    Ignore,
}

#[derive(Clone, Debug)]
pub struct VnetRule {
    pub target: Option<String>,
    pub pattern: Vec<u8>,
    pub exact: bool,
    pub action: VnetAction,
}

static GLOBAL_ENABLED: AtomicBool = AtomicBool::new(true);
static GLOBAL_RULES: RwLock<Vec<VnetRule>> = RwLock::new(Vec::new());
static GLOBAL_DEFAULT: RwLock<Option<VnetAction>> = RwLock::new(None);

struct VirtualSocket {
    target: String,
    rx: VecDeque<u8>,
    tx: Vec<u8>,
    read_cb: Option<(u32, u32)>,
    write_cb: Option<(u32, u32)>,
    http_responded: bool,
    eof: bool,
}

struct SocketTable {
    next_fd: i32,
    entries: HashMap<i32, VirtualSocket>,
}

pub struct VirtualNet {
    enabled: AtomicBool,
    rules: RwLock<Vec<(Vec<u8>, Vec<u8>)>>,
    sockets: Mutex<SocketTable>,
}

fn preview_ascii(data: &[u8]) -> String {
    data.iter()
        .take(96)
        .map(|&b| if (0x20..=0x7e).contains(&b) { b as char } else { '.' })
        .collect()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn is_http_request(data: &[u8]) -> bool {
    data.starts_with(b"GET ") || data.starts_with(b"POST ") || data.starts_with(b"HEAD ")
}

fn is_partial_http_prefix(data: &[u8]) -> bool {
    data.len() < 5
        && (b"GET ".starts_with(data) || b"POST ".starts_with(data) || b"HEAD ".starts_with(data))
}

fn rule_matches(rule: &VnetRule, url: &str, payload: &[u8]) -> bool {
    if let Some(ref t) = rule.target {
        if !contains_bytes(url.as_bytes(), t.as_bytes()) {
            return false;
        }
    }
    if rule.pattern.is_empty() {
        return rule.target.is_some();
    }
    if rule.exact {
        payload == rule.pattern.as_slice()
    } else {
        contains_bytes(payload, &rule.pattern) || contains_bytes(url.as_bytes(), &rule.pattern)
    }
}

impl VirtualNet {
    pub fn new() -> Self {
        let default_rules = vec![
            (b"CASH|".to_vec(), b"\x00\x04SASH".to_vec()),
            (b"CKN_C|".to_vec(), b"\x00\x18SKN_C|30000|30000|30000|".to_vec()),
            (b"CKN_U|".to_vec(), b"\x00\x05SKN_U".to_vec()),
            (b"IR2\t".to_vec(), b"\x00\x04IROK".to_vec()),
            (b"IR2 ".to_vec(), b"\x00\x04IROK".to_vec()),
        ];
        Self {
            enabled: AtomicBool::new(true),
            rules: RwLock::new(default_rules),
            sockets: Mutex::new(SocketTable {
                next_fd: 100,
                entries: HashMap::new(),
            }),
        }
    }

    pub fn set_global_enabled(enabled: bool) {
        GLOBAL_ENABLED.store(enabled, Ordering::Relaxed);
    }

    pub fn is_global_enabled() -> bool {
        GLOBAL_ENABLED.load(Ordering::Relaxed)
    }

    pub fn is_enabled(&self) -> bool {
        GLOBAL_ENABLED.load(Ordering::Relaxed) && self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn add_rule(&self, pattern: Vec<u8>, response: Vec<u8>) {
        self.rules.write().push((pattern, response));
    }

    pub fn open_socket(&self) -> i32 {
        let mut table = self.sockets.lock();
        let fd = table.next_fd;
        table.next_fd += 1;
        table.entries.insert(
            fd,
            VirtualSocket {
                target: String::new(),
                rx: VecDeque::new(),
                tx: Vec::new(),
                read_cb: None,
                write_cb: None,
                http_responded: false,
                eof: false,
            },
        );
        fd
    }

    pub fn connect_socket(&self, fd: i32, target: &str) -> bool {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return false;
        };
        sock.target = target.to_string();
        sock.eof = false;
        sock.http_responded = false;
        sock.tx.clear();
        sock.rx.clear();
        tracing::info!("vnet: connect fd={fd} target={target}");
        true
    }

    /// 旧版兼容接口
    pub fn set_global_rules(rules: Vec<(Vec<u8>, Vec<u8>)>) {
        let mut v2 = Vec::new();
        let mut default_action = None;
        for (pat, resp) in rules {
            if pat == b"__DEFAULT__" {
                default_action = Some(if resp == b"__EOF__" {
                    VnetAction::Eof
                } else if resp == b"__IGNORE__" {
                    VnetAction::Ignore
                } else {
                    VnetAction::Reply(resp)
                });
            } else {
                v2.push(VnetRule {
                    target: None,
                    pattern: pat,
                    exact: false,
                    action: VnetAction::Reply(resp),
                });
            }
        }
        *GLOBAL_RULES.write() = v2;
        *GLOBAL_DEFAULT.write() = default_action;
    }

    /// 新版接口：支持目标分组、exact 二进制匹配、eof/ignore 动作与独立默认兜底
    pub fn set_global_rules_v2(rules: Vec<VnetRule>, default_action: Option<VnetAction>) {
        *GLOBAL_RULES.write() = rules;
        *GLOBAL_DEFAULT.write() = default_action;
    }

    fn match_action(&self, url: &str, payload: &[u8]) -> Option<VnetAction> {
        let global = GLOBAL_RULES.read();
        // 先匹配带目标限定的规则，再匹配通用规则
        for rule in global.iter().filter(|r| r.target.is_some()) {
            if rule_matches(rule, url, payload) {
                return Some(rule.action.clone());
            }
        }
        for rule in global.iter().filter(|r| r.target.is_none()) {
            if rule_matches(rule, url, payload) {
                return Some(rule.action.clone());
            }
        }
        drop(global);

        let rules = self.rules.read();
        for (pat, resp) in rules.iter() {
            if contains_bytes(payload, pat) || contains_bytes(url.as_bytes(), pat) {
                return Some(VnetAction::Reply(resp.clone()));
            }
        }
        None
    }

    pub fn write_socket(&self, fd: i32, data: &[u8]) -> (usize, Option<(u32, u32)>) {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return (0, None);
        };
        tracing::info!(
            "vnet: tx fd={fd} target={} len={} text={:?} hex={:02x?}",
            sock.target,
            data.len(),
            preview_ascii(data),
            &data[..data.len().min(48)]
        );
        sock.tx.extend_from_slice(data);
        if sock.tx.len() > 8192 {
            let drop_n = sock.tx.len() - 4096;
            sock.tx.drain(..drop_n);
        }

        let matched = self
            .match_action(&sock.target, data)
            .or_else(|| self.match_action(&sock.target, &sock.tx));

        let action = if let Some(act) = matched {
            sock.tx.clear();
            act
        } else if is_http_request(data) || is_http_request(&sock.tx) {
            sock.tx.clear();
            VnetAction::Reply(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nOK".to_vec())
        } else if is_partial_http_prefix(&sock.tx) {
            VnetAction::Ignore
        } else {
            sock.tx.clear();
            GLOBAL_DEFAULT.read().clone().unwrap_or(VnetAction::Eof)
        };

        match action {
            VnetAction::Reply(resp) => {
                tracing::info!("vnet: rx queued fd={fd} len={} text={:?}", resp.len(), preview_ascii(&resp));
                sock.rx.extend(resp);
                sock.eof = false;
                sock.http_responded = true;
            }
            VnetAction::Eof => {
                tracing::info!("vnet: unmatched/eof fd={fd} target={} -> EOF(-1)", sock.target);
                sock.eof = true;
                sock.http_responded = true;
            }
            VnetAction::Ignore => {
                tracing::info!("vnet: ignored fd={fd} target={}", sock.target);
            }
        }

        let notify = if !sock.rx.is_empty() || sock.eof {
            sock.read_cb
        } else {
            None
        };
        (data.len(), notify)
    }

    pub fn ensure_http_response(&self, fd: i32) {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return;
        };
        if sock.http_responded || !sock.rx.is_empty() {
            return;
        }
        let resp = match self.match_action(&sock.target, &sock.tx) {
            Some(VnetAction::Reply(b)) => b,
            _ => b"OK".to_vec(),
        };
        tracing::info!(
            "vnet: http rx prepared fd={fd} target={} len={} text={:?}",
            sock.target,
            resp.len(),
            preview_ascii(&resp)
        );
        sock.rx.extend(resp);
        sock.http_responded = true;
    }

    pub fn read_socket(&self, fd: i32, max_len: usize) -> Vec<u8> {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return Vec::new();
        };
        let n = max_len.min(sock.rx.len());
        sock.rx.drain(..n).collect()
    }

    /// Some(bytes) => 正常数据或仍打开等待(空Vec)
    /// None => 对端已EOF关闭，调用方应返回 -1
    pub fn read_socket_or_eof(&self, fd: i32, max_len: usize) -> Option<Vec<u8>> {
        let mut table = self.sockets.lock();
        let sock = table.entries.get_mut(&fd)?;
        if !sock.rx.is_empty() {
            let n = max_len.min(sock.rx.len());
            return Some(sock.rx.drain(..n).collect());
        }
        if sock.eof {
            return None;
        }
        Some(Vec::new())
    }

    pub fn rx_len(&self, fd: i32) -> usize {
        let table = self.sockets.lock();
        table.entries.get(&fd).map_or(0, |s| s.rx.len())
    }

    pub fn set_read_cb(&self, fd: i32, cb: u32, param: u32) -> (bool, bool) {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return (false, false);
        };
        sock.read_cb = if cb != 0 { Some((cb, param)) } else { None };
        (true, !sock.rx.is_empty() || sock.eof)
    }

    pub fn set_write_cb(&self, fd: i32, cb: u32, param: u32) -> bool {
        let mut table = self.sockets.lock();
        let Some(sock) = table.entries.get_mut(&fd) else {
            return false;
        };
        sock.write_cb = if cb != 0 { Some((cb, param)) } else { None };
        true
    }

    pub fn close_socket(&self, fd: i32) -> bool {
        self.sockets.lock().entries.remove(&fd).is_some()
    }
}

impl Default for VirtualNet {
    fn default() -> Self {
        Self::new()
    }
}

//! Info: (20261219 - Luphia)
//! Kernel 的出口代理（PLAN §10.6「網路」）：沙箱內子程序唯一的對外出口。
//!
//! - 只接受工具宣告的網域（完全相同或其子網域）；以 IP 直連時 IP 本身也要宣告。
//! - 解析結果只要有一個是禁止的位址就拒絕：loopback、link-local、未指定、多播、廣播、本機任何介面的 IP
//!   永遠拒絕；私有網段（10/8、172.16/12、192.168/16、100.64/10、fc00::/7）預設拒絕，主人可以逐段授權。
//! - 直接連到檢查過的那個 IP，不再重新解析，因此 DNS rebinding 沒有空檔。
//! - 支援 `CONNECT`（HTTPS）與絕對網址形式的 HTTP 請求；HTTP 請求送往宣告網域時，把憑證的假值換成真值。
//!   HTTPS 的憑證替換需要在代理終止 TLS，留待之後的版本（目前 HTTPS 只轉送）。

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Info: (20261219 - Luphia) Unix socket 路徑的上限（`sun_path` 108 位元組，留結尾的 0）。
const SUN_MAX: usize = 107;

/// Info: (20261219 - Luphia) 路徑太長時，改經由 `/proc/self/fd/<目錄 fd>/<檔名>` 存取（Linux）；回傳的 `File` 必須活到操作完成。
fn short_path(path: &Path) -> io::Result<(Option<std::fs::File>, PathBuf)> {
    if path.as_os_str().len() <= SUN_MAX {
        return Ok((None, path.to_path_buf()));
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::OpenOptionsExt;
        let dir = path.parent().ok_or_else(|| io::Error::other("no parent"))?;
        let name = path
            .file_name()
            .ok_or_else(|| io::Error::other("no file name"))?;
        let f = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_PATH | libc::O_DIRECTORY)
            .open(dir)?;
        let p = PathBuf::from(format!("/proc/self/fd/{}", f.as_raw_fd())).join(name);
        Ok((Some(f), p))
    }
    #[cfg(not(target_os = "linux"))]
    Err(io::Error::other("unix socket path too long"))
}

/// Info: (20261219 - Luphia) 綁定 Unix socket（路徑太長時也可以）。
pub fn bind_unix(path: &Path) -> io::Result<UnixListener> {
    let (_guard, p) = short_path(path)?;
    UnixListener::bind(p)
}

/// Info: (20261219 - Luphia) 連到 Unix socket（路徑太長時也可以）。
pub fn connect_unix(path: &Path) -> io::Result<UnixStream> {
    let (_guard, p) = short_path(path)?;
    UnixStream::connect(p)
}

/// Info: (20261219 - Luphia) 一段 CIDR。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cidr {
    pub addr: IpAddr,
    pub prefix: u8,
}

impl Cidr {
    pub fn parse(s: &str) -> Option<Cidr> {
        let (a, p) = s.split_once('/')?;
        let addr: IpAddr = a.parse().ok()?;
        let prefix: u8 = p.parse().ok()?;
        let max = if addr.is_ipv4() { 32 } else { 128 };
        (prefix <= max).then_some(Cidr { addr, prefix })
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match (self.addr, normalize(ip)) {
            (IpAddr::V4(n), IpAddr::V4(i)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - self.prefix)
                };
                u32::from(n) & mask == u32::from(i) & mask
            }
            (IpAddr::V6(n), IpAddr::V6(i)) => {
                let mask = if self.prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - self.prefix)
                };
                u128::from(n) & mask == u128::from(i) & mask
            }
            _ => false,
        }
    }
}

/// Info: (20261219 - Luphia) IPv4-mapped 的 IPv6 位址轉回 IPv4，避免 `::ffff:127.0.0.1` 繞過檢查。
fn normalize(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

const PRIVATE: &[&str] = &[
    "10.0.0.0/8",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "100.64.0.0/10",
    "fc00::/7",
];

/// Info: (20261219 - Luphia) 永遠拒絕的位址（不能被主人授權）。
fn always_denied(ip: IpAddr, local: &[IpAddr]) -> Option<&'static str> {
    let ip = normalize(ip);
    if local.contains(&ip) {
        return Some("local interface address");
    }
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                Some("loopback")
            } else if v4.is_link_local() {
                Some("link-local")
            } else if v4.is_unspecified() || v4.octets()[0] == 0 {
                Some("unspecified")
            } else if v4.is_multicast() || v4.is_broadcast() {
                Some("multicast/broadcast")
            } else {
                None
            }
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                Some("loopback")
            } else if (v6.segments()[0] & 0xffc0) == 0xfe80 {
                Some("link-local")
            } else if v6.is_unspecified() {
                Some("unspecified")
            } else if v6.is_multicast() {
                Some("multicast")
            } else {
                None
            }
        }
    }
}

/// Info: (20261219 - Luphia) 本機所有介面的 IP。
#[allow(unsafe_code)]
pub fn local_addresses() -> Vec<IpAddr> {
    let mut out = Vec::new();
    #[cfg(unix)]
    // Info: (20261219 - Luphia) SAFETY: getifaddrs 配置一串節點，逐一讀取後以 freeifaddrs 釋放；只讀取 AF_INET/AF_INET6 的位址結構。
    unsafe {
        let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
        if libc::getifaddrs(&mut head) != 0 {
            return out;
        }
        let mut cur = head;
        while !cur.is_null() {
            let a = (*cur).ifa_addr;
            if !a.is_null() {
                match (*a).sa_family as i32 {
                    libc::AF_INET => {
                        let sin = &*(a as *const libc::sockaddr_in);
                        out.push(IpAddr::V4(Ipv4Addr::from(u32::from_be(
                            sin.sin_addr.s_addr,
                        ))));
                    }
                    libc::AF_INET6 => {
                        let sin6 = &*(a as *const libc::sockaddr_in6);
                        out.push(IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)));
                    }
                    _ => {}
                }
            }
            cur = (*cur).ifa_next;
        }
        libc::freeifaddrs(head);
    }
    out
}

/// Info: (20261219 - Luphia) 名稱解析（可替換，測試時模擬 DNS rebinding）。
pub trait Resolve: Send + Sync {
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>>;
}

pub struct SystemResolver;

impl Resolve for SystemResolver {
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        Ok((host, port).to_socket_addrs()?.collect())
    }
}

/// Info: (20261219 - Luphia) 一個憑證：子程序只拿到 `placeholder`，送往 `domain` 的 HTTP 請求才換成 `value`。
#[derive(Clone, Debug)]
pub struct Credential {
    pub placeholder: String,
    pub value: String,
    pub domain: String,
}

#[derive(Clone, Debug, Default)]
pub struct ProxyPolicy {
    /// Info: (20261219 - Luphia) 宣告的網域（或 IP）。
    pub domains: Vec<String>,
    /// Info: (20261219 - Luphia) 主人以 `net.allow(cidr:…)` 授權的私有網段。
    pub allow_cidrs: Vec<Cidr>,
    pub credentials: Vec<Credential>,
}

fn host_matches(host: &str, domain: &str) -> bool {
    let h = host.trim_end_matches('.').to_ascii_lowercase();
    let d = domain
        .trim_end_matches('.')
        .trim_start_matches("*.")
        .to_ascii_lowercase();
    h == d || h.ends_with(&format!(".{d}"))
}

impl ProxyPolicy {
    pub fn declared(&self, host: &str) -> bool {
        if host.parse::<IpAddr>().is_ok() {
            return self.domains.iter().any(|d| d.eq_ignore_ascii_case(host));
        }
        self.domains.iter().any(|d| host_matches(host, d))
    }

    /// Info: (20261219 - Luphia) 檢查一個解析出的位址；回傳拒絕原因。
    pub fn check_ip(&self, ip: IpAddr, local: &[IpAddr]) -> Option<String> {
        if let Some(r) = always_denied(ip, local) {
            return Some(r.to_owned());
        }
        let ip = normalize(ip);
        let private = PRIVATE
            .iter()
            .filter_map(|c| Cidr::parse(c))
            .any(|c| c.contains(ip));
        if private && !self.allow_cidrs.iter().any(|c| c.contains(ip)) {
            return Some("private network not authorized".into());
        }
        None
    }
}

/// Info: (20261219 - Luphia) 代理的一筆決定（Kernel 寫入事件日誌）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub host: String,
    pub port: u16,
    pub allowed: bool,
    pub reason: String,
    pub addr: Option<SocketAddr>,
}

type Guard = Arc<dyn Fn(IpAddr) -> Option<String> + Send + Sync>;

struct Shared {
    policy: ProxyPolicy,
    resolver: Arc<dyn Resolve>,
    guard: Guard,
    decisions: Mutex<Vec<Decision>>,
    tls: Option<Arc<crate::tls::TlsMitm>>,
}

/// Info: (20261219 - Luphia) 執行中的代理；drop 時停止並移除 socket。
pub struct EgressProxy {
    path: PathBuf,
    stop: Arc<AtomicBool>,
    shared: Arc<Shared>,
    handle: Option<thread::JoinHandle<()>>,
}

impl EgressProxy {
    /// Info: (20261219 - Luphia) 在 `path` 建立 Unix socket 並開始服務。
    pub fn start(path: &Path, policy: ProxyPolicy) -> io::Result<EgressProxy> {
        Self::start_tls(path, policy, None)
    }

    /// Info: (20261219 - Luphia) 同 [`EgressProxy::start`]；`tls` 不為空時，對有登記憑證的網域終止 TLS 並替換憑證。
    pub fn start_tls(
        path: &Path,
        policy: ProxyPolicy,
        tls: Option<Arc<crate::tls::TlsMitm>>,
    ) -> io::Result<EgressProxy> {
        let local = local_addresses();
        let p2 = policy.clone();
        let guard: Guard = Arc::new(move |ip| p2.check_ip(ip, &local));
        Self::start_with(path, policy, Arc::new(SystemResolver), guard, tls)
    }

    fn start_with(
        path: &Path,
        policy: ProxyPolicy,
        resolver: Arc<dyn Resolve>,
        guard: Guard,
        tls: Option<Arc<crate::tls::TlsMitm>>,
    ) -> io::Result<EgressProxy> {
        let _ = std::fs::remove_file(path);
        let listener = bind_unix(path)?;
        let stop = Arc::new(AtomicBool::new(false));
        let shared = Arc::new(Shared {
            policy,
            resolver,
            guard,
            decisions: Mutex::new(Vec::new()),
            tls,
        });
        let (s2, sh2) = (stop.clone(), shared.clone());
        let handle = thread::spawn(move || {
            for conn in listener.incoming() {
                if s2.load(Ordering::SeqCst) {
                    break;
                }
                if let Ok(c) = conn {
                    let sh = sh2.clone();
                    thread::spawn(move || {
                        let _ = serve(c, &sh);
                    });
                }
            }
        });
        Ok(EgressProxy {
            path: path.to_path_buf(),
            stop,
            shared,
            handle: Some(handle),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn decisions(&self) -> Vec<Decision> {
        self.shared
            .decisions
            .lock()
            .map(|d| d.clone())
            .unwrap_or_default()
    }
}

impl Drop for EgressProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = connect_unix(&self.path); // Info: (20261219 - Luphia) 喚醒 accept
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

const MAX_HEAD: usize = 16 * 1024;

fn read_head(c: &mut UnixStream) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = c.read(&mut tmp)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "eof before head",
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok((buf, rest));
        }
        if buf.len() > MAX_HEAD {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "head too large"));
        }
    }
}

fn deny(c: &mut UnixStream, why: &str) -> io::Result<()> {
    let why = why.replace(['\r', '\n'], " ");
    write!(
        c,
        "HTTP/1.1 403 Forbidden\r\nX-Borg-Proxy: {why}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
}

/// Info: (20261219 - Luphia) 解析 `host:port` 或 `[v6]:port`。
fn split_host_port(s: &str, default: u16) -> Option<(String, u16)> {
    if let Some(rest) = s.strip_prefix('[') {
        let (h, tail) = rest.split_once(']')?;
        let port = tail
            .strip_prefix(':')
            .map_or(Some(default), |p| p.parse().ok())?;
        return Some((h.to_owned(), port));
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_owned(), p.parse().ok()?)),
        _ => Some((s.to_owned(), default)),
    }
}

/// Info: (20261219 - Luphia) 檢查並連線；回傳連上的串流或拒絕原因。
fn connect(sh: &Shared, host: &str, port: u16) -> Result<(TcpStream, SocketAddr), String> {
    let record = |allowed: bool, reason: &str, addr: Option<SocketAddr>| {
        if let Ok(mut d) = sh.decisions.lock() {
            d.push(Decision {
                host: host.to_owned(),
                port,
                allowed,
                reason: reason.to_owned(),
                addr,
            });
        }
    };
    if !sh.policy.declared(host) {
        record(false, "undeclared host", None);
        return Err("undeclared host".into());
    }
    let addrs = match sh.resolver.resolve(host, port) {
        Ok(a) if !a.is_empty() => a,
        _ => {
            record(false, "resolution failed", None);
            return Err("resolution failed".into());
        }
    };
    // Info: (20261219 - Luphia) 解析結果只要有一個被禁止就整個拒絕
    for a in &addrs {
        if let Some(why) = (sh.guard)(a.ip()) {
            let why = format!("{} resolves to {}: {why}", host, a.ip());
            record(false, &why, Some(*a));
            return Err(why);
        }
    }
    for a in &addrs {
        if let Ok(s) = TcpStream::connect_timeout(a, Duration::from_secs(10)) {
            record(true, "ok", Some(*a));
            return Ok((s, *a));
        }
    }
    record(false, "connect failed", None);
    Err("connect failed".into())
}

fn splice(client: UnixStream, upstream: TcpStream) {
    let (c2, u2) = match (client.try_clone(), upstream.try_clone()) {
        (Ok(a), Ok(b)) => (a, b),
        _ => return,
    };
    let t = thread::spawn(move || {
        let (mut r, mut w) = (c2, u2);
        let _ = io::copy(&mut r, &mut w);
        let _ = w.shutdown(Shutdown::Write);
    });
    let (mut r, mut w) = (upstream, client);
    let _ = io::copy(&mut r, &mut w);
    let _ = w.shutdown(Shutdown::Write);
    let _ = t.join();
}

fn serve(mut c: UnixStream, sh: &Shared) -> io::Result<()> {
    c.set_read_timeout(Some(Duration::from_secs(30)))?;
    let (head, rest) = read_head(&mut c)?;
    c.set_read_timeout(None)?;
    let text = String::from_utf8_lossy(&head).into_owned();
    let first = text.lines().next().unwrap_or_default().to_owned();
    let mut parts = first.split_whitespace();
    let (method, target, version) = (
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or_default(),
        parts.next().unwrap_or("HTTP/1.1"),
    );
    if method.eq_ignore_ascii_case("CONNECT") {
        let Some((host, port)) = split_host_port(target, 443) else {
            return deny(&mut c, "bad CONNECT target");
        };
        match connect(sh, &host, port) {
            Ok((up, _)) => {
                c.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")?;
                let creds: Vec<&Credential> = sh
                    .policy
                    .credentials
                    .iter()
                    .filter(|k| host_matches(&host, &k.domain))
                    .collect();
                if let (Some(tls), false) = (&sh.tls, creds.is_empty()) {
                    // Info: (20261219 - Luphia) 有登記憑證的網域：終止 TLS、替換標頭中的假值
                    if !rest.is_empty() {
                        return deny(&mut c, "unexpected data before TLS handshake");
                    }
                    return tls.intercept(c, up, &host, &creds);
                }
                let mut up = up;
                if !rest.is_empty() {
                    up.write_all(&rest)?;
                }
                splice(c, up);
                Ok(())
            }
            Err(why) => deny(&mut c, &why),
        }
    } else {
        let Some(after) = target.strip_prefix("http://") else {
            return deny(
                &mut c,
                "only absolute http:// requests or CONNECT are proxied",
            );
        };
        let (auth, path) = match after.find('/') {
            Some(i) => (&after[..i], &after[i..]),
            None => (after, "/"),
        };
        let auth = auth.rsplit('@').next().unwrap_or(auth);
        let Some((host, port)) = split_host_port(auth, 80) else {
            return deny(&mut c, "bad url");
        };
        match connect(sh, &host, port) {
            Ok((mut up, _)) => {
                let mut new_head = format!("{method} {path} {version}");
                new_head.push_str(&text[first.len()..]);
                for cred in sh
                    .policy
                    .credentials
                    .iter()
                    .filter(|k| host_matches(&host, &k.domain))
                {
                    new_head = new_head.replace(&cred.placeholder, &cred.value);
                }
                up.write_all(new_head.as_bytes())?;
                up.write_all(&rest)?;
                splice(c, up);
                Ok(())
            }
            Err(why) => deny(&mut c, &why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    struct FakeDns(Vec<(&'static str, Vec<IpAddr>)>);

    impl Resolve for FakeDns {
        fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
            if let Ok(ip) = host.parse::<IpAddr>() {
                return Ok(vec![SocketAddr::new(ip, port)]);
            }
            self.0
                .iter()
                .find(|(h, _)| *h == host)
                .map(|(_, ips)| ips.iter().map(|ip| SocketAddr::new(*ip, port)).collect())
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "nxdomain"))
        }
    }

    fn sock(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("borg-proxy-{name}-{}.sock", std::process::id()))
    }

    fn ask(path: &Path, req: &str) -> String {
        let mut s = UnixStream::connect(path).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        s.shutdown(Shutdown::Write).ok();
        let mut out = String::new();
        s.read_to_string(&mut out).ok();
        out
    }

    /// Info: (20261219 - Luphia) 回傳收到的請求原文的上游。
    fn echo_upstream() -> SocketAddr {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        thread::spawn(move || {
            for c in l.incoming().flatten() {
                thread::spawn(move || {
                    let mut c = c;
                    let mut buf = vec![0u8; 4096];
                    let n = c.read(&mut buf).unwrap_or(0);
                    let body = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let _ = write!(
                        c,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                        body.len(),
                        body
                    );
                });
            }
        });
        addr
    }

    #[test]
    fn ip_rules() {
        let p = ProxyPolicy {
            allow_cidrs: vec![Cidr::parse("192.168.1.0/24").unwrap()],
            ..ProxyPolicy::default()
        };
        let local: Vec<IpAddr> = vec!["203.0.113.7".parse().unwrap()];
        let denied = |s: &str| p.check_ip(s.parse().unwrap(), &local).is_some();
        for ip in [
            "127.0.0.1",
            "127.8.8.8",
            "::1",
            "::ffff:127.0.0.1",
            "169.254.169.254",
            "fe80::1",
            "0.0.0.0",
            "10.1.2.3",
            "172.20.0.1",
            "192.168.2.1",
            "fd00::1",
            "100.64.0.1",
            "203.0.113.7",
            "224.0.0.1",
        ] {
            assert!(denied(ip), "{ip} should be denied");
        }
        assert!(!denied("93.184.216.34"));
        assert!(!denied("192.168.1.20"), "owner-authorized private range");
        // Info: (20261219 - Luphia) loopback 與 link-local 不能被授權
        let p2 = ProxyPolicy {
            allow_cidrs: vec![
                Cidr::parse("127.0.0.0/8").unwrap(),
                Cidr::parse("169.254.0.0/16").unwrap(),
            ],
            ..ProxyPolicy::default()
        };
        assert!(p2.check_ip("127.0.0.1".parse().unwrap(), &[]).is_some());
        assert!(p2
            .check_ip("169.254.169.254".parse().unwrap(), &[])
            .is_some());
    }

    #[test]
    fn declared_domains() {
        let p = ProxyPolicy {
            domains: vec![
                "pypi.org".into(),
                "*.github.com".into(),
                "93.184.216.34".into(),
            ],
            ..ProxyPolicy::default()
        };
        assert!(p.declared("pypi.org"));
        assert!(p.declared("files.pypi.org"));
        assert!(p.declared("API.GitHub.com."));
        assert!(!p.declared("pypi.org.evil.example"));
        assert!(!p.declared("notpypi.org"));
        assert!(p.declared("93.184.216.34"));
        assert!(!p.declared("93.184.216.35"));
    }

    #[test]
    fn default_guard_blocks_loopback_and_rebinding() {
        let up = echo_upstream();
        let path = sock("default");
        let policy = ProxyPolicy {
            domains: vec![
                "rebind.test".into(),
                "local.test".into(),
                "127.0.0.1".into(),
            ],
            ..ProxyPolicy::default()
        };
        let local = local_addresses();
        let p2 = policy.clone();
        let guard: Guard = Arc::new(move |ip| p2.check_ip(ip, &local));
        let dns = FakeDns(vec![
            ("local.test", vec![IpAddr::V4(Ipv4Addr::LOCALHOST)]),
            // Info: (20261219 - Luphia) 第一個答案是公開位址，第二個是 loopback：整個拒絕
            (
                "rebind.test",
                vec![
                    "93.184.216.34".parse().unwrap(),
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                ],
            ),
        ]);
        let proxy = EgressProxy::start_with(&path, policy, Arc::new(dns), guard, None).unwrap();
        for target in ["local.test", "rebind.test", "127.0.0.1", "undeclared.test"] {
            let r = ask(
                &path,
                &format!("CONNECT {target}:{} HTTP/1.1\r\nHost: x\r\n\r\n", up.port()),
            );
            assert!(r.starts_with("HTTP/1.1 403"), "{target}: {r}");
        }
        let r = ask(
            &path,
            &format!(
                "GET http://local.test:{}/ HTTP/1.1\r\nHost: x\r\n\r\n",
                up.port()
            ),
        );
        assert!(r.starts_with("HTTP/1.1 403"));
        assert!(proxy.decisions().iter().all(|d| !d.allowed));
        assert!(proxy
            .decisions()
            .iter()
            .any(|d| d.reason.contains("rebind.test resolves to 127.0.0.1")));
    }

    #[test]
    fn allowed_traffic_and_credential_substitution() {
        let up = echo_upstream();
        let path = sock("allow");
        let policy = ProxyPolicy {
            domains: vec!["api.test".into(), "other.test".into()],
            credentials: vec![Credential {
                placeholder: "BORG_FAKE_TOKEN_1".into(),
                value: "real-secret".into(),
                domain: "api.test".into(),
            }],
            ..ProxyPolicy::default()
        };
        // Info: (20261219 - Luphia) 測試用的守衛放行 loopback，模擬「上游是公開位址」
        let guard: Guard = Arc::new(|_| None);
        let dns = FakeDns(vec![
            ("api.test", vec![up.ip()]),
            ("other.test", vec![up.ip()]),
        ]);
        let proxy = EgressProxy::start_with(&path, policy, Arc::new(dns), guard, None).unwrap();
        let r = ask(
            &path,
            &format!(
                "GET http://api.test:{}/v1?q=1 HTTP/1.1\r\nHost: api.test\r\nAuthorization: Bearer BORG_FAKE_TOKEN_1\r\n\r\n",
                up.port()
            ),
        );
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains("GET /v1?q=1 HTTP/1.1"), "origin-form: {r}");
        assert!(r.contains("Bearer real-secret"));
        // Info: (20261219 - Luphia) 其他網域拿不到真值
        let r = ask(
            &path,
            &format!(
                "GET http://other.test:{}/ HTTP/1.1\r\nAuthorization: Bearer BORG_FAKE_TOKEN_1\r\n\r\n",
                up.port()
            ),
        );
        assert!(r.contains("BORG_FAKE_TOKEN_1") && !r.contains("real-secret"));
        // Info: (20261219 - Luphia) CONNECT 之後原樣轉送
        let mut s = UnixStream::connect(&path).unwrap();
        write!(s, "CONNECT api.test:{} HTTP/1.1\r\n\r\n", up.port()).unwrap();
        let mut buf = [0u8; 128];
        let n = s.read(&mut buf).unwrap();
        assert!(String::from_utf8_lossy(&buf[..n]).contains(" 200 "));
        s.write_all(b"PING").unwrap();
        s.shutdown(Shutdown::Write).ok();
        let mut out = String::new();
        s.read_to_string(&mut out).ok();
        assert!(out.ends_with("PING"));
        assert_eq!(proxy.decisions().iter().filter(|d| d.allowed).count(), 3);
    }

    mod https {
        use super::*;
        use crate::tls::{LocalCa, TlsMitm};
        use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
        use rustls::{
            ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection,
            StreamOwned,
        };

        fn provider() -> Arc<rustls::crypto::CryptoProvider> {
            Arc::new(rustls::crypto::ring::default_provider())
        }

        /// Info: (20261219 - Luphia) 自簽憑證的 HTTPS 上游：回傳收到的請求原文。
        fn tls_upstream(host: &str) -> (SocketAddr, CertificateDer<'static>) {
            let ck = rcgen::generate_simple_self_signed(vec![host.to_owned()]).unwrap();
            let der = ck.cert.der().clone();
            let key =
                PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
            let cfg = Arc::new(
                ServerConfig::builder_with_provider(provider())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_no_client_auth()
                    .with_single_cert(vec![der.clone()], key)
                    .unwrap(),
            );
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = l.local_addr().unwrap();
            thread::spawn(move || {
                for c in l.incoming().flatten() {
                    let cfg = cfg.clone();
                    thread::spawn(move || {
                        let Ok(conn) = ServerConnection::new(cfg) else {
                            return;
                        };
                        let mut s = StreamOwned::new(conn, c);
                        let mut got = Vec::new();
                        let mut buf = [0u8; 4096];
                        while !got.windows(4).any(|w| w == b"\r\n\r\n") {
                            match s.read(&mut buf) {
                                Ok(0) | Err(_) => return,
                                Ok(n) => got.extend_from_slice(&buf[..n]),
                            }
                        }
                        let body = String::from_utf8_lossy(&got).into_owned();
                        let _ = write!(
                            s,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        s.conn.send_close_notify();
                        let _ = s.flush();
                    });
                }
            });
            (addr, der)
        }

        /// Info: (20261219 - Luphia) 經代理以 CONNECT 建立 TLS 並送出一個請求；`trust` 是用戶端信任的根憑證。
        fn https_get(
            proxy: &Path,
            host: &str,
            port: u16,
            trust: CertificateDer<'static>,
            auth: &str,
        ) -> io::Result<String> {
            let mut s = UnixStream::connect(proxy)?;
            write!(s, "CONNECT {host}:{port} HTTP/1.1\r\n\r\n")?;
            let mut buf = [0u8; 256];
            let n = s.read(&mut buf)?;
            let line = String::from_utf8_lossy(&buf[..n]).into_owned();
            if !line.contains(" 200 ") {
                return Ok(line);
            }
            let mut roots = RootCertStore::empty();
            roots.add(trust).unwrap();
            let cfg = Arc::new(
                ClientConfig::builder_with_provider(provider())
                    .with_safe_default_protocol_versions()
                    .unwrap()
                    .with_root_certificates(roots)
                    .with_no_client_auth(),
            );
            let conn = ClientConnection::new(cfg, ServerName::try_from(host.to_owned()).unwrap())
                .map_err(io::Error::other)?;
            let mut t = StreamOwned::new(conn, s);
            write!(t, "GET /v1/me HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {auth}\r\nConnection: keep-alive\r\n\r\n")?;
            let mut out = Vec::new();
            match t.read_to_end(&mut out) {
                Ok(_) => {}
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {}
                Err(e) => return Err(e),
            }
            Ok(String::from_utf8_lossy(&out).into_owned())
        }

        fn proxy_with(
            name: &str,
            upstream_trust: CertificateDer<'static>,
            port_host: SocketAddr,
        ) -> (PathBuf, EgressProxy, Arc<LocalCa>) {
            let path = sock(name);
            let ca = Arc::new(LocalCa::generate("drone-test").unwrap());
            let mut roots = RootCertStore::empty();
            roots.add(upstream_trust).unwrap();
            let mitm = Arc::new(TlsMitm::new(ca.clone(), roots).unwrap());
            let policy = ProxyPolicy {
                domains: vec!["api.test".into(), "plain.test".into()],
                credentials: vec![Credential {
                    placeholder: "BORG_FAKE_TOKEN_9".into(),
                    value: "s3cr3t-real".into(),
                    domain: "api.test".into(),
                }],
                ..ProxyPolicy::default()
            };
            let dns = FakeDns(vec![
                ("api.test", vec![port_host.ip()]),
                ("plain.test", vec![port_host.ip()]),
            ]);
            let guard: Guard = Arc::new(|_| None);
            let p =
                EgressProxy::start_with(&path, policy, Arc::new(dns), guard, Some(mitm)).unwrap();
            (path, p, ca)
        }

        #[test]
        fn credentials_are_substituted_inside_tls() {
            let (up, up_cert) = tls_upstream("api.test");
            let (path, _p, ca) = proxy_with("https", up_cert, up);
            let r = https_get(
                &path,
                "api.test",
                up.port(),
                ca.cert_der().clone(),
                "BORG_FAKE_TOKEN_9",
            )
            .unwrap();
            assert!(r.starts_with("HTTP/1.1 200"), "{r}");
            assert!(r.contains("Bearer s3cr3t-real"), "{r}");
            assert!(!r.contains("BORG_FAKE_TOKEN_9"));
            assert!(r.contains("Connection: close") && !r.contains("keep-alive"));
        }

        #[test]
        fn domains_without_credentials_stay_opaque_tunnels() {
            let (up, up_cert) = tls_upstream("plain.test");
            let (path, _p, ca) = proxy_with("tunnel", up_cert.clone(), up);
            // Info: (20261219 - Luphia) 用戶端只信任上游自己的憑證也能連上：代理沒有終止 TLS
            let r =
                https_get(&path, "plain.test", up.port(), up_cert, "BORG_FAKE_TOKEN_9").unwrap();
            assert!(r.contains("Bearer BORG_FAKE_TOKEN_9"), "{r}");
            // Info: (20261219 - Luphia) 只信任本機 CA 時握手失敗（證明不是代理簽的）
            assert!(https_get(&path, "plain.test", up.port(), ca.cert_der().clone(), "x").is_err());
        }

        #[test]
        fn untrusted_upstream_is_refused() {
            let (up, _real_cert) = tls_upstream("api.test");
            // Info: (20261219 - Luphia) 代理只信任另一張不相干的憑證：上游驗證失敗，真值不會送出
            let other = rcgen::generate_simple_self_signed(vec!["api.test".to_owned()]).unwrap();
            let (path, _p, ca) = proxy_with("untrusted", other.cert.der().clone(), up);
            let r = https_get(
                &path,
                "api.test",
                up.port(),
                ca.cert_der().clone(),
                "BORG_FAKE_TOKEN_9",
            );
            if let Ok(body) = r {
                assert!(
                    !body.contains("s3cr3t-real") && !body.contains("200 OK"),
                    "{body}"
                );
            }
        }
    }
}

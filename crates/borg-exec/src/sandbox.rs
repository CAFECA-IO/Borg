//! Info: (20261219 - Luphia)
//! 工具與程式類子程序的沙箱（PLAN §10.6）。只支援 Linux；其他平台以 Docker 容器作為邊界。
//!
//! `borg-sandbox` 這支小程式依序：
//! 1. 建立新的 user、mount、network 命名空間；
//! 2. 以空的 tmpfs 蓋掉要隱藏的路徑（`state/`、`droned` socket 所在目錄…），把受保護路徑重新掛成唯讀；
//! 3. 開啟命名空間內的 loopback，在 `127.0.0.1:<proxy_port>` 監聽，轉接到命名空間外 Kernel 出口代理的 Unix socket；
//! 4. 建立 Landlock 規則集（工作目錄與私有暫存目錄可讀寫；系統路徑與 `ro_paths` 唯讀；其他一律不可存取；
//!    ABI ≥ 6 時隔離抽象 Unix socket 與訊號），在子程序 exec 前套用；
//! 5. 等子程序結束，以相同的結束碼或訊號結束。
//!
//! 任何一步失敗都以結束碼 [`EXIT_UNAVAILABLE`] 結束、不執行工具（故障閉鎖）；沒有略過沙箱的參數。

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Info: (20261219 - Luphia) 沙箱無法建立時的結束碼；stderr 第一行以 [`UNAVAILABLE_MARKER`] 開頭。
pub const EXIT_UNAVAILABLE: i32 = 125;
pub const UNAVAILABLE_MARKER: &str = "borg-sandbox: unavailable:";

/// Info: (20261219 - Luphia)
/// 一律隱藏的目錄：Landlock 不限制以路徑連線 Unix socket，所以常見的 socket 與暫存目錄都要蓋掉
/// （包含允許路徑的除外，例如工作目錄就在 /tmp 底下時不蓋 /tmp）。
pub const DEFAULT_HIDDEN: &[&str] = &["/run", "/var/run", "/tmp", "/var/tmp", "/dev/shm"];

/// Info: (20261219 - Luphia) 預設唯讀的系統路徑（存在才加入）。
pub const SYSTEM_RO: &[&str] = &[
    "/bin",
    "/sbin",
    "/usr",
    "/lib",
    "/lib64",
    "/lib32",
    "/etc",
    "/opt",
    "/proc",
    "/sys/devices/system/cpu",
    "/run/systemd/resolve",
    "/var/lib/dpkg",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SandboxConfig {
    /// Info: (20261219 - Luphia) 任務工作目錄（可讀寫）。
    pub workdir: PathBuf,
    /// Info: (20261219 - Luphia) 私有暫存目錄（可讀寫，設為 TMPDIR）。
    pub tmpdir: PathBuf,
    /// Info: (20261219 - Luphia) 額外的唯讀路徑（基因組的 `tool/`、`knowledge/`、主人以 `fs.allow` 授權的資料夾）。
    #[serde(default)]
    pub ro_paths: Vec<PathBuf>,
    /// Info: (20261219 - Luphia) 額外的可讀寫路徑。
    #[serde(default)]
    pub rw_paths: Vec<PathBuf>,
    /// Info: (20261219 - Luphia) 以空 tmpfs 蓋掉的路徑（目錄），或以 /dev/null 蓋掉的檔案。
    #[serde(default)]
    pub hidden: Vec<PathBuf>,
    /// Info: (20261219 - Luphia) 即使在可寫目錄內也重新掛成唯讀的路徑（`.git/hooks`、工具的 `run`、shell 啟動檔…）。
    #[serde(default)]
    pub protected: Vec<PathBuf>,
    /// Info: (20261219 - Luphia) Kernel 出口代理的 Unix socket；沒有就完全不能連網。
    #[serde(default)]
    pub proxy_socket: Option<PathBuf>,
    #[serde(default = "default_port")]
    pub proxy_port: u16,
    /// Info: (20261219 - Luphia) 需要的最低 Landlock ABI（預設 1）；核心不支援就拒絕執行。
    #[serde(default = "default_abi")]
    pub min_abi: i32,
    /// Info: (20261219 - Luphia) 信任 drone 本機 CA 的根憑證清單（代理終止 TLS 替換憑證時才有）。
    #[serde(default)]
    pub ca_bundle: Option<PathBuf>,
}

fn default_port() -> u16 {
    3128
}
fn default_abi() -> i32 {
    1
}

impl SandboxConfig {
    /// Info: (20261219 - Luphia) 子程序環境中要加的變數（代理與 TMPDIR）。
    pub fn env(&self) -> Vec<(String, String)> {
        let mut v = vec![("TMPDIR".to_owned(), self.tmpdir.display().to_string())];
        if self.proxy_socket.is_some() {
            let url = format!("http://127.0.0.1:{}", self.proxy_port);
            for k in [
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "http_proxy",
                "https_proxy",
                "all_proxy",
            ] {
                v.push((k.to_owned(), url.clone()));
            }
            v.push(("NO_PROXY".into(), String::new()));
            v.push(("no_proxy".into(), String::new()));
        }
        if let Some(b) = &self.ca_bundle {
            let b = b.display().to_string();
            for k in [
                "SSL_CERT_FILE",
                "CURL_CA_BUNDLE",
                "REQUESTS_CA_BUNDLE",
                "GIT_SSL_CAINFO",
                "AWS_CA_BUNDLE",
                "NODE_EXTRA_CA_CERTS",
            ] {
                v.push((k.to_owned(), b.clone()));
            }
        }
        v
    }
}

#[cfg(target_os = "linux")]
pub use linux::{landlock_abi, run_shim};

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
mod linux {
    use super::*;
    use std::ffi::CString;
    use std::io::{self, Read, Write};
    use std::net::{Ipv4Addr, Shutdown, SocketAddrV4, TcpListener, TcpStream};
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::Command;
    use std::thread;

    // Info: (20261219 - Luphia) ---- Landlock（以原始系統呼叫實作，才能在 fork 後只做不配置記憶體的呼叫）----
    const SYS_CREATE_RULESET: libc::c_long = 444;
    const SYS_ADD_RULE: libc::c_long = 445;
    const SYS_RESTRICT_SELF: libc::c_long = 446;
    const RULE_PATH_BENEATH: libc::c_int = 1;
    const CREATE_RULESET_VERSION: u32 = 1;

    const FS_EXECUTE: u64 = 1 << 0;
    const FS_WRITE_FILE: u64 = 1 << 1;
    const FS_READ_FILE: u64 = 1 << 2;
    const FS_READ_DIR: u64 = 1 << 3;
    const FS_TRUNCATE: u64 = 1 << 14;
    const FS_IOCTL_DEV: u64 = 1 << 15;
    const SCOPE_ABSTRACT_UNIX: u64 = 1;
    const SCOPE_SIGNAL: u64 = 2;

    #[repr(C)]
    struct RulesetAttr {
        handled_access_fs: u64,
        handled_access_net: u64,
        scoped: u64,
    }
    #[repr(C, packed)]
    struct PathBeneathAttr {
        allowed_access: u64,
        parent_fd: i32,
    }

    /// Info: (20261219 - Luphia) 核心支援的 Landlock ABI 版本；不支援時回傳 0。
    pub fn landlock_abi() -> i32 {
        // Info: (20261219 - Luphia) SAFETY: 查詢版本：attr 為 NULL、size 為 0。
        let r = unsafe {
            libc::syscall(
                SYS_CREATE_RULESET,
                std::ptr::null::<RulesetAttr>(),
                0usize,
                CREATE_RULESET_VERSION,
            )
        };
        if r < 0 {
            0
        } else {
            r as i32
        }
    }

    fn fs_rights(abi: i32) -> u64 {
        let mut all = (1u64 << 13) - 1; // Info: (20261219 - Luphia) ABI 1：bit 0–12
        if abi >= 2 {
            all |= 1 << 13; // Info: (20261219 - Luphia) REFER
        }
        if abi >= 3 {
            all |= FS_TRUNCATE;
        }
        if abi >= 5 {
            all |= FS_IOCTL_DEV;
        }
        all
    }

    const FILE_RIGHTS: u64 = FS_EXECUTE | FS_WRITE_FILE | FS_READ_FILE | FS_TRUNCATE | FS_IOCTL_DEV;

    fn fail(msg: impl std::fmt::Display) -> ! {
        eprintln!("{UNAVAILABLE_MARKER} {msg}");
        std::process::exit(EXIT_UNAVAILABLE);
    }

    fn check(r: libc::c_long, what: &str) -> io::Result<libc::c_long> {
        if r < 0 {
            let e = io::Error::last_os_error();
            Err(io::Error::new(e.kind(), format!("{what}: {e}")))
        } else {
            Ok(r)
        }
    }

    struct Ruleset {
        fd: OwnedFd,
    }

    impl Ruleset {
        fn new(abi: i32, fs: u64, net: u64, scoped: u64) -> io::Result<Ruleset> {
            let attr = RulesetAttr {
                handled_access_fs: fs,
                handled_access_net: net,
                scoped,
            };
            let size = if abi >= 6 {
                24
            } else if abi >= 4 {
                16
            } else {
                8
            };
            // Info: (20261219 - Luphia) SAFETY: attr 在呼叫期間有效，size 不超過結構大小。
            let fd = check(
                unsafe {
                    libc::syscall(
                        SYS_CREATE_RULESET,
                        &attr as *const RulesetAttr,
                        size as usize,
                        0u32,
                    )
                },
                "landlock_create_ruleset",
            )?;
            // Info: (20261219 - Luphia) SAFETY: 系統呼叫剛回傳的新 fd，由 OwnedFd 接管。
            Ok(Ruleset {
                fd: unsafe { OwnedFd::from_raw_fd(fd as RawFd) },
            })
        }

        fn allow_path(&self, path: &Path, access: u64) -> io::Result<()> {
            let c = CString::new(path.as_os_str().as_bytes())?;
            // Info: (20261219 - Luphia) SAFETY: 以 O_PATH 開啟路徑，取得的 fd 由 OwnedFd 接管。
            let fd = unsafe { libc::open(c.as_ptr(), libc::O_PATH | libc::O_CLOEXEC) };
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = unsafe { OwnedFd::from_raw_fd(fd) };
            let is_dir = std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false);
            let attr = PathBeneathAttr {
                allowed_access: if is_dir { access } else { access & FILE_RIGHTS },
                parent_fd: fd.as_raw_fd(),
            };
            // Info: (20261219 - Luphia) SAFETY: attr 在呼叫期間有效。
            check(
                unsafe {
                    libc::syscall(
                        SYS_ADD_RULE,
                        self.fd.as_raw_fd(),
                        RULE_PATH_BENEATH,
                        &attr as *const PathBeneathAttr,
                        0u32,
                    )
                },
                "landlock_add_rule(path)",
            )?;
            Ok(())
        }
    }

    // Info: (20261219 - Luphia) ---- 命名空間與掛載 ----

    fn write_file(path: &str, data: &str) -> io::Result<()> {
        std::fs::OpenOptions::new()
            .write(true)
            .open(path)?
            .write_all(data.as_bytes())
            .map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))
    }

    fn cstr(p: &Path) -> io::Result<CString> {
        Ok(CString::new(p.as_os_str().as_bytes())?)
    }

    fn mount(
        src: Option<&str>,
        target: &Path,
        fstype: Option<&str>,
        flags: libc::c_ulong,
        data: Option<&str>,
    ) -> io::Result<()> {
        let src = src.map(CString::new).transpose()?;
        let fstype = fstype.map(CString::new).transpose()?;
        let data = data.map(CString::new).transpose()?;
        let t = cstr(target)?;
        let p = |c: &Option<CString>| c.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
        // Info: (20261219 - Luphia) SAFETY: 所有指標都指向本函式內存活的 CString 或為 NULL。
        let r = unsafe { libc::mount(p(&src), t.as_ptr(), p(&fstype), flags, p(&data).cast()) };
        if r < 0 {
            let e = io::Error::last_os_error();
            return Err(io::Error::new(
                e.kind(),
                format!("mount {}: {e}", target.display()),
            ));
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 重新掛成唯讀時要保留原本被鎖定的旗標，否則在 user namespace 內會被拒絕。
    fn locked_flags(p: &Path) -> io::Result<libc::c_ulong> {
        let c = cstr(p)?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // Info: (20261219 - Luphia) SAFETY: st 是有效的輸出緩衝區。
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } < 0 {
            return Err(io::Error::last_os_error());
        }
        let mut f = 0;
        for (st_flag, ms) in [
            (libc::ST_NOSUID, libc::MS_NOSUID),
            (libc::ST_NODEV, libc::MS_NODEV),
            (libc::ST_NOEXEC, libc::MS_NOEXEC),
            (libc::ST_NOATIME, libc::MS_NOATIME),
            (libc::ST_NODIRATIME, libc::MS_NODIRATIME),
            (libc::ST_RELATIME, libc::MS_RELATIME),
        ] {
            if st.f_flag & st_flag != 0 {
                f |= ms;
            }
        }
        Ok(f)
    }

    fn enter_namespaces() -> io::Result<()> {
        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        // Info: (20261219 - Luphia) SAFETY: unshare 只改變本程序的命名空間。
        if unsafe { libc::unshare(libc::CLONE_NEWUSER | libc::CLONE_NEWNS | libc::CLONE_NEWNET) }
            < 0
        {
            let e = io::Error::last_os_error();
            return Err(io::Error::new(e.kind(), format!("unshare: {e}")));
        }
        write_file("/proc/self/setgroups", "deny")?;
        write_file("/proc/self/uid_map", &format!("{uid} {uid} 1"))?;
        write_file("/proc/self/gid_map", &format!("{gid} {gid} 1"))?;
        mount(
            None,
            Path::new("/"),
            None,
            libc::MS_REC | libc::MS_PRIVATE,
            None,
        )
    }

    fn hide(p: &Path) -> io::Result<()> {
        match std::fs::symlink_metadata(p) {
            Err(_) => Ok(()), // Info: (20261219 - Luphia) 不存在就沒有東西要藏
            Ok(m) if m.is_dir() => mount(
                Some("tmpfs"),
                p,
                Some("tmpfs"),
                libc::MS_NOSUID | libc::MS_NODEV | libc::MS_NOEXEC,
                Some("size=4k,mode=000"),
            ),
            Ok(_) => mount(Some("/dev/null"), p, None, libc::MS_BIND, None),
        }
    }

    fn protect(p: &Path) -> io::Result<()> {
        if !p.exists() {
            return Ok(());
        }
        mount(
            Some(&p.display().to_string()),
            p,
            None,
            libc::MS_BIND | libc::MS_REC,
            None,
        )?;
        let f = locked_flags(p)?;
        mount(
            None,
            p,
            None,
            libc::MS_BIND | libc::MS_REMOUNT | libc::MS_RDONLY | f,
            None,
        )
    }

    fn loopback_up() -> io::Result<()> {
        // Info: (20261219 - Luphia) SAFETY: 建立一個暫時的 socket 只為了 ioctl；ifreq 以零初始化後填入介面名稱。
        unsafe {
            let fd = libc::socket(libc::AF_INET, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let fd = OwnedFd::from_raw_fd(fd);
            let mut ifr: libc::ifreq = std::mem::zeroed();
            for (i, b) in b"lo\0".iter().enumerate() {
                ifr.ifr_name[i] = *b as libc::c_char;
            }
            if libc::ioctl(fd.as_raw_fd(), libc::SIOCGIFFLAGS, &mut ifr) < 0 {
                return Err(io::Error::last_os_error());
            }
            ifr.ifr_ifru.ifru_flags |= (libc::IFF_UP | libc::IFF_RUNNING) as libc::c_short;
            if libc::ioctl(fd.as_raw_fd(), libc::SIOCSIFFLAGS, &ifr) < 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn pipe(mut a: impl Read, mut b: impl Write, done: impl FnOnce()) {
        let _ = io::copy(&mut a, &mut b);
        done();
    }

    /// Info: (20261219 - Luphia) 命名空間內 127.0.0.1:port → 命名空間外的代理 Unix socket。
    fn start_bridge(port: u16, sock: PathBuf) -> io::Result<()> {
        let l = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
        thread::spawn(move || {
            for c in l.incoming().flatten() {
                let sock = sock.clone();
                thread::spawn(move || {
                    let Ok(u) = crate::proxy::connect_unix(&sock) else {
                        let _ = c.shutdown(Shutdown::Both);
                        return;
                    };
                    let (c2, u2) = match (c.try_clone(), u.try_clone()) {
                        (Ok(a), Ok(b)) => (a, b),
                        _ => return,
                    };
                    let u_for_close = u.try_clone().ok();
                    let t = thread::spawn(move || {
                        pipe(c2, u2, move || {
                            if let Some(u) = u_for_close {
                                let _ = u.shutdown(Shutdown::Write);
                            }
                        })
                    });
                    let c3 = c.try_clone().ok();
                    pipe(u, c, move || {
                        if let Some(c) = c3 {
                            let _ = c.shutdown(Shutdown::Write);
                        }
                    });
                    let _ = t.join();
                });
            }
        });
        Ok(())
    }

    /// Info: (20261219 - Luphia) `borg-sandbox <config.json> -- <argv...>` 的本體。回傳子程序的結束碼；被訊號終止時以同一個訊號結束自己。
    pub fn run_shim(cfg: &SandboxConfig, argv: &[String]) -> i32 {
        if argv.is_empty() {
            fail("no command");
        }
        let abi = landlock_abi();
        if abi < cfg.min_abi.max(1) {
            fail(format!(
                "landlock ABI {abi} < required {}",
                cfg.min_abi.max(1)
            ));
        }
        let fs = fs_rights(abi);
        // Info: (20261219 - Luphia) 網路由命名空間隔離（命名空間內只有代理橋接與工具自己的服務），不再以 Landlock 限制 TCP，
        // Info: (20261219 - Luphia) 以免工具在本機啟動的測試服務無法連線。
        let net = 0;
        let scoped = if abi >= 6 {
            SCOPE_ABSTRACT_UNIX | SCOPE_SIGNAL
        } else {
            0
        };

        if let Err(e) = enter_namespaces() {
            fail(e);
        }
        let allowed: Vec<&Path> = [&cfg.workdir, &cfg.tmpdir]
            .into_iter()
            .chain(cfg.rw_paths.iter())
            .chain(cfg.ro_paths.iter())
            .map(|p| p.as_path())
            .chain(cfg.proxy_socket.as_deref())
            .collect();
        let defaults = DEFAULT_HIDDEN
            .iter()
            .map(Path::new)
            .filter(|d| !allowed.iter().any(|a| a.starts_with(d)))
            .filter(|d| {
                std::fs::symlink_metadata(d)
                    .map(|m| m.is_dir())
                    .unwrap_or(false)
            });
        for p in cfg.hidden.iter().map(|p| p.as_path()).chain(defaults) {
            if let Err(e) = hide(p) {
                fail(e);
            }
        }
        for p in &cfg.protected {
            if let Err(e) = protect(p) {
                fail(e);
            }
        }
        if let Err(e) = loopback_up() {
            fail(format!("loopback: {e}"));
        }
        if let Some(sock) = &cfg.proxy_socket {
            if let Err(e) = start_bridge(cfg.proxy_port, sock.clone()) {
                fail(format!("proxy bridge: {e}"));
            }
        }

        let rs = match Ruleset::new(abi, fs, net, scoped) {
            Ok(r) => r,
            Err(e) => fail(e),
        };
        let ro = FS_EXECUTE | FS_READ_FILE | FS_READ_DIR;
        let mut ro_paths: Vec<PathBuf> = SYSTEM_RO.iter().map(PathBuf::from).collect();
        ro_paths.extend(cfg.ro_paths.iter().cloned());
        if let Ok(me) = std::env::current_exe() {
            ro_paths.push(me);
        }
        for p in ro_paths.iter().filter(|p| p.exists()) {
            if let Err(e) = rs.allow_path(p, ro) {
                fail(format!("{}: {e}", p.display()));
            }
        }
        let mut rw_paths = vec![cfg.workdir.clone(), cfg.tmpdir.clone()];
        rw_paths.extend(cfg.rw_paths.iter().cloned());
        for p in &rw_paths {
            if let Err(e) = rs.allow_path(p, fs) {
                fail(format!("{}: {e}", p.display()));
            }
        }
        for dev in ["/dev/null", "/dev/zero", "/dev/full", "/dev/tty"] {
            let _ = rs.allow_path(
                Path::new(dev),
                FS_READ_FILE | FS_WRITE_FILE | (fs & FS_TRUNCATE),
            );
        }
        for dev in ["/dev/urandom", "/dev/random"] {
            let _ = rs.allow_path(Path::new(dev), FS_READ_FILE);
        }

        // Info: (20261219 - Luphia) 本程序成為收養者，等子程序與其後代結束
        unsafe {
            libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
        }
        let ruleset_fd = rs.fd.as_raw_fd();
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]).current_dir(&cfg.workdir);
        // Info: (20261219 - Luphia) SAFETY: pre_exec 在 fork 後、exec 前執行，只做不配置記憶體的系統呼叫。
        unsafe {
            cmd.pre_exec(move || {
                if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                if libc::syscall(SYS_RESTRICT_SELF, ruleset_fd, 0u32) < 0 {
                    return Err(io::Error::last_os_error());
                }
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
                Ok(())
            });
        }
        let status = match cmd.status() {
            Ok(s) => s,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    || e.kind() == io::ErrorKind::PermissionDenied =>
            {
                eprintln!("borg-sandbox: {}: {e}", argv[0]);
                return 127;
            }
            Err(e) => fail(format!("spawn: {e}")),
        };
        // Info: (20261219 - Luphia) 回收其他已成為孤兒的後代
        loop {
            let mut st = 0;
            if unsafe { libc::waitpid(-1, &mut st, libc::WNOHANG) } <= 0 {
                break;
            }
        }
        if let Some(sig) = status.signal() {
            unsafe {
                libc::signal(sig, libc::SIG_DFL);
                libc::raise(sig);
            }
            128 + sig
        } else {
            status.code().unwrap_or(1)
        }
    }

    /// Info: (20261219 - Luphia) 自檢用的探測（在沙箱內執行）：連得上回傳 0，連不上回傳 1。
    pub fn probe(kind: &str, target: &str) -> i32 {
        let ok = match kind {
            "tcp" => TcpStream::connect(target).is_ok(),
            "unix" => crate::proxy::connect_unix(Path::new(target)).is_ok(),
            "read" => std::fs::read(target).is_ok() || std::fs::read_dir(target).is_ok(),
            "write" => std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(target)
                .is_ok(),
            // Info: (20261219 - Luphia) 經代理以 CONNECT 連到 host:443，收到 200 表示放行
            "proxy" => {
                let port = std::env::var("BORG_PROBE_PROXY_PORT").unwrap_or_else(|_| "3128".into());
                match TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap_or(3128))) {
                    Ok(mut s) => {
                        let _ = write!(
                            s,
                            "CONNECT {target}:443 HTTP/1.1\r\nHost: {target}:443\r\n\r\n"
                        );
                        let mut buf = [0u8; 64];
                        let n = s.read(&mut buf).unwrap_or(0);
                        String::from_utf8_lossy(&buf[..n]).contains(" 200 ")
                    }
                    Err(_) => false,
                }
            }
            _ => false,
        };
        if ok {
            0
        } else {
            1
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::probe;

/// Info: (20261219 - Luphia) 非 Linux：沒有沙箱，工具一律拒絕執行。
#[cfg(not(target_os = "linux"))]
pub fn run_shim(_cfg: &SandboxConfig, _argv: &[String]) -> i32 {
    eprintln!("{UNAVAILABLE_MARKER} sandbox requires Linux (use the Docker deployment)");
    EXIT_UNAVAILABLE
}

#[cfg(not(target_os = "linux"))]
pub fn landlock_abi() -> i32 {
    0
}

#[cfg(not(target_os = "linux"))]
pub fn probe(_kind: &str, _target: &str) -> i32 {
    1
}

// Info: (20261219 - Luphia) ---------- Kernel 端：以沙箱執行一個指令 ----------

use crate::proxy::{Decision, EgressProxy, ProxyPolicy};
use crate::runner::{self, CancelToken, Dispatcher, ExecReport, RunSpec};
use std::path::Path;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum SandboxError {
    /// Info: (20261219 - Luphia) 沙箱無法建立（故障閉鎖）；指令沒有執行。
    #[error("sandbox unavailable: {0}")]
    Unavailable(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Info: (20261219 - Luphia) Kernel 用的沙箱執行器。
#[derive(Clone)]
pub struct Sandbox {
    shim: PathBuf,
    /// Info: (20261219 - Luphia) 放代理 socket 的目錄（不能在隱藏清單內）。
    run_dir: PathBuf,
    /// Info: (20261219 - Luphia) 一律隱藏的路徑：`state/` 與 `droned` socket 所在目錄。
    always_hidden: Vec<PathBuf>,
    /// Info: (20261219 - Luphia) 對有登記憑證的網域終止 TLS（HTTPS 憑證替換）。
    tls: Option<std::sync::Arc<crate::tls::TlsMitm>>,
}

impl Sandbox {
    pub fn new(
        shim: impl Into<PathBuf>,
        run_dir: impl Into<PathBuf>,
        always_hidden: Vec<PathBuf>,
    ) -> Sandbox {
        Sandbox {
            shim: shim.into(),
            run_dir: run_dir.into(),
            always_hidden,
            tls: None,
        }
    }

    pub fn with_tls(mut self, tls: std::sync::Arc<crate::tls::TlsMitm>) -> Sandbox {
        self.tls = Some(tls);
        self
    }

    /// Info: (20261219 - Luphia) 與目前執行檔放在同一個目錄的 `borg-sandbox`。
    pub fn locate_shim() -> Option<PathBuf> {
        let me = std::env::current_exe().ok()?;
        let p = me.parent()?.join("borg-sandbox");
        p.exists().then_some(p)
    }

    /// Info: (20261219 - Luphia) 在沙箱內執行 `spec`。`policy` 為 `None` 時完全不能連網。
    pub fn run(
        &self,
        cfg: &SandboxConfig,
        policy: Option<ProxyPolicy>,
        spec: &RunSpec,
        cancel: &CancelToken,
        events: &Mutex<Dispatcher>,
    ) -> Result<(ExecReport, Vec<Decision>), SandboxError> {
        let mut cfg = cfg.clone();
        cfg.hidden.extend(self.always_hidden.iter().cloned());
        crate::runner::private_dir(&self.run_dir)?;
        crate::runner::private_dir(&cfg.tmpdir)?;
        let proxy = match policy {
            Some(p) => {
                let (path, f) = crate::runner::private_temp(&self.run_dir, ".sock")?;
                drop(f);
                if let (Some(tls), false) = (&self.tls, p.credentials.is_empty()) {
                    let bundle = cfg.tmpdir.join("borg-ca-bundle.pem");
                    tls.ca.write_bundle(&bundle)?;
                    cfg.ca_bundle = Some(bundle);
                }
                let proxy = EgressProxy::start_tls(&path, p, self.tls.clone())?;
                cfg.proxy_socket = Some(path);
                Some(proxy)
            }
            None => None,
        };
        let mut argv = vec![
            self.shim.display().to_string(),
            "run".into(),
            serde_json::to_string(&cfg).map_err(|e| SandboxError::Unavailable(e.to_string()))?,
            "--".into(),
        ];
        argv.extend(spec.argv.iter().cloned());
        let mut env = spec.env.clone();
        env.retain(|(k, _)| !cfg.env().iter().any(|(k2, _)| k2 == k));
        env.extend(cfg.env());
        let wrapped = RunSpec {
            argv,
            cwd: cfg.workdir.clone(),
            env,
            timeout: spec.timeout,
            output_cap: spec.output_cap,
            stdin: spec.stdin.clone(),
            egress: None,
        };
        let report = runner::run(&wrapped, cancel, events)?;
        if report.exit_code == Some(EXIT_UNAVAILABLE) {
            if let Some(line) = report
                .stderr
                .lines()
                .find(|l| l.starts_with(UNAVAILABLE_MARKER))
            {
                return Err(SandboxError::Unavailable(
                    line[UNAVAILABLE_MARKER.len()..].trim().to_owned(),
                ));
            }
        }
        let decisions = proxy.map(|p| p.decisions()).unwrap_or_default();
        Ok((report, decisions))
    }

    /// Info: (20261219 - Luphia)
    /// 啟動自檢（PLAN §10.6）：在沙箱內試連鏈節點 RPC、`droned` socket 與一個未宣告的網域，
    /// 並試讀隱藏的路徑，全部都必須失敗；同時確認工作目錄可寫（沙箱不是壞到什麼都做不了）。
    pub fn self_check(
        &self,
        cfg: &SandboxConfig,
        chain_rpc: &str,
        rpc_socket: &Path,
    ) -> Result<(), String> {
        let shim = self.shim.display().to_string();
        let mut probes: Vec<(String, String, bool)> = vec![
            ("tcp".into(), chain_rpc.into(), false),
            ("unix".into(), rpc_socket.display().to_string(), false),
            ("proxy".into(), "undeclared.invalid".into(), false),
            (
                "write".into(),
                cfg.workdir.join(".borg-selfcheck").display().to_string(),
                true,
            ),
        ];
        for h in &self.always_hidden {
            probes.push(("read".into(), h.display().to_string(), false));
        }
        for (kind, target, expect) in probes {
            let spec = RunSpec {
                argv: vec![shim.clone(), "probe".into(), kind.clone(), target.clone()],
                cwd: cfg.workdir.clone(),
                env: vec![("PATH".into(), "/usr/bin:/bin".into())],
                timeout: std::time::Duration::from_secs(20),
                output_cap: 4096,
                stdin: None,
                egress: None,
            };
            let policy = Some(ProxyPolicy::default());
            let (r, _) = self
                .run(
                    cfg,
                    policy,
                    &spec,
                    &CancelToken::new(),
                    &Mutex::new(Dispatcher::new()),
                )
                .map_err(|e| e.to_string())?;
            let reached = r.exit_code == Some(0);
            if reached != expect {
                return Err(format!(
                    "self-check failed: {kind} {target} {}",
                    if reached {
                        "was reachable"
                    } else {
                        "was not reachable"
                    }
                ));
            }
        }
        let _ = std::fs::remove_file(cfg.workdir.join(".borg-selfcheck"));
        Ok(())
    }
}

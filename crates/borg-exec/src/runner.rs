//! Info: (20261219 - Luphia)
//! 子程序執行與防禦規則（PLAN §9.2「防禦規則」，M1 驗收每條都有自動化測試）：
//!
//! 1. 執行結果分開回報 exit code、signal、逾時、截斷、記憶體不足；只有「正常結束、exit 0、未截斷」才算通過。
//! 2. 子程序環境清除帶憑證的變數。
//! 3. 暫存檔放在私有目錄、隨機名稱、權限 0600、獨占開啟。
//! 4. 刪除前先檢查符號連結：連結只移除本身；遞迴刪除只用於確認是實體目錄的路徑。
//! 5. 取消或逾時時，先關閉事件監聽，再終止整個程序樹，等子程序都結束才算完成；
//!    監聽器的例外攔在分派器內並記錄，不影響其他監聽器。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

// Info: (20261219 - Luphia) ---------- 1. 執行報告 ----------

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ExecReport {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub cancelled: bool,
    /// Info: (20261219 - Luphia) 輸出超過上限被截斷。
    pub truncated: bool,
    /// Info: (20261219 - Luphia) 被 Kernel 以外的 SIGKILL 終止（記憶體不足或 cgroup 上限，最可能的原因）。
    pub oom: bool,
    pub stdout: String,
    pub stderr: String,
    pub duration_ms: u64,
}

impl ExecReport {
    /// Info: (20261219 - Luphia) 裁判通過的唯一條件：正常結束、exit 0、未截斷（也沒有逾時、取消或記憶體不足）。
    pub fn passed(&self) -> bool {
        self.exit_code == Some(0)
            && self.signal.is_none()
            && !self.timed_out
            && !self.cancelled
            && !self.truncated
            && !self.oom
    }

    /// Info: (20261219 - Luphia) 給模型看的一行摘要。
    pub fn status_line(&self) -> String {
        let mut parts = Vec::new();
        match (self.exit_code, self.signal) {
            (Some(c), _) => parts.push(format!("exit {c}")),
            (None, Some(s)) => parts.push(format!("signal {s}")),
            _ => parts.push("no status".into()),
        }
        for (flag, name) in [
            (self.timed_out, "timed out"),
            (self.cancelled, "cancelled"),
            (self.truncated, "output truncated"),
            (self.oom, "out of memory"),
        ] {
            if flag {
                parts.push(name.into());
            }
        }
        parts.join(", ")
    }
}

// Info: (20261219 - Luphia) ---------- 2. 環境變數 ----------

/// Info: (20261219 - Luphia) 名稱含這些字（不分大小寫）的變數一律清除。
const SECRET_MARKERS: &[&str] = &[
    "KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "PASSWD",
    "PASS",
    "CREDENTIAL",
    "AUTH",
    "COOKIE",
    "SESSION",
    "PRIVATE",
    "SIGNATURE",
    "CERT",
];
/// Info: (20261219 - Luphia) 明列清單：名稱不含上面的字、但帶憑證或會洩漏內部介面的變數。
const SECRET_NAMES: &[&str] = &[
    "DATABASE_URL",
    "REDIS_URL",
    "MONGODB_URI",
    "AMQP_URL",
    "SSH_AUTH_SOCK",
    "GPG_AGENT_INFO",
    "DOCKER_HOST",
    "KUBECONFIG",
    "NETRC",
    "PGPASSFILE",
    "BORG_RPC_SOCKET",
    "BORG_STATE_DIR",
];

pub fn is_secret_var(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    SECRET_NAMES.contains(&up.as_str()) || SECRET_MARKERS.iter().any(|m| up.contains(m))
}

/// Info: (20261219 - Luphia) 清除帶憑證的變數後的環境。
pub fn scrub_env<I: IntoIterator<Item = (String, String)>>(vars: I) -> Vec<(String, String)> {
    vars.into_iter()
        .filter(|(k, _)| !is_secret_var(k))
        .collect()
}

// Info: (20261219 - Luphia) ---------- 3. 暫存檔 ----------

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut buf = vec![0u8; bytes];
    File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}

/// Info: (20261219 - Luphia) 建立（或確認）私有目錄：權限 0700，且不是符號連結。
pub fn private_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "private dir is a symlink",
            ))
        }
        Ok(m) if !m.is_dir() => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "not a directory",
            ))
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::create_dir_all(path)?,
        Err(e) => return Err(e),
    }
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

/// Info: (20261219 - Luphia) 在私有目錄裡建立暫存檔：隨機名稱、0600、獨占開啟（已存在就失敗，不會打開別人放的檔案或連結）。
pub fn private_temp(dir: &Path, suffix: &str) -> io::Result<(PathBuf, File)> {
    private_dir(dir)?;
    for _ in 0..8 {
        let p = dir.join(format!("tmp-{}{suffix}", random_hex(12)?));
        match OpenOptions::new()
            .write(true)
            .read(true)
            .create_new(true)
            .mode(0o600)
            .open(&p)
        {
            Ok(f) => return Ok((p, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not create a unique temp file",
    ))
}

// Info: (20261219 - Luphia) ---------- 4. 安全刪除 ----------

#[derive(Debug, PartialEq, Eq)]
pub enum Removed {
    Link,
    File,
    Dir,
    Missing,
}

/// Info: (20261219 - Luphia)
/// 刪除路徑。符號連結只移除連結本身、不跟隨；`recursive` 只用於確認是實體目錄的路徑
/// （目錄內的符號連結同樣只移除連結）。
pub fn safe_remove(path: &Path, recursive: bool) -> io::Result<Removed> {
    let m = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Removed::Missing),
        Err(e) => return Err(e),
    };
    let ft = m.file_type();
    if ft.is_symlink() {
        fs::remove_file(path)?;
        Ok(Removed::Link)
    } else if ft.is_dir() {
        if recursive {
            remove_tree(path)?;
        } else {
            fs::remove_dir(path)?;
        }
        Ok(Removed::Dir)
    } else {
        fs::remove_file(path)?;
        Ok(Removed::File)
    }
}

fn remove_tree(dir: &Path) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if entry.file_type()?.is_dir() {
            remove_tree(&p)?;
        } else {
            fs::remove_file(&p)?; // Info: (20261219 - Luphia) 檔案與符號連結都只移除項目本身
        }
    }
    fs::remove_dir(dir)
}

// Info: (20261219 - Luphia) ---------- 5. 事件監聽與程序樹 ----------

/// Info: (20261219 - Luphia) 執行過程中的事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RunEvent {
    Started { pid: u32 },
    Output { stream: &'static str, bytes: usize },
    Finished,
}

type Listener = Box<dyn FnMut(&RunEvent) + Send>;

/// Info: (20261219 - Luphia) 事件分派器。監聽器的 panic 攔在這裡並記錄，不影響其他監聽器。
#[derive(Default)]
pub struct Dispatcher {
    listeners: Vec<Listener>,
    closed: bool,
    pub errors: Vec<String>,
}

impl Dispatcher {
    pub fn new() -> Dispatcher {
        Dispatcher::default()
    }

    pub fn subscribe(&mut self, l: impl FnMut(&RunEvent) + Send + 'static) {
        self.listeners.push(Box::new(l));
    }

    pub fn close(&mut self) {
        self.closed = true;
        self.listeners.clear();
    }

    pub fn is_closed(&self) -> bool {
        self.closed
    }

    pub fn dispatch(&mut self, ev: &RunEvent) {
        if self.closed {
            return;
        }
        for (i, l) in self.listeners.iter_mut().enumerate() {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| l(ev)));
            if let Err(p) = r {
                let msg = p
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| p.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "listener panicked".into());
                self.errors.push(format!("listener {i}: {msg}"));
            }
        }
    }
}

/// Info: (20261219 - Luphia) 取消訊號。
#[derive(Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> CancelToken {
        CancelToken::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Info: (20261219 - Luphia) 一次執行的規格。
#[derive(Clone, Debug)]
pub struct RunSpec {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    /// Info: (20261219 - Luphia) 子程序看到的完整環境（呼叫者先經 [`scrub_env`]）。
    pub env: Vec<(String, String)>,
    pub timeout: Duration,
    /// Info: (20261219 - Luphia) stdout 與 stderr 各自的上限（位元組）。
    pub output_cap: usize,
    pub stdin: Option<Vec<u8>>,
    /// Info: (20261219 - Luphia)
    /// 這次執行可以連的網域（PLAN §4.1：工具只能連 TOOL.md 的 `network` 宣告的網域）。`Some` 時沙箱的
    /// 出口代理只允許這些網域、不帶任何憑證，空的就完全不能連網；`None` 時用執行器的設定。
    pub egress: Option<Vec<String>>,
}

impl RunSpec {
    pub fn new(argv: Vec<String>, cwd: impl Into<PathBuf>) -> RunSpec {
        RunSpec {
            argv,
            cwd: cwd.into(),
            env: scrub_env(std::env::vars()),
            timeout: Duration::from_secs(600),
            output_cap: 64 * 1024,
            stdin: None,
            egress: None,
        }
    }
}

#[allow(unsafe_code)]
fn kill_group(pgid: u32, sig: i32) -> bool {
    // Info: (20261219 - Luphia) SAFETY: kill(2) 只送訊號，不碰本程序的記憶體；負的 pid 表示整個程序群組。
    unsafe { libc::kill(-(pgid as libc::pid_t), sig) == 0 }
}

fn group_alive(pgid: u32) -> bool {
    kill_group(pgid, 0)
}

/// Info: (20261219 - Luphia) 讓本程序成為子程序的收養者：孫程序變成孤兒時改由本程序收養，才能等它們真正結束並回收。
#[allow(unsafe_code)]
fn become_subreaper() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // Info: (20261219 - Luphia) SAFETY: prctl(PR_SET_CHILD_SUBREAPER, 1) 只設定本程序的旗標。
        #[cfg(target_os = "linux")]
        unsafe {
            libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
        }
    });
}

/// Info: (20261219 - Luphia) 回收群組內已結束的程序（收養來的孤兒也在內）。
#[allow(unsafe_code)]
fn reap_group(pgid: u32) {
    loop {
        let mut status = 0;
        // Info: (20261219 - Luphia) SAFETY: waitpid 寫入本地變數 status；WNOHANG 不阻塞。
        let r = unsafe { libc::waitpid(-(pgid as libc::pid_t), &mut status, libc::WNOHANG) };
        if r <= 0 {
            break;
        }
    }
}

fn reader(mut r: impl Read + Send + 'static, cap: usize) -> thread::JoinHandle<(Vec<u8>, bool)> {
    thread::spawn(move || {
        let mut kept = Vec::new();
        let mut truncated = false;
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let room = cap.saturating_sub(kept.len());
                    if n > room {
                        truncated = true;
                    }
                    kept.extend_from_slice(&buf[..n.min(room)]);
                }
            }
        }
        (kept, truncated)
    })
}

fn lock(d: &Mutex<Dispatcher>) -> std::sync::MutexGuard<'_, Dispatcher> {
    d.lock().unwrap_or_else(|e| e.into_inner())
}

/// Info: (20261219 - Luphia)
/// 執行一個子程序。子程序自成一個程序群組；逾時或取消時先關閉監聽，再對整個群組送 SIGKILL，
/// 並等到群組內沒有任何程序才回傳。
pub fn run(
    spec: &RunSpec,
    cancel: &CancelToken,
    events: &Mutex<Dispatcher>,
) -> io::Result<ExecReport> {
    become_subreaper();
    let start = Instant::now();
    let (prog, args) = spec
        .argv
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty argv"))?;
    let mut cmd = Command::new(prog);
    cmd.args(args)
        .current_dir(&spec.cwd)
        .env_clear()
        .envs(spec.env.iter().map(|(k, v)| (k, v)))
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let mut child = cmd.spawn().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => io::Error::new(
            io::ErrorKind::NotFound,
            format!("找不到指令 `{prog}`（這台機器沒有安裝，或名稱寫錯）"),
        ),
        _ => e,
    })?;
    let pgid = child.id();
    lock(events).dispatch(&RunEvent::Started { pid: pgid });

    if let Some(input) = spec.stdin.clone() {
        if let Some(mut w) = child.stdin.take() {
            thread::spawn(move || {
                let _ = w.write_all(&input);
            });
        }
    }
    let out = reader(child.stdout.take().expect("piped"), spec.output_cap);
    let err = reader(child.stderr.take().expect("piped"), spec.output_cap);

    let mut report = ExecReport::default();
    let mut we_killed = false;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        let timed_out = start.elapsed() >= spec.timeout;
        if timed_out || cancel.is_cancelled() {
            report.timed_out = timed_out;
            report.cancelled = !timed_out;
            lock(events).close(); // Info: (20261219 - Luphia) 先關閉事件監聽
            kill_group(pgid, libc::SIGKILL); // Info: (20261219 - Luphia) 再終止整個程序樹
            we_killed = true;
            break child.wait()?;
        }
        thread::sleep(Duration::from_millis(5));
    };
    // Info: (20261219 - Luphia) 主程序結束後，群組裡可能還有背景子程序：取消／逾時時一律終止並等它們結束；
    // Info: (20261219 - Luphia) 正常結束時也不留下孤兒程序。
    if group_alive(pgid) {
        kill_group(pgid, libc::SIGKILL);
        let deadline = Instant::now() + Duration::from_secs(5);
        while group_alive(pgid) && Instant::now() < deadline {
            reap_group(pgid);
            thread::sleep(Duration::from_millis(2));
        }
    }
    let (o, ot) = out.join().unwrap_or_default();
    let (e, et) = err.join().unwrap_or_default();
    lock(events).dispatch(&RunEvent::Output {
        stream: "stdout",
        bytes: o.len(),
    });
    lock(events).dispatch(&RunEvent::Output {
        stream: "stderr",
        bytes: e.len(),
    });
    report.stdout = String::from_utf8_lossy(&o).into_owned();
    report.stderr = String::from_utf8_lossy(&e).into_owned();
    report.truncated = ot || et;
    report.exit_code = status.code();
    report.signal = status.signal();
    report.oom = !we_killed && status.signal() == Some(libc::SIGKILL);
    report.duration_ms = start.elapsed().as_millis() as u64;
    lock(events).dispatch(&RunEvent::Finished);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("borg-runner-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn sh(script: &str) -> RunSpec {
        RunSpec::new(
            vec!["/bin/sh".into(), "-c".into(), script.into()],
            std::env::temp_dir(),
        )
    }

    fn go(spec: &RunSpec) -> ExecReport {
        run(spec, &CancelToken::new(), &Mutex::new(Dispatcher::new())).unwrap()
    }

    #[test]
    fn rule1_only_clean_exit_zero_passes() {
        assert!(go(&sh("echo ok")).passed());
        let r = go(&sh("exit 3"));
        assert_eq!(r.exit_code, Some(3));
        assert!(!r.passed());
        let r = go(&sh("kill -TERM $$"));
        assert_eq!(r.signal, Some(libc::SIGTERM));
        assert!(!r.passed());
        let mut s = sh("head -c 100000 /dev/zero");
        s.output_cap = 1000;
        let r = go(&s);
        assert!(r.truncated && r.exit_code == Some(0));
        assert!(!r.passed(), "truncated output cannot pass");
        assert_eq!(r.stdout.len(), 1000);
        let mut s = sh("sleep 5");
        s.timeout = Duration::from_millis(100);
        let r = go(&s);
        assert!(r.timed_out && !r.passed());
        assert!(r.status_line().contains("timed out"));
        // Info: (20261219 - Luphia) 不是 Kernel 送出的 SIGKILL 視為記憶體不足
        let r = go(&sh("kill -KILL $$"));
        assert!(r.oom && !r.passed());
    }

    #[test]
    fn rule2_secret_variables_are_scrubbed() {
        let vars = vec![
            ("PATH".into(), "/bin".into()),
            ("OPENAI_API_KEY".into(), "sk".into()),
            ("GITHUB_TOKEN".into(), "t".into()),
            ("db_password".into(), "p".into()),
            ("DATABASE_URL".into(), "postgres://u:p@h/db".into()),
            ("SSH_AUTH_SOCK".into(), "/tmp/agent".into()),
            ("HOME".into(), "/home/d".into()),
        ];
        let kept: Vec<String> = scrub_env(vars).into_iter().map(|(k, _)| k).collect();
        assert_eq!(kept, ["PATH", "HOME"]);
        let mut s = sh("env");
        s.env = scrub_env(vec![
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("MY_SECRET".into(), "x".into()),
        ]);
        let r = go(&s);
        assert!(r.stdout.contains("PATH=") && !r.stdout.contains("MY_SECRET"));
    }

    #[test]
    fn rule3_private_temp_files() {
        let d = tmp("temp").join("private");
        let (p1, mut f) = private_temp(&d, ".txt").unwrap();
        let (p2, _) = private_temp(&d, ".txt").unwrap();
        assert_ne!(p1, p2);
        f.write_all(b"x").unwrap();
        assert_eq!(
            fs::metadata(&p1).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(
            fs::metadata(&d).unwrap().permissions().mode() & 0o777,
            0o700
        );
        // Info: (20261219 - Luphia) 私有目錄被換成符號連結時拒絕使用
        let link = d.parent().unwrap().join("evil");
        symlink("/tmp", &link).unwrap();
        assert!(private_temp(&link, "").is_err());
    }

    #[test]
    fn rule4_delete_never_follows_symlinks() {
        let d = tmp("rm");
        let victim = d.join("victim");
        fs::create_dir(&victim).unwrap();
        fs::write(victim.join("keep.txt"), "important").unwrap();
        // Info: (20261219 - Luphia) 指向目錄的連結：只移除連結
        let link = d.join("link");
        symlink(&victim, &link).unwrap();
        assert_eq!(safe_remove(&link, true).unwrap(), Removed::Link);
        assert!(victim.join("keep.txt").exists());
        // Info: (20261219 - Luphia) 實體目錄裡的連結：遞迴刪除時也只移除連結
        let work = d.join("work");
        fs::create_dir(&work).unwrap();
        symlink(&victim, work.join("inner")).unwrap();
        fs::write(work.join("a.txt"), "a").unwrap();
        assert_eq!(safe_remove(&work, true).unwrap(), Removed::Dir);
        assert!(!work.exists());
        assert!(victim.join("keep.txt").exists());
        assert_eq!(safe_remove(&work, true).unwrap(), Removed::Missing);
    }

    #[test]
    fn rule5_cancel_closes_listeners_then_kills_tree() {
        let d = tmp("tree");
        let marker = d.join("grandchild-alive");
        // Info: (20261219 - Luphia) 子程序再開一個背景孫程序；取消後兩個都必須結束
        let script = format!(
            "(sleep 0.3; touch {m}) & sleep 0.2; touch {m}.early; wait",
            m = marker.display()
        );
        let events = Mutex::new(Dispatcher::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        events
            .lock()
            .unwrap()
            .subscribe(move |e| s2.lock().unwrap().push(e.clone()));
        events.lock().unwrap().subscribe(|_| panic!("bad listener"));
        let cancel = CancelToken::new();
        let c2 = cancel.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(50));
            c2.cancel();
        });
        let r = run(&sh(&script), &cancel, &events).unwrap();
        assert!(r.cancelled && !r.passed());
        thread::sleep(Duration::from_millis(500));
        assert!(!marker.exists(), "grandchild survived cancellation");
        assert!(!d.join("grandchild-alive.early").exists());
        let d = events.lock().unwrap();
        assert!(d.is_closed());
        // Info: (20261219 - Luphia) 監聽器的 panic 被攔下並記錄，另一個監聽器照樣收到事件
        assert_eq!(d.errors.len(), 1);
        assert!(matches!(seen.lock().unwrap()[0], RunEvent::Started { .. }));
        // Info: (20261219 - Luphia) 關閉後不再收到事件（Finished 沒有送達）
        assert!(!seen.lock().unwrap().contains(&RunEvent::Finished));
    }

    #[test]
    fn background_children_do_not_outlive_a_normal_run() {
        let d = tmp("orphan");
        let marker = d.join("late");
        let r = go(&sh(&format!(
            "(sleep 0.3; touch {}) & echo done",
            marker.display()
        )));
        assert!(r.passed());
        thread::sleep(Duration::from_millis(500));
        assert!(!marker.exists());
    }
}

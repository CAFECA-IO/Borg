//! Info: (20261219 - Luphia)
//! 原生能力（PLAN §3.2）的介面與內建 provider。M1 提供四種基本能力的最小版本：
//!
//! - **sys**：[`Executor`]，本機（[`LocalExecutor`]）或沙箱（[`SandboxExecutor`]）執行指令；寫檔前快照。
//! - **sense**：[`sense_self`]，身體狀態（記憶體、磁碟、負載）。
//! - **net**：經沙箱的出口代理（`borg_exec::proxy`），工具宣告的網域才放行。
//! - **mem**：[`recall`]，在記憶與知識的 Markdown 中找相關的行（M3 換成混合檢索）。

use borg_exec::proxy::ProxyPolicy;
use borg_exec::runner::{self, CancelToken, Dispatcher, ExecReport, RunSpec};
use borg_exec::sandbox::{Sandbox, SandboxConfig, SandboxError};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Info: (20261219 - Luphia) 執行世界：同一個 provider 負責 `sys.exec` 與 shell（換身體時一起換）。
pub trait Executor: Send {
    fn name(&self) -> &str;
    fn run(&mut self, spec: &RunSpec, cancel: &CancelToken) -> Result<ExecReport, String>;
    /// Info: (20261219 - Luphia) 指令以 `fs.allow` 授權的路徑（唯讀、可讀寫）。只有沙箱用得到；本機執行世界沒有邊界可放寬。
    fn set_fs_grants(&mut self, _ro: Vec<PathBuf>, _rw: Vec<PathBuf>) {}
    /// Info: (20261219 - Luphia) 另一個同樣設定的執行器，讓唯讀指令可以同時執行（PLAN §6.1「平行執行」）；不支援時 None（依序執行）。
    fn fork(&self) -> Option<Box<dyn Executor>> {
        None
    }
}

/// Info: (20261219 - Luphia) 直接在本機（drone 的容器）執行；環境變數照樣清除憑證。
pub struct LocalExecutor;

impl Executor for LocalExecutor {
    fn name(&self) -> &str {
        "local"
    }
    fn fork(&self) -> Option<Box<dyn Executor>> {
        Some(Box::new(LocalExecutor))
    }
    fn run(&mut self, spec: &RunSpec, cancel: &CancelToken) -> Result<ExecReport, String> {
        runner::run(spec, cancel, &Mutex::new(Dispatcher::new())).map_err(|e| e.to_string())
    }
}

/// Info: (20261219 - Luphia) 工作目錄內一律唯讀的路徑：git hooks 與 shell 啟動檔（存在才生效）。
pub const PROTECTED_IN_WORKDIR: &[&str] = &[
    ".git/hooks",
    ".git/config",
    ".bashrc",
    ".profile",
    ".zshrc",
    ".envrc",
];

/// Info: (20261219 - Luphia) 在沙箱內執行（工具與程式類動作）。沙箱不可用時一律拒絕（故障閉鎖）。
pub struct SandboxExecutor {
    pub sandbox: Sandbox,
    pub base: SandboxConfig,
    pub policy: Option<ProxyPolicy>,
    /// Info: (20261219 - Luphia) 額外給子程序的環境變數（例如憑證的假值）。
    pub env: Vec<(String, String)>,
    /// Info: (20261219 - Luphia) 指令 `fs.allow` 授權的路徑（Kernel 每次讀到新的指令時更新）。
    pub grants_ro: Vec<PathBuf>,
    pub grants_rw: Vec<PathBuf>,
}

impl Executor for SandboxExecutor {
    fn name(&self) -> &str {
        "sandbox"
    }
    fn fork(&self) -> Option<Box<dyn Executor>> {
        // Info: (20261219 - Luphia) 每次執行的代理 socket 用唯一的暫存名稱，可以同時執行
        Some(Box::new(SandboxExecutor {
            sandbox: self.sandbox.clone(),
            base: self.base.clone(),
            policy: self.policy.clone(),
            env: self.env.clone(),
            grants_ro: self.grants_ro.clone(),
            grants_rw: self.grants_rw.clone(),
        }))
    }
    fn set_fs_grants(&mut self, ro: Vec<PathBuf>, rw: Vec<PathBuf>) {
        self.grants_ro = ro;
        self.grants_rw = rw;
    }
    fn run(&mut self, spec: &RunSpec, cancel: &CancelToken) -> Result<ExecReport, String> {
        let mut cfg = self.base.clone();
        cfg.workdir = spec.cwd.clone();
        cfg.ro_paths.extend(self.grants_ro.iter().cloned());
        cfg.rw_paths.extend(self.grants_rw.iter().cloned());
        // Info: (20261219 - Luphia) 受保護路徑（PLAN §10.6）：即使在可寫的工作目錄內也只能讀
        for rel in PROTECTED_IN_WORKDIR {
            cfg.protected.push(spec.cwd.join(rel));
        }
        // Info: (20261219 - Luphia) 工具的執行只開放它宣告的網域，不帶主人的憑證（PLAN §4.1）
        let policy = match &spec.egress {
            Some(d) if d.is_empty() => None,
            Some(d) => Some(ProxyPolicy {
                domains: d.clone(),
                ..ProxyPolicy::default()
            }),
            None => self.policy.clone(),
        };
        self.sandbox
            .run(&cfg, policy, spec, cancel, &Mutex::new(Dispatcher::new()))
            .map(|(r, _)| r)
            .map_err(|e| match e {
                SandboxError::Unavailable(why) => format!("sandbox unavailable: {why}"),
                other => other.to_string(),
            })
    }
}

/// Info: (20261219 - Luphia) `sense.self`：身體狀態。
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct BodyState {
    pub mem_total_mb: u64,
    pub mem_available_mb: u64,
    pub load_1m: f64,
    pub disk_free_mb: Option<u64>,
    pub cpus: usize,
}

fn meminfo(field: &str, text: &str) -> u64 {
    text.lines()
        .find(|l| l.starts_with(field))
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0)
        / 1024
}

pub fn sense_self(disk: &Path) -> BodyState {
    let mi = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let load = std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0);
    BodyState {
        mem_total_mb: meminfo("MemTotal:", &mi),
        mem_available_mb: meminfo("MemAvailable:", &mi),
        load_1m: load,
        disk_free_mb: disk_free_mb(disk),
        cpus: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
    }
}

#[allow(unsafe_code)]
fn disk_free_mb(p: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
    // Info: (20261219 - Luphia) SAFETY: statvfs 寫入本地的輸出結構。
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64) / (1024 * 1024))
}

/// Info: (20261219 - Luphia) `mem.recall` 的最小版本：在目錄下的 `.md` 檔中找含有查詢字詞的行，依符合的字詞數排序。
pub fn recall(dirs: &[PathBuf], query: &str, limit: usize) -> Vec<(PathBuf, String)> {
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|t| t.to_lowercase())
        .filter(|t| t.chars().count() >= 2)
        .collect();
    if terms.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, PathBuf, String)> = Vec::new();
    let mut stack: Vec<PathBuf> = dirs.to_vec();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                let Ok(text) = std::fs::read_to_string(&p) else {
                    continue;
                };
                for line in text.lines() {
                    let l = line.to_lowercase();
                    let score = terms.iter().filter(|t| l.contains(t.as_str())).count();
                    if score > 0 {
                        hits.push((score, p.clone(), line.trim().to_owned()));
                    }
                }
            }
        }
    }
    hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    hits.into_iter()
        .take(limit)
        .map(|(_, p, l)| (p, l))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sense_reports_something() {
        let b = sense_self(Path::new("/"));
        assert!(b.cpus >= 1);
        assert!(b.disk_free_mb.is_some());
        if cfg!(target_os = "linux") {
            assert!(b.mem_total_mb > 0); // Info: (20261219 - Luphia) 其他平台沒有 /proc，記憶體欄位為 0（M1）
        }
    }

    #[test]
    fn recall_finds_lines() {
        let d = std::env::temp_dir().join(format!("borg-recall-{}", std::process::id()));
        std::fs::create_dir_all(d.join("notes")).unwrap();
        std::fs::write(
            d.join("notes/deploy.md"),
            "# 部署\n用 rsync 部署到 staging\n無關的一行\n",
        )
        .unwrap();
        let hits = recall(std::slice::from_ref(&d), "rsync staging", 5);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].1.contains("rsync"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn local_executor_runs() {
        let mut e = LocalExecutor;
        let r = e
            .run(
                &RunSpec::new(vec!["/bin/echo".into(), "hi".into()], std::env::temp_dir()),
                &CancelToken::new(),
            )
            .unwrap();
        assert!(r.passed());
        assert_eq!(r.stdout, "hi\n");
    }
}

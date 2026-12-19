//! Info: (20261219 - Luphia)
//! 沙箱的驗收測試（PLAN §13 M1）：工具子程序讀不到 `state/` 與未授權的主人資料夾、連不到未宣告的網域、
//! `127.0.0.1:8545`、`droned` socket、私有網段與 DNS rebinding 的網域；拔掉 Landlock 時工具一律拒絕執行。
//!
//! 需要 Linux 的 user namespace 與 Landlock。環境不支援時：設定 `BORG_REQUIRE_SANDBOX=1`（CI）則失敗，
//! 否則略過並印出原因。

#![cfg(target_os = "linux")]

use borg_exec::proxy::{Cidr, ProxyPolicy};
use borg_exec::runner::{CancelToken, Dispatcher, RunSpec};
use borg_exec::sandbox::{landlock_abi, Sandbox, SandboxConfig, SandboxError};
use std::net::TcpListener;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

const SHIM: &str = env!("CARGO_BIN_EXE_borg-sandbox");

struct Env {
    root: PathBuf,
    sandbox: Sandbox,
    cfg: SandboxConfig,
    state: PathBuf,
    owner: PathBuf,
    allowed: PathBuf,
    sock: PathBuf,
    _listener: UnixListener,
}

fn env(name: &str) -> Option<Env> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sbx-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mk = |p: &str| {
        let d = root.join(p);
        std::fs::create_dir_all(&d).unwrap();
        d
    };
    let (work, tmp, state, owner, allowed, rundir, sockdir) = (
        mk("work"),
        mk("tmp"),
        mk("state"),
        mk("owner-private"),
        mk("owner-reports"),
        mk("run"),
        mk("droned"),
    );
    std::fs::write(state.join("keystore.json"), "{\"key\":\"secret\"}").unwrap();
    std::fs::write(owner.join("finance.csv"), "salary").unwrap();
    std::fs::write(allowed.join("q3.md"), "report").unwrap();
    let sock = sockdir.join("droned.sock");
    let listener = UnixListener::bind(&sock).unwrap();
    let sandbox = Sandbox::new(SHIM, rundir, vec![state.clone(), sockdir]);
    let cfg = SandboxConfig {
        workdir: work,
        tmpdir: tmp,
        ro_paths: vec![allowed.clone()],
        protected: vec![],
        proxy_port: 3128,
        min_abi: 1,
        ..SandboxConfig::default()
    };
    let e = Env {
        root,
        sandbox,
        cfg,
        state,
        owner,
        allowed,
        sock,
        _listener: listener,
    };
    // Info: (20261219 - Luphia) 環境支援嗎？
    let probe = run(&e, None, &["/bin/true"]);
    match probe {
        Ok(_) if landlock_abi() > 0 => Some(e),
        other => {
            let why = format!(
                "sandbox not supported here: abi={} {:?}",
                landlock_abi(),
                other.err()
            );
            if std::env::var("BORG_REQUIRE_SANDBOX").as_deref() == Ok("1") {
                panic!("{why}");
            }
            eprintln!("skipping: {why}");
            None
        }
    }
}

fn run(
    e: &Env,
    policy: Option<ProxyPolicy>,
    argv: &[&str],
) -> Result<borg_exec::ExecReport, SandboxError> {
    let mut spec = RunSpec::new(argv.iter().map(|s| s.to_string()).collect(), &e.cfg.workdir);
    spec.timeout = Duration::from_secs(20);
    spec.env = vec![("PATH".into(), "/usr/bin:/bin".into())];
    e.sandbox
        .run(
            &e.cfg,
            policy,
            &spec,
            &CancelToken::new(),
            &Mutex::new(Dispatcher::new()),
        )
        .map(|(r, _)| r)
}

fn probe(e: &Env, policy: Option<ProxyPolicy>, kind: &str, target: &str) -> bool {
    let r = run(e, policy, &[SHIM, "probe", kind, target]).unwrap();
    r.exit_code == Some(0)
}

fn sh(e: &Env, script: &str) -> borg_exec::ExecReport {
    run(e, None, &["/bin/sh", "-c", script]).unwrap()
}

fn p(path: &Path) -> String {
    path.display().to_string()
}

#[test]
fn filesystem_boundaries() {
    let Some(e) = env("fs") else { return };
    // Info: (20261219 - Luphia) 工作目錄可讀寫
    let r = sh(&e, "echo hi > out.txt && cat out.txt");
    assert!(r.passed() && r.stdout == "hi\n", "{r:?}");
    // Info: (20261219 - Luphia) state/ 與未授權的主人資料夾讀不到
    assert!(!probe(&e, None, "read", &p(&e.state.join("keystore.json"))));
    assert!(!probe(&e, None, "read", &p(&e.state)));
    assert!(!probe(&e, None, "read", &p(&e.owner.join("finance.csv"))));
    // Info: (20261219 - Luphia) 授權的資料夾唯讀
    assert!(probe(&e, None, "read", &p(&e.allowed.join("q3.md"))));
    assert!(!probe(&e, None, "write", &p(&e.allowed.join("new.md"))));
    // Info: (20261219 - Luphia) 工作目錄之外寫不了
    assert!(!probe(&e, None, "write", &p(&e.root.join("escape.txt"))));
    assert!(!e.root.join("escape.txt").exists());
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn protected_paths_stay_read_only_inside_workdir() {
    let Some(mut e) = env("protect") else { return };
    let hooks = e.cfg.workdir.join(".git/hooks");
    std::fs::create_dir_all(&hooks).unwrap();
    e.cfg.protected = vec![hooks.clone()];
    assert!(!probe(&e, None, "write", &p(&hooks.join("pre-commit"))));
    assert!(probe(&e, None, "write", &p(&e.cfg.workdir.join("ok.txt"))));
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn internal_interfaces_are_unreachable() {
    let Some(e) = env("net") else { return };
    // Info: (20261219 - Luphia) 主機上真的有服務在聽的 loopback 埠（代表鏈節點的 8545）
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    assert!(!probe(&e, None, "tcp", &format!("127.0.0.1:{port}")));
    assert!(!probe(&e, None, "tcp", "127.0.0.1:8545"));
    // Info: (20261219 - Luphia) droned 的 Unix socket
    assert!(!probe(&e, None, "unix", &p(&e.sock)));
    // Info: (20261219 - Luphia) 沒有代理時完全不能連網
    assert!(!probe(&e, None, "tcp", "1.1.1.1:443"));
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn proxy_refuses_undeclared_private_and_local_destinations() {
    let Some(e) = env("proxy") else { return };
    let policy = ProxyPolicy {
        // Info: (20261219 - Luphia) localhost 會解析成 loopback；10.0.0.1 是私有網段；兩者都已宣告，仍必須被拒
        domains: vec!["localhost".into(), "10.0.0.1".into(), "192.168.77.1".into()],
        allow_cidrs: vec![],
        credentials: vec![],
    };
    for host in [
        "undeclared.example",
        "localhost",
        "10.0.0.1",
        "192.168.77.1",
    ] {
        assert!(
            !probe(&e, Some(policy.clone()), "proxy", host),
            "{host} should be refused"
        );
    }
    // Info: (20261219 - Luphia) 主人授權私有網段後，代理不再以「私有網段」拒絕（之後能不能連上取決於網路）
    let mut authorized = policy.clone();
    authorized.allow_cidrs = vec![Cidr::parse("192.168.77.0/24").unwrap()];
    let mut spec = RunSpec::new(
        vec![
            SHIM.into(),
            "probe".into(),
            "proxy".into(),
            "192.168.77.1".into(),
        ],
        &e.cfg.workdir,
    );
    spec.env = vec![("PATH".into(), "/usr/bin:/bin".into())];
    let (_, decisions) = e
        .sandbox
        .run(
            &e.cfg,
            Some(authorized),
            &spec,
            &CancelToken::new(),
            &Mutex::new(Dispatcher::new()),
        )
        .unwrap();
    assert!(!decisions.is_empty());
    assert!(
        decisions
            .iter()
            .all(|d| !d.reason.contains("private network")),
        "{decisions:?}"
    );
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn missing_landlock_refuses_to_run() {
    let Some(mut e) = env("fail-closed") else {
        return;
    };
    let marker = e.cfg.workdir.join("ran");
    e.cfg.min_abi = 99; // Info: (20261219 - Luphia) 模擬核心沒有 Landlock
    let r = run(
        &e,
        None,
        &["/bin/sh", "-c", &format!("touch {}", p(&marker))],
    );
    assert!(matches!(r, Err(SandboxError::Unavailable(_))), "{r:?}");
    assert!(
        !marker.exists(),
        "the tool must not run without the sandbox"
    );
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn startup_self_check_passes() {
    let Some(e) = env("selfcheck") else { return };
    e.sandbox
        .self_check(&e.cfg, "127.0.0.1:8545", &e.sock)
        .unwrap();
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn cancel_kills_the_sandboxed_tree() {
    let Some(e) = env("cancel") else { return };
    let marker = e.cfg.workdir.join("late");
    let cancel = CancelToken::new();
    let c2 = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        c2.cancel();
    });
    let spec = {
        let mut s = RunSpec::new(
            vec![
                "/bin/sh".into(),
                "-c".into(),
                format!("(sleep 1; touch {}) & sleep 5", p(&marker)),
            ],
            &e.cfg.workdir,
        );
        s.env = vec![("PATH".into(), "/usr/bin:/bin".into())];
        s
    };
    let (r, _) = e
        .sandbox
        .run(&e.cfg, None, &spec, &cancel, &Mutex::new(Dispatcher::new()))
        .unwrap();
    assert!(r.cancelled);
    std::thread::sleep(Duration::from_millis(1300));
    assert!(!marker.exists());
    let _ = std::fs::remove_dir_all(&e.root);
}

#[test]
fn credentials_bring_a_trusted_ca_bundle_into_the_sandbox() {
    use borg_exec::proxy::Credential;
    use borg_exec::tls::{LocalCa, TlsMitm};
    use std::sync::Arc;
    let Some(e) = env("ca") else { return };
    let ca = Arc::new(LocalCa::generate("drone-test").unwrap());
    let pem = ca.cert_pem.clone();
    let sandbox = Sandbox::new(SHIM, e.root.join("run2"), vec![e.state.clone()])
        .with_tls(Arc::new(TlsMitm::with_webpki_roots(ca).unwrap()));
    let policy = ProxyPolicy {
        domains: vec!["api.github.com".into()],
        allow_cidrs: vec![],
        credentials: vec![Credential {
            placeholder: "BORG_PLACEHOLDER_GH".into(),
            value: "ghp_real".into(),
            domain: "api.github.com".into(),
        }],
    };
    let mut spec = RunSpec::new(
        vec![
            "/bin/sh".into(),
            "-c".into(),
            "tail -c 3000 \"$SSL_CERT_FILE\"; echo; echo \"tok=$GH\"".into(),
        ],
        &e.cfg.workdir,
    );
    spec.env = vec![
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("GH".into(), "BORG_PLACEHOLDER_GH".into()),
    ];
    let (r, _) = sandbox
        .run(
            &e.cfg,
            Some(policy),
            &spec,
            &CancelToken::new(),
            &Mutex::new(Dispatcher::new()),
        )
        .unwrap();
    assert!(r.passed(), "{r:?}");
    assert!(
        r.stdout.contains(pem.trim()),
        "the bundle contains the drone CA"
    );
    assert!(r.stdout.contains("tok=BORG_PLACEHOLDER_GH") && !r.stdout.contains("ghp_real"));
    let _ = std::fs::remove_dir_all(&e.root);
}

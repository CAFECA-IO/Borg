//! droned：drone 常駐程式。
//!
//! ```text
//! droned init [--root DIR] [--drone-id ID] [--owner 0xADDR] [--locutus URL --model NAME]
//! droned run [--config FILE]
//! droned sandbox-check [--config FILE]
//! droned --version
//! ```

use borg_bin::{default_root, init, key_path, DronedConfig, InitOptions, LocutusConfig};
use borg_chain::{Chain, MockChain};
use borg_exec::sandbox::{Sandbox, SandboxConfig};
use borg_exec::{CancelToken, ExecReport, RunSpec};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::http::HttpLocutus;
use borg_llm::pool::{ApproxTokenizer, Pool};
use borg_llm::Route;
use borg_organs::{Executor, LocalExecutor, SandboxExecutor};
use borg_rpc::auth::Key;
use borg_rpc::{Roles, Server};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

const USAGE: &str = "\
usage:
  droned init [--root DIR] [--drone-id ID] [--owner 0xADDR] [--locutus URL --model NAME]
  droned run [--config FILE]
  droned sandbox-check [--config FILE]
  droned --version";

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("droned {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Some("init") => cmd_init(&args[1..]),
        Some("run") => cmd_run(&args[1..]),
        Some("sandbox-check") => cmd_sandbox_check(&args[1..]),
        _ => Err(USAGE.to_owned()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("droned: {e}");
            ExitCode::FAILURE
        }
    }
}

fn config_path(args: &[String]) -> PathBuf {
    flag(args, "--config")
        .map(PathBuf::from)
        .unwrap_or_else(|| default_root().join("droned.toml"))
}

fn cmd_init(args: &[String]) -> Result<(), String> {
    let root = flag(args, "--root")
        .map(PathBuf::from)
        .unwrap_or_else(default_root);
    let drone_id = flag(args, "--drone-id").unwrap_or_else(|| "drone-1".into());
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let owner = match flag(args, "--owner") {
        Some(a) => a,
        None => {
            // 沒指定主人：產生一把主人金鑰給 borg CLI 使用
            let kp = key_path(&root);
            let key = if kp.exists() {
                Key::from_hex(&std::fs::read_to_string(&kp).map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?
            } else {
                let k = Key::generate().map_err(|e| e.to_string())?;
                write_secret(&kp, &k.to_hex())?;
                k
            };
            key.address()
        }
    };
    let locutus = match (flag(args, "--locutus"), flag(args, "--model")) {
        (Some(url), Some(model)) => Some(LocutusConfig {
            id: "dev".into(),
            kind: "public".into(),
            url,
            model,
            api_key_env: None,
        }),
        _ => None,
    };
    let path = init(&InitOptions {
        root: root.clone(),
        drone_id: drone_id.clone(),
        owner: owner.clone(),
        locutus,
    })?;
    println!(
        "initialized {} (drone {drone_id}, owner {owner})",
        root.display()
    );
    println!("config: {}", path.display());
    println!("next: droned run --config {}", path.display());
    Ok(())
}

fn write_secret(p: &std::path::Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)
        .map_err(|e| format!("{}: {e}", p.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| e.to_string())
}

/// 沙箱不可用時的執行世界：一律拒絕（故障閉鎖）。
struct Refuse(String);

impl Executor for Refuse {
    fn name(&self) -> &str {
        "refused"
    }
    fn run(&mut self, _s: &RunSpec, _c: &CancelToken) -> Result<ExecReport, String> {
        Err(format!("sandbox unavailable: {}", self.0))
    }
}

fn sandbox_for(cfg: &DronedConfig) -> Result<(Sandbox, SandboxConfig), String> {
    let shim = Sandbox::locate_shim().ok_or("borg-sandbox not found next to droned")?;
    let state = cfg.root.join("state");
    let run = cfg.root.join("run");
    let sb = Sandbox::new(shim, cfg.root.join("sandbox"), vec![state, run]);
    let base = SandboxConfig {
        workdir: cfg.root.join("work"),
        tmpdir: cfg.root.join("sandbox/tmp"),
        ro_paths: vec![
            cfg.root.join("drone/tool"),
            cfg.root.join("drone/knowledge"),
        ],
        protected: vec![],
        ..SandboxConfig::default()
    };
    Ok((sb, base))
}

fn cmd_sandbox_check(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let (sb, base) = sandbox_for(&cfg)?;
    std::fs::create_dir_all(&base.workdir).map_err(|e| e.to_string())?;
    sb.self_check(&base, "127.0.0.1:8545", &cfg.socket())?;
    println!(
        "sandbox ok (landlock ABI {})",
        borg_exec::sandbox::landlock_abi()
    );
    Ok(())
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let t0 = Instant::now();
    let cfg = DronedConfig::load(&config_path(args))?;
    if cfg.chain.mode != "mock" {
        return Err(format!(
            "chain mode '{}' is not available yet (use mock)",
            cfg.chain.mode
        ));
    }
    let chain =
        MockChain::open(&cfg.chain.path, cfg.chain.platform.clone()).map_err(|e| e.to_string())?;

    // Locutus
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    for l in &cfg.locutus {
        let kind = match l.kind.as_str() {
            "public" => Route::Public,
            "private" => Route::Private,
            "offline" => Route::Offline,
            k => return Err(format!("locutus {}: unknown kind {k}", l.id)),
        };
        let mut h = HttpLocutus::new(l.id.clone(), kind, l.url.clone(), l.model.clone());
        if let Some(env) = &l.api_key_env {
            if let Ok(k) = std::env::var(env) {
                pool.vault.add(env.clone(), k.clone());
                h = h.with_api_key(k);
            }
        }
        pool.add(Box::new(h), None);
    }
    for name in &cfg.secret_env {
        if let Ok(v) = std::env::var(name) {
            pool.vault.add(name.clone(), v);
        }
    }
    if cfg.locutus.is_empty() {
        eprintln!("droned: warning: no [[locutus]] configured; tasks will wait until one is added");
    }

    // 執行世界
    let exec: Box<dyn Executor> = if cfg.exec.sandbox {
        let (sb, base) = sandbox_for(&cfg)?;
        std::fs::create_dir_all(&base.workdir).map_err(|e| e.to_string())?;
        match sb.self_check(&base, "127.0.0.1:8545", &cfg.socket()) {
            Ok(()) => Box::new(SandboxExecutor {
                sandbox: sb,
                base,
                policy: None,
            }),
            Err(e) => {
                eprintln!("droned: sandbox self-check failed, refusing all commands: {e}");
                Box::new(Refuse(e))
            }
        }
    } else {
        Box::new(LocalExecutor)
    };

    let mut kc = KernelConfig::new(cfg.drone_id.clone(), &cfg.root);
    kc.model = cfg.model.clone();
    kc.default_max_steps = cfg.max_steps;
    kc.owner_forbids_public = cfg.owner_forbids_public;
    let owner = cfg
        .roles
        .owner
        .clone()
        .or_else(|| chain.account(&cfg.drone_id).and_then(|a| a.owner));
    let kernel =
        Kernel::open(kc.clone(), Box::new(chain), pool, exec).map_err(|e| e.to_string())?;
    let handle = borg_kernel::daemon::spawn(
        kernel,
        Duration::from_secs(cfg.heartbeat_s.max(1)),
        kc.state_dir.join("events.jsonl"),
    );
    let server = Arc::new(Server::new(
        Arc::new(handle),
        Roles {
            platform: cfg.roles.platform.clone(),
            owner,
            employers: vec![],
            host: cfg.roles.host.clone(),
        },
    ));
    let sock = cfg.socket();
    let join = server
        .serve_unix(&sock)
        .map_err(|e| format!("{}: {e}", sock.display()))?;
    println!(
        "droned {} ready: drone {}, socket {}, startup {} ms",
        env!("CARGO_PKG_VERSION"),
        cfg.drone_id,
        sock.display(),
        t0.elapsed().as_millis()
    );
    let _ = join.join();
    Ok(())
}

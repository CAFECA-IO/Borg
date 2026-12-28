//! Info: (20261219 - Luphia)
//! droned：drone 常駐程式。
//!
//! ```text
//! droned init [--root DIR] [--drone-id ID] [--owner 0xADDR] [--locutus URL --model NAME]
//! droned run [--config FILE]
//! droned sandbox-check [--config FILE]
//! droned --version
//! ```

use borg_bin::{default_root, init, key_path, DronedConfig, InitOptions, LocutusConfig};
use borg_chain::{Chain, MockChain, RpcChain, Tx, TxKind};
use borg_exec::proxy::{Cidr, Credential, ProxyPolicy};
use borg_exec::sandbox::{Sandbox, SandboxConfig};
use borg_exec::tls::{LocalCa, TlsMitm};
use borg_exec::{CancelToken, ExecReport, RunSpec};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::http::HttpLocutus;
use borg_llm::pool::{ApproxTokenizer, Pool, Tokenizer};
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
              [--chain devnet --chain-url URL [--credential 0xSIG --nullifier 0x…]]   (testnet: issuer-signed credential)
              [--cafeca https://cafeca.io/api/borg/drone]   (talk with the owner through CAFECA)
  droned cafeca <URL>|off [--config FILE]                   (an initialized drone: talk with the owner through CAFECA)
  droned aihub [--config FILE]                              (the drone's AIHub key, its cap and balance; opens a key if needed)
  droned pair --chain-url URL [--root DIR] [--owner 0xADDR] [--url URL] [--label NAME] [--no-qr] [--confirm]
                                                            (join an owner: they approve, or scan the QR code;
                                                             an initialized ownerless drone claims the owner:
                                                             --chain-url from the config, --if-ownerless)
  droned key [--root DIR]                                   (create the drone key, print its address; for the credential)
  droned run [--config FILE]
  droned sandbox-check [--config FILE]
  droned id [--config FILE]
  droned genome push [--config FILE]
  droned genome clone --root DIR --chain-url URL --genome-key-file FILE   (rebirth; the drone key goes in DIR/state/keys/drone.key first)
  droned tool publish NAME [--force] [--config FILE]       (borg://<drone>/tool-NAME; Taiwan-usage check first)
  droned tool install 0xOWNER NAME [--config FILE]         (self-test in the sandbox, refuses withdrawn versions)
  droned tool retract NAME COMMIT REASON [--config FILE]   (errata: installers disable it within a day)
  droned tool errata [--config FILE]                       (check now; droned run checks every hour)
  droned commission [--config FILE]                        (commission market once: offers, accept, deliver, review, disputes, deadlines)
  droned jury [--config FILE]                              (jury duty once: cases to the kernel, recuse, attest, advance)
  droned unit submit [--config FILE]                       (state/outbox: promise, designated frontier Locutus, push, claimFrontier)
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
        Some("cafeca") => cmd_cafeca(&args[1..]),
        Some("pair") => cmd_pair(&args[1..]),
        Some("id") => cmd_id(&args[1..]),
        Some("aihub") => cmd_aihub(&args[1..]),
        Some("key") => {
            let root = flag(&args[1..], "--root")
                .map(PathBuf::from)
                .unwrap_or_else(default_root);
            drone_key(&root).map(|k| println!("{}", k.address()))
        }
        Some("run") => cmd_run(&args[1..]),
        Some("sandbox-check") => cmd_sandbox_check(&args[1..]),
        Some("genome") => cmd_genome(&args[1..]),
        Some("tool") => cmd_tool(&args[1..]),
        Some("unit") => cmd_unit(&args[1..]),
        Some("jury") => cmd_jury(&args[1..]),
        Some("commission") => cmd_commission(&args[1..]),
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

/// Info: (20261219 - Luphia) Removes the `[cafeca]` table (up to the next table), keeping everything else.
fn without_cafeca(text: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skip = t == "[cafeca]";
        }
        if !skip {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Info: (20261219 - Luphia) 寫入（或換掉）設定檔的 `[cafeca] url`，保留其他內容與註解。
fn set_cafeca(path: &std::path::Path, url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err(format!(
            "{url}: expected an http(s) URL, e.g. https://cafeca.io/api/borg/drone"
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let out = format!(
        "{}\n[cafeca]\nurl = {}\n",
        without_cafeca(&text).trim_end(),
        toml_str(url)
    );
    std::fs::write(path, out).map_err(|e| e.to_string())?;
    DronedConfig::load(path).map(|_| ())
}

/// Info: (20261219 - Luphia)
/// `droned cafeca URL [--config FILE]`：已初始化的 drone 改經 CAFECA 與主人對話（重啟 droned 後生效）；
/// `droned cafeca off` 停用。
fn cmd_cafeca(args: &[String]) -> Result<(), String> {
    let path = config_path(args);
    match args.first().map(String::as_str) {
        Some("off") => {
            let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
            std::fs::write(&path, without_cafeca(&text)).map_err(|e| e.to_string())?;
            println!("CAFECA off; restart droned");
            Ok(())
        }
        Some(url) if !url.starts_with("--") => {
            set_cafeca(&path, url)?;
            println!("talking with the owner through {url}; restart droned");
            Ok(())
        }
        _ => Err("usage: droned cafeca <URL>|off [--config FILE]".into()),
    }
}

/// Info: (20261219 - Luphia) A TOML basic string.
fn toml_str(s: &str) -> String {
    toml::Value::String(s.to_owned()).to_string()
}

/// Info: (20261228 - Luphia) 先辨識鏈，再存取開發用金鑰。正式鏈須另備加密的 drone 金鑰流程。
fn probe_drone_chain(url: &str, cfg: Option<&DronedConfig>) -> Result<u64, String> {
    let id = RpcChain::probe_chain_id(url).map_err(|e| e.to_string())?;
    let root = borg_bin::drone_platform_root(id)?;
    if cfg.is_some_and(|c| !c.chain.platform.eq_ignore_ascii_case(root)) {
        return Err("configured platform does not match the approved chain".into());
    }
    Ok(id)
}

fn connect_on_chain(
    url: &str,
    key: k256::ecdsa::SigningKey,
    expected: u64,
) -> Result<RpcChain, String> {
    let c = borg_bin::connect_drone(url, key).map_err(|e| format!("{url}: {e}"))?;
    if c.chain_id() != expected {
        return Err("chain id changed during connection".into());
    }
    Ok(c)
}

fn cmd_init(args: &[String]) -> Result<(), String> {
    let chain_url = match flag(args, "--chain").as_deref() {
        None | Some("mock") => None,
        Some("devnet") => {
            let url = flag(args, "--chain-url").unwrap_or_else(|| "http://127.0.0.1:8545".into());
            let id = probe_drone_chain(&url, None)?;
            if id != borg_directive::sig::DEV_CHAIN_ID && flag(args, "--credential").is_none() {
                return Err(format!("an issuer credential is required on chain {id}"));
            }
            Some(url)
        }
        Some(other) => return Err(format!("--chain {other}: expected mock or devnet")),
    };
    let root = flag(args, "--root")
        .map(PathBuf::from)
        .unwrap_or_else(default_root);
    let drone_id = flag(args, "--drone-id").unwrap_or_else(|| "drone-1".into());
    std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let owner = match flag(args, "--owner") {
        Some(a) => a,
        None => {
            // Info: (20261219 - Luphia) 沒指定主人：產生一把主人金鑰給 borg CLI 使用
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
            gguf: None,
            n_ctx: None,
            gpu_layers: None,
            reasoning_effort: None,
            vision: false,
            operator: None,
            judge_only: false,
            provision: None,
            limit_usd: None,
        }),
        _ => None,
    };
    let devnet = match chain_url {
        None => None,
        Some(url) => Some(borg_bin::DevnetInit {
            url,
            drone_key_hex: drone_key(&root)?.to_hex(),
            // Info: (20261219 - Luphia) 測試網：發行者簽好的憑證（`borg-chain credential --issuer-key …`）
            credential: match (flag(args, "--credential"), flag(args, "--nullifier")) {
                (Some(signature), Some(nullifier)) => Some(borg_bin::IssuedCredential {
                    owner: flag(args, "--owner"),
                    nullifier,
                    signature,
                }),
                (None, None) => None,
                _ => return Err("--credential and --nullifier go together".into()),
            },
        }),
    };
    let path = init(&InitOptions {
        root: root.clone(),
        drone_id: drone_id.clone(),
        owner: owner.clone(),
        locutus,
        devnet,
    })?;
    // Info: (20261219 - Luphia) 經 CAFECA 與主人對話：`--cafeca https://cafeca.io/api/borg/drone`
    if let Some(url) = flag(args, "--cafeca") {
        set_cafeca(&path, &url)?;
    }
    let cfg = DronedConfig::load(&path)?;
    println!(
        "initialized {} (drone {}, owner {owner}, chain {})",
        root.display(),
        cfg.drone_id,
        cfg.chain.mode
    );
    println!("config: {}", path.display());
    println!("next: droned run --config {}", path.display());
    Ok(())
}

/// Info: (20261219 - Luphia)
/// `droned pair`：新的 drone 經發行者（CAFECA）加入主人（`docs/spec/pairing.md`）。主人同意、drone 驗證憑證後，
/// 等同帶憑證的 `droned init`，並開啟與主人的對話。
fn cmd_pair(args: &[String]) -> Result<(), String> {
    use borg_bin::pair;
    let root = flag(args, "--root")
        .map(PathBuf::from)
        .unwrap_or_else(default_root);
    let cfg_path = root.join("droned.toml");
    // Info: (20261219 - Luphia) 已初始化的 drone：無主時以第 2 版憑證 claimOwner（配對第二步）；有主人時不能配對
    let cfg = cfg_path
        .exists()
        .then(|| DronedConfig::load(&cfg_path))
        .transpose()?;
    let initialized = cfg.is_some();
    let chain_url = match (flag(args, "--chain-url"), &cfg) {
        (Some(u), _) => u,
        (None, Some(c)) => c
            .chain
            .url
            .clone()
            .ok_or("this drone is not on a chain (chain.url)")?,
        (None, None) => return Err("--chain-url URL (the chain's JSON-RPC)".into()),
    };
    let url = flag(args, "--url")
        .or_else(|| std::env::var("BORG_PAIR_URL").ok())
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| pair::DEFAULT_URL.into());
    if !url.starts_with("https://") && !url.starts_with("http://127.0.0.1") {
        return Err(format!("{url}: the issuer's endpoint must be https"));
    }
    let id = probe_drone_chain(&chain_url, cfg.as_ref())?;
    let key = drone_key(&root)?;
    let mut chain = connect_on_chain(
        &chain_url,
        borg_chain::rpc::key_from_hex(&key.to_hex())?,
        id,
    )?;
    if initialized {
        let a = chain
            .protocol_account(&chain.address())
            .map_err(|e| e.to_string())?;
        if a.kind == 0 {
            return Err(format!(
                "{} is initialized but the drone is not registered on {chain_url}",
                root.display()
            ));
        }
        if let Some(o) = a.owner {
            if args.iter().any(|a| a == "--if-ownerless") {
                return Ok(());
            }
            return Err(format!(
                "the drone already has an owner ({}); only the platform reassigns an owner",
                borg_chain::eth::addr_hex(&o)
            ));
        }
    }
    let mut o = pair::Options::new(&root, &url, chain.address());
    o.mode = flag(args, "--owner").map(pair::Mode::Owner);
    if let Some(l) = flag(args, "--label") {
        o.label = pair::clean_label(&l);
    }
    o.qr = !args.iter().any(|a| a == "--no-qr");
    o.confirm = args.iter().any(|a| a == "--confirm");
    let client = borg_bin::cafeca::Client::new(
        &url,
        Key::from_hex(&key.to_hex()).map_err(|e| e.to_string())?,
    );
    println!("drone address: {}", key.address());
    let a = pair::run(&o, &client, &chain, &mut pair::Tty)?;
    let addr = key.address();
    if initialized {
        let cred = hex::decode(a.credential.trim_start_matches("0x")).map_err(|e| e.to_string())?;
        if borg_chain::rpc::credential_expiry(&cred).is_none() {
            return Err(format!(
                "{url} signed a version-1 credential; an ownerless drone claims an owner only with version 2 \
                 (the issuer signs it once the chain supports credentialVersion 2)"
            ));
        }
        let nullifier: [u8; 32] = hex::decode(a.nullifier.trim_start_matches("0x"))
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or("nullifier: not 32 bytes of hex")?;
        // Info: (20261219 - Luphia) 執行中的 droned 用同一把金鑰送交易，nonce 可能相撞：沒等到收據就以同一個冪等鍵重送（只會執行一次），
        // Info: (20261219 - Luphia) 以鏈上的主人為準
        let want = borg_chain::eth::parse_addr(&a.owner)?;
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(3));
            }
            let r = chain.submit(
                Tx {
                    from: chain.address_hex(),
                    idem_key: borg_types::sha256_parts(&[
                        b"claimOwner",
                        addr.as_bytes(),
                        a.credential.as_bytes(),
                    ]),
                    kind: TxKind::ClaimOwner {
                        owner: a.owner.clone(),
                        nullifier: borg_types::Hash32(nullifier),
                        credential: a.credential.clone(),
                    },
                },
                0,
            );
            let now = chain
                .protocol_account(&chain.address())
                .ok()
                .and_then(|x| x.owner);
            if now == Some(want) {
                last.clear();
                break;
            }
            last = match r {
                Ok(r) if !r.ok => return Err(format!("claimOwner failed: {}", r.detail)),
                Ok(_) => "the owner did not change".into(),
                Err(e) => e.to_string(),
            };
        }
        if !last.is_empty() {
            return Err(format!("claimOwner: {last}"));
        }
        set_cafeca(&cfg_path, &url)?;
    } else {
        cmd_init(&[
            "--root".into(),
            root.display().to_string(),
            "--drone-id".into(),
            addr,
            "--owner".into(),
            a.owner.clone(),
            "--chain".into(),
            "devnet".into(),
            "--chain-url".into(),
            chain_url,
            "--credential".into(),
            a.credential.clone(),
            "--nullifier".into(),
            a.nullifier.clone(),
            "--cafeca".into(),
            url,
        ])?;
    }
    println!("{}", pair::joined_notice(&a));
    if let Err(e) = pair::greet(&client, &o.label) {
        eprintln!("droned: could not greet the owner yet ({e}); the inbox starts with droned run");
    }
    Ok(())
}

/// Info: (20261219 - Luphia)
/// 基因組倉庫（Vinculum，CHAIN §4.5）：`push` 把 `<root>/drone` 的快照推到 `borg://<drone>/genome`（私人、加密）；
/// `clone` 在另一台機器上以 drone 金鑰與基因組金鑰轉生。
fn cmd_genome(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("push") => {
            let cfg = DronedConfig::load(&config_path(args))?;
            let url = cfg
                .chain
                .url
                .clone()
                .ok_or("genome push needs a chain (droned init --chain devnet)")?;
            // Info: (20261219 - Luphia) 臺灣用語檢查（PLAN §3.5）：私人倉庫不擋，只提醒
            for w in borg_bin::toolpkg::tw_check(&cfg.root.join("drone")) {
                eprintln!("warning: {w}");
            }
            let head = borg_bin::genome::push(&cfg.root, &url, &drone_key(&cfg.root)?.to_hex())?;
            println!(
                "genome {head} pushed to borg://{}/genome",
                drone_key(&cfg.root)?.address()
            );
            Ok(())
        }
        Some("clone") => {
            let root = PathBuf::from(flag(args, "--root").ok_or("--root DIR")?);
            let url = flag(args, "--chain-url").ok_or("--chain-url URL")?;
            let kf = flag(args, "--genome-key-file").ok_or("--genome-key-file FILE")?;
            let k = std::fs::read_to_string(&kf).map_err(|e| format!("{kf}: {e}"))?;
            let k: [u8; 32] = hex::decode(k.trim())
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or("genome key: 64 hex")?;
            let p = borg_bin::drone_key_path(&root);
            if !p.exists() {
                return Err(format!("put the drone key in {} first", p.display()));
            }
            let head = borg_bin::genome::clone(&root, &url, &drone_key(&root)?.to_hex(), k)?;
            println!(
                "reborn from genome {head} in {}",
                root.join("drone").display()
            );
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn chain_url(cfg: &DronedConfig) -> Result<String, String> {
    cfg.chain
        .url
        .clone()
        .ok_or_else(|| "this needs a chain (droned init --chain devnet)".to_owned())
}

/// Info: (20261219 - Luphia) 在 drone 的執行世界（有沙箱就在沙箱內、不能連網）執行 `tool test <dir>`。
fn tool_self_test(cfg: &DronedConfig, dir: &std::path::Path) -> Result<(), String> {
    let bin = borg_kernel::tool_bin_dir().ok_or("the tool command is not next to droned")?;
    let mut exec: Box<dyn Executor> = if cfg.exec.sandbox {
        let (sb, base) = sandbox_for(cfg)?;
        Box::new(SandboxExecutor {
            sandbox: sb,
            base,
            policy: None,
            env: vec![],
            grants_ro: vec![],
            grants_rw: vec![],
        })
    } else {
        Box::new(LocalExecutor)
    };
    let mut spec = RunSpec::new(
        vec![
            bin.join("tool").display().to_string(),
            "test".into(),
            dir.display().to_string(),
        ],
        dir.parent().unwrap_or(dir),
    );
    spec.egress = Some(vec![]);
    spec.timeout = Duration::from_secs(600);
    let r = exec.run(&spec, &CancelToken::default())?;
    if r.exit_code == Some(0) {
        Ok(())
    } else {
        Err(format!("self-test failed:\n{}{}", r.stdout, r.stderr))
    }
}

/// Info: (20261219 - Luphia) 送出訓練資料單元（PLAN §9.6.2；M5）。
fn cmd_unit(args: &[String]) -> Result<(), String> {
    if args.first().map(String::as_str) != Some("submit") {
        return Err(USAGE.to_owned());
    }
    let cfg = DronedConfig::load(&config_path(args))?;
    let key = drone_key(&cfg.root)?.to_hex();
    let mut failed = 0;
    for o in borg_bin::units::submit(&cfg.root, &chain_url(&cfg)?, &key)? {
        match o {
            borg_bin::units::Outcome::Sent { unit, commit } => {
                println!("sent {} (commit {})", &unit[..16], &commit[..16])
            }
            borg_bin::units::Outcome::Recheck { unit } => println!(
                "recheck {}: the chain designated other Locutus; moved to outbox/recheck",
                &unit[..16]
            ),
            borg_bin::units::Outcome::Failed { unit, why } => {
                failed += 1;
                eprintln!("failed {unit}: {why}")
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} unit(s) not sent"));
    }
    Ok(())
}

fn cmd_commission(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let key = drone_key(&cfg.root)?.to_hex();
    for l in borg_bin::commission::sync(&cfg.root, &chain_url(&cfg)?, &key)? {
        println!("{l}");
    }
    Ok(())
}

fn cmd_jury(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let key = drone_key(&cfg.root)?.to_hex();
    for l in borg_bin::jury::sync(&cfg.root, &chain_url(&cfg)?, &key)? {
        println!("{l}");
    }
    Ok(())
}

fn cmd_tool(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let key = drone_key(&cfg.root)?.to_hex();
    let pos: Vec<&String> = {
        let mut v = Vec::new();
        let mut skip = false;
        for a in &args[1..] {
            if skip {
                skip = false;
                continue;
            }
            if a == "--config" {
                skip = true;
                continue;
            }
            if a.starts_with("--") {
                continue;
            }
            v.push(a);
        }
        v
    };
    match (args.first().map(String::as_str), pos.as_slice()) {
        (Some("publish"), [name]) => {
            let (head, warnings) = borg_bin::toolpkg::publish(
                &cfg.root,
                &chain_url(&cfg)?,
                &key,
                name,
                args.iter().any(|a| a == "--force"),
            )?;
            for w in warnings {
                eprintln!("warning: {w}");
            }
            println!(
                "{name} {head} published as borg://{}/{}",
                drone_key(&cfg.root)?.address(),
                borg_bin::toolpkg::repo_name(name)
            );
            Ok(())
        }
        (Some("install"), [owner, name]) => {
            let (m, o) = borg_bin::toolpkg::install(
                &cfg.root,
                &chain_url(&cfg)?,
                &key,
                owner,
                name,
                |dir| tool_self_test(&cfg, dir),
            )?;
            println!(
                "installed {} {} from {}/{} at {}",
                m.name, m.version, o.owner, o.repo, o.commit
            );
            Ok(())
        }
        (Some("retract"), [name, commit, reason]) => {
            borg_bin::toolpkg::retract(&chain_url(&cfg)?, &key, name, commit, reason)?;
            println!("{name} {commit} withdrawn");
            Ok(())
        }
        (Some("errata"), []) => {
            for (t, why) in borg_bin::toolpkg::check_errata(&cfg.root, &chain_url(&cfg)?, &key)? {
                println!("disabled {t}: {why}");
            }
            Ok(())
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// Info: (20261219 - Luphia) drone 的金鑰：不存在就產生（0600）。
fn drone_key(root: &std::path::Path) -> Result<Key, String> {
    let p = borg_bin::drone_key_path(root);
    if p.exists() {
        return Key::from_hex(&std::fs::read_to_string(&p).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string());
    }
    std::fs::create_dir_all(p.parent().expect("has parent")).map_err(|e| e.to_string())?;
    let k = Key::generate().map_err(|e| e.to_string())?;
    write_secret(&p, &k.to_hex())?;
    Ok(k)
}

/// Info: (20261219 - Luphia) `droned aihub [--config FILE]`: the drone's AIHub key (opening one if needed), its cap and balance.
fn cmd_aihub(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let l = cfg
        .locutus
        .iter()
        .find(|l| l.provision.as_deref() == Some("aihub"))
        .ok_or("no [[locutus]] with provision = \"aihub\" in the configuration")?;
    let (k, new) = borg_bin::aihub::ensure_key(
        &l.url,
        &drone_key(&cfg.root)?,
        &cfg.root.join("state").join("aihub.key"),
        l.limit_usd,
    )
    .map_err(|e| e.to_string())?;
    let info = borg_bin::aihub::Client::new(&l.url)
        .key_info(&k)
        .map_err(|e| e.to_string())?;
    let usd = |v: Option<f64>| v.map_or("none".to_owned(), |v| format!("{v:.2} USD"));
    println!("account {}", info.account);
    println!("key     {}{}", info.prefix, if new { " (new)" } else { "" });
    println!("limit   {}", usd(info.limit_usd));
    println!("balance {}", usd(info.balance_usd));
    Ok(())
}

fn cmd_id(args: &[String]) -> Result<(), String> {
    let cfg = DronedConfig::load(&config_path(args))?;
    let key = drone_key(&cfg.root)?;
    println!("address {}", key.address());
    println!("node    {}", borg_rpc::p2p::peer_id(&key)?);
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

/// Info: (20261219 - Luphia) 以內嵌的 llama.cpp 載入離線後備模型。
#[cfg(feature = "offline-llama")]
fn load_gguf(
    id: &str,
    path: &std::path::Path,
    n_ctx: u32,
    gpu_layers: Option<u32>,
) -> Result<Box<dyn borg_llm::pool::Locutus>, String> {
    let l = borg_llm::llama::LlamaLocutus::load_with(id, path, n_ctx, gpu_layers)?;
    eprintln!(
        "droned: offline model {} loaded in {} ms",
        path.display(),
        l.last.load_ms
    );
    Ok(Box::new(l))
}

#[cfg(not(feature = "offline-llama"))]
fn load_gguf(
    id: &str,
    _path: &std::path::Path,
    _n_ctx: u32,
    _gpu_layers: Option<u32>,
) -> Result<Box<dyn borg_llm::pool::Locutus>, String> {
    Err(format!(
        "locutus {id}: gguf requires droned built with --features offline-llama"
    ))
}

/// Info: (20261219 - Luphia) 沙箱不可用時的執行世界：一律拒絕（故障閉鎖）。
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

type Egress = (
    Option<ProxyPolicy>,
    Vec<(String, String)>,
    Option<Arc<TlsMitm>>,
);

/// Info: (20261219 - Luphia) 出口代理的設定：宣告的網域、授權的私有網段、憑證（子程序只拿到假值；真值同時登記為 secret）。
fn egress(cfg: &DronedConfig, pool: &mut Pool) -> Result<Egress, String> {
    if cfg.exec.allow_domains.is_empty() && cfg.exec.credential.is_empty() {
        return Ok((None, vec![], None));
    }
    let mut allow_cidrs = Vec::new();
    for c in &cfg.exec.allow_cidrs {
        allow_cidrs.push(Cidr::parse(c).ok_or_else(|| format!("bad cidr {c}"))?);
    }
    let mut credentials = Vec::new();
    let mut env = Vec::new();
    for c in &cfg.exec.credential {
        let Ok(value) = std::env::var(&c.env) else {
            eprintln!(
                "droned: warning: credential {} is not set in the environment",
                c.env
            );
            continue;
        };
        let placeholder = format!("BORG_PLACEHOLDER_{}", c.env.to_ascii_uppercase());
        pool.vault.add(c.env.clone(), value.clone());
        env.push((c.env.clone(), placeholder.clone()));
        credentials.push(Credential {
            placeholder,
            value,
            domain: c.domain.clone(),
        });
    }
    let mut domains = cfg.exec.allow_domains.clone();
    for c in &credentials {
        if !domains.iter().any(|d| d.eq_ignore_ascii_case(&c.domain)) {
            domains.push(c.domain.clone());
        }
    }
    let tls = if credentials.is_empty() {
        None
    } else {
        let ca = LocalCa::load_or_create(&cfg.root.join("state/ca"), &cfg.drone_id)
            .map_err(|e| e.to_string())?;
        Some(Arc::new(
            TlsMitm::with_webpki_roots(Arc::new(ca)).map_err(|e| e.to_string())?,
        ))
    };
    Ok((
        Some(ProxyPolicy {
            domains,
            allow_cidrs,
            credentials,
        }),
        env,
        tls,
    ))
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

/// Info: (20261219 - Luphia) 從 `LocutusRegistry` 找到的 Locutus。
struct Discovered {
    id: String,
    endpoint: String,
    model: String,
    operator: String,
    price: borg_llm::Price,
    vision: bool,
    /// Info: (20261219 - Luphia) 付費模式：要開推論通道。
    paid: bool,
}

/// Info: (20261219 - Luphia)
/// `LocutusRegistry` 上公開的 Locutus。端點是 libp2p 位址（`/ip4/…/p2p/…`，L1）或開發用的 HTTP 端點。
/// 免費模式（`locutus.free`）兩種都收；付費模式只收 libp2p（憑證隨請求送出，HTTP 端點沒有收憑證的地方）。
fn discover_locutus(cfg: &DronedConfig, chain_id: u64) -> Result<Vec<Discovered>, String> {
    let url = cfg.chain.url.as_deref().unwrap_or_default();
    let key = borg_chain::rpc::key_from_hex(&drone_key(&cfg.root)?.to_hex())?;
    let c = connect_on_chain(url, key, chain_id)?;
    let paid = c.param("locutus.free").map_err(|e| e.to_string())? == 0;
    Ok(c.locutus_registry()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|l| !l.private && !l.models.is_empty())
        .filter(|l| (!paid && l.endpoint.starts_with("http")) || l.endpoint.contains("/p2p/"))
        .map(|l| {
            let m = &l.models[0];
            let op = borg_chain::eth::addr_hex(&l.operator);
            Discovered {
                id: format!("chain:{}", &op[..10]),
                endpoint: l.endpoint,
                model: m.model.clone(),
                operator: op,
                vision: l.vision,
                paid,
                price: borg_llm::Price {
                    input_per_mtok: u64::try_from(m.input_price).unwrap_or(u64::MAX),
                    cached_per_mtok: u64::try_from(m.cached_price).unwrap_or(u64::MAX),
                    output_per_mtok: u64::try_from(m.output_price).unwrap_or(u64::MAX),
                    cache_ttl_s: m.cache_ttl,
                },
            }
        })
        .collect())
}

/// Info: (20261219 - Luphia) 付費模式：確保對營運者有推論通道（不夠就補押金），回傳帶簽章者的通道。
fn open_paid_channel(
    cfg: &DronedConfig,
    operator: &str,
    chain_id: u64,
) -> Result<borg_llm::Channel, String> {
    use borg_bin::channels;
    let url = cfg.chain.url.as_deref().unwrap_or_default();
    let key = borg_chain::rpc::key_from_hex(&drone_key(&cfg.root)?.to_hex())?;
    let c = connect_on_chain(url, key.clone(), chain_id)?;
    let op: borg_chain::eth::Addr = hex::decode(operator.trim_start_matches("0x"))
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("{operator}: not an address"))?;
    let path = channels::ledger_path(&cfg.root);
    let ledger = channels::load_ledger(&path);
    let o = channels::ensure(&c, &op, cfg.chain.channel_deposit, &ledger)?;
    if o.funded {
        eprintln!(
            "droned: inference channel {} to {operator}: {} nanite locked",
            o.id,
            o.info.locked_wei / borg_chain::rpc::WEI_PER_MICRO / 1_000_000
        );
    }
    Ok(channels::channel(
        &o,
        &ledger,
        channels::signer(key, c.chain_id(), path),
    ))
}

fn cmd_run(args: &[String]) -> Result<(), String> {
    let t0 = Instant::now();
    let cfg = DronedConfig::load(&config_path(args))?;
    // Info: (20261219 - Luphia) 鏈 id 決定平台根地址（編譯進 Kernel 的表，`sig::platform_root`）與指令簽章的網域
    let mut chain_id = borg_directive::sig::DEV_CHAIN_ID;
    let chain: Box<dyn Chain> = match cfg.chain.mode.as_str() {
        "mock" => Box::new(
            MockChain::open(&cfg.chain.path, cfg.chain.platform.clone())
                .map_err(|e| e.to_string())?,
        ),
        "devnet" => {
            let url = cfg
                .chain
                .url
                .as_deref()
                .ok_or("chain.url is required for devnet")?;
            chain_id = probe_drone_chain(url, Some(&cfg))?;
            let key = borg_chain::rpc::key_from_hex(&drone_key(&cfg.root)?.to_hex())?;
            Box::new(connect_on_chain(url, key, chain_id)?)
        }
        m => return Err(format!("chain mode '{m}': expected mock or devnet")),
    };
    let platform_root = borg_directive::sig::platform_root(chain_id).map_err(|e| e.to_string())?;

    // Info: (20261219 - Luphia) Locutus
    // Info: (20261219 - Luphia) 用模型自己的 tokenizer 重算 token 數（LOCUTUS §3）；載入失敗時退回近似值，照常啟動
    let tokenizer: Box<dyn Tokenizer> = match cfg.tokenizer_dir() {
        Some(dir) => match borg_llm::bpe::BpeTokenizer::load(&dir) {
            Ok(t) => Box::new(t),
            Err(e) => {
                eprintln!("droned: tokenizer: {e}; counting tokens with the approximation");
                Box::new(ApproxTokenizer)
            }
        },
        None => Box::new(ApproxTokenizer),
    };
    let mut pool = Pool::new(tokenizer);
    pool.attempt_timeout = Duration::from_secs(cfg.locutus_timeout_s.max(10));
    pool.failover_budget = pool.attempt_timeout;
    for l in &cfg.locutus {
        let kind = match l.kind.as_str() {
            "public" => Route::Public,
            "private" => Route::Private,
            "offline" => Route::Offline,
            k => return Err(format!("locutus {}: unknown kind {k}", l.id)),
        };
        if let Some(path) = &l.gguf {
            pool.add(
                load_gguf(&l.id, path, l.n_ctx.unwrap_or(4096), l.gpu_layers)?,
                None,
            );
            continue;
        }
        if l.url.contains("/p2p/") {
            // Info: (20261219 - Luphia) L1：/borg/locutus/1，回覆必須由登記的營運者簽署
            let op = l
                .operator
                .clone()
                .ok_or_else(|| format!("locutus {}: a libp2p endpoint needs operator", l.id))?;
            let addr = l
                .url
                .parse()
                .map_err(|e| format!("Locutus endpoint {}: {e}", l.url))?;
            let key = drone_key(&cfg.root)?;
            pool.add(
                Box::new(
                    borg_locutus::P2pLocutus::new(
                        l.id.clone(),
                        kind,
                        addr,
                        op,
                        &key,
                        borg_llm::Price {
                            input_per_mtok: 0,
                            cached_per_mtok: 0,
                            output_per_mtok: 0,
                            cache_ttl_s: 300,
                        },
                    )?
                    .with_model(l.model.clone())
                    .with_vision(l.vision),
                ),
                None,
            );
            continue;
        }
        let mut h = HttpLocutus::new(l.id.clone(), kind, l.url.clone(), l.model.clone())
            .with_vision(l.vision);
        if l.judge_only {
            if let Some(e) = &l.reasoning_effort {
                h = h.with_reasoning_effort(e.clone());
            }
            pool.add_judge(Box::new(h));
            continue;
        }
        if let Some(e) = &l.reasoning_effort {
            h = h.with_reasoning_effort(e.clone());
        }
        match l.provision.as_deref() {
            // Info: (20261219 - Luphia) AIHub：以 drone 的帳戶金鑰自助開通 API 金鑰（docs/spec/aihub.md）
            Some("aihub") => {
                if l.api_key_env.is_some() {
                    return Err(format!(
                        "locutus {}: provision and api_key_env cannot both be set",
                        l.id
                    ));
                }
                let (k, new) = borg_bin::aihub::ensure_key(
                    &l.url,
                    &drone_key(&cfg.root)?,
                    &cfg.root.join("state").join("aihub.key"),
                    l.limit_usd,
                )
                .map_err(|e| format!("locutus {}: {e}", l.id))?;
                if new {
                    eprintln!(
                        "droned: Locutus {}: opened an AIHub key for this drone",
                        l.id
                    );
                }
                pool.vault.add("AIHUB_API_KEY", k.clone());
                h = h.with_api_key(k);
            }
            Some(other) => {
                return Err(format!(
                    "locutus {}: unknown provision '{other}' (expected aihub)",
                    l.id
                ))
            }
            None => {
                if let Some(env) = &l.api_key_env {
                    if let Ok(k) = std::env::var(env) {
                        pool.vault.add(env.clone(), k.clone());
                        h = h.with_api_key(k);
                    }
                }
            }
        }
        pool.add(Box::new(h), None);
    }
    // Info: (20261219 - Luphia) 付費的 Locutus（雇用通道用）
    let mut paid_ops: Vec<(String, borg_chain::eth::Addr)> = Vec::new();
    if cfg.chain.mode == "devnet" && cfg.chain.discover_locutus {
        for d in discover_locutus(&cfg, chain_id)? {
            if cfg.locutus.iter().any(|l| l.url == d.endpoint) {
                continue;
            }
            eprintln!(
                "droned: Locutus {} from the chain registry: {} ({})",
                d.id, d.endpoint, d.model
            );
            if d.endpoint.contains("/p2p/") {
                // Info: (20261219 - Luphia) L1：/borg/locutus/1，回覆必須由登記的營運者簽署
                let addr = d
                    .endpoint
                    .parse()
                    .map_err(|e| format!("Locutus endpoint {}: {e}", d.endpoint))?;
                let key = drone_key(&cfg.root)?;
                if d.paid {
                    if let Ok(op) = borg_chain::eth::parse_addr(&d.operator) {
                        paid_ops.push((d.id.clone(), op));
                    }
                }
                let channel = if d.paid {
                    match open_paid_channel(&cfg, &d.operator, chain_id) {
                        Ok(ch) => Some(ch),
                        Err(e) => {
                            eprintln!("droned: Locutus {}: no inference channel: {e}", d.id);
                            continue;
                        }
                    }
                } else {
                    None
                };
                pool.add(
                    Box::new(
                        borg_locutus::P2pLocutus::new(
                            d.id,
                            Route::Public,
                            addr,
                            d.operator,
                            &key,
                            d.price,
                        )?
                        .with_model(d.model),
                    ),
                    channel,
                );
            } else {
                pool.add(
                    Box::new(
                        HttpLocutus::new(d.id, Route::Public, d.endpoint, d.model)
                            .with_price(d.price)
                            .with_vision(d.vision),
                    ),
                    None,
                );
            }
        }
    }
    for name in &cfg.secret_env {
        if let Ok(v) = std::env::var(name) {
            pool.vault.add(name.clone(), v);
        }
    }
    if pool.is_empty() {
        eprintln!("droned: warning: no [[locutus]] configured; tasks will wait until one is added");
    }

    // Info: (20261219 - Luphia) 執行世界
    let exec: Box<dyn Executor> = if cfg.exec.sandbox {
        let (sb, base) = sandbox_for(&cfg)?;
        std::fs::create_dir_all(&base.workdir).map_err(|e| e.to_string())?;
        match sb.self_check(&base, "127.0.0.1:8545", &cfg.socket()) {
            Ok(()) => {
                let (policy, env, tls) = egress(&cfg, &mut pool)?;
                let sb = match tls {
                    Some(t) => sb.with_tls(t),
                    None => sb,
                };
                Box::new(SandboxExecutor {
                    sandbox: sb,
                    base,
                    policy,
                    env,
                    grants_ro: vec![],
                    grants_rw: vec![],
                })
            }
            Err(e) => {
                eprintln!("droned: sandbox self-check failed, refusing all commands: {e}");
                Box::new(Refuse(e))
            }
        }
    } else {
        Box::new(LocalExecutor)
    };

    let mut kc = KernelConfig::new(cfg.drone_id.clone(), &cfg.root);
    kc.chain_id = chain_id;
    kc.platform_root = platform_root.into();
    kc.model = cfg.model.clone();
    kc.default_max_steps = cfg.max_steps;
    kc.owner_forbids_public = cfg.owner_forbids_public;
    kc.context = cfg.context.clone();
    kc.stages = cfg.stages;
    kc.stage_variant = cfg.stage_variant.clone();
    kc.acceptance_checks = cfg.acceptance_checks;
    kc.commissions = cfg.commissions;
    // Info: (20261219 - Luphia) 截圖工具（`tool shot`）找得到瀏覽器時，驗收清單才能用 look
    kc.screenshot = borg_tools::shot::browser().is_some();
    kc.agenda = cfg.agenda.enabled;
    kc.agenda_daily = cfg.agenda.daily_nanite * borg_types::NANITE;
    kc.drives = cfg.agenda.drives.clone();
    kc.collective_model = cfg.collective_model.clone();
    kc.embed = cfg.embed.as_ref().map(|e| (e.url.clone(), e.model.clone()));
    kc.tool_bin = borg_kernel::tool_bin_dir();
    let owner = cfg
        .roles
        .owner
        .clone()
        .or_else(|| chain.account(&cfg.drone_id).and_then(|a| a.owner));
    let hire_channels = pool.hire.clone();
    let kernel = Kernel::open(kc.clone(), chain, pool, exec).map_err(|e| e.to_string())?;
    // Info: (20261219 - Luphia) 勘誤（PLAN §9.7.6）：每小時檢查安裝的工具，發布者撤回的版本移到 tool/.disabled/
    if let Some(url) = cfg.chain.url.clone() {
        let (root, key) = (cfg.root.clone(), drone_key(&cfg.root)?.to_hex());
        std::thread::spawn(move || loop {
            match borg_bin::toolpkg::check_errata(&root, &url, &key) {
                Ok(v) => {
                    for (t, why) in v {
                        eprintln!("droned: tool {t} disabled (errata): {why}");
                    }
                }
                Err(e) => eprintln!("droned: errata check: {e}"),
            }
            std::thread::sleep(Duration::from_secs(3600));
        });
    }
    // Info: (20261219 - Luphia) 委託市場（PLAN §7.6）：發現、承接、交付、驗收、仲裁與期限
    if let (Some(url), true) = (cfg.chain.url.clone(), cfg.chain.commission_poll_s > 0) {
        let (root, key) = (cfg.root.clone(), drone_key(&cfg.root)?.to_hex());
        let every = Duration::from_secs(cfg.chain.commission_poll_s);
        std::thread::spawn(move || loop {
            match borg_bin::commission::sync(&root, &url, &key) {
                Ok(v) => {
                    for l in v {
                        eprintln!("droned: commission: {l}");
                    }
                }
                Err(e) => eprintln!("droned: commission: {e}"),
            }
            std::thread::sleep(every);
        });
    }
    // Info: (20261219 - Luphia) 陪審值勤（PLAN §9.6.4）：案件交給 Kernel、送出迴避與 attest、推進結案
    if let (Some(url), true) = (cfg.chain.url.clone(), cfg.chain.jury_poll_s > 0) {
        let (root, key) = (cfg.root.clone(), drone_key(&cfg.root)?.to_hex());
        let every = Duration::from_secs(cfg.chain.jury_poll_s);
        std::thread::spawn(move || loop {
            match borg_bin::jury::sync(&root, &url, &key) {
                Ok(v) => {
                    for l in v {
                        eprintln!("droned: jury: {l}");
                    }
                }
                Err(e) => eprintln!("droned: jury: {e}"),
            }
            std::thread::sleep(every);
        });
    }
    let handle = borg_kernel::daemon::spawn(
        kernel,
        Duration::from_secs(cfg.heartbeat_s.max(1)),
        kc.state_dir.join("events.jsonl"),
    );
    let handle = Arc::new(handle);
    // Info: (20261219 - Luphia) 經 CAFECA 與主人對話（CAFECA docs/borg-drone-inbox.md）：drone 自己去取訊息、回覆，不必對外開放網址。
    // Info: (20261219 - Luphia) 執行中才配對到主人（claimOwner）時，設定檔多了 [cafeca]，由下面的主人監看啟動
    let cafeca_on = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start_cafeca = {
        let (root, h, on) = (cfg.root.clone(), handle.clone(), cafeca_on.clone());
        let (state, events) = (
            kc.state_dir.join("cafeca.json"),
            kc.state_dir.join("events.jsonl"),
        );
        move |url: String| -> Result<(), String> {
            if on.swap(true, std::sync::atomic::Ordering::SeqCst) {
                return Ok(());
            }
            let key = drone_key(&root)?;
            let (h, state, events) = (h.clone(), state.clone(), events.clone());
            eprintln!("droned: cafeca: talking with the owner through {url}");
            std::thread::spawn(move || borg_bin::cafeca::run(url, key, h, state, events));
            Ok(())
        }
    };
    if let Some(url) = cfg.cafeca_url() {
        start_cafeca(url)?;
    }
    // Info: (20261219 - Luphia) 執行中會變的角色：主人（claimOwner、平台改派）與雇主（按天雇用）
    let live = Arc::new(std::sync::Mutex::new((owner.clone(), Vec::<String>::new())));
    let roles_now = {
        let (base, live) = (cfg.roles.clone(), live.clone());
        move || {
            let l = live.lock().unwrap_or_else(|e| e.into_inner());
            Roles {
                platform: base.platform.clone(),
                owner: l.0.clone(),
                employers: l.1.clone(),
                host: base.host.clone(),
            }
        }
    };
    let server = Arc::new(Server::new(handle, roles_now()));
    // Info: (20261219 - Luphia) 按天雇用（PLAN §7.6）：邀約、雇用通道、每日工作報告；雇用中把雇主設成 RPC 的雇主角色
    if let (Some(url), true) = (cfg.chain.url.clone(), cfg.chain.commission_poll_s > 0) {
        let (root, key) = (cfg.root.clone(), drone_key(&cfg.root)?.to_hex());
        let every = Duration::from_secs(cfg.chain.commission_poll_s);
        let (server, live, roles_now) = (server.clone(), live.clone(), roles_now.clone());
        std::thread::spawn(move || loop {
            match borg_bin::hire::sync(&root, &url, &key, &paid_ops, &hire_channels) {
                Ok(r) => {
                    for l in r.log {
                        eprintln!("droned: hire: {l}");
                    }
                    live.lock().unwrap_or_else(|e| e.into_inner()).1 =
                        r.employer.into_iter().collect();
                    server.set_roles(roles_now());
                }
                Err(e) => eprintln!("droned: hire: {e}"),
            }
            std::thread::sleep(every);
        });
    }
    // Info: (20261219 - Luphia) 主人監看（配對第二步）：主人不是設定檔指定的時候，每分鐘讀一次鏈上的主人；變了（claimOwner、平台改派）
    // Info: (20261219 - Luphia) 就換 RPC 的主人角色，設定檔有 [cafeca] 而收件匣還沒開時開啟，不必重啟
    if let (Some(url), None) = (cfg.chain.url.clone(), cfg.roles.owner.clone()) {
        let (key, id) = (drone_key(&cfg.root)?.to_hex(), cfg.drone_id.clone());
        let (server, live, path) = (server.clone(), live.clone(), config_path(args));
        let every = Duration::from_secs(cfg.heartbeat_s.clamp(30, 300));
        std::thread::spawn(move || {
            let mut chain: Option<RpcChain> = None;
            loop {
                std::thread::sleep(every);
                if chain.is_none() {
                    chain = borg_chain::rpc::key_from_hex(&key)
                        .ok()
                        .and_then(|k| connect_on_chain(&url, k, chain_id).ok());
                }
                let Some(c) = chain.as_ref() else { continue };
                let Some(acct) = c.account(&id) else {
                    chain = None;
                    continue;
                };
                let now = acct.owner.map(|o| o.to_lowercase());
                let changed = {
                    let mut l = live.lock().unwrap_or_else(|e| e.into_inner());
                    let before = l.0.as_ref().map(|o| o.to_lowercase());
                    (before != now).then(|| l.0 = now.clone()).is_some()
                };
                if !changed {
                    continue;
                }
                eprintln!(
                    "droned: owner is now {}",
                    now.as_deref().unwrap_or("nobody (ownerless)")
                );
                server.set_roles(roles_now());
                if let Some(u) = DronedConfig::load(&path).ok().and_then(|c| c.cafeca_url()) {
                    if let Err(e) = start_cafeca(u) {
                        eprintln!("droned: cafeca: {e}");
                    }
                }
            }
        });
    }
    // Info: (20261219 - Luphia) 合約帳戶的主人（ERC-1271，2026-12-10 主人決定）：簽章不是這個地址的 secp256k1 簽章時，問鏈上的合約
    if let Some(url) = cfg.chain.url.clone() {
        let key = drone_key(&cfg.root)?.to_hex();
        server.set_contract_signatures(Arc::new(borg_bin::erc1271::ChainSignatures::new(
            &url, &key,
        )));
    }
    let sock = cfg.socket();
    let join = server
        .clone()
        .serve_unix(&sock)
        .map_err(|e| format!("{}: {e}", sock.display()))?;
    let mut p2p_line = String::new();
    if let Some(addr) = cfg.http.address() {
        let mut only = Vec::new();
        for r in &cfg.http.roles {
            only.push(
                borg_rpc::Role::parse(r)
                    .ok_or_else(|| format!("[http] roles: unknown role {r}"))?,
            );
        }
        let (local, _) = server
            .clone()
            .serve_http(&addr, only)
            .map_err(|e| format!("http {addr}: {e}"))?;
        p2p_line.push_str(&format!(
            "\nhttp {local} (signed JSON-RPC; roles {})",
            cfg.http.roles.join(", ")
        ));
    }
    if !cfg.p2p.listen.is_empty() {
        let key = drone_key(&cfg.root)?;
        let mut listen = Vec::new();
        for a in &cfg.p2p.listen {
            listen.push(a.parse().map_err(|e| format!("p2p listen {a}: {e}"))?);
        }
        let srv = borg_rpc::p2p::serve(server, &key, &listen)?;
        p2p_line += &format!(
            "\nnode {}\n{}",
            srv.peer_id,
            srv.addrs
                .iter()
                .map(|a| format!("  listening on {a}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
    println!(
        "droned {} ready: drone {}, socket {}, startup {} ms{p2p_line}",
        env!("CARGO_PKG_VERSION"),
        cfg.drone_id,
        sock.display(),
        t0.elapsed().as_millis()
    );
    let _ = join.join();
    Ok(())
}

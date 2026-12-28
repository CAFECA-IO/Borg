//! Info: (20261219 - Luphia) borg：命令列工具。連到 `droned` 的子命令以 `<root>/owner.key` 簽章（`--root` 或 `$BORG_ROOT`，預設 `~/.borg`）。

use borg_bin::{default_root, key_path, socket_path};
use borg_directive::{Context, Directive, Engine, Verdict};
use borg_events::blob::BlobStore;
use borg_events::EventLog;
use borg_rpc::auth::Key;
use borg_rpc::Client;
use borg_types::Action;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  borg --version
  borg log verify <events.jsonl>
  borg directive check <platform.toml> [--owner <owner.toml>] [--untrusted] <action.json>
  borg directive sign <directive.toml> --version N --chain-id N --key KEYSTORE [--seal FILE] [--out FILE]
       （平台指令；金鑰是 v3 keystore，密碼由 --seal 的 TPM 封存檔或終端機輸入，PLAN §11.5）
  borg key new [--out FILE]
  （以下子命令可加 --peer /ip4/…/tcp/…/p2p/<節點 ID> 改經 libp2p 直連，
    或 --url https://… 經 droned 的 HTTP 入口（[http]，只收主人簽章）；
    主人是合約帳戶時加 --as <合約地址>，以合約接受的金鑰簽章，drone 以 ERC-1271 向合約確認）
  borg [--root DIR] status
  borg [--root DIR] task create <request> [--steps N] [--budget MICRO_NANITE] [--priority low|normal|high]
  borg [--root DIR] task get|cancel|watch <task>
  borg [--root DIR] task steer <task> <text>
  borg [--root DIR] events [--task ID] [--since N] [--type T] [--wait S]
  borg [--root DIR] replay <task> [--from N]
  borg [--root DIR] pause|resume|directives";

fn main() -> ExitCode {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut root = default_root();
    if let Some(i) = args.iter().position(|a| a == "--root") {
        if let Some(r) = args.get(i + 1) {
            root = PathBuf::from(r);
            args.drain(i..i + 2);
        }
    }
    let mut peer = None;
    if let Some(i) = args.iter().position(|a| a == "--url") {
        if let Some(r) = args.get(i + 1) {
            peer = Some(r.clone());
            args.drain(i..i + 2);
        }
    }
    if let Some(i) = args.iter().position(|a| a == "--peer") {
        if let Some(r) = args.get(i + 1) {
            peer = Some(r.clone());
            args.drain(i..i + 2);
        }
    }
    let mut account = None;
    if let Some(i) = args.iter().position(|a| a == "--as") {
        if let Some(r) = args.get(i + 1) {
            account = Some(r.to_ascii_lowercase());
            args.drain(i..i + 2);
        }
    }
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match refs.as_slice() {
        ["--version"] | ["-V"] => {
            println!("borg {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["log", "verify", path] => log_verify(path),
        ["directive", "check", rest @ ..] => directive_check(rest),
        ["directive", "sign", rest @ ..] => directive_sign(rest),
        ["key", "new", rest @ ..] => key_new(rest),
        [cmd, rest @ ..] if is_rpc(cmd) => rpc(&root, peer.as_deref(), account, cmd, rest),
        _ => Err(USAGE.to_owned()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn log_verify(path: &str) -> Result<(), String> {
    if !std::path::Path::new(path).exists() {
        return Err(format!("{path}: no such file"));
    }
    let log = EventLog::open(path).map_err(|e| format!("{path}: {e}"))?;
    // Info: (20261219 - Luphia) 同一目錄下有 blobs/ 時，也檢查每個模型輸入都能重建
    let blobs_dir = std::path::Path::new(path).with_file_name("blobs");
    if blobs_dir.is_dir() {
        let blobs = BlobStore::open(&blobs_dir).map_err(|e| e.to_string())?;
        let n =
            borg_events::model::verify_inputs(&log, &blobs).map_err(|e| format!("{path}: {e}"))?;
        println!("model inputs: {n} reconstructible");
    }
    let tasks = log.count_by_task();
    println!(
        "ok: {} events, {} tasks, pending intents {}, head {}",
        log.len(),
        tasks.len(),
        log.pending_intents().len(),
        log.head()
    );
    Ok(())
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

/// Info: (20261219 - Luphia) 以平台金鑰簽署平台指令（測試網、主網由平台執行；開發鏈用 `sig::dev`）。
fn directive_sign(args: &[&str]) -> Result<(), String> {
    use borg_directive::sig;
    let opt = |n: &str| {
        args.iter()
            .position(|a| *a == n)
            .and_then(|i| args.get(i + 1))
            .map(|s| s.to_string())
    };
    let file = args.first().filter(|a| !a.starts_with("--")).ok_or(
        "usage: borg directive sign <directive.toml> --version N --chain-id N --key KEYSTORE",
    )?;
    let version: u32 = opt("--version")
        .ok_or("--version is required")?
        .parse()
        .map_err(|_| "--version must be a number")?;
    let chain_id: u64 = opt("--chain-id")
        .ok_or("--chain-id is required")?
        .parse()
        .map_err(|_| "--chain-id must be a number")?;
    let root = sig::platform_root(chain_id).map_err(|e| e.to_string())?;
    let key_file = opt("--key").ok_or("--key KEYSTORE is required")?;
    let seal = opt("--seal").map(PathBuf::from);
    let text = std::fs::read_to_string(file).map_err(|e| format!("{file}: {e}"))?;
    let secret = borg_keystore::load_secret(
        std::path::Path::new(&key_file),
        &borg_keystore::Password::from_seal(seal.as_deref()),
        borg_keystore::allow_plaintext(chain_id),
    )?;
    let key = sig::key_from_hex(&hex::encode(*secret)).map_err(|e| e.to_string())?;
    let me = sig::key_address(&key);
    if !me.eq_ignore_ascii_case(root) {
        return Err(format!(
            "{me} is not the platform root {root} of chain {chain_id}"
        ));
    }
    let signed = sig::sign(
        &text,
        borg_directive::Issuer::Platform,
        None,
        version,
        chain_id,
        &key,
        None,
    )
    .map_err(|e| e.to_string())?;
    match opt("--out") {
        Some(o) => std::fs::write(&o, signed).map_err(|e| format!("{o}: {e}"))?,
        None => print!("{signed}"),
    }
    Ok(())
}

fn directive_check(args: &[&str]) -> Result<(), String> {
    let mut platform = None;
    let mut owner = None;
    let mut untrusted = false;
    let mut action = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--owner" => owner = Some(*it.next().ok_or(USAGE)?),
            "--untrusted" => untrusted = true,
            p if platform.is_none() => platform = Some(p),
            p if action.is_none() => action = Some(p),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let (Some(platform), Some(action)) = (platform, action) else {
        return Err(USAGE.to_owned());
    };
    let p = Directive::from_toml(&read(platform)?).map_err(|e| format!("{platform}: {e}"))?;
    let o = match owner {
        Some(path) => Some(Directive::from_toml(&read(path)?).map_err(|e| format!("{path}: {e}"))?),
        None => None,
    };
    let engine = Engine::new(p, o).map_err(|e| e.to_string())?;
    let a: Action = serde_json::from_str(&read(action)?).map_err(|e| format!("{action}: {e}"))?;
    let v = engine.evaluate(&a, Context { untrusted });
    match &v {
        Verdict::Forbid { issuer, rule } => println!("forbid ({issuer:?} rule {rule})"),
        Verdict::Judge { reasons, high_risk } => {
            println!(
                "judge (high_risk={high_risk}, confidence_min={})",
                engine.confidence_min()
            );
            for r in reasons {
                println!("  - {r:?}");
            }
        }
        Verdict::Allow {
            rule: Some((issuer, id)),
        } => println!("allow ({issuer:?} rule {id})"),
        Verdict::Allow { rule: None } => println!("allow (class default)"),
    }
    Ok(())
}

fn key_new(args: &[&str]) -> Result<(), String> {
    let k = Key::generate().map_err(|e| e.to_string())?;
    match args {
        ["--out", file] => {
            use std::io::Write;
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(file)
                .map_err(|e| format!("{file}: {e}"))?;
            f.write_all(k.to_hex().as_bytes())
                .map_err(|e| e.to_string())?;
            println!("{}", k.address());
        }
        [] => {
            println!("address: {}", k.address());
            println!("secret:  {}", k.to_hex());
        }
        _ => return Err(USAGE.to_owned()),
    }
    Ok(())
}

fn is_rpc(cmd: &str) -> bool {
    matches!(
        cmd,
        "status" | "task" | "events" | "replay" | "pause" | "resume" | "directives"
    )
}

fn opt<'a>(args: &'a [&str], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| *a == name)
        .and_then(|i| args.get(i + 1).copied())
}

fn print(v: &Value) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

/// Info: (20261219 - Luphia) 連到 droned 的方式：本機 Unix socket（簽章）、libp2p 以節點 ID 直連，或 HTTP 入口（簽章）。
enum Conn {
    Local(Client),
    P2p {
        key: Key,
        addr: borg_rpc::p2p::Addr,
    },
    Http {
        key: Key,
        url: String,
        account: Option<String>,
    },
}

impl Conn {
    fn call(&mut self, m: &str, p: Value) -> Result<Value, borg_rpc::RpcError> {
        match self {
            Conn::Local(c) => c.call(m, p),
            Conn::P2p { key, addr } => {
                borg_rpc::p2p::call(key, addr, m, p, std::time::Duration::from_secs(75))
            }
            Conn::Http { key, url, account } => http_call(key, account.as_deref(), url, m, p),
        }
    }
}

/// Info: (20261219 - Luphia) 經 droned 的 HTTP 入口送一個簽章的 JSON-RPC 請求。
fn http_call(
    key: &Key,
    account: Option<&str>,
    url: &str,
    m: &str,
    p: Value,
) -> Result<Value, borg_rpc::RpcError> {
    let fail = |e: String| borg_rpc::RpcError {
        code: borg_rpc::ERR_INTERNAL,
        message: e,
    };
    let now = borg_kernel::daemon::now_s();
    let auth = match account {
        Some(a) => key.sign_as(a, m, &p, now),
        None => key.sign(m, &p, now),
    }
    .map_err(|e| fail(e.to_string()))?;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": m, "params": p, "auth": auth});
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(75)))
        .http_status_as_error(false)
        .build()
        .into();
    let text = agent
        .post(url)
        .header("content-type", "application/json")
        .send(body.to_string())
        .map_err(|e| fail(format!("{url}: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| fail(format!("{url}: {e}")))?;
    let v: Value = serde_json::from_str(&text).map_err(|e| fail(format!("{url}: {e}")))?;
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        return Err(borg_rpc::RpcError {
            code: e["code"].as_i64().unwrap_or(borg_rpc::ERR_INTERNAL),
            message: e["message"].as_str().unwrap_or_default().to_owned(),
        });
    }
    Ok(v["result"].clone())
}

fn rpc(
    root: &std::path::Path,
    peer: Option<&str>,
    account: Option<String>,
    cmd: &str,
    args: &[&str],
) -> Result<(), String> {
    let kp = key_path(root);
    let key =
        Key::from_hex(&std::fs::read_to_string(&kp).map_err(|e| format!("{}: {e}", kp.display()))?)
            .map_err(|e| e.to_string())?;
    let mut c = match peer {
        Some(u) if u.starts_with("http://") || u.starts_with("https://") => Conn::Http {
            key,
            url: u.to_owned(),
            account,
        },
        Some(_) if account.is_some() => {
            return Err(
                "--as works with the local socket or --url (libp2p identifies the node key)".into(),
            )
        }
        Some(a) => Conn::P2p {
            key,
            addr: a.parse().map_err(|e| format!("{a}: {e}"))?,
        },
        None => Conn::Local(Client::new(socket_path(root), key).acting_as(account)),
    };
    let call = |c: &mut Conn, m: &str, p: Value| c.call(m, p).map_err(|e| e.to_string());
    match (cmd, args) {
        ("status", []) => print(&call(&mut c, "borg_status", json!({}))?),
        ("directives", []) => print(&call(&mut c, "borg_directives", json!({}))?),
        ("pause", []) => print(&call(&mut c, "borg_pause", json!({}))?),
        ("resume", []) => print(&call(&mut c, "borg_resume", json!({}))?),
        ("task", ["create", request, rest @ ..]) => {
            let mut p = json!({ "request": request });
            if let Some(n) = opt(rest, "--steps") {
                p["max_steps"] = json!(n.parse::<u32>().map_err(|e| e.to_string())?);
            }
            if let Some(b) = opt(rest, "--budget") {
                p["budget"] = json!(b.parse::<u64>().map_err(|e| e.to_string())?);
            }
            if let Some(x) = opt(rest, "--priority") {
                p["priority"] = json!(x);
            }
            let r = call(&mut c, "borg_createTask", p)?;
            println!("{}", r["task"].as_str().unwrap_or_default());
        }
        ("task", ["get", id]) => print(&call(&mut c, "borg_getTask", json!({ "task": id }))?),
        ("task", ["cancel", id]) => print(&call(&mut c, "borg_cancelTask", json!({ "task": id }))?),
        ("task", ["steer", id, text]) => print(&call(
            &mut c,
            "borg_steerTask",
            json!({ "task": id, "text": text }),
        )?),
        ("task", ["watch", id]) => {
            let mut since = 0u64;
            loop {
                let r = call(
                    &mut c,
                    "borg_events",
                    json!({ "task": id, "since": since, "wait": 30, "types": ["step", "observation", "directive_check", "self_check", "task_end", "failure"] }),
                )?;
                since = r["next"].as_u64().unwrap_or(since);
                for e in r["events"].as_array().cloned().unwrap_or_default() {
                    let b = &e["body"];
                    println!("#{} {}", e["seq"], b);
                    if b["type"] == "task_end" {
                        let v = call(&mut c, "borg_getTask", json!({ "task": id }))?;
                        println!("outcome: {}", v["outcome"]);
                        if let Some(o) = v["last_observation"].as_str() {
                            println!("{o}");
                        }
                        return Ok(());
                    }
                }
            }
        }
        ("events", rest) => {
            let mut p = json!({
                "since": opt(rest, "--since").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
                "wait": opt(rest, "--wait").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0),
            });
            if let Some(t) = opt(rest, "--task") {
                p["task"] = json!(t);
            }
            if let Some(t) = opt(rest, "--type") {
                p["types"] = json!([t]);
            }
            print(&call(&mut c, "borg_events", p)?);
        }
        ("replay", [id, rest @ ..]) => {
            let from = opt(rest, "--from")
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(1);
            print(&call(
                &mut c,
                "borg_replay",
                json!({ "task": id, "from_step": from }),
            )?);
        }
        _ => return Err(USAGE.to_owned()),
    }
    Ok(())
}

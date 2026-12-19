//! Info: (20261219 - Luphia)
//! `git-remote-borg`: the git remote helper for `borg://<owner>/<name>` (gitremote-helpers(7)).
//!
//! ```text
//! git clone borg://0x1234…/borg-tools
//! git remote add origin borg://0x1234…/genome
//! ```
//!
//! Settings (git config, or the environment):
//!
//! | git config | environment | meaning |
//! |---|---|---|
//! | `borg.chain` | `BORG_CHAIN_URL` | chain node JSON-RPC (default `http://127.0.0.1:8545`) |
//! | `borg.key` / `borg.keyFile` | `BORG_KEY` | account key (hex) that signs pushes |
//! | `borg.repoKey` | `BORG_REPO_KEY` | private repository key (64 hex) |
//! | `borg.kind`, `borg.private`, `borg.license` | | how a first push creates the repository |

use crate::chain::{kind_of, Vinculum, REPO_CODE, REPO_GENOME};
use crate::local::Local;
use crate::remote::{CreateAs, Remote, Update};
use borg_chain::eth::parse_addr;
use borg_chain::rpc::key_from_hex;
use borg_chain::RpcChain;
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// Info: (20261219 - Luphia) `borg://<owner>/<name>` → (owner, name).
pub fn parse_url(url: &str) -> Result<([u8; 20], String), String> {
    let rest = url
        .strip_prefix("borg://")
        .ok_or("Vinculum URLs look like borg://<owner>/<name>")?;
    let (owner, name) = rest
        .split_once('/')
        .ok_or("Vinculum URLs look like borg://<owner>/<name>")?;
    let name = name.trim_end_matches('/').trim_end_matches(".git");
    Ok((parse_addr(owner)?, name.to_owned()))
}

fn setting(local: &Local, key: &str, env: &str) -> Option<String> {
    std::env::var(env)
        .ok()
        .filter(|s| !s.is_empty())
        .or_else(|| local.config(key))
}

fn hex32(s: &str) -> Result<[u8; 32], String> {
    hex::decode(s.trim().trim_start_matches("0x"))
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "expected 32 bytes of hex".to_owned())
}

/// Info: (20261219 - Luphia) Connects the remote described by `url` for the repository `local`.
pub fn connect(local: &Local, url: &str) -> Result<Remote, String> {
    let (owner, name) = parse_url(url)?;
    let chain_url = setting(local, "borg.chain", "BORG_CHAIN_URL")
        .unwrap_or_else(|| "http://127.0.0.1:8545".into());
    let key = match setting(local, "borg.key", "BORG_KEY") {
        Some(k) => Some(k),
        None => local
            .config("borg.keyFile")
            .map(|p| std::fs::read_to_string(p).map_err(|e| format!("borg.keyFile: {e}")))
            .transpose()?,
    };
    // Info: (20261219 - Luphia) Reading needs no account; a fixed throwaway key signs nothing.
    let signer = match key {
        Some(k) => key_from_hex(&k)?,
        None => key_from_hex(&hex::encode(borg_types::sha256(b"borg read-only").0))?,
    };
    let chain = RpcChain::connect(&chain_url, signer).map_err(|e| e.to_string())?;
    let repo_key = setting(local, "borg.repoKey", "BORG_REPO_KEY")
        .map(|k| hex32(&k))
        .transpose()?;
    Ok(Remote::new(Vinculum::new(chain), owner, &name, repo_key))
}

fn create_as(local: &Local) -> Result<CreateAs, String> {
    let kind = match local.config("borg.kind") {
        Some(k) => kind_of(&k)
            .ok_or_else(|| format!("borg.kind {k}: use genome, package, dataset, model or code"))?,
        None => REPO_CODE,
    };
    let private = kind == REPO_GENOME || local.config("borg.private").is_some_and(|v| v == "true");
    Ok(CreateAs {
        kind,
        private,
        license: local.config("borg.license").unwrap_or_default(),
    })
}

/// Info: (20261219 - Luphia) Runs the helper protocol on stdin/stdout.
pub fn run(remote_name: &str, url: &str) -> Result<(), String> {
    let _ = remote_name;
    let dir = PathBuf::from(
        std::env::var("GIT_DIR").map_err(|_| "GIT_DIR is not set (run through git)")?,
    );
    let mut local = Local::open(&dir)?;
    let remote = connect(&local, url)?;
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    let mut lines = stdin.lock().lines();
    let mut object_format = false;
    while let Some(line) = lines.next() {
        let line = line.map_err(|e| e.to_string())?;
        let mut w = |s: &str| -> Result<(), String> {
            out.write_all(s.as_bytes())
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())
        };
        if line.is_empty() {
            break;
        } else if line == "capabilities" {
            w("fetch\npush\noption\nobject-format\n\n")?;
        } else if line.starts_with("option object-format") {
            // Info: (20261219 - Luphia) Ids in the local repository's format (git assumes SHA-1 otherwise).
            object_format = true;
            w("ok\n")?;
        } else if line.starts_with("option ") {
            w("unsupported\n")?;
        } else if line == "list" || line == "list for-push" {
            let refs = remote.list(local.format)?;
            let mut s = String::new();
            if object_format {
                s.push_str(&format!(":object-format {}\n", local.format.name()));
            }
            for (name, id) in &refs {
                s.push_str(&format!("{} {name}\n", hex::encode(id)));
            }
            let head = refs
                .iter()
                .find(|(n, _)| n == "refs/heads/main")
                .or_else(|| refs.first());
            if let (Some((name, _)), false) = (head, line.ends_with("for-push")) {
                s.push_str(&format!("@{name} HEAD\n"));
            }
            s.push('\n');
            w(&s)?;
        } else if line.starts_with("fetch ") {
            // Info: (20261219 - Luphia) A batch of fetch lines ends with a blank line; everything is fetched at once.
            for l in lines.by_ref() {
                if l.map_err(|e| e.to_string())?.is_empty() {
                    break;
                }
            }
            remote.fetch(&mut local)?;
            w("\n")?;
        } else if let Some(spec) = line.strip_prefix("push ") {
            let mut specs = vec![spec.to_owned()];
            for l in lines.by_ref() {
                let l = l.map_err(|e| e.to_string())?;
                if l.is_empty() {
                    break;
                }
                specs.push(l.strip_prefix("push ").unwrap_or(&l).to_owned());
            }
            let updates: Vec<Update> = specs
                .iter()
                .map(|s| {
                    let force = s.starts_with('+');
                    let s = s.trim_start_matches('+');
                    let (src, dst) = s.split_once(':').unwrap_or((s, s));
                    Update {
                        src: (!src.is_empty()).then(|| src.to_owned()),
                        dst: dst.to_owned(),
                        force,
                    }
                })
                .collect();
            let create = create_as(&local)?;
            let res = remote.push(&mut local, &updates, Some(&create));
            let mut s = String::new();
            for u in &updates {
                match &res {
                    Ok(()) => s.push_str(&format!("ok {}\n", u.dst)),
                    Err(e) => s.push_str(&format!("error {} {}\n", u.dst, e.replace('\n', " "))),
                }
            }
            s.push('\n');
            w(&s)?;
        } else {
            return Err(format!("unknown command {line}"));
        }
    }
    Ok(())
}

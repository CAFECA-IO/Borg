//! Info: (20261219 - Luphia)
//! Tools on Vinculum (PLAN §4.1, §9.7.6): publish a tool as a public package repository
//! `borg://<drone>/tool-<name>`, install one (self-test first, never over a withdrawn commit), and
//! errata: the publisher retracts a commit on chain; installers check daily and disable what they
//! installed from it.
//!
//! Package repositories are SHA-256 git repositories, so the commit id the installer records is the
//! id the protocol knows.

use crate::genome::git;
use borg_chain::rpc::key_from_hex;
use borg_chain::RpcChain;
use borg_tools::{ToolMeta, Tools};
use borg_vinculum::chain::{repo_id, Vinculum, REPO_PACKAGE};
use borg_vinculum::local::Local;
use borg_vinculum::object::Format;
use borg_vinculum::remote::{CreateAs, Remote, Update};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) Where an installed tool came from (`tool/<name>/.origin`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// Info: (20261219 - Luphia) Publisher (`0x…`).
    pub owner: String,
    /// Info: (20261219 - Luphia) Repository name (`tool-<name>`).
    pub repo: String,
    /// Info: (20261219 - Luphia) SHA-256 commit id (hex).
    pub commit: String,
}

pub const ORIGIN_FILE: &str = ".origin";
/// Info: (20261219 - Luphia) Disabled tools: `tool/.disabled/<name>-<commit prefix>/` with a `DISABLED.md`.
pub const DISABLED_DIR: &str = ".disabled";

pub fn repo_name(tool: &str) -> String {
    format!("tool-{tool}")
}

fn vinculum(chain_url: &str, key_hex: &str) -> Result<Vinculum, String> {
    Ok(Vinculum::new(
        RpcChain::connect(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?,
    ))
}

fn parse_addr(s: &str) -> Result<[u8; 20], String> {
    hex::decode(s.trim().trim_start_matches("0x"))
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("{s}: not an address"))
}

fn w32(hex_id: &str) -> Result<[u8; 32], String> {
    hex::decode(hex_id)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("{hex_id}: not a SHA-256 commit id"))
}

fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let n = e.file_name();
        if n == ".git" || n == ".versions" || n == ORIGIN_FILE {
            continue;
        }
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy_tree(&e.path(), &dst.join(&n))?;
        } else if ty.is_file() {
            std::fs::copy(e.path(), dst.join(&n))?;
        }
    }
    Ok(())
}

/// Info: (20261219 - Luphia)
/// Taiwan-usage hints for the tool's Markdown files (PLAN §3.5: checked before anything leaves for
/// Vinculum). Returned as warnings; the caller decides.
pub fn tw_check(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if e.file_name() == ".git" {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md" || x == "txt") {
                if let Some(h) = std::fs::read_to_string(&p)
                    .ok()
                    .and_then(|t| borg_memory::tw::hint(&t))
                {
                    out.push(format!(
                        "{}: {h}",
                        p.strip_prefix(dir).unwrap_or(&p).display()
                    ));
                }
            }
        }
    }
    out.sort();
    out
}

/// Info: (20261219 - Luphia)
/// Publishes `tool/<name>` from the genome. Returns the commit id and the Taiwan-usage warnings.
/// Refuses when there are warnings unless `force`.
pub fn publish(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    name: &str,
    force: bool,
) -> Result<(String, Vec<String>), String> {
    let tools = Tools::new(&root.join("drone"));
    let meta = tools.meta(name)?;
    let src = root.join("drone").join("tool").join(name);
    let warnings = tw_check(&src);
    if !warnings.is_empty() && !force {
        return Err(format!(
            "Taiwan-usage check before publishing (fix, or publish with --force):\n{}",
            warnings.join("\n")
        ));
    }
    let dir = root.join("state").join("publish").join(name);
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        git(
            &dir,
            &[],
            &["init", "-q", "--object-format=sha256", "-b", "main"],
            None,
        )?;
    }
    for e in std::fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .flatten()
    {
        if e.file_name() == ".git" {
            continue;
        }
        let p = e.path();
        let r = if p.is_dir() {
            std::fs::remove_dir_all(&p)
        } else {
            std::fs::remove_file(&p)
        };
        r.map_err(|e| e.to_string())?;
    }
    copy_tree(&src, &dir).map_err(|e| e.to_string())?;
    git(&dir, &[], &["add", "-A"], None)?;
    if !git(&dir, &[], &["status", "--porcelain"], None)?.is_empty() {
        git(
            &dir,
            &[],
            &["commit", "-q", "-m", &format!("{name} {}", meta.version)],
            None,
        )?;
    }
    let head = git(&dir, &[], &["rev-parse", "HEAD"], None)?;
    let vin = vinculum(chain_url, key_hex)?;
    let me = vin.chain.address();
    let remote = Remote::new(vin, me, &repo_name(name), None);
    let mut local = Local::open(&dir.join(".git"))?;
    remote.push(
        &mut local,
        &[Update {
            src: Some("refs/heads/main".into()),
            dst: "refs/heads/main".into(),
            force: false,
        }],
        Some(&CreateAs {
            kind: REPO_PACKAGE,
            private: false,
            license: "unspecified".into(),
        }),
    )?;
    Ok((head, warnings))
}

/// Info: (20261219 - Luphia) Withdraws a published commit of `tool-<name>` (errata).
pub fn retract(
    chain_url: &str,
    key_hex: &str,
    name: &str,
    commit: &str,
    reason: &str,
) -> Result<(), String> {
    let vin = vinculum(chain_url, key_hex)?;
    let id = repo_id(&vin.chain.address(), &repo_name(name));
    vin.retract(&id, &w32(commit)?, reason)
}

/// Info: (20261219 - Luphia)
/// Installs `owner`'s `tool-<name>` at its current `main`: fetched into `<root>/work/_install/`,
/// refused when that commit is withdrawn, format-checked, self-tested with `test` (the caller runs
/// `tool test <dir>` in its sandbox) and saved into the genome with its origin.
pub fn install(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    owner: &str,
    name: &str,
    test: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(ToolMeta, Origin), String> {
    let owner_addr = parse_addr(owner)?;
    let vin = vinculum(chain_url, key_hex)?;
    let repo = repo_name(name);
    let id = repo_id(&owner_addr, &repo);
    let dir: PathBuf = root
        .join("work")
        .join("_install")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    git(
        &dir,
        &[],
        &["init", "-q", "--object-format=sha256", "-b", "main"],
        None,
    )?;
    let remote = Remote::new(vinculum(chain_url, key_hex)?, owner_addr, &repo, None);
    let mut local = Local::open(&dir.join(".git"))?;
    remote.fetch(&mut local)?;
    let refs = remote.list(Format::Sha256)?;
    let (_, head) = refs
        .iter()
        .find(|(n, _)| n == "refs/heads/main")
        .ok_or_else(|| format!("{owner}/{repo} has no main branch"))?;
    let head = hex::encode(head);
    if let Some(why) = vin.retracted(&id, &w32(&head)?)? {
        return Err(format!("{owner}/{repo} at {head} was withdrawn: {why}"));
    }
    git(&dir, &[], &["update-ref", "refs/heads/main", &head], None)?;
    git(&dir, &[], &["reset", "-q", "--hard", "main"], None)?;
    std::fs::remove_dir_all(dir.join(".git")).map_err(|e| e.to_string())?;
    let meta = Tools::check(&dir)?;
    if meta.name != name {
        return Err(format!("the package holds tool {}, not {name}", meta.name));
    }
    test(&dir)?;
    let tools = Tools::new(&root.join("drone"));
    let m = tools.install(&dir)?;
    let origin = Origin {
        owner: format!("0x{}", hex::encode(owner_addr)),
        repo,
        commit: head,
    };
    std::fs::write(
        root.join("drone/tool").join(name).join(ORIGIN_FILE),
        serde_json::to_string_pretty(&origin).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&dir);
    Ok((m, origin))
}

/// Info: (20261219 - Luphia)
/// Errata check (run daily by `droned`): every installed tool whose origin commit was withdrawn is
/// moved to `tool/.disabled/` with the reason. Returns `(tool, reason)` for each one disabled.
pub fn check_errata(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
) -> Result<Vec<(String, String)>, String> {
    let vin = vinculum(chain_url, key_hex)?;
    let tool_dir = root.join("drone").join("tool");
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&tool_dir) else {
        return Ok(out);
    };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Some(o) = std::fs::read_to_string(e.path().join(ORIGIN_FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<Origin>(&t).ok())
        else {
            continue;
        };
        let id = repo_id(&parse_addr(&o.owner)?, &o.repo);
        if let Some(why) = vin.retracted(&id, &w32(&o.commit)?)? {
            let dst = tool_dir
                .join(DISABLED_DIR)
                .join(format!("{name}-{}", &o.commit[..12.min(o.commit.len())]));
            std::fs::create_dir_all(dst.parent().expect("has parent"))
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(&dst);
            std::fs::rename(e.path(), &dst).map_err(|e| e.to_string())?;
            std::fs::write(
                dst.join("DISABLED.md"),
                format!(
                    "# 已停用：{name}\n\n發布者撤回了這個版本（{}/{} 的 commit {}）。\n\n原因：{why}\n",
                    o.owner, o.repo, o.commit
                ),
            )
            .map_err(|e| e.to_string())?;
            out.push((name, why));
        }
    }
    Ok(out)
}

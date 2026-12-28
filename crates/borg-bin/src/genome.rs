//! Info: (20261219 - Luphia)
//! The drone's genome on Vinculum (CHAIN.md §4.5, C1.5): `<root>/drone` is a git repository whose
//! first commit is the seed instantiated for this drone (the seed's tree, a message naming the
//! drone), pushed to the drone's private, encrypted repository `borg://<drone>/genome`. Rebirth
//! is a clone of that repository on another machine.
//!
//! The genome key (encryption) is separate from the drone key (signing). It is kept in
//! `state/keys/genome.key`; escrow with the platform and two beacon-drawn validators arrives with
//! the beacon (C1.5 remainder).

use borg_chain::rpc::key_from_hex;
use borg_chain::RpcChain;
use borg_vinculum::chain::{Vinculum, REPO_GENOME};
use borg_vinculum::local::Local;
use borg_vinculum::remote::{CreateAs, Remote, Update};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Info: (20261219 - Luphia) The genome repository's name.
pub const GENOME_REPO: &str = "genome";

pub fn genome_key_path(root: &Path) -> PathBuf {
    root.join("state").join("keys").join("genome.key")
}

fn random32() -> Result<[u8; 32], String> {
    use std::io::Read;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("random: {e}"))?;
    Ok(b)
}

/// Info: (20261219 - Luphia) The genome key; created (0600) when missing.
pub fn genome_key(root: &Path) -> Result<[u8; 32], String> {
    let p = genome_key_path(root);
    if let Ok(t) = std::fs::read_to_string(&p) {
        return hex::decode(t.trim())
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| format!("{}: not 32 bytes of hex", p.display()));
    }
    let k = random32()?;
    std::fs::create_dir_all(p.parent().expect("has parent")).map_err(|e| e.to_string())?;
    std::fs::write(&p, hex::encode(k)).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    Ok(k)
}

pub(crate) fn git(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    stdin: Option<&[u8]>,
) -> Result<String, String> {
    use std::io::Write;
    let mut c = Command::new("git");
    c.current_dir(dir)
        .env_remove("GIT_DIR")
        .env("GIT_AUTHOR_NAME", "drone")
        .env("GIT_COMMITTER_NAME", "drone")
        .env("GIT_AUTHOR_EMAIL", "drone@borg")
        .env("GIT_COMMITTER_EMAIL", "drone@borg")
        .envs(env.iter().copied())
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut ch = c.spawn().map_err(|e| format!("git: {e}"))?;
    if let Some(i) = stdin {
        ch.stdin
            .take()
            .expect("piped")
            .write_all(i)
            .map_err(|e| e.to_string())?;
    }
    drop(ch.stdin.take());
    let o = ch.wait_with_output().map_err(|e| e.to_string())?;
    if !o.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
}

/// Info: (20261219 - Luphia) Writes the seed's tree into the repository at `dir`; returns its id.
fn seed_tree(dir: &Path) -> Result<String, String> {
    let index = dir.join(".git").join("borg-seed-index");
    let idx = index.display().to_string();
    let env = [("GIT_INDEX_FILE", idx.as_str())];
    let _ = std::fs::remove_file(&index);
    for (rel, text) in crate::SEED {
        let id = git(
            dir,
            &env,
            &["hash-object", "-w", "--stdin"],
            Some(text.as_bytes()),
        )?;
        git(
            dir,
            &env,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{id},{rel}"),
            ],
            None,
        )?;
    }
    let t = git(dir, &env, &["write-tree"], None)?;
    let _ = std::fs::remove_file(&index);
    Ok(t)
}

/// Info: (20261219 - Luphia) The SHA-256 id of the seed's tree: what the platform registers with `addSeed`.
pub fn seed_tree_sha256(scratch: &Path) -> Result<[u8; 32], String> {
    // Info: (20261219 - Luphia) 絕對路徑：git 在倉庫目錄裡執行，相對的 `GIT_INDEX_FILE` 會指到別處（`droned init --root 相對路徑`）
    let d = std::path::absolute(scratch.join("seed-tree")).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    git(&d, &[], &["init", "-q", "--object-format=sha256"], None)?;
    let t = seed_tree(&d)?;
    let _ = std::fs::remove_dir_all(&d);
    hex::decode(t)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| "bad tree id".into())
}

/// Info: (20261219 - Luphia)
/// Makes `<root>/drone` a git repository whose first commit is the seed for `drone` (once), then
/// commits the current genome. Returns the head commit.
pub fn snapshot(root: &Path, drone: &str) -> Result<String, String> {
    let dir = root.join("drone");
    if !dir.join(".git").exists() {
        git(&dir, &[], &["init", "-q", "-b", "main"], None)?;
        let tree = seed_tree(&dir)?;
        let first = git(
            &dir,
            &[],
            &["commit-tree", &tree, "-m", &format!("seed for {drone}")],
            None,
        )?;
        git(&dir, &[], &["update-ref", "refs/heads/main", &first], None)?;
        git(&dir, &[], &["read-tree", "main"], None)?;
    }
    git(&dir, &[], &["add", "-A"], None)?;
    if git(&dir, &[], &["diff", "--cached", "--quiet"], None).is_err() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        git(
            &dir,
            &[],
            &["commit", "-q", "-m", &format!("genome at {now}")],
            None,
        )?;
    }
    git(&dir, &[], &["rev-parse", "HEAD"], None)
}

fn remote(chain_url: &str, drone_key_hex: &str, key: [u8; 32]) -> Result<Remote, String> {
    let chain =
        crate::connect_drone(chain_url, key_from_hex(drone_key_hex)?).map_err(|e| e.to_string())?;
    let me = chain.address();
    Ok(Remote::new(
        Vinculum::new(chain),
        me,
        GENOME_REPO,
        Some(key),
    ))
}

/// Info: (20261219 - Luphia)
/// Snapshots the genome and pushes it to `borg://<drone>/genome` (created on the first push;
/// free system transactions). Returns the head commit.
pub fn push(root: &Path, chain_url: &str, drone_key_hex: &str) -> Result<String, String> {
    let key = genome_key(root)?;
    let r = remote(chain_url, drone_key_hex, key)?;
    let me = r.vin.chain.address_hex();
    let head = snapshot(root, &me)?;
    let mut local = Local::open(&root.join("drone").join(".git"))?;
    r.push(
        &mut local,
        &[Update {
            src: Some("refs/heads/main".into()),
            dst: "refs/heads/main".into(),
            force: false,
        }],
        Some(&CreateAs {
            kind: REPO_GENOME,
            private: true,
            license: String::new(),
        }),
    )?;
    Ok(head)
}

/// Info: (20261219 - Luphia)
/// Rebirth: recreates `<root>/drone` from the drone's genome repository, with the drone key and
/// the genome key. Returns the head commit.
pub fn clone(
    root: &Path,
    chain_url: &str,
    drone_key_hex: &str,
    genome_key: [u8; 32],
) -> Result<String, String> {
    let dir = root.join("drone");
    if dir.join(".git").exists() {
        return Err(format!("{} already holds a genome", dir.display()));
    }
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let r = remote(chain_url, drone_key_hex, genome_key)?;
    git(&dir, &[], &["init", "-q", "-b", "main"], None)?;
    let mut local = Local::open(&dir.join(".git"))?;
    r.fetch(&mut local)?;
    let refs = r.list(local.format)?;
    let (_, head) = refs
        .iter()
        .find(|(n, _)| n == "refs/heads/main")
        .ok_or("the genome has no main branch")?;
    let head = hex::encode(head);
    git(&dir, &[], &["update-ref", "refs/heads/main", &head], None)?;
    git(&dir, &[], &["reset", "-q", "--hard", "main"], None)?;
    let kp = genome_key_path(root);
    std::fs::create_dir_all(kp.parent().expect("has parent")).map_err(|e| e.to_string())?;
    std::fs::write(&kp, hex::encode(genome_key)).map_err(|e| e.to_string())?;
    Ok(head)
}

/// Info: (20261219 - Luphia)
/// Development chains: the platform (public development key) registers the seed's tree, so drones
/// can create their genome repositories. Repeatable.
pub fn register_dev_seed(chain_url: &str, scratch: &Path) -> Result<(), String> {
    use borg_chain::eth::{self, Abi};
    use borg_chain::rpc::{DEV_PLATFORM_KEY, PROTOCOL};
    let p =
        RpcChain::connect(chain_url, key_from_hex(DEV_PLATFORM_KEY)?).map_err(|e| e.to_string())?;
    crate::require_devnet(&p)?;
    let tree = seed_tree_sha256(scratch)?;
    let r = p
        .send(
            PROTOCOL,
            0,
            eth::call("addSeed(bytes32)", &[Abi::Word(tree)]),
            borg_types::sha256_parts(&[b"dev-seed", &tree]),
            false,
        )
        .map_err(|e| e.to_string())?;
    if r.ok {
        Ok(())
    } else {
        Err(format!("registering the seed failed: {}", r.detail))
    }
}

/// Info: (20261219 - Luphia)
/// Escrows the genome key 2-of-3 with the platform and two beacon-drawn holders (CHAIN.md §4.5):
/// each share is encrypted to its holder. Uses the beacon of the latest epoch that has one (the
/// current one, else the one before). Returns the epoch used.
pub fn escrow(root: &Path, chain_url: &str, drone_key_hex: &str) -> Result<u64, String> {
    use borg_vinculum::escrow::{seal_to, share_bytes, split};
    let key = genome_key(root)?;
    let r = remote(chain_url, drone_key_hex, key)?;
    let now = r.vin.epoch()?;
    let (epoch, holders) = [now, now.saturating_sub(1)]
        .into_iter()
        .find_map(|e| r.vin.escrow_holders(&r.id, e).ok().map(|h| (e, h)))
        .ok_or("no beacon yet to draw the escrow holders")?;
    let shares = split(&key)?;
    let sealed = holders
        .iter()
        .zip(&shares)
        .map(|(h, s)| seal_to(h, &share_bytes(s)))
        .collect::<Result<Vec<_>, _>>()?;
    r.vin.escrow_key(&r.id, epoch, &sealed)?;
    Ok(epoch)
}

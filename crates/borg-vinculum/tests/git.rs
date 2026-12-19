//! Info: (20261219 - Luphia)
//! C1.5 acceptance, git side (CHAIN.md §6): people use ordinary git against Vinculum; a drone keeps
//! its private, encrypted genome there and is reborn from it on another machine; another account
//! cannot register the same history.
//!
//! Needs the chain node: `BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-vinculum
//! --test git` (build it with `cd chain && cargo build -p borg-node`). Skipped when unset.

use borg_chain::eth::{self, Abi};
use borg_chain::rpc::{key_from_hex, sign_credential, DEV_ISSUER_KEY, DEV_PLATFORM_KEY, PROTOCOL};
use borg_chain::RpcChain;
use borg_vinculum::chain::{repo_id, Vinculum, REPO_GENOME};
use borg_vinculum::local::Local;
use borg_vinculum::remote::Remote;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Info: (20261219 - Luphia) Hardhat account #2, funded by the development genesis.
const HUMAN_KEY: &str = "5de4111afa1a4b94908f83103eb1f1706367c2e68ca870fc3fb9a804cdab365a";

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Devnet {
    _node: Kill,
    url: String,
    dir: PathBuf,
}

fn devnet() -> Option<Devnet> {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return None;
    };
    let bin = {
        let p = PathBuf::from(&bin);
        if p.is_absolute() {
            p
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(p)
        }
    };
    assert!(
        bin.is_file(),
        "BORG_CHAIN_BIN={} does not exist",
        bin.display()
    );
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("vinculum-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let genesis = dir.join("genesis.json");
    assert!(Command::new(&bin)
        .args([
            "genesis",
            "--epoch-slots",
            "1000",
            "--slot-seconds",
            "1",
            "--out"
        ])
        .arg(&genesis)
        .status()
        .unwrap()
        .success());
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let node = Kill(
        Command::new(&bin)
            .args(["devnet", "--no-p2p", "--block-time", "1", "--rpc"])
            .arg(format!("127.0.0.1:{port}"))
            .arg("--genesis")
            .arg(&genesis)
            .arg("--datadir")
            .arg(dir.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let url = format!("http://127.0.0.1:{port}");
    let t0 = Instant::now();
    while RpcChain::connect(&url, key_from_hex(DEV_PLATFORM_KEY).unwrap()).is_err() {
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "devnet did not start"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    Some(Devnet {
        _node: node,
        url,
        dir,
    })
}

/// Info: (20261219 - Luphia) Runs git in `dir` with the helper on PATH.
fn git(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Result<String, String> {
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_git-remote-borg"));
    let path = format!(
        "{}:{}",
        helper.parent().unwrap().display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let o = Command::new("git")
        .current_dir(dir)
        .env("PATH", path)
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_AUTHOR_DATE", "1700000000 +0800")
        .env("GIT_COMMITTER_DATE", "1700000000 +0800")
        .env_remove("GIT_DIR")
        .envs(env.iter().copied())
        .args(args)
        .output()
        .unwrap();
    if o.status.success() {
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_owned())
    } else {
        Err(format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        ))
    }
}

fn init(dir: &Path, format: &str) {
    std::fs::create_dir_all(dir).unwrap();
    git(
        dir,
        &[],
        &[
            "init",
            "-q",
            "-b",
            "main",
            &format!("--object-format={format}"),
        ],
    )
    .unwrap();
}

fn commit(dir: &Path, file: &str, content: &[u8], msg: &str) {
    let p = dir.join(file);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, content).unwrap();
    git(dir, &[], &["add", "-A"]).unwrap();
    git(dir, &[], &["commit", "-q", "-m", msg]).unwrap();
}

#[test]
fn people_use_ordinary_git_and_drones_are_reborn_from_their_genome() {
    let Some(net) = devnet() else { return };
    let chain_env = [("BORG_CHAIN_URL", net.url.as_str())];

    // Info: (20261219 - Luphia) ---- A person: ordinary git, public repository ----
    let human = RpcChain::connect(&net.url, key_from_hex(HUMAN_KEY).unwrap()).unwrap();
    let owner = human.address_hex();
    let url = format!("borg://{owner}/borg-tools");
    let a = net.dir.join("a");
    init(&a, "sha1");
    commit(&a, "README.md", b"# Borg tools\n", "first");
    commit(&a, "src/lib.rs", b"pub fn hi() {}\n", "second");
    // Info: (20261219 - Luphia) A file larger than one block, and an annotated tag.
    let big: Vec<u8> = (0..1_500_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    commit(&a, "data/big.bin", &big, "big file");
    git(&a, &[], &["tag", "-a", "v1", "-m", "release 1"]).unwrap();
    let with_key = [
        ("BORG_CHAIN_URL", net.url.as_str()),
        ("BORG_KEY", HUMAN_KEY),
    ];
    git(&a, &[], &["remote", "add", "origin", &url]).unwrap();
    git(&a, &with_key, &["push", "origin", "main", "v1"]).unwrap();
    let head_a = git(&a, &[], &["rev-parse", "main"]).unwrap();

    // Info: (20261219 - Luphia) The protocol records the repository, its refs and commits.
    let vin = Vinculum::new(RpcChain::connect(&net.url, key_from_hex(HUMAN_KEY).unwrap()).unwrap());
    let id = repo_id(&human.address(), "borg-tools");
    let r = vin.repo(&id).unwrap().unwrap();
    assert!(!r.private && r.manifest != [0u8; 32]);

    // Info: (20261219 - Luphia) Clone into SHA-1: the same commit ids, the same files.
    let b = net.dir.join("b");
    git(
        &net.dir,
        &chain_env,
        &["clone", "-q", &url, b.to_str().unwrap()],
    )
    .unwrap();
    assert_eq!(git(&b, &[], &["rev-parse", "HEAD"]).unwrap(), head_a);
    assert_eq!(std::fs::read(b.join("data/big.bin")).unwrap(), big);
    assert_eq!(
        git(&b, &[], &["cat-file", "-p", "v1"]).unwrap(),
        git(&a, &[], &["cat-file", "-p", "v1"]).unwrap()
    );
    git(&b, &[], &["fsck", "--strict"]).unwrap();

    // Info: (20261219 - Luphia) Clone into SHA-256 (Vinculum's own format): the same content.
    let c = net.dir.join("c");
    init(&c, "sha256");
    git(
        &c,
        &chain_env,
        &["fetch", "-q", &url, "main:refs/remotes/v/main"],
    )
    .unwrap();
    git(
        &c,
        &[],
        &["checkout", "-q", "-B", "main", "refs/remotes/v/main"],
    )
    .unwrap();
    assert_eq!(
        std::fs::read(c.join("src/lib.rs")).unwrap(),
        b"pub fn hi() {}\n"
    );
    assert_eq!(std::fs::read(c.join("data/big.bin")).unwrap(), big);
    git(&c, &[], &["fsck", "--strict"]).unwrap();
    // Info: (20261219 - Luphia) The SHA-256 commit is the one the protocol recorded.
    let s256 = git(&c, &[], &["rev-parse", "main"]).unwrap();
    let meta = vin
        .chain
        .view(eth::call(
            "commitMeta(bytes32)",
            &[Abi::Word(hex::decode(&s256).unwrap().try_into().unwrap())],
        ))
        .unwrap();
    assert_eq!(&meta[..32], &id, "commit metadata names the repository");

    // Info: (20261219 - Luphia) Work continues from the SHA-256 clone; the SHA-1 repository pulls it with the same ids.
    commit(
        &c,
        "src/lib.rs",
        b"pub fn hi() {}\npub fn bye() {}\n",
        "third",
    );
    git(&c, &with_key, &["push", "-q", &url, "main"]).unwrap();
    git(
        &a,
        &chain_env,
        &["pull", "-q", "--ff-only", "origin", "main"],
    )
    .unwrap();
    assert_eq!(
        std::fs::read(a.join("src/lib.rs")).unwrap(),
        b"pub fn hi() {}\npub fn bye() {}\n"
    );
    git(&b, &chain_env, &["pull", "-q", "--ff-only"]).unwrap();
    assert_eq!(
        git(&b, &[], &["rev-parse", "HEAD"]).unwrap(),
        git(&a, &[], &["rev-parse", "HEAD"]).unwrap()
    );

    // Info: (20261219 - Luphia) A stale clone cannot overwrite: non-fast-forward is refused, and so is pushing without the key.
    let d = net.dir.join("d");
    git(
        &net.dir,
        &chain_env,
        &["clone", "-q", &url, d.to_str().unwrap()],
    )
    .unwrap();
    commit(&b, "x.txt", b"from b\n", "b work");
    git(&b, &with_key, &["push", "-q", "origin", "main"]).unwrap();
    commit(&d, "y.txt", b"from d\n", "d work");
    let e = git(&d, &with_key, &["push", "-q", "origin", "main"]).unwrap_err();
    assert!(
        e.contains("rejected") || e.contains("fetch first") || e.contains("non-fast-forward"),
        "{e}"
    );
    let e = git(&d, &chain_env, &["push", "-q", "--force", "origin", "main"]).unwrap_err();
    assert!(e.contains("error") || e.contains("failed"), "{e}");

    // Info: (20261219 - Luphia) ---- A drone: private, encrypted genome; rebirth on another machine ----
    let platform = RpcChain::connect(&net.url, key_from_hex(DEV_PLATFORM_KEY).unwrap()).unwrap();
    let issuer = key_from_hex(DEV_ISSUER_KEY).unwrap();
    let new_drone = |seed: &str| {
        let k = hex::encode(borg_types::sha256(seed.as_bytes()).0);
        let c = RpcChain::connect(&net.url, key_from_hex(&k).unwrap()).unwrap();
        let null = borg_types::sha256(format!("null {seed}").as_bytes()).0;
        let cred = sign_credential(&issuer, c.chain_id(), &c.address(), &[0u8; 20], &null).unwrap();
        assert!(c.register(None, null, &cred, b"node").unwrap().ok);
        (k, c)
    };
    let (drone_key, drone) = new_drone("drone one");
    let repo_key = hex::encode(borg_types::sha256(b"genome key").0);
    let g = net.dir.join("genome");
    init(&g, "sha1");
    // Info: (20261219 - Luphia) The seed, instantiated for this drone (its first commit names the drone).
    commit(&g, "mind/playbooks/README.md", b"seed playbooks\n", "seed");
    git(
        &g,
        &[],
        &[
            "commit",
            "-q",
            "--amend",
            "-m",
            &format!("seed for {}", drone.address_hex()),
        ],
    )
    .unwrap();
    // Info: (20261219 - Luphia) The platform registers the seed tree.
    let mut l = Local::open(&g.join(".git")).unwrap();
    let rem = Remote::new(
        Vinculum::new(RpcChain::connect(&net.url, key_from_hex(&drone_key).unwrap()).unwrap()),
        drone.address(),
        "genome",
        None,
    );
    let first = l.rev("HEAD").unwrap();
    let (root, tree) = rem.sha256_of_commit(&mut l, &first).unwrap();
    drop(l);
    let r = platform
        .send(
            PROTOCOL,
            0,
            eth::call("addSeed(bytes32)", &[Abi::Word(tree)]),
            borg_types::sha256_parts(&[b"seed", &tree]),
            false,
        )
        .unwrap();
    assert!(r.ok, "{}", r.detail);
    commit(&g, "notes/today.md", b"learned something\n", "notes");
    let genome_url = format!("borg://{}/genome", drone.address_hex());
    let drone_env = [
        ("BORG_CHAIN_URL", net.url.as_str()),
        ("BORG_KEY", drone_key.as_str()),
        ("BORG_REPO_KEY", repo_key.as_str()),
    ];
    git(&g, &[], &["config", "borg.kind", "genome"]).unwrap();
    git(&g, &drone_env, &["push", "-q", &genome_url, "main"]).unwrap();
    let gid = repo_id(&drone.address(), "genome");
    let gr = vin.repo(&gid).unwrap().unwrap();
    assert!(gr.private && gr.kind == REPO_GENOME);
    assert_eq!(gr.root, root);
    assert_eq!(vin.root_owner(&root).unwrap(), drone.address());
    // Info: (20261219 - Luphia) The drone paid nothing: genome pushes are free system transactions.
    assert_eq!(drone.balance_wei(&drone.address()).unwrap(), 0);
    commit(
        &g,
        "notes/today.md",
        b"learned something\nand more\n",
        "more notes",
    );
    git(&g, &drone_env, &["push", "-q", &genome_url, "main"]).unwrap();

    // Info: (20261219 - Luphia) Nothing readable without the key.
    let x = net.dir.join("stranger");
    let e = git(
        &net.dir,
        &chain_env,
        &["clone", "-q", &genome_url, x.to_str().unwrap()],
    )
    .unwrap_err();
    assert!(e.contains("key"), "{e}");

    // Info: (20261219 - Luphia) Another machine: clone with the drone's keys, same history.
    let reborn = net.dir.join("reborn");
    git(
        &net.dir,
        &drone_env,
        &["clone", "-q", &genome_url, reborn.to_str().unwrap()],
    )
    .unwrap();
    assert_eq!(
        git(&reborn, &[], &["rev-parse", "HEAD"]).unwrap(),
        git(&g, &[], &["rev-parse", "HEAD"]).unwrap()
    );
    assert_eq!(
        std::fs::read(reborn.join("notes/today.md")).unwrap(),
        b"learned something\nand more\n"
    );
    git(&reborn, &[], &["fsck", "--strict"]).unwrap();

    // Info: (20261219 - Luphia) Another account registering the same history is refused.
    let (_, other) = new_drone("drone two");
    let other_vin = Vinculum::new(other);
    let e = other_vin
        .create_repo("genome", REPO_GENOME, true, "", root, tree)
        .unwrap_err();
    assert!(e.contains("already registered"), "{e}");
}

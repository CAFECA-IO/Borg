//! Info: (20261219 - Luphia)
//! 基因組倉庫（C1.5）：drone 把 `<root>/drone` 推到 Vinculum 上自己的私人加密倉庫；另一台機器以 drone 金鑰與
//! 基因組金鑰 clone 轉生；沒有基因組金鑰的人讀不到內容。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test genome`。

use borg_bin::{genome, init, DevnetInit, InitOptions};
use borg_chain::rpc::key_from_hex;
use borg_chain::RpcChain;
use borg_vinculum::chain::{repo_id, Vinculum};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Info: (20261219 - Luphia) OpenAI 相容的假 Locutus：先寫 hello.txt，再回報完成。
#[test]
fn a_drone_is_reborn_from_its_genome_on_another_machine() {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return;
    };
    // Info: (20261219 - Luphia) 測試的工作目錄是 crates/borg-bin；相對路徑以倉庫根目錄為準。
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
        "BORG_CHAIN_BIN={} does not exist (build it: cd chain && cargo build -p borg-node)",
        bin.display()
    );
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("devnet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let genesis = dir.join("genesis.json");
    let ok = Command::new(&bin)
        .args([
            "genesis",
            "--epoch-slots",
            "4",
            "--slot-seconds",
            "1",
            "--out",
        ])
        .arg(&genesis)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let port = free_port();
    let url = format!("http://127.0.0.1:{port}");
    let _node = Kill(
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
    let t0 = Instant::now();
    while RpcChain::connect(
        &url,
        key_from_hex(borg_chain::rpc::DEV_PLATFORM_KEY).unwrap(),
    )
    .is_err()
    {
        assert!(t0.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(200));
    }
    let root = dir.join("machine-a");
    let drone_hex = hex::encode(borg_types::sha256(b"genome test drone").0);
    let owner = borg_rpc::auth::Key::generate().unwrap();
    init(&InitOptions {
        root: root.clone(),
        drone_id: "ignored".into(),
        owner: owner.address(),
        locutus: None,
        devnet: Some(DevnetInit {
            url: url.clone(),
            drone_key_hex: drone_hex.clone(),
            credential: None,
        }),
    })
    .unwrap();
    let head1 = genome::push(&root, &url, &drone_hex).unwrap();
    std::fs::write(
        root.join("drone/memory/notes/first.md"),
        "learned: run tests before done\n",
    )
    .unwrap();
    let head2 = genome::push(&root, &url, &drone_hex).unwrap();
    assert_ne!(head1, head2);
    // Info: (20261219 - Luphia) Pushing again without changes is a no-op push.
    assert_eq!(genome::push(&root, &url, &drone_hex).unwrap(), head2);

    let drone = RpcChain::connect(&url, key_from_hex(&drone_hex).unwrap()).unwrap();
    let vin = Vinculum::new(RpcChain::connect(&url, key_from_hex(&drone_hex).unwrap()).unwrap());
    let r = vin
        .repo(&repo_id(&drone.address(), genome::GENOME_REPO))
        .unwrap()
        .unwrap();
    assert!(r.private);
    assert_eq!(vin.root_owner(&r.root).unwrap(), drone.address());

    // Info: (20261219 - Luphia) Another machine: the drone key and the genome key.
    let root_b = dir.join("machine-b");
    let kp = borg_bin::drone_key_path(&root_b);
    std::fs::create_dir_all(kp.parent().unwrap()).unwrap();
    std::fs::write(&kp, &drone_hex).unwrap();
    let gk = genome::genome_key(&root).unwrap();
    // Info: (20261219 - Luphia) A wrong genome key reads nothing.
    let wrong = borg_types::sha256(b"wrong").0;
    let e = genome::clone(&dir.join("machine-x"), &url, &drone_hex, wrong).unwrap_err();
    assert!(e.contains("key"), "{e}");
    let head_b = genome::clone(&root_b, &url, &drone_hex, gk).unwrap();
    assert_eq!(head_b, head2);
    assert_eq!(
        std::fs::read_to_string(root_b.join("drone/memory/notes/first.md")).unwrap(),
        "learned: run tests before done\n"
    );
    for (rel, text) in borg_bin::SEED {
        assert_eq!(
            std::fs::read_to_string(root_b.join("drone").join(rel)).unwrap(),
            *text,
            "{rel}"
        );
    }
    // Info: (20261219 - Luphia) The reborn drone continues the same history.
    std::fs::write(
        root_b.join("drone/memory/notes/second.md"),
        "after rebirth\n",
    )
    .unwrap();
    let head3 = genome::push(&root_b, &url, &drone_hex).unwrap();
    assert_ne!(head3, head2);
}

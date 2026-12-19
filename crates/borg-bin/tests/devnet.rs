//! Info: (20261219 - Luphia)
//! 身體接上開發鏈（CHAIN-C0 §8 的最後兩項）：`droned init --chain devnet` 在鏈上建立並啟動 drone、讀指令；
//! 開發鏈的 Locutus 免費模式下，drone 經 `LocutusRegistry` 找到 Locutus 並完成任務；交易冪等鍵重送只執行一次。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test devnet`
//! （先 `cd chain && cargo build -p borg-node`；相對路徑以倉庫根目錄為準）。沒設定時略過。

use borg_bin::{init, DevnetInit, DronedConfig, InitOptions};
use borg_chain::rpc::{key_from_hex, ModelEntry, DEV_PLATFORM_KEY};
use borg_chain::{Chain, DirectiveKind, RpcChain, Tx, TxKind};
use borg_types::{sha256, NANITE};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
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

/// Info: (20261219 - Luphia) OpenAI 相容的假 Locutus：還沒寫過就寫 hello.txt，寫過就回報完成。
fn fake_locutus() -> (String, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                if r.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            n2.fetch_add(1, Ordering::SeqCst);
            // Info: (20261219 - Luphia) 依對話內容回覆，不依呼叫順序：drone 也會為自己的議程、財務反思呼叫模型。
            let content = if !String::from_utf8_lossy(&body).contains("hi from the chain") {
                r#"{"action":"write","path":"hello.txt","content":"hi from the chain"}"#
            } else {
                r#"{"action":"done","summary":"wrote hello.txt"}"#
            };
            let resp = serde_json::json!({
                "choices": [{"message": {"role": "assistant", "content": content}}],
                "usage": {"prompt_tokens": 10, "completion_tokens": 10}
            })
            .to_string();
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                resp.len()
            );
        }
    });
    (url, n)
}

#[test]
fn drone_lives_on_the_devnet() {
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
    let platform = loop {
        match RpcChain::connect(&url, key_from_hex(DEV_PLATFORM_KEY).unwrap()) {
            Ok(c) => break c,
            Err(_) if t0.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Err(e) => panic!("devnet did not start: {e}"),
        }
    };

    // Info: (20261219 - Luphia) A Locutus registers on chain (dev free mode).
    let (loc_url, served) = fake_locutus();
    let op_key = key_from_hex(&"07".repeat(32)).unwrap();
    let op = RpcChain::connect(&url, op_key).unwrap();
    let mut p = platform;
    let fund = |p: &mut RpcChain, to: String, k: &str| {
        let r = p
            .submit(
                Tx {
                    from: p.address_hex(),
                    idem_key: sha256(k.as_bytes()),
                    kind: TxKind::Transfer {
                        to,
                        amount: 10 * NANITE,
                    },
                },
                0,
            )
            .unwrap();
        assert!(r.ok, "{}", r.detail);
    };
    fund(&mut p, op.address_hex(), "fund-op");
    op.register_locutus(
        &loc_url,
        false,
        false,
        &ModelEntry {
            model: "fake".into(),
            input_price: 0,
            cached_price: 0,
            output_price: 0,
            cache_ttl: 300,
        },
    )
    .unwrap();

    // Info: (20261219 - Luphia) droned init --chain devnet: platform directive, register (free), fund, activate.
    let root = dir.join("borg");
    std::fs::create_dir_all(&root).unwrap();
    let drone_hex = "11".repeat(32);
    // Info: (20261219 - Luphia) The owner's key, used by the `borg` CLI to sign requests.
    let owner_key = borg_rpc::auth::Key::generate().unwrap();
    std::fs::write(borg_bin::key_path(&root), owner_key.to_hex()).unwrap();
    let owner_addr = owner_key.address().to_lowercase();
    let owner = owner_addr.as_str();
    let cfg_path = init(&InitOptions {
        root: root.clone(),
        drone_id: "ignored".into(),
        owner: owner.into(),
        locutus: None,
        devnet: Some(DevnetInit {
            url: url.clone(),
            drone_key_hex: drone_hex.clone(),
            credential: None,
        }),
    })
    .unwrap();
    let mut cfg = DronedConfig::load(&cfg_path).unwrap();
    let drone = RpcChain::connect(&url, key_from_hex(&drone_hex).unwrap()).unwrap();
    assert_eq!(cfg.drone_id, drone.address_hex());
    assert_eq!(cfg.chain.mode, "devnet");
    let a = drone.protocol_account(&drone.address()).unwrap();
    assert_eq!(
        (a.kind, a.status, a.owner_id),
        (1, 2, 1),
        "registered and active"
    );
    assert_eq!(borg_chain::eth::addr_hex(&a.owner.unwrap()), owner);
    assert_eq!(a.floor_wei, 672 * 1_000_000_000_000_000_000u128);
    let acct = drone.account(&cfg.drone_id).unwrap();
    assert_eq!(acct.balance, 100 * NANITE);
    assert_eq!(acct.owner.as_deref(), Some(owner));
    let d = drone
        .directive(DirectiveKind::Platform, None)
        .unwrap()
        .unwrap();
    assert!(d.text.contains("[meta]"));
    // Info: (20261219 - Luphia) Re-running init is idempotent.
    init(&InitOptions {
        root: root.clone(),
        drone_id: "ignored".into(),
        owner: owner.into(),
        locutus: None,
        devnet: Some(DevnetInit {
            url: url.clone(),
            drone_key_hex: drone_hex.clone(),
            credential: None,
        }),
    })
    .unwrap();
    assert_eq!(drone.account(&cfg.drone_id).unwrap().balance, 100 * NANITE);

    // Info: (20261219 - Luphia) Idempotency: an anchor resent with the same key executes once.
    let mut dc = RpcChain::connect(&url, key_from_hex(&drone_hex).unwrap()).unwrap();
    let anchor = |dc: &mut RpcChain, events| {
        dc.submit(
            Tx {
                from: dc.address_hex(),
                idem_key: sha256(b"anchor-1"),
                kind: TxKind::Anchor {
                    head: sha256(b"head"),
                    events,
                },
            },
            0,
        )
        .unwrap()
    };
    let r1 = anchor(&mut dc, 12);
    assert!(r1.ok && !r1.duplicate, "{}", r1.detail);
    let r2 = anchor(&mut dc, 99);
    assert!(r2.duplicate);
    assert_eq!(r2.detail, r1.detail, "the first transaction's hash");
    assert_eq!(
        dc.account(&cfg.drone_id).unwrap().last_anchor.unwrap().1,
        12
    );
    // Info: (20261219 - Luphia) Spending below the floor is refused before the EVM.
    let e = dc
        .submit(
            Tx {
                from: dc.address_hex(),
                idem_key: sha256(b"t1"),
                kind: TxKind::Transfer {
                    to: owner.into(),
                    amount: 50 * NANITE,
                },
            },
            0,
        )
        .unwrap_err();
    assert!(e.to_string().contains("transfer floor"), "{e}");

    // Info: (20261219 - Luphia) droned run: the drone thinks through the registered Locutus and completes a task.
    cfg.p2p.listen.clear();
    cfg.heartbeat_s = 1;
    std::fs::write(&cfg_path, toml::to_string_pretty(&cfg).unwrap()).unwrap();
    let mut droned = Command::new(env!("CARGO_BIN_EXE_droned"))
        .args(["run", "--config"])
        .arg(&cfg_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut out = BufReader::new(droned.stdout.take().unwrap());
    let mut line = String::new();
    out.read_line(&mut line).unwrap();
    let _droned = Kill(droned);
    assert!(line.contains("ready"), "{line}");
    let borg = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_borg"))
            .arg("--root")
            .arg(&root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "borg {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8(o.stdout).unwrap()
    };
    let id = borg(&["task", "create", "write hello.txt"])
        .trim()
        .to_owned();
    let t0 = Instant::now();
    loop {
        let v: serde_json::Value = serde_json::from_str(&borg(&["task", "get", &id])).unwrap();
        if v["outcome"] == "success" {
            break;
        }
        assert!(v["outcome"].is_null(), "{v}");
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "task did not finish: {v}"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(served.load(Ordering::SeqCst) >= 2);
    let hello = std::fs::read_to_string(root.join("work").join(&id).join("hello.txt")).unwrap();
    assert_eq!(hello, "hi from the chain");
}

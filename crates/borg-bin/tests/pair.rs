//! Info: (20261219 - Luphia)
//! Pairing a new drone with its owner through a stand-in issuer (`docs/spec/pairing.md`): the owner
//! address and the QR code, a declined QR, a resumed pairing, and approvals the drone must refuse.

use borg_bin::cafeca::{self, Client};
use borg_bin::pair::{self, Console, Issuers, Mode, Options, PairState};
use borg_chain::eth::{self, Addr};
use borg_chain::rpc::{key_from_hex, sign_credential, DEV_ISSUER_KEY};
use borg_rpc::auth::{Auth, Key};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const CHAIN: u64 = 28222;
const OWNER: &str = "0x7f8b12baeb21702d3cab6cb271641f8252a180f6";
const NULLIFIER: &str = "0x050903daadd59a6433b58873efb158d676cfb2f0dc3088c88e5bbf10d3207a95";

struct Chain(Addr);
impl Issuers for Chain {
    fn chain_id(&self) -> u64 {
        CHAIN
    }
    fn is_issuer(&self, a: &Addr) -> Result<bool, String> {
        Ok(*a == self.0)
    }
    fn head(&self) -> u64 {
        1_000
    }
}

fn credential_v2(chain: u64, drone: &Addr, owner: &str, exp: u64) -> String {
    let k = key_from_hex(DEV_ISSUER_KEY).unwrap();
    let n: [u8; 32] = hex::decode(&NULLIFIER[2..]).unwrap().try_into().unwrap();
    let o = eth::parse_addr(owner).unwrap();
    format!(
        "0x{}",
        hex::encode(borg_chain::rpc::sign_credential_v2(&k, chain, drone, &o, &n, exp).unwrap())
    )
}

fn issuer() -> Addr {
    eth::address_of(&key_from_hex(DEV_ISSUER_KEY).unwrap())
}

fn credential(chain: u64, drone: &Addr, owner: &str) -> String {
    let k = key_from_hex(DEV_ISSUER_KEY).unwrap();
    let n: [u8; 32] = hex::decode(&NULLIFIER[2..]).unwrap().try_into().unwrap();
    format!(
        "0x{}",
        hex::encode(
            sign_credential(&k, chain, drone, &eth::parse_addr(owner).unwrap(), &n).unwrap()
        )
    )
}

#[derive(Default)]
struct Said {
    lines: Vec<String>,
    answers: Vec<String>,
}
impl Console for Said {
    fn say(&mut self, t: &str) {
        self.lines.push(t.to_owned());
    }
    fn ask(&mut self, _q: &str, _force: bool) -> Option<String> {
        if self.answers.is_empty() {
            None
        } else {
            Some(self.answers.remove(0))
        }
    }
}

fn signer(method: &str, params: &Value, a: &Auth) -> String {
    let msg = borg_rpc::auth::message_in(cafeca::DOMAIN, method, params, a.ts, &a.nonce);
    let b = hex::decode(&a.sig).unwrap();
    let sig = k256::ecdsa::Signature::from_slice(&b[..64]).unwrap();
    let rec = k256::ecdsa::RecoveryId::from_byte(b[64]).unwrap();
    let vk = k256::ecdsa::VerifyingKey::recover_from_prehash(&msg, &sig, rec).unwrap();
    borg_rpc::auth::address_of(&vk)
}

type Handler = dyn FnMut(&str, &Value, &str) -> Value + Send;

/// Info: (20261219 - Luphia) A stand-in issuer: `handler(method, params, signer)` returns `{"result": …}` or `{"error": …}`.
fn issuer_server(mut handler: Box<Handler>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/borg/drone", l.local_addr().unwrap());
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
            let req: Value = serde_json::from_slice(&body).unwrap();
            let method = req["method"].as_str().unwrap().to_owned();
            let auth: Auth = serde_json::from_value(req["auth"].clone()).unwrap();
            let who = signer(&method, &req["params"], &auth);
            let mut out = handler(&method, &req["params"], &who);
            out["jsonrpc"] = json!("2.0");
            out["id"] = req["id"].clone();
            let resp = out.to_string();
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                resp.len()
            );
        }
    });
    url
}

fn root(name: &str) -> PathBuf {
    let r = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("pair-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&r);
    std::fs::create_dir_all(&r).unwrap();
    r
}

fn options(root: &std::path::Path, url: &str, drone: Addr, mode: Option<Mode>) -> Options {
    let mut o = Options::new(root, url, drone);
    o.mode = mode;
    o.label = "living-room-pc".into();
    o.wait_s = 0;
    o.retry = Duration::from_millis(10);
    o
}

#[test]
fn an_owner_address_is_asked_and_approves() {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let me = key.address();
    let log = Arc::new(Mutex::new(Vec::<(String, Value, String)>::new()));
    let log2 = log.clone();
    let mut waits = 0;
    let url = issuer_server(Box::new(move |m, p, who| {
        log2.lock()
            .unwrap()
            .push((m.to_owned(), p.clone(), who.to_owned()));
        match m {
            "cafeca_pair_open" => {
                json!({"result": {"pair": "p-1", "expires_at": 4_000_000_000u64}})
            }
            "cafeca_pair_wait" => {
                waits += 1;
                if waits < 3 {
                    json!({"result": {"status": "pending"}})
                } else {
                    json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
                        "credential": credential(CHAIN, &drone, OWNER), "chain_id": CHAIN}})
                }
            }
            _ => json!({"error": {"code": -32601, "message": "no"}}),
        }
    }));
    let r = root("owner");
    let o = options(
        &r,
        &url,
        drone,
        Some(Mode::Owner(OWNER.to_uppercase().replace("0X", "0x"))),
    );
    let mut con = Said::default();
    let a = pair::run(&o, &Client::new(&url, key), &Chain(issuer()), &mut con).unwrap();
    assert_eq!(a.owner, OWNER);
    assert_eq!(a.nullifier, NULLIFIER);
    assert!(!a.by_qr);
    let log = log.lock().unwrap();
    let (m, p, who) = &log[0];
    assert_eq!(m, "cafeca_pair_open");
    assert_eq!(p["owner"], OWNER);
    assert_eq!(p["label"], "living-room-pc");
    assert_eq!(p["chain_id"], CHAIN);
    assert!(p.get("code_hash").is_none());
    assert_eq!(who.to_lowercase(), me.to_lowercase());
    assert!(log
        .iter()
        .skip(1)
        .all(|(m, p, _)| m == "cafeca_pair_wait" && p["pair"] == "p-1"));
    assert!(con.lines.iter().any(|l| l.contains("0x7f8b…80f6")));
    assert!(
        !PairState::path(&r).exists(),
        "the pairing is cleared once approved"
    );
}

#[test]
fn a_qr_code_carries_the_code_the_issuer_checks() {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let hashes = Arc::new(Mutex::new(Vec::<String>::new()));
    let h2 = hashes.clone();
    let (mut opens, mut waits) = (0, 0);
    let url = issuer_server(Box::new(move |m, p, _| match m {
        "cafeca_pair_open" => {
            opens += 1;
            h2.lock()
                .unwrap()
                .push(p["code_hash"].as_str().unwrap().to_owned());
            json!({"result": {"pair": format!("q-{opens}"), "expires_at": 4_000_000_000u64,
                "url": "https://cafeca.io/borg/pair"}})
        }
        "cafeca_pair_wait" => {
            waits += 1;
            // Info: (20261219 - Luphia) 第一個 QR 被拒絕：drone 重新產生一個
            if p["pair"] == "q-1" {
                json!({"result": {"status": "declined"}})
            } else if waits < 3 {
                json!({"result": {"status": "pending"}})
            } else {
                json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
                    "credential": credential(CHAIN, &drone, OWNER)}})
            }
        }
        _ => json!({"error": {"code": -32601, "message": "no"}}),
    }));
    let r = root("qr");
    let o = options(&r, &url, drone, Some(Mode::Qr));
    let mut con = Said::default();
    let a = pair::run(&o, &Client::new(&url, key), &Chain(issuer()), &mut con).unwrap();
    assert!(a.by_qr);
    assert_eq!(a.owner, OWNER);
    assert!(pair::joined_notice(&a).starts_with("===="));
    let hashes = hashes.lock().unwrap();
    assert_eq!(hashes.len(), 2, "a declined QR code is replaced");
    assert_ne!(hashes[0], hashes[1]);
    // Info: (20261219 - Luphia) 印出的連結裡的 code 就是交給發行者的雜湊的原文
    let links: Vec<&String> = con
        .lines
        .iter()
        .filter(|l| l.starts_with("或開啟 "))
        .collect();
    assert_eq!(links.len(), 2);
    let link = links[1].trim_start_matches("或開啟 ");
    assert!(link.starts_with("https://cafeca.io/borg/pair#p=q-2&c="));
    let code = link.rsplit("c=").next().unwrap();
    assert_eq!(code.len(), 26);
    let raw = base32_decode(code);
    assert_eq!(pair::code_hash(&raw), hashes[1]);
    assert!(con.lines.iter().any(|l| l.contains('█') || l.contains('▀')));
}

fn base32_decode(s: &str) -> Vec<u8> {
    let (mut acc, mut bits, mut out) = (0u32, 0u32, Vec::new());
    for c in s.bytes() {
        let v = match c {
            b'a'..=b'z' => c - b'a',
            b'2'..=b'7' => c - b'2' + 26,
            _ => panic!("{c}"),
        } as u32;
        acc = (acc << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

#[test]
fn a_restart_resumes_the_pairing() {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let opens = Arc::new(Mutex::new(0));
    let o2 = opens.clone();
    let url = issuer_server(Box::new(move |m, p, _| match m {
        "cafeca_pair_open" => {
            *o2.lock().unwrap() += 1;
            json!({"result": {"pair": "new", "expires_at": 4_000_000_000u64}})
        }
        "cafeca_pair_wait" => {
            assert_eq!(p["pair"], "saved");
            json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
                "credential": credential(CHAIN, &drone, OWNER)}})
        }
        _ => json!({"error": {"code": -32601, "message": "no"}}),
    }));
    let r = root("resume");
    let saved = PairState {
        pair: "saved".into(),
        owner: Some(OWNER.into()),
        expires_at: 4_000_000_000,
        chain_id: CHAIN,
        url: url.clone(),
        ..Default::default()
    };
    std::fs::create_dir_all(r.join("state")).unwrap();
    std::fs::write(PairState::path(&r), serde_json::to_vec(&saved).unwrap()).unwrap();
    // Info: (20261219 - Luphia) 沒指定方式：接續存下的配對，不問 console
    let o = options(&r, &url, drone, None);
    let a = pair::run(
        &o,
        &Client::new(&url, key),
        &Chain(issuer()),
        &mut Said::default(),
    )
    .unwrap();
    assert_eq!(a.owner, OWNER);
    assert_eq!(*opens.lock().unwrap(), 0);
}

/// Info: (20261219 - Luphia) Runs an owner-address pairing whose approval is `approval`; returns the drone's error.
fn refused(name: &str, approval: impl Fn(&Addr) -> Value + Send + 'static, chain: Chain) -> String {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let url = issuer_server(Box::new(move |m, _, _| match m {
        "cafeca_pair_open" => json!({"result": {"pair": "x", "expires_at": 4_000_000_000u64}}),
        "cafeca_pair_wait" => json!({"result": approval(&drone)}),
        _ => json!({"error": {"code": -32601, "message": "no"}}),
    }));
    let r = root(name);
    let o = options(&r, &url, drone, Some(Mode::Owner(OWNER.into())));
    pair::run(&o, &Client::new(&url, key), &chain, &mut Said::default()).unwrap_err()
}

#[test]
fn forged_approvals_are_refused() {
    let other = "0x00000000000000000000000000000000000000c0";
    // Info: (20261219 - Luphia) 簽章者不在鏈上的發行者清單
    let e = refused(
        "not-issuer",
        |d| json!({"status": "approved", "owner": OWNER, "nullifier": NULLIFIER, "credential": credential(CHAIN, d, OWNER)}),
        Chain([9u8; 20]),
    );
    assert!(e.contains("not an issuer"), "{e}");
    // Info: (20261219 - Luphia) 不是 drone 請求的那位主人
    let e = refused(
        "other-owner",
        move |d| json!({"status": "approved", "owner": other, "nullifier": NULLIFIER, "credential": credential(CHAIN, d, other)}),
        Chain(issuer()),
    );
    assert!(e.contains("this drone asked"), "{e}");
    // Info: (20261219 - Luphia) 另一條鏈的憑證
    let e = refused(
        "other-chain",
        |d| json!({"status": "approved", "owner": OWNER, "nullifier": NULLIFIER, "credential": credential(1, d, OWNER), "chain_id": 1}),
        Chain(issuer()),
    );
    assert!(e.contains("chain 1"), "{e}");
    let e = refused(
        "other-chain-silent",
        |d| json!({"status": "approved", "owner": OWNER, "nullifier": NULLIFIER, "credential": credential(1, d, OWNER)}),
        Chain(issuer()),
    );
    assert!(e.contains("not an issuer"), "{e}");
    // Info: (20261219 - Luphia) 主人拒絕
    let e = refused(
        "declined",
        |_| json!({"status": "declined"}),
        Chain(issuer()),
    );
    assert!(e.contains("declined"), "{e}");
}

#[test]
fn version_2_credentials_count_until_they_expire() {
    // Info: (20261219 - Luphia) 第 2 版（有到期區塊）：還沒到期就接受
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let ok = credential_v2(CHAIN, &drone, OWNER, 2_000);
    assert!(pair::verify(
        &drone,
        Some(OWNER),
        OWNER,
        NULLIFIER,
        &ok,
        None,
        &Chain(issuer())
    )
    .is_ok());
    let old = credential_v2(CHAIN, &drone, OWNER, 999);
    let e = pair::verify(
        &drone,
        Some(OWNER),
        OWNER,
        NULLIFIER,
        &old,
        None,
        &Chain(issuer()),
    )
    .unwrap_err();
    assert!(e.contains("expired"), "{e}");
}

#[test]
fn an_address_that_is_not_an_owner_points_to_the_qr_code() {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let url = issuer_server(Box::new(
        |_, _, _| json!({"error": {"code": pair::ERR_NOT_OWNER, "message": "not an owner"}}),
    ));
    let r = root("not-owner");
    let o = options(&r, &url, drone, Some(Mode::Owner(OWNER.into())));
    let e = pair::run(
        &o,
        &Client::new(&url, key),
        &Chain(issuer()),
        &mut Said::default(),
    )
    .unwrap_err();
    assert!(e.contains("QR code"), "{e}");
}

#[test]
fn the_console_chooses_and_can_refuse_a_qr_owner() {
    let key = Key::generate().unwrap();
    let drone = eth::parse_addr(&key.address()).unwrap();
    let cancelled = Arc::new(Mutex::new(false));
    let c2 = cancelled.clone();
    let url = issuer_server(Box::new(move |m, p, _| match m {
        "cafeca_pair_open" => {
            assert!(
                p.get("code_hash").is_some(),
                "Enter at the prompt means a QR code"
            );
            json!({"result": {"pair": "c", "expires_at": 4_000_000_000u64, "url": "https://cafeca.io/borg/pair"}})
        }
        "cafeca_pair_wait" => {
            json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
            "credential": credential(CHAIN, &drone, OWNER)}})
        }
        "cafeca_pair_cancel" => {
            *c2.lock().unwrap() = true;
            json!({"result": {"ok": true}})
        }
        _ => json!({"error": {"code": -32601, "message": "no"}}),
    }));
    let r = root("console");
    let o = options(&r, &url, drone, None);
    let mut con = Said {
        answers: vec!["".into(), "n".into()],
        ..Default::default()
    };
    let e = pair::run(&o, &Client::new(&url, key), &Chain(issuer()), &mut con).unwrap_err();
    assert!(e.contains("refused"), "{e}");
    assert!(*cancelled.lock().unwrap());
}

/// Info: (20261219 - Luphia)
/// `droned pair` on a real devnet: the stand-in issuer approves at once with the development
/// issuer's credential; the drone checks it against the chain, registers under the owner, writes
/// `[cafeca] url` and greets the owner.
///
/// 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/release/borg-chain cargo test -p borg-bin --test pair`。
#[test]
fn droned_pair_registers_the_drone_on_the_devnet() {
    use std::process::{Command, Stdio};
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return;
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
    let dir = root("devnet");
    let (_node, chain_url, watcher) = start_devnet(&bin, &dir);
    let chain_id = watcher.chain_id();
    let replies = Arc::new(Mutex::new(Vec::<String>::new()));
    let r2 = replies.clone();
    let url = issuer_server(Box::new(move |m, p, who| match m {
        "cafeca_pair_open" => {
            assert_eq!(p["chain_id"], chain_id);
            json!({"result": {"pair": "d", "expires_at": 4_000_000_000u64}})
        }
        "cafeca_pair_wait" => {
            let d = eth::parse_addr(who).unwrap();
            json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
                "credential": credential(chain_id, &d, OWNER), "chain_id": chain_id}})
        }
        "cafeca_reply" => {
            r2.lock()
                .unwrap()
                .push(p["text"].as_str().unwrap().to_owned());
            json!({"result": {"ok": true}})
        }
        _ => json!({"error": {"code": -32601, "message": "no"}}),
    }));
    let drone_root = dir.join("drone");
    let out = Command::new(env!("CARGO_BIN_EXE_droned"))
        .args([
            "pair",
            "--chain-url",
            &chain_url,
            "--owner",
            OWNER,
            "--url",
            &url,
        ])
        .args(["--label", "test-box", "--root"])
        .arg(&drone_root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("已加入主人 0x7f8b12baeb21702d3cab6cb271641f8252a180f6"),
        "{text}"
    );
    let addr = std::fs::read_to_string(borg_bin::drone_key_path(&drone_root)).unwrap();
    let drone = eth::address_of(&key_from_hex(addr.trim()).unwrap());
    let acct = watcher.protocol_account(&drone).unwrap();
    assert_eq!(acct.kind, 1, "registered as a drone");
    assert_eq!(acct.owner, Some(eth::parse_addr(OWNER).unwrap()));
    let cfg = borg_bin::DronedConfig::load(&drone_root.join("droned.toml")).unwrap();
    assert_eq!(cfg.cafeca.map(|c| c.url), Some(url.clone()));
    assert_eq!(replies.lock().unwrap().as_slice(), ["已加入：test-box"]);
    // Info: (20261219 - Luphia) 已初始化的 drone 不再配對
    let again = Command::new(env!("CARGO_BIN_EXE_droned"))
        .args(["pair", "--chain-url", &chain_url, "--url", &url, "--root"])
        .arg(&drone_root)
        .output()
        .unwrap();
    assert!(!again.status.success());
}

struct Kill(std::process::Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn chain_bin() -> Option<PathBuf> {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return None;
    };
    let p = PathBuf::from(&bin);
    Some(if p.is_absolute() {
        p
    } else {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(p)
    })
}

/// Info: (20261219 - Luphia) A one-validator devnet: (its process, RPC URL, a read-only client).
fn start_devnet(
    bin: &std::path::Path,
    dir: &std::path::Path,
) -> (Kill, String, borg_chain::RpcChain) {
    use std::process::{Command, Stdio};
    let genesis = dir.join("genesis.json");
    assert!(Command::new(bin)
        .args([
            "genesis",
            "--epoch-slots",
            "4",
            "--slot-seconds",
            "1",
            "--out"
        ])
        .arg(&genesis)
        .stdout(Stdio::null())
        .status()
        .unwrap()
        .success());
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let node = Kill(
        Command::new(bin)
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
    let t0 = std::time::Instant::now();
    loop {
        match borg_chain::RpcChain::connect(&url, key_from_hex(&"22".repeat(32)).unwrap()) {
            Ok(c) => return (node, url, c),
            Err(_) if t0.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Err(e) => panic!("devnet did not start: {e}"),
        }
    }
}

/// Info: (20261219 - Luphia)
/// Pairing step 2 on a real devnet: an ownerless drone that is already running pairs with an
/// owner (`droned pair --owner`), claims it with a version-2 credential (`claimOwner`), and the
/// running droned takes the new owner and opens the inbox without a restart.
#[test]
fn a_running_ownerless_drone_claims_its_owner() {
    use borg_chain::Chain;
    use std::process::{Command, Stdio};
    let Some(bin) = chain_bin() else { return };
    let dir = root("claim");
    let (_node, chain_url, watcher) = start_devnet(&bin, &dir);
    let chain_id = watcher.chain_id();
    let droned = env!("CARGO_BIN_EXE_droned");
    let r = dir.join("drone");
    // Info: (20261219 - Luphia) An ownerless drone (the development issuer's credential for owner 0).
    let out = Command::new(droned)
        .args(["key", "--root"])
        .arg(&r)
        .output()
        .unwrap();
    let addr = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    let drone = eth::parse_addr(&addr).unwrap();
    let k = key_from_hex(DEV_ISSUER_KEY).unwrap();
    let zero_cred =
        hex::encode(sign_credential(&k, chain_id, &drone, &[0u8; 20], &[0u8; 32]).unwrap());
    let ok = Command::new(droned)
        .args([
            "init",
            "--chain",
            "devnet",
            "--chain-url",
            &chain_url,
            "--credential",
            &zero_cred,
        ])
        .args(["--nullifier", &format!("0x{}", "00".repeat(32)), "--root"])
        .arg(&r)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "{}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(watcher.account(&addr).unwrap().owner, None);
    let cfg = r.join("droned.toml");
    let t = std::fs::read_to_string(&cfg).unwrap();
    let t: String = t
        .lines()
        .map(|l| {
            if l.starts_with("heartbeat_s") {
                "heartbeat_s = 30".to_owned()
            } else {
                l.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&cfg, t + "\n").unwrap();
    let log = dir.join("run.log");
    let _run = Kill(
        Command::new(droned)
            .args(["run", "--config"])
            .arg(&cfg)
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    let head = watcher.height();
    let url = issuer_server(Box::new(move |m, _, who| match m {
        "cafeca_pair_open" => json!({"result": {"pair": "c2", "expires_at": 4_000_000_000u64}}),
        "cafeca_pair_wait" => {
            let d = eth::parse_addr(who).unwrap();
            json!({"result": {"status": "approved", "owner": OWNER, "nullifier": NULLIFIER,
                "credential": credential_v2(chain_id, &d, OWNER, head + 1_000), "chain_id": chain_id}})
        }
        _ => json!({"result": {"ok": true, "messages": [], "next": 0}}),
    }));
    let out = Command::new(droned)
        .args(["pair", "--owner", OWNER, "--url", &url, "--no-qr", "--root"])
        .arg(&r)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success(), "{text}");
    assert_eq!(
        watcher.account(&addr).unwrap().owner.as_deref(),
        Some(OWNER)
    );
    assert_eq!(
        borg_bin::DronedConfig::load(&cfg)
            .unwrap()
            .cafeca
            .map(|c| c.url),
        Some(url.clone())
    );
    // Info: (20261219 - Luphia) 已有主人：不能再配對；--if-ownerless 安靜結束
    let again = Command::new(droned)
        .args(["pair", "--owner", OWNER, "--url", &url, "--root"])
        .arg(&r)
        .output()
        .unwrap();
    assert!(!again.status.success());
    let quiet = Command::new(droned)
        .args([
            "pair",
            "--owner",
            OWNER,
            "--url",
            &url,
            "--if-ownerless",
            "--root",
        ])
        .arg(&r)
        .output()
        .unwrap();
    assert!(quiet.status.success());
    // Info: (20261219 - Luphia) 執行中的 droned 換上新主人、開啟收件匣
    let t0 = std::time::Instant::now();
    let mut seen = String::new();
    while t0.elapsed() < Duration::from_secs(120) {
        seen = std::fs::read_to_string(&log).unwrap_or_default();
        if seen.contains(&format!("owner is now {OWNER}"))
            && seen.contains("talking with the owner")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    assert!(seen.contains(&format!("owner is now {OWNER}")), "{seen}");
    assert!(seen.contains("talking with the owner"), "{seen}");
}

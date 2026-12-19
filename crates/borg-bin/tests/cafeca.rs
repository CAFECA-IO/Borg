//! Info: (20261219 - Luphia)
//! Talking with the owner through CAFECA (CAFECA `docs/borg-drone-inbox.md`): droned's loop signs
//! with its own key, takes the owner's message from a stand-in CAFECA, works on it as an owner task
//! and replies with the task's summary.

use borg_bin::cafeca;
use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
use borg_organs::LocalExecutor;
use borg_rpc::auth::{Auth, Key};
use borg_types::sha256;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct Done;

impl Locutus for Done {
    fn id(&self) -> &str {
        "loc"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, _r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        Ok(LlmReply {
            reasoning: String::new(),
            text: r#"{"action":"done","summary":"週報已整理好"}"#.into(),
            reported: Usage::default(),
        })
    }
}

/// Info: (20261219 - Luphia) The address that signed a CAFECA request (the stand-in verifies like CAFECA's drone-auth.ts).
fn signer(method: &str, params: &Value, a: &Auth) -> String {
    let msg = borg_rpc::auth::message_in(cafeca::DOMAIN, method, params, a.ts, &a.nonce);
    let b = hex::decode(&a.sig).unwrap();
    let sig = k256::ecdsa::Signature::from_slice(&b[..64]).unwrap();
    let rec = k256::ecdsa::RecoveryId::from_byte(b[64]).unwrap();
    let vk = k256::ecdsa::VerifyingKey::recover_from_prehash(&msg, &sig, rec).unwrap();
    borg_rpc::auth::address_of(&vk)
}

#[test]
fn the_owner_messages_through_cafeca_and_hears_back() {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cafeca-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut chain = MockChain::new("platform");
    chain
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"r"),
                kind: TxKind::Register {
                    account: "drone-1".into(),
                    owner: Some("0x00000000000000000000000000000000000000c0".into()),
                },
            },
            0,
        )
        .unwrap();
    chain
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"p"),
                kind: TxKind::PublishDirective {
                    kind: DirectiveKind::Platform,
                    drone: None,
                    version: 1,
                    text: borg_directive::sig::dev::sign_platform(
                        "[meta]\nkind = \"platform\"\nversion = 1\n",
                        1,
                    ),
                },
            },
            0,
        )
        .unwrap();
    let mut cfg = KernelConfig::new("drone-1", &root);
    cfg.stages = false;
    // Info: (20261219 - Luphia) Scheduled reflection would add a second task_start after the daily cutoff.
    cfg.sleep_at = None;
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(Box::new(Done), None);
    let k = Kernel::open(cfg.clone(), Box::new(chain), pool, Box::new(LocalExecutor)).unwrap();
    let events = cfg.state_dir.join("events.jsonl");
    let h = Arc::new(borg_kernel::daemon::spawn(
        k,
        Duration::from_millis(200),
        events.clone(),
    ));

    // Info: (20261219 - Luphia) The stand-in CAFECA: one owner message, then nothing; records the replies.
    let drone = Key::generate().unwrap();
    let drone_addr = drone.address();
    let replies = Arc::new(Mutex::new(Vec::<Value>::new()));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/api/borg/drone", l.local_addr().unwrap());
    let rec = replies.clone();
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut len = 0usize;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let req: Value = serde_json::from_slice(&body).unwrap();
            let auth: Auth = serde_json::from_value(req["auth"].clone()).unwrap();
            let method = req["method"].as_str().unwrap();
            let result = if signer(method, &req["params"], &auth) != drone_addr
                || auth.addr != drone_addr
            {
                json!({"jsonrpc":"2.0","id":1,"error":{"code":-32001,"message":"bad signature"}})
            } else if method == "cafeca_inbox" {
                let since = req["params"]["since"].as_u64().unwrap();
                let msgs = if since < 1 {
                    json!([{"id":"m1","seq":1,"text":"幫我整理週報","at":1}])
                } else {
                    std::thread::sleep(Duration::from_millis(300));
                    json!([])
                };
                json!({"jsonrpc":"2.0","id":1,"result":{"messages":msgs,"next":since.max(1)}})
            } else {
                rec.lock().unwrap().push(req["params"].clone());
                json!({"jsonrpc":"2.0","id":1,"result":{"id":"r1","seq":2}})
            };
            let out = result.to_string();
            let mut c = c;
            let _ = write!(c, "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len());
        }
    });

    let state = root.join("state/cafeca.json");
    let (u, hh, st, ev) = (url.clone(), h.clone(), state.clone(), events.clone());
    std::thread::spawn(move || cafeca::run(u, drone, hh, st, ev));
    for _ in 0..300 {
        if !replies.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let r = replies.lock().unwrap().clone();
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0]["text"], "週報已整理好");
    assert_eq!(r[0]["reply_to"], "m1");
    assert_eq!(r[0]["kind"], "reply");
    // Info: (20261219 - Luphia) progress is saved after the round: nothing left open, the cursor at the message
    let mut s = cafeca::State::load(&state);
    for _ in 0..100 {
        if s.open.is_empty() && s.next == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        s = cafeca::State::load(&state);
    }
    assert_eq!((s.next, s.open.len()), (1, 0));
    // Info: (20261219 - Luphia) the message became an owner task (owner_private rules)
    let starts = borg_kernel::daemon::read_events(&events, 0, &["task_start".into()], None, 10);
    assert_eq!(starts.len(), 1);
    let start = serde_json::to_value(&starts[0].body).unwrap();
    assert_eq!(start["from"], "owner");
    assert_eq!(
        start["request_hash"],
        json!(sha256("幫我整理週報".as_bytes()))
    );
}

/// Info: (20261219 - Luphia) `droned init --cafeca URL` and `droned cafeca URL|off` write the `[cafeca]` table.
#[test]
fn droned_sets_and_clears_the_cafeca_url() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cafeca-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let droned = |args: &[&str]| {
        let o = std::process::Command::new(env!("CARGO_BIN_EXE_droned"))
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    };
    let r = root.to_str().unwrap();
    droned(&[
        "init",
        "--root",
        r,
        "--cafeca",
        "https://cafeca.example/api/borg/drone",
    ]);
    let cfg_path = root.join("droned.toml");
    let url = |p: &PathBuf| {
        borg_bin::DronedConfig::load(p)
            .unwrap()
            .cafeca
            .map(|c| c.url)
    };
    assert_eq!(
        url(&cfg_path).as_deref(),
        Some("https://cafeca.example/api/borg/drone")
    );
    let c = cfg_path.to_str().unwrap();
    droned(&["cafeca", "https://cafeca.example/v2", "--config", c]);
    assert_eq!(url(&cfg_path).as_deref(), Some("https://cafeca.example/v2"));
    let text = std::fs::read_to_string(&cfg_path).unwrap();
    assert_eq!(text.matches("[cafeca]").count(), 1);
    droned(&["cafeca", "off", "--config", c]);
    assert_eq!(url(&cfg_path), None);
    // Info: (20261219 - Luphia) the rest of the file is untouched
    borg_bin::DronedConfig::load(&cfg_path).unwrap();
}

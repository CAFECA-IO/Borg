//! RPC 驗收：未簽章或角色不符的請求被拒；主人能交辦並查詢任務；重放被拒。

use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
use borg_organs::LocalExecutor;
use borg_rpc::auth::Key;
use borg_rpc::{Client, Roles, Server, ERR_AUTH, ERR_ROLE};
use borg_types::sha256;
use serde_json::json;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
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
            text: r#"{"action":"done","summary":"hello from the drone"}"#.into(),
            reported: Usage::default(),
        })
    }
}

const PLATFORM: &str = "[meta]\nkind = \"platform\"\nversion = 1\n";

fn start(name: &str, with_directive: bool) -> (PathBuf, Key, Key, Arc<Server>) {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("rpc-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let owner = Key::generate().unwrap();
    let platform = Key::generate().unwrap();
    let mut chain = MockChain::new("platform");
    chain
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"r"),
                kind: TxKind::Register {
                    account: "drone-1".into(),
                    owner: Some(owner.address()),
                },
            },
            0,
        )
        .unwrap();
    if with_directive {
        chain
            .submit(
                Tx {
                    from: "platform".into(),
                    idem_key: sha256(b"p"),
                    kind: TxKind::PublishDirective {
                        kind: DirectiveKind::Platform,
                        drone: None,
                        version: 1,
                        text: borg_directive::sig::dev::sign_platform(PLATFORM, 1),
                    },
                },
                0,
            )
            .unwrap();
    }
    let mut cfg = KernelConfig::new("drone-1", &root);
    cfg.stages = false;
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(Box::new(Done), None);
    let k = Kernel::open(cfg.clone(), Box::new(chain), pool, Box::new(LocalExecutor)).unwrap();
    let h = borg_kernel::daemon::spawn(
        k,
        Duration::from_millis(200),
        cfg.state_dir.join("events.jsonl"),
    );
    // 等工作執行緒發布第一次狀態
    for _ in 0..100 {
        if h.status().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let server = Arc::new(Server::new(
        Arc::new(h),
        Roles {
            platform: vec![platform.address()],
            owner: Some(owner.address()),
            ..Roles::default()
        },
    ));
    let sock = root.join("run/droned.sock");
    server.clone().serve_unix(&sock).unwrap();
    (sock, owner, platform, server)
}

fn raw(sock: &PathBuf, line: &str) -> serde_json::Value {
    let mut c = UnixStream::connect(sock).unwrap();
    c.write_all(format!("{line}\n").as_bytes()).unwrap();
    let mut out = String::new();
    BufReader::new(c).read_line(&mut out).unwrap();
    serde_json::from_str(&out).unwrap()
}

#[test]
fn signed_roles_and_task_flow() {
    let (sock, owner, platform, _server) = start("flow", true);
    let mut o = Client::new(&sock, owner);
    let mut p = Client::new(&sock, platform);
    let mut stranger = Client::new(&sock, Key::generate().unwrap());

    // 未簽章
    let v = raw(
        &sock,
        r#"{"jsonrpc":"2.0","id":1,"method":"borg_status","params":{}}"#,
    );
    assert_eq!(v["error"]["code"], ERR_AUTH);

    // 任何簽章者都能看公開狀態，但看不到細節
    let s = stranger.call("borg_status", json!({})).unwrap();
    assert_eq!(s["role"], "user");
    assert!(s["status"].get("body").is_none());
    let s = o.call("borg_status", json!({})).unwrap();
    assert_eq!(s["role"], "owner");
    assert!(s["status"].get("body").is_some());

    // 角色不符
    for (m, params) in [
        ("borg_createTask", json!({"request": "x"})),
        ("borg_events", json!({})),
        ("borg_cancelTask", json!({"task": "t"})),
        ("borg_replay", json!({"task": "t"})),
    ] {
        let e = stranger.call(m, params).unwrap_err();
        assert_eq!(e.code, ERR_ROLE, "{m}");
    }
    assert_eq!(
        p.call("borg_createTask", json!({"request": "x"}))
            .unwrap_err()
            .code,
        ERR_ROLE
    );

    // 主人交辦、查詢、看事件；平台可以調閱事件與重播
    let t = o
        .call("borg_createTask", json!({"request": "say hello"}))
        .unwrap();
    let id = t["task"].as_str().unwrap().to_owned();
    let mut done = false;
    for _ in 0..100 {
        let v = o.call("borg_getTask", json!({"task": id})).unwrap();
        if v["outcome"] == "success" {
            assert_eq!(v["last_observation"], "hello from the drone");
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(done);
    let ev = o
        .call(
            "borg_events",
            json!({"task": id, "types": ["task_end"], "wait": 2}),
        )
        .unwrap();
    assert_eq!(ev["events"].as_array().unwrap().len(), 1);
    let ev = p
        .call("borg_events", json!({"since": 0, "limit": 5}))
        .unwrap();
    assert_eq!(ev["events"].as_array().unwrap().len(), 5);
    assert_eq!(ev["next"], 5);
    let rep = p.call("borg_replay", json!({"task": id})).unwrap();
    assert!(rep["first_divergence"].is_null());
    assert_eq!(
        o.call("borg_steerTask", json!({"task": id, "text": "more"}))
            .unwrap_err()
            .code,
        borg_rpc::ERR_INTERNAL
    );
}

/// 雇主（PLAN §7.6「指定與雇用」）：雇用期間可以交辦任務，只看得到、只能操作自己交辦的。
#[test]
fn employers_see_only_their_own_tasks() {
    let (sock, owner, platform, server) = start("employer", true);
    let boss_key = Key::generate().unwrap();
    let boss_addr = boss_key.address();
    let mut boss = Client::new(&sock, boss_key);
    let mut o = Client::new(&sock, owner);
    let owner_task = o
        .call("borg_createTask", json!({"request": "owner job"}))
        .unwrap()["task"]
        .as_str()
        .unwrap()
        .to_owned();
    // 還沒被雇用：一般使用者
    assert_eq!(
        boss.call("borg_createTask", json!({"request": "x"}))
            .unwrap_err()
            .code,
        ERR_ROLE
    );
    server.set_roles(Roles {
        platform: vec![platform.address()],
        employers: vec![boss_addr.clone()],
        ..Roles::default()
    });
    let t = boss
        .call("borg_createTask", json!({"request": "boss job"}))
        .unwrap();
    let id = t["task"].as_str().unwrap().to_owned();
    let v = boss.call("borg_getTask", json!({"task": id})).unwrap();
    assert_eq!(v["from"], format!("employer:{}", boss_addr.to_lowercase()));
    assert_eq!(
        boss.call("borg_getTask", json!({"task": owner_task}))
            .unwrap_err()
            .code,
        borg_rpc::ERR_NOT_FOUND
    );
    assert_eq!(
        boss.call("borg_cancelTask", json!({"task": owner_task}))
            .unwrap_err()
            .code,
        borg_rpc::ERR_NOT_FOUND
    );
    std::thread::sleep(Duration::from_millis(500));
    let ev = boss
        .call("borg_events", json!({"since": 0, "limit": 1000}))
        .unwrap();
    let evs = ev["events"].as_array().unwrap();
    assert!(!evs.is_empty());
    assert!(evs.iter().all(|e| e["task"] == id), "{evs:?}");
}

#[test]
fn tampered_and_replayed_requests_are_rejected() {
    let (sock, owner, _platform, _server) = start("replay", true);
    let params = json!({"request": "x"});
    let auth = owner
        .sign("borg_createTask", &params, borg_kernel::daemon::now_s())
        .unwrap();
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "borg_createTask", "params": params, "auth": auth}).to_string();
    let first = raw(&sock, &line);
    assert!(first.get("result").is_some(), "{first}");
    let again = raw(&sock, &line);
    assert_eq!(
        again["error"]["code"], ERR_AUTH,
        "replayed request must be refused"
    );
    // 改參數
    let tampered = line.replace("\"request\":\"x\"", "\"request\":\"rm everything\"");
    assert_eq!(raw(&sock, &tampered)["error"]["code"], ERR_AUTH);
}

#[test]
fn standstill_is_reported_and_tasks_refused() {
    let (sock, owner, _p, _server) = start("standstill", false);
    let mut o = Client::new(&sock, owner);
    let s = o.call("borg_status", json!({})).unwrap();
    assert_eq!(s["status"]["state"], "standstill");
    let e = o
        .call("borg_createTask", json!({"request": "x"}))
        .unwrap_err();
    assert_eq!(e.code, borg_rpc::ERR_DIRECTIVE);
}

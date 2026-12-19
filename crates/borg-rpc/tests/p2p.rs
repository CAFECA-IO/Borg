//! Info: (20261219 - Luphia) M1 驗收：另一隻 Borg 經 libp2p 以節點 ID 直連呼叫；角色由 Noise 驗證的節點 ID 決定。

use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
use borg_organs::LocalExecutor;
use borg_rpc::auth::Key;
use borg_rpc::{p2p, Roles, Server, ERR_ROLE};
use borg_types::sha256;
use serde_json::json;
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
            reasoning: String::new(),
            text: r#"{"action":"done","summary":"hi over libp2p"}"#.into(),
            reported: Usage::default(),
        })
    }
}

#[test]
fn another_borg_calls_by_node_id() {
    let root =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("p2p-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let owner = Key::generate().unwrap();
    let drone_key = Key::generate().unwrap();
    let mut chain = MockChain::new("platform");
    for (k, kind) in [
        (
            "r",
            TxKind::Register {
                account: "drone-1".into(),
                owner: Some(owner.address()),
            },
        ),
        (
            "p",
            TxKind::PublishDirective {
                kind: DirectiveKind::Platform,
                drone: None,
                version: 1,
                text: borg_directive::sig::dev::sign_platform(
                    "[meta]\nkind = \"platform\"\nversion = 1\n",
                    1,
                ),
            },
        ),
    ] {
        chain
            .submit(
                Tx {
                    from: "platform".into(),
                    idem_key: sha256(k.as_bytes()),
                    kind,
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
    for _ in 0..100 {
        if h.status().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let server = Arc::new(Server::new(
        Arc::new(h),
        Roles {
            owner: Some(owner.address()),
            ..Roles::default()
        },
    ));
    let srv = p2p::serve(
        server,
        &drone_key,
        &["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
    )
    .unwrap();
    assert_eq!(srv.peer_id, p2p::peer_id(&drone_key).unwrap());
    let addr = srv.addrs[0].clone();
    assert!(addr.to_string().contains(&srv.peer_id.to_string()));
    let t = Duration::from_secs(20);

    // Info: (20261219 - Luphia) 另一隻 Borg（只是一般的對象）：能看公開狀態，不能交辦
    let other_borg = Key::generate().unwrap();
    let s = p2p::call(&other_borg, &addr, "borg_status", json!({}), t).unwrap();
    assert_eq!(s["role"], "user");
    assert_eq!(s["status"]["drone_id"], "drone-1");
    let e = p2p::call(
        &other_borg,
        &addr,
        "borg_createTask",
        json!({"request": "x"}),
        t,
    )
    .unwrap_err();
    assert_eq!(e.code, ERR_ROLE);

    // Info: (20261219 - Luphia) 主人從遠端以 libp2p 直連交辦任務：不需要另外簽章，角色由節點 ID 決定
    let s = p2p::call(&owner, &addr, "borg_status", json!({}), t).unwrap();
    assert_eq!(s["role"], "owner");
    let task = p2p::call(
        &owner,
        &addr,
        "borg_createTask",
        json!({"request": "say hi"}),
        t,
    )
    .unwrap();
    let id = task["task"].as_str().unwrap().to_owned();
    let mut outcome = serde_json::Value::Null;
    // Info: (20261219 - Luphia) null 必須原樣傳回（不能變成空陣列）
    let running = p2p::call(&owner, &addr, "borg_getTask", json!({"task": id}), t).unwrap();
    assert!(
        running["outcome"].is_null() || running["outcome"].is_string(),
        "{running}"
    );
    for _ in 0..400 {
        let v = p2p::call(&owner, &addr, "borg_getTask", json!({"task": id}), t).unwrap();
        if !v["outcome"].is_null() {
            outcome = v;
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(outcome["outcome"], "success");
    assert_eq!(outcome["last_observation"], "hi over libp2p");

    // Info: (20261219 - Luphia) 位址中的節點 ID 不對：Noise 驗證失敗，連不上
    let wrong: libp2p::Multiaddr = format!(
        "/ip4/127.0.0.1/tcp/{}/p2p/{}",
        addr.iter()
            .find_map(|p| match p {
                libp2p::multiaddr::Protocol::Tcp(port) => Some(port),
                _ => None,
            })
            .unwrap(),
        p2p::peer_id(&Key::generate().unwrap()).unwrap()
    )
    .parse()
    .unwrap();
    assert!(p2p::call(
        &owner,
        &wrong,
        "borg_status",
        json!({}),
        Duration::from_secs(5)
    )
    .is_err());
}

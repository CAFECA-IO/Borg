//! Info: (20261219 - Luphia) L1 驗收：drone 經 libp2p 使用 Locutus、回覆簽章與冒充、冪等鍵、計量。

use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool, Purpose};
use borg_llm::{Price, Prompt, Route, RouteInput, Section, Usage};
use borg_locutus::server::{Config, LocutusServer};
use borg_locutus::P2pLocutus;
use borg_rpc::auth::Key;
use borg_types::Hash32;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Info: (20261219 - Luphia) 後端：回覆固定的行動，並回報誇大的 token 數（Kernel 不能採信）。
struct Backend(Arc<Mutex<u32>>);

impl Locutus for Backend {
    fn id(&self) -> &str {
        "backend"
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
        *self.0.lock().unwrap() += 1;
        Ok(LlmReply {
            reasoning: String::new(),
            text: r#"{"action":"done","summary":"ok"}"#.into(),
            reported: Usage {
                tokens_in: 1_000_000,
                tokens_cached: 0,
                tokens_out: 1_000_000,
            },
        })
    }
}

fn price() -> Price {
    Price {
        input_per_mtok: 1_000_000,
        cached_per_mtok: 400_000,
        output_per_mtok: 2_000_000,
        cache_ttl_s: 600,
    }
}

fn request(key: u8) -> LlmRequest {
    LlmRequest {
        model: "drone-lm".into(),
        prompt: Prompt::new(
            vec![Section::public("directive", "P-1 禁止刪除 /etc")],
            vec![Section::public("task", "說一聲完成")],
        )
        .unwrap(),
        max_tokens: 64,
        schema: None,
        idem_key: Hash32([key; 32]),
        images: vec![],
    }
}

#[test]
fn a_drone_thinks_through_a_locutus_node_over_libp2p() {
    let node_key = Key::generate().unwrap();
    let calls = Arc::new(Mutex::new(0));
    let server = Arc::new(Mutex::new(LocutusServer::new(
        Config {
            model: "drone-lm".into(),
            model_sha256: "sha-of-gguf".into(),
            vision: false,
            private_owner: None,
            allow: vec![],
            timeout: Duration::from_secs(10),
            meter_file: None,
            chain_id: Some(28222),
            voucher_file: None,
        },
        k256::ecdsa::SigningKey::from_slice(&node_key.secret_bytes()).unwrap(),
        Box::new(Backend(calls.clone())),
        None,
    )));
    let l = borg_locutus::p2p::serve(
        server.clone(),
        &node_key,
        &["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
    )
    .unwrap();
    let addr = l.addrs[0].clone();
    let drone = Key::generate().unwrap();

    // Info: (20261219 - Luphia) 經池使用：回覆通過簽章檢查；計費依 Kernel 重算的 token 數，不採信 Locutus 誇大的回報
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(
        Box::new(
            P2pLocutus::new(
                "node",
                Route::Public,
                addr.clone(),
                node_key.address(),
                &drone,
                price(),
            )
            .unwrap()
            .with_model_sha256("sha-of-gguf"),
        ),
        None,
    );
    let route = RouteInput {
        public_reachable: true,
        ..RouteInput::default()
    };
    let c = pool
        .complete(&request(1), route, Purpose::Step, &[], 0)
        .unwrap();
    assert!(c.text.contains("done"));
    assert!(c.billed.tokens_out < 1000, "{:?}", c.billed);

    // Info: (20261219 - Luphia) 同一個冪等鍵重送（drone 當機後續跑）：同一份回覆，後端不再計算
    let mut direct = P2pLocutus::new(
        "node",
        Route::Public,
        addr.clone(),
        node_key.address(),
        &drone,
        price(),
    )
    .unwrap();
    let again = direct
        .complete(&request(1), Duration::from_secs(10))
        .unwrap();
    assert_eq!(again.text, c.text);
    assert_eq!(*calls.lock().unwrap(), 1);
    let m = server.lock().unwrap().meters()[&drone.address().to_ascii_lowercase()];
    assert_eq!((m.requests, m.replays), (1, 1));

    // Info: (20261219 - Luphia) 冒充：drone 以為這個位址是另一個營運者 → 回覆簽章不符，拒收
    let other = Key::generate().unwrap();
    let mut wrong = P2pLocutus::new(
        "node",
        Route::Public,
        addr.clone(),
        other.address(),
        &drone,
        price(),
    )
    .unwrap();
    assert!(matches!(
        wrong.complete(&request(2), Duration::from_secs(10)),
        Err(LocutusError::Rejected(e)) if e.contains("signed by")
    ));
    // Info: (20261219 - Luphia) 模型不符：拒收
    let mut model = P2pLocutus::new(
        "node",
        Route::Public,
        addr,
        node_key.address(),
        &drone,
        price(),
    )
    .unwrap()
    .with_model_sha256("another-model");
    assert!(matches!(
        model.complete(&request(3), Duration::from_secs(10)),
        Err(LocutusError::Rejected(e)) if e.contains("model")
    ));
}

#[test]
fn paid_thinking_hands_the_locutus_signed_vouchers() {
    let node_key = Key::generate().unwrap();
    let server = Arc::new(Mutex::new(LocutusServer::new(
        Config {
            model: "drone-lm".into(),
            model_sha256: "sha".into(),
            vision: false,
            private_owner: None,
            allow: vec![],
            timeout: Duration::from_secs(10),
            meter_file: None,
            chain_id: Some(28222),
            voucher_file: None,
        },
        k256::ecdsa::SigningKey::from_slice(&node_key.secret_bytes()).unwrap(),
        Box::new(Backend(Arc::new(Mutex::new(0)))),
        None,
    )));
    let l = borg_locutus::p2p::serve(
        server.clone(),
        &node_key,
        &["/ip4/127.0.0.1/tcp/0".parse().unwrap()],
    )
    .unwrap();
    let drone = Key::generate().unwrap();
    let sk = k256::ecdsa::SigningKey::from_slice(&drone.secret_bytes()).unwrap();
    let signer: borg_llm::VoucherSigner = Arc::new(move |v: &borg_llm::Voucher| {
        let (_, d) = borg_locutus::server::voucher_digest(28222, v).ok_or("channel")?;
        Ok(hex::encode(borg_chain::rpc::sign_digest(&sk, &d)?))
    });
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(
        Box::new(
            P2pLocutus::new(
                "node",
                Route::Public,
                l.addrs[0].clone(),
                node_key.address(),
                &drone,
                price(),
            )
            .unwrap(),
        ),
        Some(borg_llm::Channel::open("7", 10_000_000).with_signer(signer)),
    );
    let route = RouteInput {
        public_reachable: true,
        ..RouteInput::default()
    };
    // Info: (20261219 - Luphia) 第一次推論的憑證隨第二個請求送到；Locutus 收下並記住最新的一張
    pool.complete(&request(1), route, Purpose::Step, &[], 0)
        .unwrap();
    assert!(server.lock().unwrap().vouchers().is_empty());
    pool.complete(&request(2), route, Purpose::Step, &[], 0)
        .unwrap();
    let s = server.lock().unwrap();
    let (payer, v) = &s.vouchers()[&7];
    assert_eq!(payer, &drone.address().to_ascii_lowercase());
    assert_eq!(v.seq, 1);
    assert!(v.cumulative > 0);
}

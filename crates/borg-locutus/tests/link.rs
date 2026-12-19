//! Info: (20261219 - Luphia) 平台連線（`borg-locutus-link/1`）：模擬的集線器與後端，驗證握手、派單、串流、取消、收據與重連。

use borg_locutus::link::{self, hello_message, receipt_message, LinkConfig, ModelInfo};
use borg_locutus::proto::{personal_recover, personal_sign};
use futures::{SinkExt, StreamExt};
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

/// Info: (20261219 - Luphia) Hardhat #0；簽章由 viem 的 `privateKeyToAccount(...).signMessage` 產生（同一套平台端驗證程式庫）。
const HARDHAT0: &str = "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
const VIEM_SIG: &str = "0xe09cd565ce33333abf11e4226d416831fbc0830a25dd0fcb03decb976529e6f04c4ed40842d89251bf2115925777fc7bd5318ccc4a4572449b61cb062aca55e41c";

#[test]
fn hello_signature_matches_viem() {
    let key = SigningKey::from_slice(&hex::decode(HARDHAT0).unwrap()).unwrap();
    let addr = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";
    // Info: (20261219 - Luphia) 簽章是以這個集線器名稱產生的固定向量，名稱不能換
    let msg = hello_message("sinobee.ai", "00ff", addr, 1793700000);
    assert_eq!(personal_sign(&key, &msg), VIEM_SIG);
    assert_eq!(personal_recover(&msg, VIEM_SIG).unwrap(), addr);
}

#[test]
fn usage_is_read_from_plain_and_streamed_answers() {
    assert_eq!(
        link::usage_of(r#"{"choices":[],"usage":{"prompt_tokens":12,"completion_tokens":3}}"#),
        (12, 3)
    );
    let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":2}}\n\ndata: [DONE]\n\n";
    assert_eq!(link::usage_of(sse), (7, 2));
    // Info: (20261219 - Luphia) Anthropic：input 加上快取；output 取最後的 message_delta
    let anth = "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"cache_read_input_tokens\":10,\"output_tokens\":1}}}\n\nevent: message_delta\ndata: {\"type\":\"message_delta\",\"usage\":{\"output_tokens\":9}}\n\n";
    assert_eq!(link::usage_of(anth), (15, 9));
    assert_eq!(link::usage_of("not json"), (0, 0));
}

#[test]
fn usage_at_the_end_of_a_very_long_stream_is_found() {
    // Info: (20261219 - Luphia) 超過 8 MiB 的串流，用量在最後一個事件；分段的邊界落在行的中間
    let event = "data: {\"choices\":[{\"delta\":{\"content\":\"好\"}}]}\n\n";
    let mut text = event.repeat((9 << 20) / event.len() + 1);
    text.push_str("data: {\"choices\":[],\"usage\":{\"prompt_tokens\":21,\"completion_tokens\":65536}}\n\ndata: [DONE]\n\n");
    assert_eq!(link::usage_of(&text), (21, 65536));
    let mut scan = link::UsageScan::default();
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let mut cut = rest.len().min(16 * 1024 + 7);
        while !rest.is_char_boundary(cut) {
            cut -= 1;
        }
        scan.feed(&rest[..cut]);
        rest = &rest[cut..];
    }
    assert_eq!(scan.finish(), (21, 65536));
}

#[test]
fn the_default_reasoning_effort_is_added_in_each_format_only_when_the_request_has_none() {
    let effort = |path: &str, body: Value, e: &str| {
        let mut v = body;
        link::default_effort(&mut v, path, e);
        v
    };
    assert_eq!(
        effort("chat/completions", json!({"model":"m"}), "low")["reasoning_effort"],
        "low"
    );
    assert_eq!(
        effort(
            "chat/completions",
            json!({"reasoning_effort":"high"}),
            "low"
        )["reasoning_effort"],
        "high"
    );
    // Info: (20261219 - Luphia) Anthropic 格式：output_config.effort；none 是關閉思考；請求自己指定時不動
    let v = effort("messages", json!({"output_config":{"format":"x"}}), "low");
    assert_eq!(v["output_config"], json!({"format":"x","effort":"low"}));
    assert!(v.get("reasoning_effort").is_none());
    assert_eq!(
        effort("messages", json!({}), "none")["thinking"],
        json!({"type":"disabled"})
    );
    let own = json!({"thinking":{"type":"enabled","budget_tokens":2048}});
    assert_eq!(effort("messages", own.clone(), "low"), own);
    let own = json!({"output_config":{"effort":"high"}});
    assert_eq!(effort("messages", own.clone(), "none"), own);
}

/// Info: (20261219 - Luphia) 假的後端：每個連線回一段 SSE；`slow` 時每個 chunk 間隔 200 ms（給取消測試用）。回傳收到的請求本文。
fn backend(slow: bool) -> (String, Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/v1", l.local_addr().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let closed = Arc::new(AtomicUsize::new(0));
    let (s2, c2) = (seen.clone(), closed.clone());
    std::thread::spawn(move || {
        for conn in l.incoming() {
            let Ok(mut c) = conn else { continue };
            let (s3, c3) = (s2.clone(), c2.clone());
            std::thread::spawn(move || {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let (mut len, mut line) = (0usize, String::new());
                loop {
                    line.clear();
                    r.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                s3.lock().unwrap().push(String::from_utf8(body).unwrap());
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n");
                let chunks = [
                    "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"，世界\"}}]}\n\n",
                    "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":11,\"completion_tokens\":4}}\n\n",
                    "data: [DONE]\n\n",
                ];
                for (i, ch) in chunks.iter().enumerate() {
                    if slow {
                        std::thread::sleep(Duration::from_millis(if i == 0 { 50 } else { 400 }));
                    }
                    // Info: (20261219 - Luphia) 把「你」切在位元組中間送出，節點必須等完整的 UTF-8 才轉送
                    let b = ch.as_bytes();
                    let cut = if i == 0 {
                        ch.find("你").unwrap() + 1
                    } else {
                        b.len()
                    };
                    if c.write_all(&b[..cut]).is_err() || c.flush().is_err() {
                        c3.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    if c.write_all(&b[cut..]).is_err() {
                        c3.fetch_add(1, Ordering::SeqCst);
                        return;
                    }
                }
            });
        }
    });
    (url, seen, closed)
}

fn model() -> ModelInfo {
    ModelInfo {
        id: "qwen-test".into(),
        sha256: "abc123".into(),
        vision: false,
        formats: vec!["openai".into()],
        context: Some(65536),
        backend: String::new(),
        reasoning_effort: None,
    }
}

fn cfg(url: String, backend_url: String) -> LinkConfig {
    LinkConfig {
        url,
        hub: Some("hub.test".into()),
        models: vec![model()],
        slots: 1,
        backend_url,
        backend_key: None,
        timeout: Duration::from_secs(30),
        agent: "locutusd/test".into(),
        ready: None,
        stop: Arc::new(AtomicBool::new(false)),
        grace: Duration::from_secs(10),
    }
}

type Ws = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn recv(ws: &mut Ws) -> Value {
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("frame in time")
            .expect("open")
            .expect("ok");
        if let Message::Text(t) = m {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

async fn send(ws: &mut Ws, v: Value) {
    ws.send(Message::text(v.to_string())).await.unwrap();
}

/// Info: (20261219 - Luphia) 接受一個節點：challenge → 驗證 hello → welcome。回傳節點地址。
async fn accept(l: &tokio::net::TcpListener) -> (Ws, Value) {
    let (s, _) = l.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
    send(
        &mut ws,
        json!({"t":"challenge","v":1,"nonce":"9a9a","hub":"hub.test"}),
    )
    .await;
    let hello = recv(&mut ws).await;
    (ws, hello)
}

#[tokio::test(flavor = "current_thread")]
async fn a_node_links_serves_a_streamed_job_and_signs_a_receipt() {
    let (backend_url, seen, _) = backend(false);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    let key = SigningKey::from_slice(&[7u8; 32]).unwrap();
    let addr = borg_locutus::proto::address_of(key.verifying_key());
    let usage = Arc::new(Mutex::new((0, 0)));
    let u2 = usage.clone();
    link::spawn(
        cfg(url, backend_url),
        key,
        None,
        Some(Arc::new(move |p, o| *u2.lock().unwrap() = (p, o))),
    );
    let (mut ws, hello) = accept(&l).await;
    // Info: (20261219 - Luphia) hello：地址、宣告的模型、簽章能以 EIP-191 還原出同一個地址
    assert_eq!(hello["t"], "hello");
    assert_eq!(hello["address"], addr);
    assert_eq!(hello["models"][0]["id"], "qwen-test");
    assert_eq!(hello["slots"], 1);
    let msg = hello_message("hub.test", "9a9a", &addr, hello["ts"].as_u64().unwrap());
    assert_eq!(
        personal_recover(&msg, hello["sig"].as_str().unwrap()).unwrap(),
        addr
    );
    send(&mut ws, json!({"t":"welcome","label":"test node"})).await;

    // Info: (20261219 - Luphia) 派單：body 以字串傳送，節點原樣交給後端
    let body =
        json!({"model":"qwen-test","stream":true,"messages":[{"role":"user","content":"hi"}]})
            .to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"j1","path":"chat/completions","body":body}),
    )
    .await;
    let head = recv(&mut ws).await;
    assert_eq!(
        (head["t"].as_str(), head["status"].as_u64()),
        (Some("head"), Some(200))
    );
    assert_eq!(head["type"], "text/event-stream");
    let mut text = String::new();
    let end = loop {
        let f = recv(&mut ws).await;
        match f["t"].as_str() {
            Some("data") => text.push_str(f["chunk"].as_str().unwrap()),
            Some("end") => break f,
            other => panic!("unexpected {other:?}"),
        }
    };
    assert!(
        text.contains("你好") && text.contains("，世界") && text.ends_with("data: [DONE]\n\n"),
        "{text}"
    );
    assert_eq!(seen.lock().unwrap()[0], body);
    // Info: (20261219 - Luphia) 收據：請求雜湊、用量、簽章
    let r = &end["receipt"];
    use sha2::Digest;
    let req_hash = hex::encode(sha2::Sha256::digest(body.as_bytes()));
    assert_eq!(r["request"], req_hash);
    assert_eq!(
        (r["prompt"].as_u64(), r["output"].as_u64()),
        (Some(11), Some(4))
    );
    let rm = receipt_message("j1", &req_hash, "qwen-test", "abc123", 11, 4, &addr);
    assert_eq!(
        personal_recover(&rm, r["sig"].as_str().unwrap()).unwrap(),
        addr
    );
    assert_eq!(*usage.lock().unwrap(), (11, 4));

    // Info: (20261219 - Luphia) 不服務的模型、不轉送的路徑：在 head 之前 fail
    let other = json!({"model":"gpt-x","messages":[]}).to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"j2","path":"chat/completions","body":other}),
    )
    .await;
    let f = recv(&mut ws).await;
    assert_eq!(
        (f["t"].as_str(), f["status"].as_u64()),
        (Some("fail"), Some(404))
    );
    send(
        &mut ws,
        json!({"t":"job","id":"j3","path":"../admin","body":body}),
    )
    .await;
    let f = recv(&mut ws).await;
    assert_eq!(
        (f["t"].as_str(), f["status"].as_u64()),
        (Some("fail"), Some(400))
    );
    // Info: (20261219 - Luphia) Anthropic 格式：這個模型只宣告 openai
    send(
        &mut ws,
        json!({"t":"job","id":"j4","path":"messages","body":body}),
    )
    .await;
    let f = recv(&mut ws).await;
    assert_eq!(
        (f["t"].as_str(), f["status"].as_u64()),
        (Some("fail"), Some(400))
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_cancelled_job_stops_reading_the_backend_and_sends_no_receipt() {
    let (backend_url, _, closed) = backend(true);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    link::spawn(
        cfg(url, backend_url),
        SigningKey::from_slice(&[8u8; 32]).unwrap(),
        None,
        None,
    );
    let (mut ws, _) = accept(&l).await;
    send(&mut ws, json!({"t":"welcome","label":"n"})).await;
    let body = json!({"model":"qwen-test","stream":true,"messages":[]}).to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"c1","path":"chat/completions","body":body}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["t"], "head");
    assert_eq!(recv(&mut ws).await["t"], "data");
    send(&mut ws, json!({"t":"cancel","id":"c1"})).await;
    // Info: (20261219 - Luphia) 之後不會再有 end（最多再收到正在送的一個 data）
    let deadline = tokio::time::Instant::now() + Duration::from_millis(2500);
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(Message::Text(t)))) =
            tokio::time::timeout(Duration::from_millis(300), ws.next()).await
        {
            let v: Value = serde_json::from_str(&t).unwrap();
            assert_ne!(v["t"], "end", "cancelled job sent a receipt");
        }
    }
    // Info: (20261219 - Luphia) 節點停止讀取並關閉連線，後端寫不出去
    assert!(closed.load(Ordering::SeqCst) >= 1, "backend kept streaming");
}

#[test]
fn the_expected_hub_is_the_configured_name_or_the_host_of_the_url() {
    let mut c = cfg(
        "wss://platform.example:8443/locutus/link".into(),
        String::new(),
    );
    assert_eq!(link::expected_hub(&c).as_deref(), Some("hub.test"));
    c.hub = None;
    assert_eq!(link::expected_hub(&c).as_deref(), Some("platform.example"));
    c.url = "ws://127.0.0.1:10026/link".into();
    assert_eq!(link::expected_hub(&c).as_deref(), Some("127.0.0.1"));
    c.url = "not a url".into();
    assert_eq!(link::expected_hub(&c), None);
}

#[tokio::test(flavor = "current_thread")]
async fn a_node_does_not_sign_a_challenge_for_another_hub() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    link::spawn(
        cfg(url, "http://127.0.0.1:9/v1".into()),
        SigningKey::from_slice(&[9u8; 32]).unwrap(),
        None,
        None,
    );
    // Info: (20261219 - Luphia) 第一次：轉來別的平台的 challenge。節點不簽，直接斷線
    let (s, _) = l.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
    send(
        &mut ws,
        json!({"t":"challenge","v":1,"nonce":"9a9a","hub":"other.test"}),
    )
    .await;
    let next = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("node dropped the link");
    assert!(
        !matches!(next, Some(Ok(Message::Text(_)))),
        "node answered a challenge for another hub: {next:?}"
    );
    drop(ws);
    // Info: (20261219 - Luphia) 重連後名稱相符，照常簽 hello
    let (_ws, hello) = tokio::time::timeout(Duration::from_secs(5), accept(&l))
        .await
        .expect("node reconnected");
    assert_eq!(hello["t"], "hello");
}

#[tokio::test(flavor = "current_thread")]
async fn a_node_links_only_while_its_backend_is_ready() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    let up = Arc::new(AtomicBool::new(false));
    let mut c = cfg(url, "http://127.0.0.1:9/v1".into());
    let u2 = up.clone();
    c.ready = Some(Arc::new(move || u2.load(Ordering::SeqCst)));
    link::spawn(c, SigningKey::from_slice(&[9u8; 32]).unwrap(), None, None);
    // Info: (20261219 - Luphia) 後端還在載入：不連集線器
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), l.accept())
            .await
            .is_err(),
        "node linked before its backend was ready"
    );
    // Info: (20261219 - Luphia) 就緒後連上
    up.store(true, Ordering::SeqCst);
    let (mut ws, hello) = tokio::time::timeout(Duration::from_secs(5), accept(&l))
        .await
        .expect("node linked once ready");
    assert_eq!(hello["t"], "hello");
    send(&mut ws, json!({"t":"welcome","label":"n"})).await;
    // Info: (20261219 - Luphia) 後端停了：連續幾次檢查不到之後斷線，而且不再連回來
    up.store(false, Ordering::SeqCst);
    let closed = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                _ => {}
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "node stayed linked with its backend down");
    assert!(
        tokio::time::timeout(Duration::from_millis(1500), l.accept())
            .await
            .is_err(),
        "node relinked with its backend down"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_stopping_node_finishes_its_job_refuses_new_ones_and_closes() {
    let (backend_url, _, _) = backend(true);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    let c = cfg(url, backend_url);
    let stop = c.stop.clone();
    let t = link::spawn(c, SigningKey::from_slice(&[8u8; 32]).unwrap(), None, None);
    let (mut ws, _) = accept(&l).await;
    send(&mut ws, json!({"t":"welcome","label":"n"})).await;
    let body = json!({"model":"qwen-test","stream":true,"messages":[]}).to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"s1","path":"chat/completions","body":body}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["t"], "head");
    stop.store(true, Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(400)).await;
    send(
        &mut ws,
        json!({"t":"job","id":"s2","path":"chat/completions","body":body}),
    )
    .await;
    // Info: (20261219 - Luphia) 新的請求被拒絕；進行中的照常結束並附收據；然後節點關閉連線
    let (mut refused, mut ended) = (false, false);
    loop {
        let m = tokio::time::timeout(Duration::from_secs(10), ws.next())
            .await
            .expect("frame in time");
        let Some(Ok(Message::Text(t))) = m else { break };
        let v: Value = serde_json::from_str(&t).unwrap();
        match (v["t"].as_str(), v["id"].as_str()) {
            (Some("fail"), Some("s2")) => {
                assert_eq!(v["status"], 503);
                refused = true;
            }
            (Some("end"), Some("s1")) => {
                assert_eq!(v["receipt"]["output"], 4);
                ended = true;
            }
            (Some("fail"), Some("s1")) => panic!("the job in flight was failed: {v}"),
            _ => {}
        }
    }
    assert!(refused && ended, "refused {refused}, ended {ended}");
    // Info: (20261219 - Luphia) 不再重連，背景執行緒結束
    let done = tokio::time::Instant::now() + Duration::from_secs(3);
    while !t.is_finished() && tokio::time::Instant::now() < done {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(t.is_finished(), "the link thread kept running after stop");
}

#[tokio::test(flavor = "current_thread")]
async fn a_stopping_node_fails_what_is_left_when_the_grace_runs_out() {
    let (backend_url, _, _) = backend(true);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    let mut c = cfg(url, backend_url);
    c.grace = Duration::from_millis(100);
    let stop = c.stop.clone();
    link::spawn(c, SigningKey::from_slice(&[8u8; 32]).unwrap(), None, None);
    let (mut ws, _) = accept(&l).await;
    send(&mut ws, json!({"t":"welcome","label":"n"})).await;
    let body = json!({"model":"qwen-test","stream":true,"messages":[]}).to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"g1","path":"chat/completions","body":body}),
    )
    .await;
    assert_eq!(recv(&mut ws).await["t"], "head");
    stop.store(true, Ordering::SeqCst);
    let mut failed = false;
    loop {
        let m = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("frame in time");
        let Some(Ok(Message::Text(t))) = m else { break };
        let v: Value = serde_json::from_str(&t).unwrap();
        assert_ne!(v["t"], "end", "a receipt after the grace ran out");
        if v["t"] == "fail" {
            assert_eq!(
                (v["id"].as_str(), v["status"].as_u64()),
                (Some("g1"), Some(503))
            );
            failed = true;
        }
    }
    assert!(failed, "no fail for the job that was cut off");
}

#[tokio::test(flavor = "current_thread")]
async fn a_refused_node_reconnects() {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    link::spawn(
        cfg(url, "http://127.0.0.1:9/v1".into()),
        SigningKey::from_slice(&[9u8; 32]).unwrap(),
        None,
        None,
    );
    // Info: (20261219 - Luphia) 第一次：不認得這個地址
    let (mut ws, _) = accept(&l).await;
    send(
        &mut ws,
        json!({"t":"error","message":"address not registered"}),
    )
    .await;
    drop(ws);
    // Info: (20261219 - Luphia) 節點約 1 秒後重連，這次歡迎
    let (mut ws, hello) = tokio::time::timeout(Duration::from_secs(5), accept(&l))
        .await
        .expect("node reconnected");
    assert_eq!(hello["t"], "hello");
    send(&mut ws, json!({"t":"welcome","label":"n"})).await;
    // Info: (20261219 - Luphia) 後端連不上：fail 502
    let body = json!({"model":"qwen-test","messages":[]}).to_string();
    send(
        &mut ws,
        json!({"t":"job","id":"x","path":"chat/completions","body":body}),
    )
    .await;
    let f = recv(&mut ws).await;
    assert_eq!(
        (f["t"].as_str(), f["status"].as_u64()),
        (Some("fail"), Some(502)),
        "{f}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn the_backend_gets_its_own_model_name_and_the_nodes_default_reasoning_effort() {
    let (backend_url, seen, _) = backend(false);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}/link", l.local_addr().unwrap());
    let mut c = cfg(url, backend_url);
    c.models[0].backend = "gemma4:12b".into();
    c.models[0].reasoning_effort = Some("none".into());
    link::spawn(c, SigningKey::from_slice(&[9u8; 32]).unwrap(), None, None);
    let (mut ws, hello) = accept(&l).await;
    assert!(
        hello["models"][0].get("backend").is_none()
            && hello["models"][0].get("reasoning_effort").is_none()
    );
    send(&mut ws, json!({"t":"welcome","label":"test node"})).await;
    let bodies = [
        json!({"model":"qwen-test","messages":[]}),
        json!({"model":"qwen-test","reasoning_effort":"high","messages":[]}),
    ];
    for (i, b) in bodies.iter().enumerate() {
        let id = format!("r{i}");
        send(
            &mut ws,
            json!({"t":"job","id":id,"path":"chat/completions","body":b.to_string()}),
        )
        .await;
        loop {
            let f = recv(&mut ws).await;
            if f["t"] == "end" || f["t"] == "fail" {
                assert_eq!(f["t"], "end", "{f}");
                break;
            }
        }
    }
    let seen: Vec<Value> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(seen[0]["model"], "gemma4:12b");
    assert_eq!(
        seen[0]["reasoning_effort"], "none",
        "added when the request says nothing"
    );
    assert_eq!(
        seen[1]["reasoning_effort"], "high",
        "the caller's choice is kept"
    );
}

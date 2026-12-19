//! Info: (20261219 - Luphia)
//! 平台連線的現場探針：扮演集線器（只用於測試，不是正式的集線器；正式的集線器由各平台實作，參考實作在 SinoBee.ai `scripts/locutus-hub.ts`）。
//!
//! 在節點的機器上執行：等一個節點連上、驗證它的 hello，然後派送幾個請求，印出回應與收據的檢查結果。
//!
//!     cargo run --release --example link_probe -- 127.0.0.1:18026 <模型 id>
//!
//! 節點的 locutus.toml：`[platform] url = "ws://127.0.0.1:18026/link"`、`hub = "probe"`（探針自稱 `probe`）。

use borg_locutus::link::{hello_message, receipt_message};
use borg_locutus::proto::personal_recover;
use futures::{SinkExt, StreamExt};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

async fn recv(ws: &mut Ws, wait: Duration) -> Option<Value> {
    loop {
        match tokio::time::timeout(wait, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => return serde_json::from_str(&t).ok(),
            Ok(Some(Ok(_))) => continue,
            _ => return None,
        }
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (addr, model) = (args[1].clone(), args[2].clone());
    let l = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("probe hub on {addr}; waiting for a node…");
    let (s, _) = l.accept().await.expect("accept");
    let mut ws = tokio_tungstenite::accept_async(s).await.expect("ws");
    ws.send(Message::text(
        json!({"t":"challenge","v":1,"nonce":"5ca1ab1e","hub":"probe"}).to_string(),
    ))
    .await
    .unwrap();
    let hello = recv(&mut ws, Duration::from_secs(15)).await.expect("hello");
    let address = hello["address"].as_str().unwrap_or("").to_owned();
    let msg = hello_message(
        "probe",
        "5ca1ab1e",
        &address,
        hello["ts"].as_u64().unwrap_or(0),
    );
    let signer = personal_recover(&msg, hello["sig"].as_str().unwrap_or("")).unwrap_or_default();
    println!(
        "hello from {address} ({}), signature {}, models {}",
        hello["agent"],
        if signer == address { "OK" } else { "MISMATCH" },
        hello["models"]
    );
    ws.send(Message::text(
        json!({"t":"welcome","label":"probe"}).to_string(),
    ))
    .await
    .unwrap();

    let cases = [
        (
            "openai stream",
            "chat/completions",
            json!({"model":model,"stream":true,"stream_options":{"include_usage":true},"max_tokens":200,"messages":[{"role":"user","content":"用一句繁體中文說明什麼是 Locutus 節點。"}]}),
        ),
        (
            "openai plain",
            "chat/completions",
            json!({"model":model,"max_tokens":120,"messages":[{"role":"user","content":"1+1=? 只回答數字"}]}),
        ),
        (
            "anthropic stream",
            "messages",
            json!({"model":model,"stream":true,"max_tokens":120,"messages":[{"role":"user","content":"Say hi in one word."}]}),
        ),
    ];
    for (i, (name, path, body)) in cases.iter().enumerate() {
        let id = format!("probe-{i}");
        let body = body.to_string();
        let t = Instant::now();
        ws.send(Message::text(
            json!({"t":"job","id":id,"path":path,"body":body}).to_string(),
        ))
        .await
        .unwrap();
        let (mut status, mut text, mut first) = (0, String::new(), None);
        let end = loop {
            // Info: (20261219 - Luphia) 冷啟動的模型要先載入：等第一個訊框最多 5 分鐘
            let Some(f) = recv(&mut ws, Duration::from_secs(300)).await else {
                break None;
            };
            match f["t"].as_str() {
                Some("head") => {
                    status = f["status"].as_u64().unwrap_or(0);
                    first.get_or_insert(t.elapsed());
                }
                Some("data") => text.push_str(f["chunk"].as_str().unwrap_or("")),
                Some("end") => break Some(f),
                Some("fail") => {
                    println!("{name}: FAIL {f}");
                    break None;
                }
                _ => {}
            }
        };
        let Some(end) = end else { continue };
        let r = &end["receipt"];
        let request = hex::encode(Sha256::digest(body.as_bytes()));
        let rm = receipt_message(
            &id,
            r["request"].as_str().unwrap_or(""),
            r["model"].as_str().unwrap_or(""),
            r["model_sha256"].as_str().unwrap_or(""),
            r["prompt"].as_u64().unwrap_or(0),
            r["output"].as_u64().unwrap_or(0),
            &address,
        );
        let ok = r["request"] == request.as_str()
            && personal_recover(&rm, r["sig"].as_str().unwrap_or("")).unwrap_or_default()
                == address;
        let preview: String = text.chars().take(240).collect();
        println!(
            "{name}: HTTP {status}, first byte {:.1}s, total {:.1}s, {} bytes, receipt {} (in {} out {})\n  {}",
            first.unwrap_or_default().as_secs_f64(),
            t.elapsed().as_secs_f64(),
            text.len(),
            if ok { "OK" } else { "INVALID" },
            r["prompt"],
            r["output"],
            preview.replace('\n', "⏎")
        );
    }
}

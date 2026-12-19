//! Info: (20261219 - Luphia)
//! 假的後端：不需要 GPU 的 OpenAI／Anthropic 相容伺服器，回固定的內容。給平台測試自己的集線器用
//! （節點映像的 `mock` 預設檔，`deploy/locutus/`）；不是推論引擎。
//!
//!     cargo run --release --example mock_backend -- 127.0.0.1:8080
//!
//! - `GET /v1/models`：`{"data":[{"id":"mock","status":"loaded"}]}`
//! - `POST /v1/chat/completions`：串流或非串流；有 `tools` 時回一個工具呼叫，有 `response_format` 時回 JSON，
//!   否則回一句話。`reasoning_effort` 不是 `none` 時先有一段 `reasoning_content`。
//! - `POST /v1/messages`：Anthropic 格式，串流或非串流。
//! - 都帶 `usage`（串流時要 `stream_options.include_usage`，Anthropic 格式一律有）。
//! - 環境變數 `MOCK_DELAY_MS`：串流時每段之間等多久（預設 20；測取消時調大）。
//! - 環境變數 `MOCK_API_KEY`：有設定時每個請求都要 `Authorization: Bearer <金鑰>`，否則回 401。

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

const TEXT: &str = "你好，這是假的後端。Hello from the mock backend.";
const THINK: &str = "（假的思考）";

fn main() {
    let addr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:8080".into());
    let delay = std::env::var("MOCK_DELAY_MS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(20);
    let l = TcpListener::bind(&addr).expect("bind");
    println!("mock backend on {addr}");
    for c in l.incoming().flatten() {
        std::thread::spawn(move || {
            let _ = serve(c, Duration::from_millis(delay));
        });
    }
}

fn serve(mut c: TcpStream, delay: Duration) -> std::io::Result<()> {
    let mut r = BufReader::new(c.try_clone()?);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let mut parts = first.split_whitespace();
    let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let mut len = 0usize;
    let mut auth = String::new();
    loop {
        let mut line = String::new();
        if r.read_line(&mut line)? == 0 || line == "\r\n" {
            break;
        }
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().unwrap_or(0);
        }
        if line.to_ascii_lowercase().starts_with("authorization:") {
            auth = line["authorization:".len()..].trim().to_owned();
        }
    }
    let mut body = vec![0; len.min(64 << 20)];
    r.read_exact(&mut body)?;
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    if let Ok(key) = std::env::var("MOCK_API_KEY") {
        if auth != format!("Bearer {key}") {
            return json_reply(
                &mut c,
                401,
                &json!({"error":{"message":"missing or wrong API key","type":"authentication_error"}}),
            );
        }
    }
    let prompt = (body.len() / 4).max(1) as u64;
    match (method, path.trim_end_matches('/')) {
        ("GET", p) if p.ends_with("/models") => json_reply(
            &mut c,
            200,
            &json!({"object":"list","data":[{"id":"mock","object":"model","status":"loaded"}]}),
        ),
        ("POST", p) if p.ends_with("/chat/completions") => chat(&mut c, &req, prompt, delay),
        ("POST", p) if p.ends_with("/messages") => messages(&mut c, &req, prompt, delay),
        _ => json_reply(
            &mut c,
            404,
            &json!({"error":{"message":"not found","type":"not_found"}}),
        ),
    }
}

fn json_reply(c: &mut TcpStream, status: u16, v: &Value) -> std::io::Result<()> {
    let b = v.to_string();
    write!(
        c,
        "HTTP/1.1 {status} OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{b}",
        b.len()
    )
}

fn sse_head(c: &mut TcpStream) -> std::io::Result<()> {
    c.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n")
}

/// Info: (20261219 - Luphia) 把文字切成幾個字一段。
fn pieces(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    chars.chunks(4).map(|c| c.iter().collect()).collect()
}

fn chat(c: &mut TcpStream, req: &Value, prompt: u64, delay: Duration) -> std::io::Result<()> {
    let model = req["model"].as_str().unwrap_or("mock");
    let think = req["reasoning_effort"].as_str() != Some("none");
    let tool = req["tools"]
        .as_array()
        .and_then(|t| t.first())
        .and_then(|t| t["function"]["name"].as_str());
    let content = if req.get("response_format").is_some() {
        r#"{"ok":true}"#
    } else {
        TEXT
    };
    let output = (if think { THINK.chars().count() } else { 0 }
        + if tool.is_some() {
            8
        } else {
            content.chars().count()
        }) as u64;
    let usage =
        json!({"prompt_tokens":prompt,"completion_tokens":output,"total_tokens":prompt + output});
    let call = tool.map(|name| json!([{"index":0,"id":"call_mock_1","type":"function","function":{"name":name,"arguments":"{}"}}]));
    let finish = if tool.is_some() { "tool_calls" } else { "stop" };
    if req["stream"] != true {
        let mut msg = json!({"role":"assistant","content": if tool.is_some() { Value::Null } else { json!(content) }});
        if think {
            msg["reasoning_content"] = json!(THINK);
        }
        if let Some(call) = call {
            msg["tool_calls"] = call;
        }
        return json_reply(
            c,
            200,
            &json!({"id":"chatcmpl-mock","object":"chat.completion","model":model,
                "choices":[{"index":0,"message":msg,"finish_reason":finish}],"usage":usage}),
        );
    }
    sse_head(c)?;
    let mut send = |delta: Value, finish: Value| -> std::io::Result<()> {
        let v = json!({"id":"chatcmpl-mock","object":"chat.completion.chunk","model":model,
            "choices":[{"index":0,"delta":delta,"finish_reason":finish}]});
        write!(c, "data: {v}\n\n")?;
        c.flush()?;
        std::thread::sleep(delay);
        Ok(())
    };
    send(json!({"role":"assistant"}), Value::Null)?;
    if think {
        send(json!({"reasoning_content":THINK}), Value::Null)?;
    }
    match call {
        Some(call) => send(json!({"tool_calls":call}), Value::Null)?,
        None => {
            for p in pieces(content) {
                send(json!({"content":p}), Value::Null)?;
            }
        }
    }
    send(json!({}), json!(finish))?;
    if req["stream_options"]["include_usage"] == true {
        let v = json!({"id":"chatcmpl-mock","object":"chat.completion.chunk","model":model,"choices":[],"usage":usage});
        write!(c, "data: {v}\n\n")?;
    }
    c.write_all(b"data: [DONE]\n\n")
}

fn messages(c: &mut TcpStream, req: &Value, prompt: u64, delay: Duration) -> std::io::Result<()> {
    let model = req["model"].as_str().unwrap_or("mock");
    let output = TEXT.chars().count() as u64;
    if req["stream"] != true {
        return json_reply(
            c,
            200,
            &json!({"id":"msg_mock","type":"message","role":"assistant","model":model,
                "content":[{"type":"text","text":TEXT}],"stop_reason":"end_turn",
                "usage":{"input_tokens":prompt,"output_tokens":output}}),
        );
    }
    sse_head(c)?;
    let mut send = |event: &str, v: Value| -> std::io::Result<()> {
        write!(c, "event: {event}\ndata: {v}\n\n")?;
        c.flush()?;
        std::thread::sleep(delay);
        Ok(())
    };
    send(
        "message_start",
        json!({"type":"message_start","message":{"id":"msg_mock","type":"message","role":"assistant",
            "model":model,"content":[],"usage":{"input_tokens":prompt,"output_tokens":0}}}),
    )?;
    send(
        "content_block_start",
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
    )?;
    for p in pieces(TEXT) {
        send(
            "content_block_delta",
            json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":p}}),
        )?;
    }
    send(
        "content_block_stop",
        json!({"type":"content_block_stop","index":0}),
    )?;
    send(
        "message_delta",
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":output}}),
    )?;
    send("message_stop", json!({"type":"message_stop"}))
}

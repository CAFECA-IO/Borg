//! 平台連線（`borg-locutus-link/1`，`docs/spec/locutus-platform-link.md`）：讓 Locutus 節點成為平台
//! （https://sinobee.ai）模型轉接的供應節點。
//!
//! 節點主動以 WebSocket 連到平台的集線器並保持連線，所以不用開對外的埠。集線器派來的請求是 OpenAI／Anthropic
//! 格式的原文，節點原樣交給自己的後端（例如 Strata），串流原樣送回，結束時附上簽章的收據。
//!
//! 每個請求在自己的執行緒上讀後端（`ureq` 是阻塞式的），透過通道把訊框交給連線；連線本身在一條 tokio 執行緒上。

use crate::ondemand::Control;
use crate::proto::{address_of, personal_sign};
use futures::{SinkExt, StreamExt};
use k256::ecdsa::SigningKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

/// hello 的簽章網域。
pub const LINK_DOMAIN: &str = "borg-locutus-link/1";
/// 收據的簽章網域。
pub const RECEIPT_DOMAIN: &str = "borg-locutus-receipt/1";
/// 只轉送這些路徑（相對於後端的 `backend_url`）。
pub const PATHS: &[&str] = &["chat/completions", "messages"];
/// 多久沒收到任何訊框就重連（集線器每 20 秒 ping）。
const IDLE: Duration = Duration::from_secs(60);
/// 進行中的請求超過 `slots + QUEUE` 時拒絕。
pub const QUEUE: usize = 3;

/// hello 裡宣告的模型。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub sha256: String,
    #[serde(default)]
    pub vision: bool,
    pub formats: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// 後端的模型名稱（例如 Ollama 的 `gemma4:12b`）；空的話與 `id` 相同。不送給平台。
    #[serde(skip)]
    pub backend: String,
    /// 節點的預設思考程度（`reasoning_effort`，例如 Gemma 4 用 `none`）：OpenAI 格式的請求沒有指定時才加上。不送給平台。
    #[serde(skip)]
    pub reasoning_effort: Option<String>,
}

#[derive(Clone, Debug)]
pub struct LinkConfig {
    /// 集線器的位址，例如 `wss://sinobee.ai/locutus/link`。
    pub url: String,
    pub models: Vec<ModelInfo>,
    pub slots: usize,
    /// 後端的 OpenAI 相容根位址，例如 `http://127.0.0.1:8080/v1`。
    pub backend_url: String,
    /// 後端需要的金鑰（Strata `--api-key`）。
    pub backend_key: Option<String>,
    /// 單一請求的上限（含串流）。
    pub timeout: Duration,
    pub agent: String,
}

/// 用量回報給呼叫端（寫進節點的計量）。
pub type OnUsage = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// hello 簽署的文字。
pub fn hello_message(hub: &str, nonce: &str, address: &str, ts: u64) -> String {
    format!(
        "{LINK_DOMAIN}\nhub:{hub}\nnonce:{nonce}\naddress:{}\nts:{ts}",
        address.to_ascii_lowercase()
    )
}

/// 收據簽署的文字。
#[allow(clippy::too_many_arguments)]
pub fn receipt_message(
    id: &str,
    request: &str,
    model: &str,
    model_sha256: &str,
    prompt: u64,
    output: u64,
    address: &str,
) -> String {
    format!(
        "{RECEIPT_DOMAIN}\nid:{id}\nrequest:{request}\nmodel:{model}\nmodel_sha256:{model_sha256}\nprompt:{prompt}\noutput:{output}\naddress:{}",
        address.to_ascii_lowercase()
    )
}

fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 從後端的回應文字找出用量：非串流的 `usage`，或串流中最後一個帶用量的事件。
/// OpenAI：`prompt_tokens`／`completion_tokens`；Anthropic：`input_tokens`（含快取）／`output_tokens`。
pub fn usage_of(text: &str) -> (u64, u64) {
    let mut out = (0, 0);
    let mut take = |v: &Value| {
        let u = v
            .get("usage")
            .or_else(|| v.get("message").and_then(|m| m.get("usage")));
        let Some(u) = u else { return };
        let n = |k: &str| u.get(k).and_then(Value::as_u64);
        if let Some(p) = n("prompt_tokens") {
            out.0 = p;
        }
        if let Some(o) = n("completion_tokens") {
            out.1 = o;
        }
        if let Some(i) = n("input_tokens") {
            out.0 = i
                + n("cache_read_input_tokens").unwrap_or(0)
                + n("cache_creation_input_tokens").unwrap_or(0);
        }
        if let Some(o) = n("output_tokens") {
            out.1 = o;
        }
    };
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        take(&v);
        return out;
    }
    for line in text.lines() {
        if let Some(d) = line.strip_prefix("data:") {
            if let Ok(v) = serde_json::from_str::<Value>(d.trim()) {
                take(&v);
            }
        }
    }
    out
}

/// 一個進行中的請求。
struct Job {
    cancel: Arc<AtomicBool>,
}

/// 共用的狀態：進行中的請求。
#[derive(Default)]
struct Jobs(Mutex<HashMap<String, Job>>);

impl Jobs {
    fn len(&self) -> usize {
        self.0.lock().map(|m| m.len()).unwrap_or(0)
    }
}

/// 連線一次直到斷線（回傳原因）。
async fn session(
    cfg: &LinkConfig,
    key: &SigningKey,
    ctl: Option<Arc<Control>>,
    on_usage: Option<OnUsage>,
) -> Result<(), String> {
    let (ws, _) = tokio_tungstenite::connect_async(cfg.url.as_str())
        .await
        .map_err(|e| format!("connect {}: {e}", cfg.url))?;
    let (mut tx, mut rx) = ws.split();
    let address = address_of(key.verifying_key());

    // 1. challenge → hello → welcome
    let first = tokio::time::timeout(Duration::from_secs(15), rx.next())
        .await
        .map_err(|_| "no challenge from the hub".to_string())?
        .ok_or("hub closed before the challenge")?
        .map_err(|e| e.to_string())?;
    let ch: Value =
        serde_json::from_str(first.to_text().unwrap_or("")).map_err(|e| e.to_string())?;
    if ch["t"] != "challenge" {
        return Err(format!("expected a challenge, got {ch}"));
    }
    let (hub, nonce) = (
        ch["hub"].as_str().unwrap_or("").to_owned(),
        ch["nonce"].as_str().unwrap_or("").to_owned(),
    );
    let ts = now_s();
    let sig = personal_sign(key, &hello_message(&hub, &nonce, &address, ts));
    let hello = json!({
        "t": "hello", "v": 1, "address": address, "ts": ts, "sig": sig,
        "agent": cfg.agent, "slots": cfg.slots, "models": cfg.models,
    });
    tx.send(Message::text(hello.to_string()))
        .await
        .map_err(|e| e.to_string())?;
    let w = tokio::time::timeout(Duration::from_secs(15), rx.next())
        .await
        .map_err(|_| "no welcome from the hub".to_string())?
        .ok_or("hub closed after hello")?
        .map_err(|e| e.to_string())?;
    let w: Value = serde_json::from_str(w.to_text().unwrap_or("")).map_err(|e| e.to_string())?;
    if w["t"] != "welcome" {
        return Err(format!(
            "hub refused: {}",
            w["message"].as_str().unwrap_or("no reason")
        ));
    }
    eprintln!(
        "locutusd: linked to {} as {}",
        cfg.url,
        w["label"].as_str().unwrap_or(&address)
    );

    // 2. 派單：工作執行緒經 `out` 送訊框，連線在這裡寫出
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    let jobs = Arc::new(Jobs::default());
    loop {
        tokio::select! {
            msg = tokio::time::timeout(IDLE, rx.next()) => {
                let msg = match msg {
                    Err(_) => return Err("hub silent for 60 s".into()),
                    Ok(None) => return Err("hub closed the link".into()),
                    Ok(Some(Err(e))) => return Err(e.to_string()),
                    Ok(Some(Ok(m))) => m,
                };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => return Err("hub closed the link".into()),
                    _ => continue, // ping／pong 由函式庫處理
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["t"].as_str() {
                    Some("job") => start_job(cfg, key, &v, &jobs, &out_tx, ctl.clone(), on_usage.clone()),
                    Some("cancel") => {
                        if let Some(id) = v["id"].as_str() {
                            if let Ok(m) = jobs.0.lock() {
                                if let Some(j) = m.get(id) {
                                    j.cancel.store(true, Ordering::SeqCst);
                                }
                            }
                        }
                    }
                    Some("error") => return Err(format!("hub: {}", v["message"].as_str().unwrap_or(""))),
                    _ => {}
                }
            }
            Some(frame) = out_rx.recv() => {
                tx.send(Message::text(frame)).await.map_err(|e| e.to_string())?;
            }
        }
    }
}

fn fail(out: &mpsc::UnboundedSender<String>, id: &str, status: u16, message: &str) {
    let _ = out.send(json!({"t":"fail","id":id,"status":status,"message":message}).to_string());
}

fn start_job(
    cfg: &LinkConfig,
    key: &SigningKey,
    v: &Value,
    jobs: &Arc<Jobs>,
    out: &mpsc::UnboundedSender<String>,
    ctl: Option<Arc<Control>>,
    on_usage: Option<OnUsage>,
) {
    let id = v["id"].as_str().unwrap_or("").to_owned();
    let path = v["path"].as_str().unwrap_or("").to_owned();
    let body = v["body"].as_str().unwrap_or("").to_owned();
    if id.is_empty() {
        return;
    }
    if !PATHS.contains(&path.as_str()) {
        return fail(out, &id, 400, &format!("path {path} is not served"));
    }
    let model = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|b| b["model"].as_str().map(str::to_owned))
        .unwrap_or_default();
    let Some(info) = cfg.models.iter().find(|m| m.id == model).cloned() else {
        return fail(out, &id, 404, &format!("this node does not serve {model}"));
    };
    let fmt = if path == "messages" {
        "anthropic"
    } else {
        "openai"
    };
    if !info.formats.iter().any(|f| f == fmt) {
        return fail(
            out,
            &id,
            400,
            &format!("{model} is not served in the {fmt} format here"),
        );
    }
    if jobs.len() >= cfg.slots + QUEUE {
        return fail(out, &id, 503, "node busy");
    }
    let cancel = Arc::new(AtomicBool::new(false));
    if let Ok(mut m) = jobs.0.lock() {
        m.insert(
            id.clone(),
            Job {
                cancel: cancel.clone(),
            },
        );
    }
    let (cfg, key, jobs, out) = (cfg.clone(), key.clone(), jobs.clone(), out.clone());
    std::thread::spawn(move || {
        run_job(
            &cfg,
            &key,
            &id,
            &path,
            &body,
            &info,
            &cancel,
            &out,
            ctl.as_deref(),
            on_usage,
        );
        if let Ok(mut m) = jobs.0.lock() {
            m.remove(&id);
        }
    });
}

/// 把一個請求交給後端，串流送回，最後送收據。
#[allow(clippy::too_many_arguments)]
fn run_job(
    cfg: &LinkConfig,
    key: &SigningKey,
    id: &str,
    path: &str,
    body: &str,
    info: &ModelInfo,
    cancel: &AtomicBool,
    out: &mpsc::UnboundedSender<String>,
    ctl: Option<&Control>,
    on_usage: Option<OnUsage>,
) {
    // 按需載入的後端：先確保它在跑；平台的請求也算使用中
    if let Some(c) = ctl {
        if let Err(e) = c.begin() {
            return fail(out, id, 503, &e.to_string());
        }
    }
    let result = forward(cfg, key, id, path, body, info, cancel, out, on_usage);
    if let Some(c) = ctl {
        c.done();
    }
    if let Err(e) = result {
        fail(out, id, 502, &e);
    }
}

#[allow(clippy::too_many_arguments)]
fn forward(
    cfg: &LinkConfig,
    key: &SigningKey,
    id: &str,
    path: &str,
    body: &str,
    info: &ModelInfo,
    cancel: &AtomicBool,
    out: &mpsc::UnboundedSender<String>,
    on_usage: Option<OnUsage>,
) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(cfg.timeout))
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("{}/{path}", cfg.backend_url.trim_end_matches('/'));
    // 平台用宣告的 id；後端的模型名稱不同時改寫，請求沒指定思考程度時加上節點的預設
    // （收據的請求雜湊仍是收到的原文）
    let rename = !info.backend.is_empty() && info.backend != info.id;
    let effort = info
        .reasoning_effort
        .as_ref()
        .filter(|_| path == "chat/completions");
    let rewritten;
    let body_out = if rename || effort.is_some() {
        let mut v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
        if rename {
            v["model"] = Value::String(info.backend.clone());
        }
        if let Some(e) = effort {
            if v.get("reasoning_effort").is_none() && v.get("reasoning").is_none() {
                v["reasoning_effort"] = Value::String(e.clone());
            }
        }
        rewritten = v.to_string();
        rewritten.as_str()
    } else {
        body
    };
    let mut req = agent.post(&url).header("content-type", "application/json");
    if let Some(k) = &cfg.backend_key {
        req = req.header("authorization", &format!("Bearer {k}"));
    }
    let resp = req
        .send(body_out.as_bytes())
        .map_err(|e| format!("backend {url}: {e}"))?;
    let status = resp.status().as_u16();
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_owned();
    let _ = out.send(json!({"t":"head","id":id,"status":status,"type":ctype}).to_string());
    let mut reader = resp.into_body().into_reader();
    let mut buf = [0u8; 16 * 1024];
    let mut pending: Vec<u8> = Vec::new();
    let mut all = String::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(()); // 集線器取消：不送 end
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        pending.extend_from_slice(&buf[..n]);
        // 只送完整的 UTF-8，跨讀取邊界的多位元組字留到下一次
        let valid = match std::str::from_utf8(&pending) {
            Ok(s) => s.len(),
            Err(e) => e.valid_up_to(),
        };
        if valid > 0 {
            let chunk = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            if all.len() < 8 << 20 {
                all.push_str(&chunk);
            }
            let _ = out.send(json!({"t":"data","id":id,"chunk":chunk}).to_string());
        }
    }
    if !pending.is_empty() {
        let chunk = String::from_utf8_lossy(&pending).into_owned();
        all.push_str(&chunk);
        let _ = out.send(json!({"t":"data","id":id,"chunk":chunk}).to_string());
    }
    let (prompt, output) = if status < 300 { usage_of(&all) } else { (0, 0) };
    if let Some(f) = on_usage {
        f(prompt, output);
    }
    let address = address_of(key.verifying_key());
    let request = hex::encode(Sha256::digest(body.as_bytes()));
    let sig = personal_sign(
        key,
        &receipt_message(
            id,
            &request,
            &info.id,
            &info.sha256,
            prompt,
            output,
            &address,
        ),
    );
    let receipt = json!({
        "id": id, "request": request, "model": info.id, "model_sha256": info.sha256,
        "prompt": prompt, "output": output, "address": address, "sig": sig,
    });
    let _ = out.send(json!({"t":"end","id":id,"receipt":receipt}).to_string());
    Ok(())
}

/// 在背景保持連線：斷線後 1、2、4… 秒（最多 60 秒）重連。永不返回。
pub fn spawn(
    cfg: LinkConfig,
    key: SigningKey,
    ctl: Option<Arc<Control>>,
    on_usage: Option<OnUsage>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio runtime");
        let mut wait = 1u64;
        loop {
            let started = std::time::Instant::now();
            let r = rt.block_on(session(&cfg, &key, ctl.clone(), on_usage.clone()));
            if let Err(e) = r {
                eprintln!("locutusd: platform link: {e}; retrying in {wait} s");
            }
            // 連線維持過一段時間才算恢復正常，退避重新從 1 秒開始
            if started.elapsed() > Duration::from_secs(120) {
                wait = 1;
            }
            std::thread::sleep(Duration::from_secs(wait));
            wait = (wait * 2).min(60);
        }
    })
}

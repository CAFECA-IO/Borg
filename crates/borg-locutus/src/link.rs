//! Info: (20261219 - Luphia)
//! 平台連線（`borg-locutus-link/1`，`docs/spec/locutus-platform-link.md`）：讓 Locutus 節點成為平台
//! 模型轉接的供應節點。平台是任何執行這個協定的集線器（sinobee.ai 是第一個）。
//!
//! 節點主動以 WebSocket 連到平台的集線器並保持連線，所以不用開對外的埠。集線器派來的請求是 OpenAI／Anthropic
//! 格式的原文，節點原樣交給自己的後端（例如 Strata），串流原樣送回，結束時附上簽章的收據。
//!
//! 每個請求在自己的執行緒上讀後端（`ureq` 是阻塞式的），透過通道把訊框交給連線；連線本身在一條 tokio 執行緒上。

#[path = "report.rs"]
mod report;
#[path = "tokenize.rs"]
mod tokenize;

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

/// Info: (20261219 - Luphia) hello 的簽章網域。
pub const LINK_DOMAIN: &str = "borg-locutus-link/1";
/// Info: (20261219 - Luphia) 收據的簽章網域。
pub const RECEIPT_DOMAIN: &str = "borg-locutus-receipt/1";
/// Info: (20261219 - Luphia) 只轉送這些路徑（相對於後端的 `backend_url`）。
pub const PATHS: &[&str] = &["chat/completions", "messages"];
/// Info: (20261219 - Luphia) 多久沒收到任何訊框就重連（集線器每 20 秒 ping）。
const IDLE: Duration = Duration::from_secs(60);
/// Info: (20261219 - Luphia) 進行中的請求超過 `slots + QUEUE` 時拒絕。
pub const QUEUE: usize = 3;

/// Info: (20261219 - Luphia) hello 裡宣告的模型。
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub sha256: String,
    #[serde(default)]
    pub vision: bool,
    pub formats: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// Info: (20261219 - Luphia) 後端的模型名稱（例如 Ollama 的 `gemma4:12b`）；空的話與 `id` 相同。不送給平台。
    #[serde(skip)]
    pub backend: String,
    /// Info: (20261219 - Luphia) 節點的預設思考程度（`reasoning_effort`，例如 Gemma 4 用 `none`）：OpenAI 格式的請求沒有指定時才加上。不送給平台。
    #[serde(skip)]
    pub reasoning_effort: Option<String>,
}

impl ModelInfo {
    fn backend_id(&self) -> &str {
        if self.backend.is_empty() {
            &self.id
        } else {
            &self.backend
        }
    }
}

/// Info: (20261219 - Luphia) 後端是否就緒（`GET {backend_url}/models`；測試時換成假的）。
pub type Ready = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
pub struct LinkConfig {
    /// Info: (20261219 - Luphia) 集線器的位址，由平台公布，例如 `wss://<平台>/locutus/link`。
    pub url: String,
    /// Info: (20261219 - Luphia) 預期的集線器名稱（challenge 的 `hub`）；`None` 時是 `url` 的主機名稱。
    pub hub: Option<String>,
    pub models: Vec<ModelInfo>,
    pub slots: usize,
    /// Info: (20261219 - Luphia) 後端的 OpenAI 相容根位址，例如 `http://127.0.0.1:8080/v1`。
    pub backend_url: String,
    /// Info: (20261219 - Luphia) 後端需要的金鑰（Strata `--api-key`）。
    pub backend_key: Option<String>,
    /// Info: (20261219 - Luphia) 單一請求的上限（含串流）。
    pub timeout: Duration,
    pub agent: String,
    /// Info: (20261219 - Luphia) 有設定時，後端就緒才連集線器；連線中連續 [`READY_MISSES`] 次檢查不到就斷線，就緒後再連。
    pub ready: Option<Ready>,
    /// Info: (20261219 - Luphia) 設為 true 時收尾：不再接新的請求，等進行中的請求最多 `grace`，然後關閉連線、不再重連。
    pub stop: Arc<AtomicBool>,
    pub grace: Duration,
}

/// Info: (20261219 - Luphia) 連線中連續幾次檢查不到後端才算停了（後端忙碌時單次檢查可能逾時）。
pub const READY_MISSES: u32 = 3;
/// Info: (20261219 - Luphia) 就緒檢查的間隔。
const READY_POLL: Duration = Duration::from_secs(2);
/// Info: (20261219 - Luphia) 連線中多久看一次後端與收尾的狀態。
const TICK: Duration = Duration::from_millis(250);

/// Info: (20261219 - Luphia) 用量回報給呼叫端（寫進節點的計量）。
pub type OnUsage = Arc<dyn Fn(u64, u64) + Send + Sync>;

/// Info: (20261219 - Luphia) 預期的集線器名稱：設定的 `hub`，沒設定時是 `url` 的主機名稱（不含埠）。
pub fn expected_hub(cfg: &LinkConfig) -> Option<String> {
    cfg.hub.clone().or_else(|| {
        cfg.url
            .parse::<tokio_tungstenite::tungstenite::http::Uri>()
            .ok()
            .and_then(|u| u.host().map(str::to_owned))
    })
}

/// Info: (20261219 - Luphia) hello 簽署的文字。
pub fn hello_message(hub: &str, nonce: &str, address: &str, ts: u64) -> String {
    format!(
        "{LINK_DOMAIN}\nhub:{hub}\nnonce:{nonce}\naddress:{}\nts:{ts}",
        address.to_ascii_lowercase()
    )
}

/// Info: (20261219 - Luphia) 收據簽署的文字。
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

/// Info: (20261219 - Luphia)
/// 從後端的回應文字找出用量：非串流的 `usage`，或串流中最後一個帶用量的事件。
/// OpenAI：`prompt_tokens`／`completion_tokens`；Anthropic：`input_tokens`（含快取）／`output_tokens`。
pub fn usage_of(text: &str) -> (u64, u64) {
    let mut s = UsageScan::default();
    s.feed(text);
    s.finish()
}

/// Info: (20261219 - Luphia)
/// 邊讀邊找用量：串流的用量在最後一個事件，回應再長也不能漏掉。
/// 逐行看 SSE 的 `data:`；整份是一個 JSON（非串流）時在結束時解析，只保留前 [`UsageScan::WHOLE`] 位元組。
#[derive(Default)]
pub struct UsageScan {
    whole: String,
    whole_cut: bool,
    line: String,
    line_cut: bool,
    out: (u64, u64),
}

impl UsageScan {
    /// Info: (20261219 - Luphia) 非串流回應最多保留多少來解析；單行超過這個長度也放棄那一行。
    const WHOLE: usize = 8 << 20;

    pub fn feed(&mut self, chunk: &str) {
        if !self.whole_cut {
            if self.whole.len() + chunk.len() <= Self::WHOLE {
                self.whole.push_str(chunk);
            } else {
                self.whole_cut = true;
                self.whole = String::new();
            }
        }
        let mut rest = chunk;
        while let Some(i) = rest.find('\n') {
            if !self.line_cut {
                self.line.push_str(&rest[..i]);
                let line = std::mem::take(&mut self.line);
                self.take_line(&line);
            }
            self.line.clear();
            self.line_cut = false;
            rest = &rest[i + 1..];
        }
        if !self.line_cut {
            if self.line.len() + rest.len() <= Self::WHOLE {
                self.line.push_str(rest);
            } else {
                self.line_cut = true;
                self.line.clear();
            }
        }
    }

    fn take_line(&mut self, line: &str) {
        let Some(d) = line.strip_prefix("data:") else {
            return;
        };
        if !d.contains("usage") {
            return;
        }
        if let Ok(v) = serde_json::from_str::<Value>(d.trim()) {
            take_usage(&v, &mut self.out);
        }
    }

    pub fn finish(mut self) -> (u64, u64) {
        if !self.whole_cut {
            if let Ok(v) = serde_json::from_str::<Value>(&self.whole) {
                let mut out = (0, 0);
                take_usage(&v, &mut out);
                return out;
            }
        }
        let line = std::mem::take(&mut self.line);
        self.take_line(&line);
        self.out
    }
}

fn take_usage(v: &Value, out: &mut (u64, u64)) {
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
}

/// Info: (20261219 - Luphia) 一個進行中的請求。
struct Job {
    cancel: Arc<AtomicBool>,
}

/// Info: (20261219 - Luphia) 共用的狀態：進行中的請求。
struct Jobs {
    active: Mutex<HashMap<String, Job>>,
    confirm_cancel: bool,
}

impl Jobs {
    fn len(&self) -> usize {
        self.active.lock().map(|m| m.len()).unwrap_or(0)
    }
}

/// Info: (20261219 - Luphia) 連線一次直到斷線（回傳原因）。`Ok` 只在收尾完成時回傳。`down` 是後端連續檢查不到的旗標。
async fn session(
    cfg: &LinkConfig,
    key: &SigningKey,
    ctl: Option<Arc<Control>>,
    on_usage: Option<OnUsage>,
    down: &AtomicBool,
) -> Result<(), String> {
    let (ws, _) = tokio_tungstenite::connect_async(cfg.url.as_str())
        .await
        .map_err(|e| format!("connect {}: {e}", cfg.url))?;
    let (mut tx, mut rx) = ws.split();
    let address = address_of(key.verifying_key());

    // Info: (20261219 - Luphia) 1. challenge → hello → welcome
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
    // Info: (20261219 - Luphia) 只簽給設定的平台。別的平台轉來的 challenge 不簽，否則對方能拿這個簽章冒充節點去那個平台接單。
    let want = expected_hub(cfg).ok_or_else(|| format!("no host name in {}", cfg.url))?;
    if !hub.eq_ignore_ascii_case(&want) {
        return Err(format!(
            "the hub calls itself {hub:?}, expected {want:?}; not signing (set [platform] hub if that is the platform's name)"
        ));
    }
    let ts = now_s();
    let sig = personal_sign(key, &hello_message(&hub, &nonce, &address, ts));
    let reporting = ch["reports"] == true && ctl.is_none();
    if !reporting && report::startup().is_some() {
        return Err("waiting for backend before linking to a legacy hub".into());
    }
    // Info: (20270102 - Luphia) 只有具備 Strata 對話分詞介面的常駐節點才協商此擴充。
    let can_tokenize = reporting
        && ch["tokenize"] == true
        && std::env::var("LOCUTUS_STRATA_TOKENIZE").as_deref() == Ok("1");
    let hello = json!({
        "tokenize": can_tokenize,
        "reports": reporting,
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

    // Info: (20261219 - Luphia) 2. 派單：工作執行緒經 `out` 送訊框，連線在這裡寫出
    let (out_tx, mut out_rx) = mpsc::unbounded_channel::<String>();
    // Info: (20261219 - Luphia) 用獨立的阻塞工作查詢後端，慢回應不阻塞收據、取消與串流。
    let mut reports = tokio::time::interval(Duration::from_secs(8));
    let mut probe = None;
    let mut previous = String::new();
    let jobs = Arc::new(Jobs {
        active: Mutex::default(),
        confirm_cancel: can_tokenize,
    });
    let mut tick = tokio::time::interval(TICK);
    let mut last_frame = tokio::time::Instant::now();
    // Info: (20261219 - Luphia) 收尾：`Some(期限)` 之後不接新的請求
    let mut draining: Option<tokio::time::Instant> = None;
    loop {
        tokio::select! {
            _ = reports.tick(), if reporting && draining.is_none() && probe.is_none() => {
                let config = cfg.clone();
                probe = Some(tokio::task::spawn_blocking(move || report::snapshot(&config)));
            }
            result = async { probe.as_mut().unwrap().await }, if probe.is_some() => {
                probe = None;
                if draining.is_none() {
                    let snapshot = result.map_err(|e| e.to_string())?;
                    if previous != snapshot.diagnostic {
                        eprintln!("locutusd: model report {}", snapshot.diagnostic);
                        previous = snapshot.diagnostic;
                    }
                    tx.send(Message::text(snapshot.frame)).await.map_err(|e| e.to_string())?;
                }
            }
            _ = tick.tick() => {
                if last_frame.elapsed() > IDLE {
                    return Err("hub silent for 60 s".into());
                }
                if down.load(Ordering::SeqCst) && report::startup().is_none() {
                    return Err("backend stopped".into());
                }
                if draining.is_none() && cfg.stop.load(Ordering::SeqCst) {
                    eprintln!("locutusd: stopping; {} request(s) in flight", jobs.len());
                    if reporting {
                        tx.send(Message::text(r#"{"t":"report","models":[]}"#)).await.map_err(|e| e.to_string())?;
                    }
                    draining = Some(tokio::time::Instant::now() + cfg.grace);
                }
                if let Some(deadline) = draining {
                    let late = tokio::time::Instant::now() >= deadline;
                    if late {
                        // Info: (20261219 - Luphia) 逾時：停掉剩下的請求，各回一個 fail（工作執行緒看到取消後不再送訊框）
                        let left: Vec<String> = jobs.active.lock().map(|mut m| {
                            m.drain().map(|(id, j)| { j.cancel.store(true, Ordering::SeqCst); id }).collect()
                        }).unwrap_or_default();
                        for id in left {
                            let f = json!({"t":"fail","id":id,"status":503,"message":"node shutting down"});
                            let _ = tx.send(Message::text(f.to_string())).await;
                        }
                    }
                    if late || (jobs.len() == 0 && out_rx.is_empty()) {
                        let _ = tx.send(Message::Close(None)).await;
                        return Ok(());
                    }
                }
            }
            msg = rx.next() => {
                last_frame = tokio::time::Instant::now();
                let msg = match msg {
                    None => return Err("hub closed the link".into()),
                    Some(Err(e)) => return Err(e.to_string()),
                    Some(Ok(m)) => m,
                };
                let text = match msg {
                    Message::Text(t) => t.to_string(),
                    Message::Close(_) => return Err("hub closed the link".into()),
                    _ => continue, // Info: (20261219 - Luphia) ping／pong 由函式庫處理
                };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["t"].as_str() {
                    Some("tokenize") if can_tokenize => {
                        if draining.is_some() || cfg.stop.load(Ordering::SeqCst) || report::startup().is_some() {
                            if let Some(id) = v["id"].as_str() {
                                fail(&out_tx, id, 503, "tokenizer unavailable");
                            }
                        } else {
                            tokenize::start(cfg, &v, &out_tx);
                        }
                    }
                    Some("job") if draining.is_some() || cfg.stop.load(Ordering::SeqCst) => {
                        if let Some(id) = v["id"].as_str() {
                            fail(&out_tx, id, 503, "node shutting down");
                        }
                    }
                    Some("job") if report::startup().is_some() => {
                        if let Some(id) = v["id"].as_str() {
                            fail(&out_tx, id, 503, "node starting");
                        }
                    }
                    Some("job") => start_job(cfg, key, &v, &jobs, &out_tx, ctl.clone(), on_usage.clone()),
                    Some("cancel") => {
                        if let Some(id) = v["id"].as_str() {
                            if let Ok(m) = jobs.active.lock() {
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
    if let Ok(mut m) = jobs.active.lock() {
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
        if let Ok(mut m) = jobs.active.lock() {
            m.remove(&id);
        }
        // Info: (20270102 - Luphia) 阻塞讀取結束才可交還槽位。取消時不產生收據。
        if jobs.confirm_cancel && cancel.load(Ordering::SeqCst) {
            let _ = out.send(json!({"t":"cancelled","id":id}).to_string());
        }
    });
}

/// Info: (20261219 - Luphia) 把一個請求交給後端，串流送回，最後送收據。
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
    // Info: (20261219 - Luphia) 按需載入的後端：先確保它在跑；平台的請求也算使用中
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
        if !cancel.load(Ordering::SeqCst) {
            fail(out, id, 502, &e);
        }
    }
}

// Info: (20270102 - Luphia) 分詞與推理套用相同的後端模型名稱與思考設定。收據仍使用平台派單原文。
fn backend_body<'a>(
    body: &'a str,
    path: &str,
    info: &ModelInfo,
) -> Result<std::borrow::Cow<'a, str>, String> {
    let rename = info.backend_id() != info.id;
    if !rename && info.reasoning_effort.is_none() {
        return Ok(body.into());
    }
    let mut v: Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    if rename {
        v["model"] = Value::String(info.backend_id().to_owned());
    }
    if let Some(e) = &info.reasoning_effort {
        default_effort(&mut v, path, e);
    }
    Ok(v.to_string().into())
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
    let body_out = backend_body(body, path, info)?;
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
    // Info: (20270102 - Luphia) 取消之後不再送出資料或收據，退出工作時再向支援取消確認的集線器回覆。
    let cancelled = || cancel.load(Ordering::SeqCst);
    if cancelled() {
        return Ok(());
    }
    let _ = out.send(json!({"t":"head","id":id,"status":status,"type":ctype}).to_string());
    let mut reader = resp.into_body().into_reader();
    let mut buf = [0u8; 16 * 1024];
    let mut pending: Vec<u8> = Vec::new();
    let mut scan = UsageScan::default();
    loop {
        if cancelled() {
            return Ok(()); // Info: (20261219 - Luphia) 集線器取消：不送 end
        }
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        if cancelled() {
            return Ok(());
        }
        pending.extend_from_slice(&buf[..n]);
        // Info: (20261219 - Luphia) 只送完整的 UTF-8，跨讀取邊界的多位元組字留到下一次
        let valid = match std::str::from_utf8(&pending) {
            Ok(s) => s.len(),
            Err(e) => e.valid_up_to(),
        };
        if valid > 0 {
            let chunk = String::from_utf8_lossy(&pending[..valid]).into_owned();
            pending.drain(..valid);
            scan.feed(&chunk);
            let _ = out.send(json!({"t":"data","id":id,"chunk":chunk}).to_string());
        }
    }
    if !pending.is_empty() {
        let chunk = String::from_utf8_lossy(&pending).into_owned();
        scan.feed(&chunk);
        let _ = out.send(json!({"t":"data","id":id,"chunk":chunk}).to_string());
    }
    let usage = scan.finish();
    let (prompt, output) = if status < 300 { usage } else { (0, 0) };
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
    if cancelled() {
        return Ok(());
    }
    let _ = out.send(json!({"t":"end","id":id,"receipt":receipt}).to_string());
    Ok(())
}

/// Info: (20261219 - Luphia)
/// 請求沒有指定思考程度時，加上節點的預設（`none`、`low`、`medium`、`high`）。
/// OpenAI 格式是 `reasoning_effort`；Anthropic 格式是 `output_config.effort`，`none` 是 `thinking: disabled`
/// （Strata 的 `/v1/messages` 接受的寫法）。
pub fn default_effort(v: &mut Value, path: &str, effort: &str) {
    if path == "messages" {
        let has_effort = v
            .get("output_config")
            .and_then(|o| o.get("effort"))
            .is_some();
        if v.get("thinking").is_some() || has_effort {
            return;
        }
        if effort == "none" {
            v["thinking"] = json!({"type": "disabled"});
        } else {
            if !v.get("output_config").is_some_and(Value::is_object) {
                v["output_config"] = json!({});
            }
            v["output_config"]["effort"] = Value::String(effort.to_owned());
        }
    } else if v.get("reasoning_effort").is_none() && v.get("reasoning").is_none() {
        v["reasoning_effort"] = Value::String(effort.to_owned());
    }
}

/// Info: (20261219 - Luphia) 等 `d`，收尾旗標設了就提早回來（回傳是否該停）。
fn pause(stop: &AtomicBool, d: Duration) -> bool {
    let until = std::time::Instant::now() + d;
    while std::time::Instant::now() < until {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100).min(d));
    }
    stop.load(Ordering::SeqCst)
}

/// Info: (20261219 - Luphia) 在背景保持連線：斷線後 1、2、4… 秒（最多 60 秒）重連。`cfg.stop` 設了之後收尾並返回。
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
        // Info: (20261219 - Luphia) 後端的看門狗：連線中連續檢查不到就設 `down`，連線看到後斷線
        let down = Arc::new(AtomicBool::new(false));
        if let Some(ready) = cfg.ready.clone() {
            let (down, stop) = (down.clone(), cfg.stop.clone());
            std::thread::spawn(move || {
                let mut misses = 0u32;
                while !pause(&stop, READY_POLL) {
                    misses = if report::startup().is_some() || ready() {
                        0
                    } else {
                        misses + 1
                    };
                    down.store(misses >= READY_MISSES, Ordering::SeqCst);
                }
            });
        }
        let mut wait = 1u64;
        let mut waiting = false;
        loop {
            if cfg.stop.load(Ordering::SeqCst) {
                return;
            }
            // Info: (20261219 - Luphia) 有啟動階段時可先回報進度，舊版集線器仍等待就緒
            if let Some(ready) = &cfg.ready {
                if report::startup().is_none() && !ready() {
                    if !waiting {
                        eprintln!("locutusd: platform link: waiting for the backend");
                        waiting = true;
                    }
                    pause(&cfg.stop, READY_POLL);
                    continue;
                }
                if waiting {
                    eprintln!("locutusd: backend ready");
                }
                waiting = false;
                down.store(false, Ordering::SeqCst);
            }
            let started = std::time::Instant::now();
            match rt.block_on(session(&cfg, &key, ctl.clone(), on_usage.clone(), &down)) {
                Ok(()) => {
                    eprintln!("locutusd: platform link closed");
                    return;
                }
                Err(e) => eprintln!("locutusd: platform link: {e}; retrying in {wait} s"),
            }
            // Info: (20261219 - Luphia) 連線維持過一段時間才算恢復正常，退避重新從 1 秒開始
            if started.elapsed() > Duration::from_secs(120) {
                wait = 1;
            }
            if pause(&cfg.stop, Duration::from_secs(wait)) {
                return;
            }
            wait = (wait * 2).min(60);
        }
    })
}

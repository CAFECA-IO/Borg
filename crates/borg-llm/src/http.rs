//! Info: (20261219 - Luphia)
//! 開發用的 Locutus 後端：任何 OpenAI 相容的 `/v1/chat/completions` 伺服器
//! （llama.cpp 的 llama-server、Ollama、vLLM、LM Studio）。
//!
//! Locutus 節點（L1，`/borg/locutus/1` over libp2p、簽章與計量）完成前，以這個「免費模式」開發；
//! 同一個後端也可以當成離線後備模型（指向本機的小模型）。

use crate::pool::{LlmReply, LlmRequest, Locutus, LocutusError};
use crate::{Price, Route, Section, Usage};
use std::time::Duration;

pub struct HttpLocutus {
    id: String,
    kind: Route,
    base_url: String,
    model: String,
    api_key: Option<String>,
    price: Price,
    reasoning_effort: Option<String>,
    vision: bool,
}

impl HttpLocutus {
    /// Info: (20261219 - Luphia) `base_url` 例如 `http://127.0.0.1:8080/v1`；`model` 是伺服器上的模型名稱。
    pub fn new(
        id: impl Into<String>,
        kind: Route,
        base_url: impl Into<String>,
        model: impl Into<String>,
    ) -> HttpLocutus {
        HttpLocutus {
            id: id.into(),
            kind,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            model: model.into(),
            api_key: None,
            price: Price {
                input_per_mtok: 0,
                cached_per_mtok: 0,
                output_per_mtok: 0,
                cache_ttl_s: 300,
            },
            reasoning_effort: None,
            vision: false,
        }
    }

    /// Info: (20261219 - Luphia) 這個端點的模型能看圖片。
    pub fn with_vision(mut self, v: bool) -> HttpLocutus {
        self.vision = v;
        self
    }

    /// Info: (20261219 - Luphia)
    /// 送出 `reasoning_effort`（例如 Ollama 的思考模型用 `"none"` 關閉思考）。只對支援的伺服器設定：
    /// 有些伺服器遇到不認識的欄位會拒絕請求。
    pub fn with_reasoning_effort(mut self, effort: impl Into<String>) -> HttpLocutus {
        self.reasoning_effort = Some(effort.into());
        self
    }

    /// Info: (20261219 - Luphia) 前後的空白與換行會去掉（從檔案或環境變數讀來的金鑰常帶換行）。
    pub fn with_api_key(mut self, key: impl Into<String>) -> HttpLocutus {
        self.api_key = Some(key.into().trim().to_owned());
        self
    }

    pub fn with_price(mut self, p: Price) -> HttpLocutus {
        self.price = p;
        self
    }
}

pub(crate) fn join(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|s| format!("## {}\n{}", s.name, s.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Info: (20261219 - Luphia) 組成 OpenAI 相容的請求本文：快取標記之前的段落放 system，之後放 user，讓伺服器的前綴快取生效。
pub fn chat_body(model: &str, req: &LlmRequest) -> serde_json::Value {
    // Info: (20261219 - Luphia) 有圖片時，使用者訊息改成 OpenAI 的多段內容：文字之後依序是圖片（data URL）
    let user = if req.images.is_empty() {
        serde_json::Value::String(join(req.prompt.rest()))
    } else {
        let mut parts = vec![serde_json::json!({"type": "text", "text": join(req.prompt.rest())})];
        for im in &req.images {
            parts.push(
                serde_json::json!({"type": "image_url", "image_url": {"url": im.data_url()}}),
            );
        }
        serde_json::Value::Array(parts)
    };
    let mut body = serde_json::json!({
        "model": model,
        "messages": [
            {"role": "system", "content": join(req.prompt.prefix())},
            {"role": "user", "content": user},
        ],
        "max_tokens": req.max_tokens,
        "temperature": 0,
        "cache_prompt": true,
    });
    if let Some(schema) = &req.schema {
        body["response_format"] = serde_json::json!({
            "type": "json_schema",
            "json_schema": {"name": "action", "strict": true, "schema": schema},
        });
    }
    body
}

/// Info: (20261219 - Luphia) 解析回覆本文。
pub fn parse_reply(v: &serde_json::Value) -> Result<LlmReply, LocutusError> {
    let choice = &v["choices"][0];
    let msg = &choice["message"];
    let text = msg["content"].as_str().unwrap_or_default().to_owned();
    if text.trim().is_empty() {
        // Info: (20261219 - Luphia) 思考模型（Gemma 4、Qwen3…）可能把 max_tokens 全花在思考上，答案是空的
        let thought = ["reasoning", "reasoning_content", "thinking"]
            .iter()
            .any(|k| msg[k].as_str().is_some_and(|s| !s.is_empty()));
        let finish = choice["finish_reason"].as_str().unwrap_or("?");
        return Err(LocutusError::Rejected(if thought {
            format!(
                "empty answer: the model spent its output on reasoning (finish_reason={finish}); \
                 disable thinking (reasoning_effort = \"none\") or raise max_tokens"
            )
        } else {
            format!(
                "empty answer (finish_reason={finish}): {}",
                truncate(&v.to_string(), 200)
            )
        }));
    }
    let u = &v["usage"];
    let reasoning = ["reasoning_content", "reasoning", "thinking"]
        .iter()
        .find_map(|k| msg[k].as_str().filter(|s| !s.is_empty()))
        .unwrap_or_default()
        .to_owned();
    Ok(LlmReply {
        text,
        reasoning,
        reported: Usage {
            tokens_in: u["prompt_tokens"].as_u64().unwrap_or(0),
            tokens_cached: u["prompt_tokens_details"]["cached_tokens"]
                .as_u64()
                .unwrap_or(0),
            tokens_out: u["completion_tokens"].as_u64().unwrap_or(0),
        },
    })
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl Locutus for HttpLocutus {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> Route {
        self.kind
    }
    fn price(&self) -> Price {
        self.price
    }
    fn vision(&self) -> bool {
        self.vision
    }
    fn model(&self) -> &str {
        &self.model
    }

    fn complete(&mut self, req: &LlmRequest, timeout: Duration) -> Result<LlmReply, LocutusError> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .http_status_as_error(false)
            .build()
            .into();
        let mut body = chat_body(&self.model, req);
        if let Some(e) = &self.reasoning_effort {
            body["reasoning_effort"] = serde_json::json!(e);
        }
        let body = body.to_string();
        let mut r = agent
            .post(&format!("{}/chat/completions", self.base_url))
            .header("Content-Type", "application/json")
            .header("Idempotency-Key", &req.idem_key.to_hex());
        if let Some(k) = &self.api_key {
            // Info: (20261219 - Luphia) HTTP 標頭只能放可見的 ASCII：範例裡的「…」、全形字元或夾在中間的空白都會讓請求送不出去
            if k.is_empty() || !k.bytes().all(|b| b.is_ascii_graphic()) {
                return Err(LocutusError::Rejected(
                    "the API key is empty or has characters that cannot go in an HTTP header \
                     (a placeholder such as \"sk-…\", a quote or a space?): check the key's environment variable"
                        .into(),
                ));
            }
            r = r.header("Authorization", &format!("Bearer {k}"));
        }
        let mut resp = r.send(body.as_bytes()).map_err(|e| match e {
            ureq::Error::Timeout(_) => LocutusError::Timeout,
            other => LocutusError::Unreachable(other.to_string()),
        })?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| LocutusError::Unreachable(e.to_string()))?;
        if status >= 500 || status == 429 {
            return Err(LocutusError::Unreachable(format!(
                "HTTP {status}{}",
                if text.trim().is_empty() {
                    String::new()
                } else {
                    format!(": {}", truncate(&text, 160))
                }
            )));
        }
        if status >= 400 {
            return Err(LocutusError::Rejected(format!(
                "HTTP {status}: {}",
                truncate(&text, 200)
            )));
        }
        let v: serde_json::Value = serde_json::from_str(&text)
            .map_err(|e| LocutusError::Rejected(format!("bad JSON: {e}")))?;
        parse_reply(&v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Prompt;
    use borg_types::sha256;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn req() -> LlmRequest {
        LlmRequest {
            model: "drone-lm".into(),
            prompt: Prompt::new(
                vec![Section::public("directive", "rules")],
                vec![Section::private("task", "hi")],
            )
            .unwrap(),
            max_tokens: 64,
            schema: Some(serde_json::json!({"type": "object"})),
            idem_key: sha256(b"k"),
            images: vec![],
        }
    }

    #[test]
    fn images_become_content_parts() {
        let mut r = req();
        r.images = vec![crate::Image {
            mime: "image/png".into(),
            data: vec![0x89, b'P', b'N', b'G'],
        }];
        let b = chat_body("m", &r);
        let parts = b["messages"][1]["content"].as_array().unwrap();
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(
            parts[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw=="
        );
    }

    #[test]
    fn body_layout() {
        let b = chat_body("m", &req());
        assert_eq!(b["messages"][0]["content"], "## directive\nrules");
        assert_eq!(b["messages"][1]["content"], "## task\nhi");
        assert_eq!(b["response_format"]["type"], "json_schema");
        assert_eq!(b["temperature"], 0);
    }

    /// Info: (20261219 - Luphia) 一個只回固定 JSON 的 HTTP 伺服器，順便記下收到的請求。
    fn server(status: u16, body: &'static str) -> (String, std::sync::mpsc::Receiver<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Some(Ok(mut c)) = l.incoming().next() {
                let mut buf = vec![0u8; 65536];
                let mut got = Vec::new();
                loop {
                    let n = c.read(&mut buf).unwrap_or(0);
                    got.extend_from_slice(&buf[..n]);
                    let s = String::from_utf8_lossy(&got).to_string();
                    if let Some(i) = s.find("\r\n\r\n") {
                        let len = s[..i]
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap_or(0))
                            })
                            .unwrap_or(0);
                        if got.len() >= i + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                tx.send(String::from_utf8_lossy(&got).into_owned()).ok();
                let _ = write!(c, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        (url, rx)
    }

    #[test]
    fn talks_to_an_openai_compatible_server() {
        let (url, rx) = server(
            200,
            r#"{"choices":[{"message":{"content":"{\"action\":\"done\",\"summary\":\"ok\"}"}}],"usage":{"prompt_tokens":12,"completion_tokens":7}}"#,
        );
        let mut l = HttpLocutus::new("dev", Route::Public, url, "qwen").with_api_key("k-1");
        let r = l.complete(&req(), Duration::from_secs(5)).unwrap();
        assert_eq!(r.text, r#"{"action":"done","summary":"ok"}"#);
        assert_eq!(r.reported.tokens_in, 12);
        let sent = rx.recv().unwrap();
        assert!(sent.starts_with("POST /v1/chat/completions"));
        assert!(sent.to_ascii_lowercase().contains("idempotency-key: "));
        assert!(sent.contains("Bearer k-1"));
    }

    #[test]
    fn errors_map_to_failover_kinds() {
        let (url, _rx) = server(503, "{}");
        let mut l = HttpLocutus::new("dev", Route::Public, url, "m");
        assert!(matches!(
            l.complete(&req(), Duration::from_secs(5)),
            Err(LocutusError::Unreachable(_))
        ));
        let (url, _rx) = server(400, r#"{"error":"bad"}"#);
        let mut l = HttpLocutus::new("dev", Route::Public, url, "m");
        assert!(matches!(
            l.complete(&req(), Duration::from_secs(5)),
            Err(LocutusError::Rejected(_))
        ));
        let mut l = HttpLocutus::new("dev", Route::Public, "http://127.0.0.1:9/v1", "m");
        assert!(matches!(
            l.complete(&req(), Duration::from_secs(2)),
            Err(LocutusError::Unreachable(_))
        ));
    }

    #[test]
    fn empty_answers_explain_reasoning_and_effort_is_sent() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"choices":[{"message":{"content":"","reasoning":"let me think"},"finish_reason":"length"}]}"#,
        )
        .unwrap();
        match parse_reply(&v) {
            Err(LocutusError::Rejected(m)) => {
                assert!(m.contains("reasoning") && m.contains("length"), "{m}")
            }
            other => panic!("{other:?}"),
        }
        let v: serde_json::Value = serde_json::from_str(
            r#"{"choices":[{"message":{"content":""},"finish_reason":"stop"}]}"#,
        )
        .unwrap();
        assert!(parse_reply(&v).is_err());
    }

    #[test]
    fn reasoning_is_kept_for_billing() {
        let v: serde_json::Value = serde_json::from_str(
            r#"{"choices":[{"message":{"content":"ok","reasoning_content":"let me think"}}],"usage":{"prompt_tokens":9,"completion_tokens":7}}"#,
        )
        .unwrap();
        let r = parse_reply(&v).unwrap();
        assert_eq!(
            (r.text.as_str(), r.reasoning.as_str()),
            ("ok", "let me think")
        );
        assert_eq!(r.billable_output(), "let me think\nok");
    }
}

//! Info: (20270102 - Luphia) 使用推理服務已載入的分詞器。只回傳長度，不轉送 token ID、原文或後端錯誤。
use super::{backend_body, fail, LinkConfig};
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::{mpsc, Semaphore};

// Info: (20270102 - Luphia) CPU 分詞不佔 GPU 槽位。跨連線共用上限，取消或重連也不能耗盡執行緒。
static WORKERS: Semaphore = Semaphore::const_new(2);
const PATH: &str = "chat/completions";

#[derive(Deserialize)]
struct Count {
    count: u64,
    max_model_len: u64,
}

pub(super) fn start(cfg: &LinkConfig, frame: &Value, out: &mpsc::UnboundedSender<String>) {
    let Some(id) = frame["id"]
        .as_str()
        .filter(|v| !v.is_empty() && v.len() <= 128)
    else {
        return;
    };
    let Some(body) = frame["body"].as_str().filter(|_| frame["path"] == PATH) else {
        return fail(out, id, 400, "expected a chat request");
    };
    let Ok(permit) = WORKERS.try_acquire() else {
        return fail(out, id, 503, "tokenizer busy");
    };
    let (cfg, id, body, out) = (cfg.clone(), id.to_owned(), body.to_owned(), out.clone());
    tokio::task::spawn_blocking(move || {
        let result = count(&cfg, &body);
        drop(permit);
        match result {
            Ok(result) => {
                let _ = out.send(json!({"t":"tokenized","id":id,"count":result.count,"context":result.max_model_len}).to_string());
            }
            Err(400) => fail(&out, &id, 400, "invalid chat request for tokenizer"),
            Err(_) => fail(&out, &id, 503, "tokenizer unavailable"),
        }
    });
}

fn count(cfg: &LinkConfig, body: &str) -> Result<Count, u16> {
    let v: Value = serde_json::from_str(body).map_err(|_| 400u16)?;
    let model = v["model"].as_str().ok_or(400u16)?;
    let info = cfg
        .models
        .iter()
        .find(|m| m.id == model && m.formats.iter().any(|f| f == "openai"))
        .ok_or(400u16)?;
    if !v["messages"].is_array() || v.get("prompt").is_some() || v.get("content").is_some() {
        return Err(400);
    }
    let body = backend_body(body, PATH, info).map_err(|_| 400u16)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(cfg.timeout.min(Duration::from_secs(25))))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let url = format!("{}/tokenize", cfg.backend_url.trim_end_matches('/'));
    let mut req = agent.post(&url).header("content-type", "application/json");
    if let Some(k) = &cfg.backend_key {
        req = req.header("authorization", &format!("Bearer {k}"));
    }
    let mut resp = req.send(body.as_bytes()).map_err(|_| 503u16)?;
    match resp.status().as_u16() {
        200 => {}
        400 | 413 | 422 => return Err(400),
        _ => return Err(503),
    }
    // Info: (20270102 - Luphia) Strata 0.2.47 一併回傳完整 ID 陣列，限制讀取量並略過無需保留的欄位。
    let data = resp
        .body_mut()
        .with_config()
        .limit(16 << 20)
        .read_to_vec()
        .map_err(|_| 503u16)?;
    let count: Count = serde_json::from_slice(&data).map_err(|_| 503u16)?;
    if count.count == 0 || count.max_model_len <= 8 {
        return Err(503);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{atomic::AtomicBool, Arc};

    fn config(url: String) -> LinkConfig {
        let mut model: super::super::ModelInfo = serde_json::from_value(json!({
            "id":"advertised","sha256":"ab","formats":["openai"],"context":262144
        }))
        .unwrap();
        model.backend = "actual".into();
        model.reasoning_effort = Some("low".into());
        LinkConfig {
            url: String::new(),
            hub: None,
            models: vec![model],
            slots: 1,
            backend_url: url,
            backend_key: Some("local-test".into()),
            timeout: Duration::from_secs(3),
            agent: String::new(),
            ready: None,
            stop: Arc::new(AtomicBool::new(false)),
            grace: Duration::ZERO,
        }
    }

    #[test]
    fn refuses_unserved_or_non_chat_inputs_before_http() {
        let cfg = config("http://127.0.0.1:0".into());
        for bad in [
            json!({"model":"missing","messages":[]}),
            json!({"model":"advertised","prompt":"raw"}),
            json!({"model":"advertised","messages":[],"prompt":"raw"}),
        ] {
            assert_eq!(count(&cfg, &bad.to_string()).err(), Some(400));
        }
    }

    #[tokio::test]
    async fn counts_the_backend_chat_without_forwarding_ids_or_backend_details() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let cfg = config(format!("http://{}/v1/", listener.local_addr().unwrap()));
        let request = json!({"model":"advertised","messages":[{"role":"user","content":"本季的帳目"}],
            "tools":[{"type":"function","function":{"name":"total"}}],"tool_choice":"required",
            "response_format":{"type":"json_object"}});
        let mut expected = request.clone();
        expected["model"] = json!("actual");
        expected["reasoning_effort"] = json!("low");
        let server = std::thread::spawn(move || {
            for (status, reply) in [
                (
                    200,
                    r#"{"count":260521,"tokens":[91,22,8],"max_model_len":262144,"token_strs":null}"#,
                ),
                (200, r#"{"count":true,"max_model_len":8}"#),
                (400, "input or backend details"),
                (401, "credentials"),
                (503, "busy"),
            ] {
                let (mut s, _) = listener.accept().unwrap();
                let mut rd = BufReader::new(&s);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(rd.read_line(&mut headers).unwrap() > 0);
                }
                let headers = headers.to_lowercase();
                assert!(headers.starts_with("post /v1/tokenize "));
                assert!(headers.contains("authorization: bearer local-test"));
                let n = headers
                    .lines()
                    .find_map(|v| v.strip_prefix("content-length: "))
                    .unwrap()
                    .parse()
                    .unwrap();
                let mut body = vec![0; n];
                rd.read_exact(&mut body).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), expected);
                write!(s,"HTTP/1.1 {status} Status\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len()).unwrap();
            }
        });
        let (tx, mut rx) = mpsc::unbounded_channel();
        let frame = json!({"id":"p","path":PATH,"body":request.to_string()});
        start(
            &cfg,
            &json!({"id":"p","path":"messages","body":request.to_string()}),
            &tx,
        );
        assert!(rx.recv().await.unwrap().contains("expected a chat"));
        for code in [200, 503, 400, 503, 503] {
            start(&cfg, &frame, &tx);
            let result: Value = serde_json::from_str(
                &tokio::time::timeout(Duration::from_secs(6), rx.recv())
                    .await
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
            if code == 200 {
                assert_eq!(
                    result,
                    json!({"t":"tokenized","id":"p","count":260521,"context":262144})
                );
            } else {
                assert_eq!(result["t"], "fail");
                assert_eq!(result["status"], code);
                assert!(matches!(
                    result["message"].as_str(),
                    Some("invalid chat request for tokenizer" | "tokenizer unavailable")
                ));
            }
        }
        server.join().unwrap();
    }
}

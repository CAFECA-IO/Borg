//! Info: (20261219 - Luphia) 只回報本節點能派送的模型，後端金鑰、別名和其他欄位不離開節點。
use super::{LinkConfig, ModelInfo};
use serde_json::{json, Value};
use std::time::Duration;

fn describe(model: &ModelInfo, data: Option<&Vec<Value>>) -> Value {
    let mut out = json!(model);
    let id = if model.backend.is_empty() {
        &model.id
    } else {
        &model.backend
    };
    let Some(row) = data.and_then(|rows| rows.iter().find(|r| r["id"].as_str() == Some(id))) else {
        out["state"] = json!(if data.is_some() {
            "unloaded"
        } else {
            "unhealthy"
        });
        return out;
    };
    out["state"] = json!(match row["status"].as_str() {
        None | Some("ready" | "loaded" | "running" | "available") => "ready",
        Some("loading" | "starting") => "loading",
        Some("unloaded" | "stopped") => "unloaded",
        _ => "unhealthy",
    });
    let positive = |v: &Value| v.as_u64().filter(|n| *n > 0);
    if let Some(ctx) = positive(&row["context_length"]).or_else(|| positive(&row["max_model_len"]))
    {
        out["context"] = json!(model.context.unwrap_or(ctx).min(ctx));
    }
    if let Some(limit) = positive(&row["max_output_tokens"]) {
        out["maxOutputTokens"] = json!(limit.min(out["context"].as_u64().unwrap_or(limit)));
    }
    let caps = &row["capabilities"];
    let params = row["supported_parameters"].as_array();
    let supports = |key: &str| params.is_some_and(|p| p.iter().any(|v| v == key));
    for (field, key) in [
        ("tools", "tools"),
        ("parallelToolCalls", "parallel_tool_calls"),
        ("reasoning", "reasoning"),
    ] {
        if let Some(value) = caps[field]
            .as_bool()
            .or_else(|| caps[key].as_bool())
            .or_else(|| supports(key).then_some(true))
        {
            out[field] = json!(value);
        }
    }
    if let Some(choice @ ("auto" | "required" | "any")) = caps["toolChoice"]
        .as_str()
        .or_else(|| caps["tool_choice"].as_str())
    {
        out["toolChoice"] = json!(choice);
    }
    if let Some(fmt @ ("none" | "json_object" | "json_schema")) = caps["responseFormat"]
        .as_str()
        .or_else(|| caps["response_format"].as_str())
    {
        out["responseFormat"] = json!(fmt);
    } else if supports("structured_outputs") {
        out["responseFormat"] = json!("json_schema");
    }
    if let Some(vision) = caps["vision"].as_bool() {
        out["vision"] = json!(vision && model.vision);
    }
    out
}

pub(super) fn snapshot(cfg: &LinkConfig) -> String {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .max_redirects(0)
        .build()
        .into();
    let url = format!("{}/models", cfg.backend_url.trim_end_matches('/'));
    let mut req = agent.get(&url);
    if let Some(k) = &cfg.backend_key {
        req = req.header("authorization", &format!("Bearer {k}"));
    }
    let body = req
        .call()
        .ok()
        .filter(|r| r.status().is_success())
        .and_then(|mut r| {
            r.body_mut()
                .with_config()
                .limit(2 << 20)
                .read_to_string()
                .ok()
        })
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let data = body.as_ref().and_then(|v| v["data"].as_array());
    let models: Vec<_> = cfg.models.iter().map(|m| describe(m, data)).collect();
    json!({"t":"report","models":models}).to_string()
}

#[test]
fn only_reports_matching_backend_and_explicit_capabilities() {
    let model: ModelInfo = serde_json::from_value(
        json!({"id":"public","sha256":"aa","formats":["openai"],"context":4096}),
    )
    .unwrap();
    let model = ModelInfo {
        backend: "local".into(),
        ..model
    };
    let mut rows = vec![json!({"id":"public","status":"loaded"})];
    assert_eq!(describe(&model, None)["state"], "unhealthy");
    assert_eq!(describe(&model, Some(&rows))["state"], "unloaded");
    rows.push(json!({"id":"local","status":"loading","context_length":8192,"max_output_tokens":1024,"supported_parameters":["tools"],"capabilities":{"reasoning":false,"secret":"hidden"}}));
    let r = describe(&model, Some(&rows));
    assert_eq!(r["id"], "public");
    assert_eq!(r["state"], "loading");
    assert_eq!(r["context"], 4096);
    assert_eq!(r["maxOutputTokens"], 1024);
    assert_eq!(r["tools"], true);
    assert_eq!(r["reasoning"], false);
    assert!(r.get("parallelToolCalls").is_none());
    assert!(!r.to_string().contains("hidden"));
}

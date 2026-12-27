//! Info: (20261220 - Luphia) 節點使用相同的後端代號查核及推論。只回報公開代號、健康狀態和白名單規格。
use super::{LinkConfig, ModelInfo};
use serde_json::{json, Value};
use std::time::Duration;

fn describe(model: &ModelInfo, data: Option<&[Value]>, health: Option<&Value>) -> Value {
    let mut out = json!(model);
    let expected = model.backend_id();
    let strata = health.is_some();
    let health = health.unwrap_or(&Value::Null);
    if strata {
        out["engine"] = json!(if health["status"] == "ok" {
            "healthy"
        } else {
            "unhealthy"
        });
    }
    let fail = |mut out: Value, issue: &str| {
        out["state"] = json!("unhealthy");
        out["issue"] = json!(issue);
        out
    };
    let Some(rows) = data else {
        return fail(out, "probe_failed");
    };
    if rows.is_empty() {
        if health["loaded"] == false {
            out["state"] = json!("unloaded");
            return out;
        }
        return fail(out, "empty_list");
    }
    if rows
        .iter()
        .any(|r| r["id"].as_str().is_none_or(str::is_empty))
    {
        return fail(out, "invalid_response");
    }
    // Info: (20261220 - Luphia) 只接受精確代號或後端明列的別名，禁止取第一筆或以名稱前綴猜測。
    let mut matches = rows.iter().filter(|r| {
        r.get("alias_of").is_none()
            && (r["id"] == expected
                || r["aliases"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|v| v == expected)))
    });
    let Some(row) = matches.next() else {
        return fail(out, "id_mismatch");
    };
    if matches.next().is_some()
        || (strata && health["model"].as_str().is_some_and(|id| row["id"] != id))
    {
        return fail(out, "id_mismatch");
    }
    let status = match row.get("status") {
        None if !strata => "ready",
        Some(Value::String(v)) => v.as_str(),
        Some(v) => v["value"].as_str().unwrap_or(""),
        None => "",
    };
    let state = match status {
        "ready" | "loaded" | "running" | "available" => "ready",
        "loading" | "starting" => "loading",
        "unloaded" | "stopped" => "unloaded",
        "error" | "failed" | "unhealthy" => return fail(out, "model_failed"),
        _ => return fail(out, "invalid_response"),
    };
    out["state"] = json!(state);
    if strata && state == "ready" {
        if out["engine"] != "healthy" {
            return fail(out, "probe_failed");
        }
        if health["loaded"] != true {
            return fail(out, "not_ready");
        }
    }
    let positive = |v: &Value| v.as_u64().filter(|n| *n > 0);
    if let Some(ctx) = [
        &row["context_length"],
        &row["max_model_len"],
        &row["max_context_length"],
        &row["limit"]["context"],
        &row["meta"]["n_ctx"],
    ]
    .into_iter()
    .filter_map(positive)
    .min()
    {
        out["context"] = json!(model.context.unwrap_or(ctx).min(ctx));
    }
    if let Some(limit) = [
        &row["max_output_tokens"],
        &row["limit"]["output"],
        &row["meta"]["llamaswap"]["max_output_tokens"],
    ]
    .into_iter()
    .filter_map(positive)
    .min()
    {
        out["maxOutputTokens"] = json!(limit.min(out["context"].as_u64().unwrap_or(limit)));
    }
    if let Some(inputs) = row["architecture"]["input_modalities"].as_array() {
        out["vision"] = json!(model.vision && inputs.iter().any(|v| v == "image"));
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
        out["vision"] = json!(vision && out["vision"] == true);
    }
    out
}

// Info: (20261226 - Luphia) /props 是引擎層級資料，必須與已載入的模型一致。只傳能力，不傳模板、路徑或設定。
fn strata_caps(out: &mut Value, backend: &str, props: &Value, schema: bool) {
    if out["state"] != "ready"
        || out["engine"] != "healthy"
        || props["model_alias"] != backend
        || props["is_sleeping"] != false
    {
        return;
    }
    let caps = &props["chat_template_caps"];
    if let (Some(declare), Some(calls)) = (
        caps["supports_tools"].as_bool(),
        caps["supports_tool_calls"].as_bool(),
    ) {
        let tools = declare && calls && out["tools"] != false;
        out["tools"] = json!(tools);
        if let Some(parallel) = caps["supports_parallel_tool_calls"].as_bool() {
            out["parallelToolCalls"] =
                json!(tools && parallel && out["parallelToolCalls"] != false);
        }
    }
    if let Some(preserve) = caps["supports_preserve_reasoning"].as_bool() {
        out["preserveReasoning"] = json!(preserve);
    }
    // Info: (20261226 - Luphia) 僅套用已核對的 Ultra 模板與 Strata 介面。保留思考歷史不代表能輸出思考內容。
    if backend != "qwen4-35b-a3b-ultra" {
        return;
    }
    let Some(template) = props["chat_template"].as_str() else {
        return;
    };
    use sha2::{Digest, Sha256};
    let hash = hex::encode(Sha256::digest(template.replace("\r\n", "\n").as_bytes()));
    if hash != "fa5c7fb06ab489f810663114f507c0473460162d89721c3b6b85081a1b65da4f" {
        return;
    }
    ultra_caps(out, schema);
}

fn ultra_caps(out: &mut Value, schema: bool) {
    if out["tools"] == true && out["toolChoice"].is_null() {
        out["toolChoice"] = json!("any");
    }
    if out["reasoning"].is_null() {
        out["reasoning"] = json!(true);
    }
    if out["responseFormat"].is_null() {
        out["responseFormat"] = json!(if schema { "json_schema" } else { "json_object" });
    }
}

pub(super) struct Snapshot {
    pub frame: String,
    pub diagnostic: String,
}

// Info: (20261226 - Luphia) 僅接受啟動腳本的階段代碼，讀取失敗時保守地維持載入中。
pub(super) fn startup() -> Option<String> {
    let file = std::env::var_os("LOCUTUS_STARTUP_FILE")?;
    match std::fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Ok(v)
            if matches!(
                v.trim(),
                "weights_download"
                    | "weights_verify"
                    | "engine_check"
                    | "engine_download"
                    | "model_prepare"
                    | "model_loading"
            ) =>
        {
            Some(v.trim().into())
        }
        _ => Some("model_loading".into()),
    }
}

fn loading(models: &[ModelInfo], phase: &str) -> Snapshot {
    let rows: Vec<_> = models
        .iter()
        .map(|m| {
            let mut row = json!(m);
            row["state"] = json!("loading");
            row["startup"] = json!(phase);
            row
        })
        .collect();
    Snapshot {
        frame: json!({"t":"report","models":rows}).to_string(),
        diagnostic: format!("starting: {phase}"),
    }
}

// Info: (20261226 - Luphia) 以映像驗證過的版本為準。若服務另有版本回報，兩者須一致才可派送。
fn check_engine(out: &mut Value, props: &Value, version: &str) {
    if out["state"] != "ready" {
        return;
    }
    let actual = props["build_info"]
        .as_str()
        .and_then(|v| v.strip_prefix("Strata "))
        .and_then(|v| v.split_whitespace().next());
    if let Some(actual) = actual.filter(|v| *v != version) {
        out["state"] = json!("unhealthy");
        out["issue"] = json!("model_failed");
        if actual.len() <= 17 && actual.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
            out["engineVersion"] = json!(actual);
        }
        return;
    }
    out["engineVersion"] = json!(version);
}

pub(super) fn snapshot(cfg: &LinkConfig) -> Snapshot {
    if let Some(phase) = startup() {
        return loading(&cfg.models, &phase);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(4)))
        .max_redirects(0)
        .build()
        .into();
    let fetch = |url: &str| -> Option<Value> {
        let mut req = agent.get(url);
        if let Some(k) = &cfg.backend_key {
            req = req.header("authorization", &format!("Bearer {k}"));
        }
        let mut res = req.call().ok().filter(|r| r.status().is_success())?;
        let body = res
            .body_mut()
            .with_config()
            .limit(2 << 20)
            .read_to_string()
            .ok()?;
        serde_json::from_str(&body).ok()
    };
    let base = cfg.backend_url.trim_end_matches('/');
    let body = fetch(&format!("{base}/models"));
    let data = body
        .as_ref()
        .and_then(|v| v["data"].as_array())
        .map(Vec::as_slice);
    let strata = cfg
        .models
        .iter()
        .any(|m| m.backend_id() == "qwen4-35b-a3b-ultra")
        || data.is_some_and(|rows| rows.iter().any(|r| r["owned_by"] == "strata"));
    let health = strata.then(|| {
        fetch(&format!(
            "{}/health",
            base.strip_suffix("/v1").unwrap_or(base)
        ))
        .unwrap_or(Value::Null)
    });
    let mut models: Vec<_> = cfg
        .models
        .iter()
        .map(|m| describe(m, data, health.as_ref()))
        .collect();
    if strata && models.iter().any(|m| m["state"] == "ready") {
        if let Some(props) = fetch(&format!(
            "{}/props",
            base.strip_suffix("/v1").unwrap_or(base)
        )) {
            let schema = std::env::var("LOCUTUS_SCHEMA").as_deref() == Ok("1");
            for (model, out) in cfg.models.iter().zip(&mut models) {
                strata_caps(out, model.backend_id(), &props, schema);
                if model.backend_id() == "qwen4-35b-a3b-ultra" {
                    if let Ok(version) = std::env::var("LOCUTUS_ENGINE_VERSION") {
                        check_engine(out, &props, &version);
                    }
                }
            }
        }
    }
    let actual: Vec<_> = data
        .unwrap_or_default()
        .iter()
        .filter_map(|v| v["id"].as_str())
        .take(12)
        .map(|id| id.chars().take(150).collect::<String>())
        .collect();
    let status:Vec<_>=cfg.models.iter().zip(&models).map(|(m,v)|json!({"model":m.id,"expected":m.backend_id(),"engine":v["engine"],"state":v["state"],"reason":v["issue"]})).collect();
    Snapshot {
        frame: json!({"t":"report","models":models}).to_string(),
        diagnostic: json!({"actual":actual,"reports":status}).to_string(),
    }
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
    assert_eq!(describe(&model, None, None)["state"], "unhealthy");
    assert_eq!(describe(&model, Some(&rows), None)["issue"], "id_mismatch");
    rows.push(json!({"id":"local","status":"loading","context_length":8192,"max_output_tokens":1024,"supported_parameters":["tools"],"capabilities":{"reasoning":false,"secret":"hidden"}}));
    let r = describe(&model, Some(&rows), None);
    assert_eq!(r["id"], "public");
    assert_eq!(r["state"], "loading");
    assert_eq!(r["context"], 4096);
    assert_eq!(r["maxOutputTokens"], 1024);
    assert_eq!(r["tools"], true);
    assert_eq!(r["reasoning"], false);
    assert!(r.get("parallelToolCalls").is_none());
    assert!(!r.to_string().contains("hidden"));
}

#[test]
fn strata_ultra_wire_format_and_health() {
    let mut model: ModelInfo = serde_json::from_value(
        json!({"id":"qwen4-35b-a3b","sha256":"aa","formats":["openai"],"context":262144}),
    )
    .unwrap();
    let body: Value =
        serde_json::from_str(include_str!("../tests/fixtures/strata-ultra.json")).unwrap();
    let mut rows = body["data"].as_array().unwrap().clone();
    let mut health = json!({"status":"ok","model":"qwen4-35b-a3b-ultra","loaded":true});
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["issue"],
        "id_mismatch"
    );
    model.backend = "qwen4-35b-a3b-ultra".into();
    let r = describe(&model, Some(&rows), Some(&health));
    assert_eq!(r["id"], model.id);
    assert_eq!(r["state"], "ready");
    assert_eq!(r["engine"], "healthy");
    assert_eq!(r["context"], 32768);
    assert_eq!(r["maxOutputTokens"], 32760);
    assert_eq!(r["vision"], false);
    assert_eq!(
        describe(&model, Some(&rows), Some(&Value::Null))["issue"],
        "probe_failed"
    );
    health["loaded"] = json!(false);
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["issue"],
        "not_ready"
    );
    rows[0]["status"]["value"] = json!("unloaded");
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["state"],
        "unloaded"
    );
    rows[0]["status"] = json!({});
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["issue"],
        "invalid_response"
    );
    rows[0]["status"] = json!({"value":"loading"});
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["state"],
        "loading"
    );
    assert_eq!(describe(&model, Some(&[]), None)["issue"], "empty_list");
    rows[0]["aliases"] = json!([model.id]);
    model.backend.clear();
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["state"],
        "loading"
    );
    rows.push(rows[0].clone());
    assert_eq!(
        describe(&model, Some(&rows), Some(&health))["issue"],
        "id_mismatch"
    );
}

#[test]
fn props_only_enrich_matching_live_model() {
    let mut out = json!({"state":"ready","engine":"healthy"});
    let props = json!({"model_alias":"x","is_sleeping":false,"chat_template":"private","chat_template_caps":{"supports_tools":true,"supports_tool_calls":true,"supports_parallel_tool_calls":true,"supports_preserve_reasoning":true}});
    strata_caps(&mut out, "y", &props, true);
    assert!(out.get("tools").is_none());
    strata_caps(&mut out, "x", &props, false);
    assert_eq!(
        out,
        json!({"state":"ready","engine":"healthy","tools":true,"parallelToolCalls":true,"preserveReasoning":true})
    );
    ultra_caps(&mut out, false);
    assert_eq!(out["toolChoice"], "any");
    assert_eq!(out["responseFormat"], "json_object");
    assert_eq!(out["reasoning"], true);
    let mut other = json!({"tools":false,"reasoning":false});
    ultra_caps(&mut other, true);
    assert_eq!(
        other,
        json!({"tools":false,"reasoning":false,"responseFormat":"json_schema"})
    );
}

#[test]
fn startup_reports_no_readiness_or_backend_credentials() {
    let m: ModelInfo =
        serde_json::from_value(json!({"id":"qwen","sha256":"aa","formats":["openai"]})).unwrap();
    for stage in [
        "weights_download",
        "weights_verify",
        "engine_check",
        "engine_download",
        "model_prepare",
        "model_loading",
    ] {
        let frame: Value =
            serde_json::from_str(&loading(std::slice::from_ref(&m), stage).frame).unwrap();
        let row = &frame["models"][0];
        assert_eq!(row["state"], "loading");
        assert_eq!(row["startup"], stage);
        assert_eq!(row["id"], "qwen");
        assert!(row.get("backend").is_none());
    }
}

#[test]
fn only_verified_engine_version_is_dispatchable() {
    for props in [json!({}), json!({"build_info":"Strata 0.1.94 cuda13"})] {
        let mut out = json!({"state":"ready"});
        check_engine(&mut out, &props, "0.1.94");
        assert_eq!(out, json!({"state":"ready","engineVersion":"0.1.94"}));
    }
    let mut out = json!({"state":"ready"});
    check_engine(&mut out, &json!({"build_info":"Strata 0.1.95"}), "0.1.94");
    assert_eq!(
        out,
        json!({"state":"unhealthy","issue":"model_failed","engineVersion":"0.1.95"})
    );
}

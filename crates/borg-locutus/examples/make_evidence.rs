//! Info: (20261219 - Luphia)
//! 產生稽核實測用的證據（開發用）：以指定的金鑰扮演被稽核的 Locutus，簽署給定的回覆。
//!
//! `make_evidence KEY_HEX MODEL MODEL_SHA256 INPUT.json OUT_DIR`：`INPUT.json` 是
//! `[{"name":…, "system":…, "user":…, "text":…}]`，每項輸出 `OUT_DIR/<name>.json`（`audit::Evidence`）。

use borg_llm::{Section, Usage};
use borg_locutus::audit::Evidence;
use borg_locutus::proto::{LocutusReply, LocutusRequest};
use k256::ecdsa::SigningKey;

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let [key, model, sha, input, out] = a.as_slice() else {
        return Err("usage: make_evidence KEY_HEX MODEL MODEL_SHA256 INPUT.json OUT_DIR".into());
    };
    let key = SigningKey::from_slice(
        &hex::decode(key.trim_start_matches("0x")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let items: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(input).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    for (i, it) in items.iter().enumerate() {
        let s = |k: &str| it[k].as_str().unwrap_or("").to_owned();
        let request = LocutusRequest {
            reasoning: false,
            model: model.clone(),
            prefix: vec![Section::public("system", s("system"))],
            rest: vec![Section::public("user", s("user"))],
            max_tokens: 400,
            schema: None,
            idem_key: hex::encode(borg_types::sha256(format!("{i}-{}", s("name")).as_bytes()).0),
            images: vec![],
            voucher: None,
        };
        let mut reply = LocutusReply {
            reasoning: String::new(),
            text: s("text"),
            usage: Usage::default(),
            model_sha256: sha.clone(),
            request_hash: hex::encode(request.hash()),
            idem_key: request.idem_key.clone(),
            locutus: String::new(),
            signature: String::new(),
        };
        reply.sign(&key);
        let ev = Evidence { request, reply };
        std::fs::write(
            format!("{out}/{}.json", s("name")),
            serde_json::to_string_pretty(&ev).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
    }
    println!("{}", borg_locutus::proto::address_of(key.verifying_key()));
    Ok(())
}

//! Info: (20261219 - Luphia)
//! 似然稽核（LOCUTUS §6；CHAIN.md §4.11；M5 第 3 步）。
//!
//! 照實以登記的模型、確定性設定產生的輸出，幾乎每個 token 都是模型的第一名；以較小的模型冒充或捏造答案時，
//! 會有許多 token 不在前幾名。稽核者在**同一個登記的模型**下逐個計算輸出 token 的排名：
//!
//! - **證據**：請求與 Locutus 簽章的回覆（[`Evidence`]）。先確認回覆真的由被稽核者簽署、對應這個請求。
//! - **排名**：[`Ranker`] 回傳每個輸出 token 的名次（1 = 第一名；不在前 [`TOP_K`] 名記為 `TOP_K + 1`）。
//!   [`LlamaRanker`] 用 llama.cpp 相容伺服器的 `/apply-template`、`/tokenize`、`/completion`（`n_probs`）。
//! - **判定**：不在前 5 名的比例超過 `locutus.fraud_ratio`（預設 5%）就是不符（[`MISMATCH`]）。
//! - 只稽核確定性的回覆（`temperature = 0`）。有思考過程的模型要以關閉思考的請求稽核（思考的 token 不在
//!   回覆裡，排名會失真），主動稽核的請求因此一律關閉思考。

use crate::proto::{LocutusReply, LocutusRequest};
use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) 排名看前幾名。
pub const TOP_K: u32 = 5;
/// Info: (20261219 - Luphia) 判定：相符、不符（與協定 `borg_protocol::locutus::{MATCH, MISMATCH}` 相同）。
pub const MATCH: u8 = 1;
pub const MISMATCH: u8 = 2;
/// Info: (20261219 - Luphia) 預設的 `locutus.fraud_ratio`（萬分比）。
pub const FRAUD_RATIO_BP: u32 = 500;

/// Info: (20261219 - Luphia) 送稽核的證據。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub request: LocutusRequest,
    pub reply: LocutusReply,
}

/// Info: (20261219 - Luphia) 稽核結果。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub tokens: usize,
    /// Info: (20261219 - Luphia) 不在前 [`TOP_K`] 名的 token 數。
    pub outside: usize,
    /// Info: (20261219 - Luphia) 第一名的比例。
    pub top1: f64,
    pub ratio: f64,
    /// Info: (20261219 - Luphia) [`MATCH`] 或 [`MISMATCH`]。
    pub option: u8,
}

/// Info: (20261219 - Luphia) 依名次判定。
pub fn judge(ranks: &[u32], fraud_ratio_bp: u32) -> Verdict {
    let n = ranks.len();
    let outside = ranks.iter().filter(|r| **r > TOP_K).count();
    let top1 = ranks.iter().filter(|r| **r == 1).count();
    let ratio = if n == 0 {
        0.0
    } else {
        outside as f64 / n as f64
    };
    Verdict {
        tokens: n,
        outside,
        top1: if n == 0 { 1.0 } else { top1 as f64 / n as f64 },
        ratio,
        option: if ratio * 10_000.0 > fraud_ratio_bp as f64 {
            MISMATCH
        } else {
            MATCH
        },
    }
}

/// Info: (20261219 - Luphia)
/// 多份證據合併判定：所有回覆的 token 一起算比例（2026-11-19 實測：單一短回覆的比例變動大，同一個 Locutus
/// 的多筆稽核合併後，照實與冒充分得開）。
pub fn combine(vs: &[Verdict], fraud_ratio_bp: u32) -> Verdict {
    let tokens: usize = vs.iter().map(|v| v.tokens).sum();
    let outside: usize = vs.iter().map(|v| v.outside).sum();
    let top1: f64 = vs.iter().map(|v| v.top1 * v.tokens as f64).sum();
    let mut ranks = vec![1u32; tokens - outside];
    ranks.extend(std::iter::repeat_n(TOP_K + 1, outside));
    let mut v = judge(&ranks, fraud_ratio_bp);
    v.top1 = if tokens == 0 {
        1.0
    } else {
        top1 / tokens as f64
    };
    v
}

/// Info: (20261219 - Luphia) 計算輸出 token 的名次。
pub trait Ranker {
    fn ranks(&mut self, req: &LocutusRequest, output: &str) -> Result<Vec<u32>, String>;
}

/// Info: (20261219 - Luphia) 稽核一份證據：簽章、對應的請求、排名、判定。
pub fn audit(
    ev: &Evidence,
    accused: &str,
    model_sha256: Option<&str>,
    ranker: &mut dyn Ranker,
    fraud_ratio_bp: u32,
) -> Result<Verdict, String> {
    ev.reply
        .verify(&ev.request, accused, model_sha256)
        .map_err(|e| format!("the evidence is not a reply of {accused}: {e}"))?;
    let ranks = ranker.ranks(&ev.request, &ev.reply.text)?;
    Ok(judge(&ranks, fraud_ratio_bp))
}

/// Info: (20261219 - Luphia) llama.cpp 相容伺服器的排名（`base_url` 不含 `/v1`，例如 `http://127.0.0.1:8080`）。
pub struct LlamaRanker {
    pub base_url: String,
    pub timeout: std::time::Duration,
    /// Info: (20261219 - Luphia) 聊天模板的參數；預設關閉思考（`{"enable_thinking": false}`），與稽核請求的送法相同。
    pub template_kwargs: serde_json::Value,
}

impl LlamaRanker {
    pub fn new(base_url: impl Into<String>, timeout: std::time::Duration) -> LlamaRanker {
        LlamaRanker {
            base_url: base_url.into(),
            timeout,
            template_kwargs: serde_json::json!({"enable_thinking": false}),
        }
    }
}

fn post(
    url: &str,
    body: &serde_json::Value,
    timeout: std::time::Duration,
) -> Result<serde_json::Value, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .build()
        .into();
    let text = agent
        .post(url)
        .header("content-type", "application/json")
        .send(body.to_string())
        .map_err(|e| format!("{url}: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("{url}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{url}: {e}"))
}

/// Info: (20261219 - Luphia) `/tokenize` 的結果（數字陣列，或 `{id, piece}` 物件陣列）。
pub fn parse_tokens(v: &serde_json::Value) -> Result<Vec<u64>, String> {
    v["tokens"]
        .as_array()
        .ok_or("no tokens in /tokenize reply")?
        .iter()
        .map(|t| {
            t.as_u64()
                .or_else(|| t["id"].as_u64())
                .ok_or_else(|| "bad token".to_owned())
        })
        .collect()
}

/// Info: (20261219 - Luphia) `/completion`（`n_probs`）的回覆中，下一個 token 的候選 id（依機率排序）。
pub fn parse_top(v: &serde_json::Value) -> Result<Vec<u64>, String> {
    let first = &v["completion_probabilities"][0];
    let list = first["top_logprobs"]
        .as_array()
        .or_else(|| first["top_probs"].as_array())
        .or_else(|| first["probs"].as_array())
        .ok_or("no completion_probabilities in /completion reply")?;
    Ok(list
        .iter()
        .filter_map(|p| p["id"].as_u64().or_else(|| p["tok_id"].as_u64()))
        .collect())
}

/// Info: (20261219 - Luphia) `id` 在候選中的名次（不在其中為 `TOP_K + 1`）。
pub fn rank_of(top: &[u64], id: u64) -> u32 {
    top.iter()
        .take(TOP_K as usize)
        .position(|t| *t == id)
        .map_or(TOP_K + 1, |i| i as u32 + 1)
}

impl Ranker for LlamaRanker {
    fn ranks(&mut self, req: &LocutusRequest, output: &str) -> Result<Vec<u32>, String> {
        let llm = req.to_llm()?;
        let body = borg_llm::http::chat_body(&req.model, &llm);
        let b = self.base_url.trim_end_matches('/');
        let t = self.timeout;
        // Info: (20261219 - Luphia) 與服務時相同的聊天模板
        let prompt = post(
            &format!("{b}/apply-template"),
            &serde_json::json!({
                "messages": body["messages"],
                "chat_template_kwargs": self.template_kwargs,
            }),
            t,
        )?["prompt"]
            .as_str()
            .ok_or("no prompt in /apply-template reply")?
            .to_owned();
        let tok = |content: &str| {
            post(
                &format!("{b}/tokenize"),
                &serde_json::json!({"content": content, "add_special": false}),
                t,
            )
            .and_then(|v| parse_tokens(&v))
        };
        let p = tok(&prompt)?;
        let full = tok(&format!("{prompt}{output}"))?;
        if full.len() < p.len() || full[..p.len()] != p[..] {
            return Err("the output does not tokenize as a continuation of the prompt".into());
        }
        let out = &full[p.len()..];
        let mut ranks = Vec::with_capacity(out.len());
        for i in 0..out.len() {
            // Info: (20261219 - Luphia) 下一個 token 是不完整的 UTF-8 字元（中文常拆成多個 token）時，伺服器會先不回這一步的機率；
            // Info: (20261219 - Luphia) 這時多產生幾個 token，取第一個
            let mut top = None;
            for n in [1, 4] {
                let v = post(
                    &format!("{b}/completion"),
                    &serde_json::json!({
                        "prompt": &full[..p.len() + i],
                        "n_predict": n,
                        "n_probs": TOP_K,
                        "temperature": 0,
                        // Info: (20261219 - Luphia) 模型在這裡想結束時也要給候選
                        "ignore_eos": true,
                        "cache_prompt": true,
                    }),
                    t,
                )?;
                if let Ok(x) = parse_top(&v) {
                    top = Some(x);
                    break;
                }
            }
            let top = top.ok_or("no completion_probabilities in /completion reply")?;
            ranks.push(rank_of(&top, out[i]));
        }
        Ok(ranks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_llm::{Section, Usage};
    use k256::ecdsa::SigningKey;

    /// Info: (20261219 - Luphia) 假的模型：照實的輸出每個 token 都第一名；冒充者有 30% 的 token 不在前 5 名。
    struct Fake(Vec<u32>);
    impl Ranker for Fake {
        fn ranks(&mut self, _: &LocutusRequest, _: &str) -> Result<Vec<u32>, String> {
            Ok(self.0.clone())
        }
    }

    fn evidence(key: &SigningKey, text: &str) -> Evidence {
        let request = LocutusRequest {
            reasoning: false,
            model: "qwen".into(),
            prefix: vec![Section::public("directive", "P-1")],
            rest: vec![Section::public("task", "1+1?")],
            max_tokens: 16,
            schema: None,
            idem_key: hex::encode([7u8; 32]),
            images: vec![],
            voucher: None,
        };
        let mut reply = LocutusReply {
            reasoning: String::new(),
            text: text.into(),
            usage: Usage::default(),
            model_sha256: "abc".into(),
            request_hash: hex::encode(request.hash()),
            idem_key: request.idem_key.clone(),
            locutus: String::new(),
            signature: String::new(),
        };
        reply.sign(key);
        Evidence { request, reply }
    }

    #[test]
    fn honest_output_matches_and_an_impostor_does_not() {
        let key = SigningKey::from_slice(&[3u8; 32]).unwrap();
        let op = crate::proto::address_of(key.verifying_key());
        let ev = evidence(&key, "2");
        let honest = audit(
            &ev,
            &op,
            Some("abc"),
            &mut Fake(vec![1; 40]),
            FRAUD_RATIO_BP,
        )
        .unwrap();
        assert_eq!((honest.option, honest.outside), (MATCH, 0));
        // Info: (20261219 - Luphia) 一兩個 token 掉出前 5（文法約束、數值誤差）仍算相符
        let mut near = vec![1; 40];
        near[3] = 7;
        near[9] = 2;
        assert_eq!(judge(&near, FRAUD_RATIO_BP).option, MATCH);
        let mut fake = vec![1; 40];
        for r in fake.iter_mut().step_by(3) {
            *r = 9;
        }
        let v = audit(&ev, &op, Some("abc"), &mut Fake(fake), FRAUD_RATIO_BP).unwrap();
        assert_eq!(v.option, MISMATCH);
        assert!(v.ratio > 0.3);
        // Info: (20261219 - Luphia) 合併：照實的回覆中偶爾有幾個 token 掉出前 5，合併後仍相符
        let a = judge(&near, FRAUD_RATIO_BP);
        assert_eq!(
            combine(&[honest.clone(), a.clone(), v.clone()], FRAUD_RATIO_BP).option,
            MISMATCH
        );
        assert_eq!(combine(&[honest, a], FRAUD_RATIO_BP).option, MATCH);
        // Info: (20261219 - Luphia) 不是被稽核者簽的、或改過內容的證據不能用
        let other = SigningKey::from_slice(&[4u8; 32]).unwrap();
        assert!(audit(
            &evidence(&other, "2"),
            &op,
            None,
            &mut Fake(vec![1]),
            FRAUD_RATIO_BP
        )
        .is_err());
        let mut tampered = ev.clone();
        tampered.reply.text = "3".into();
        assert!(audit(&tampered, &op, None, &mut Fake(vec![1]), FRAUD_RATIO_BP).is_err());
    }

    #[test]
    fn llama_replies_parse() {
        let v = serde_json::json!({"tokens": [1, 2, {"id": 3, "piece": "x"}]});
        assert_eq!(parse_tokens(&v).unwrap(), vec![1, 2, 3]);
        let v = serde_json::json!({"completion_probabilities": [{"id": 9, "top_probs": [
            {"id": 9, "token": "a", "logprob": -0.1}, {"id": 4, "token": "b", "logprob": -2.0}]}]});
        let top = parse_top(&v).unwrap();
        assert_eq!(
            (rank_of(&top, 9), rank_of(&top, 4), rank_of(&top, 77)),
            (1, 2, 6)
        );
        // Info: (20261219 - Luphia) 目前的 llama.cpp（2026-11）：top_logprobs
        let v = serde_json::json!({"completion_probabilities": [{"id": 11, "token": ",", "logprob": -1.1,
            "top_logprobs": [{"id": 11, "token": ",", "logprob": -1.1}, {"id": 0, "token": "!", "logprob": -1.4}]}]});
        assert_eq!(parse_top(&v).unwrap(), vec![11, 0]);
        // Info: (20261219 - Luphia) 舊版 llama.cpp 的格式
        let v = serde_json::json!({"completion_probabilities": [{"probs": [{"tok_id": 5, "prob": 0.9}]}]});
        assert_eq!(parse_top(&v).unwrap(), vec![5]);
    }
}

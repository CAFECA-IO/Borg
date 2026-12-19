//! Info: (20261219 - Luphia)
//! `/borg/locutus/1` 的訊息與簽章（LOCUTUS §3）。
//!
//! - **請求**：模型、快取標記之前的段落（`prefix`）與之後的段落（`rest`）、`max_tokens`、文法（行動格式的
//!   JSON Schema）、冪等鍵。請求不另外簽章：libp2p 的 Noise 已驗證送出者的節點 ID，地址由它導出。
//! - **回覆**：輸出、Locutus 回報的 token 數、模型 sha256、請求雜湊、冪等鍵、Locutus 簽章。
//!   簽章涵蓋以上全部，回覆事後不能否認；Kernel 計費仍以自己重算的 token 數為準（`borg-llm`）。

use borg_llm::pool::LlmRequest;
use borg_llm::{Prompt, Section, Usage};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};

pub const PROTOCOL: &str = "/borg/locutus/1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocutusRequest {
    pub model: String,
    pub prefix: Vec<Section>,
    pub rest: Vec<Section>,
    pub max_tokens: u32,
    /// Info: (20261219 - Luphia) 行動格式的 JSON Schema（文字）；Locutus 必須以它約束解碼。
    #[serde(default)]
    pub schema: Option<String>,
    /// Info: (20261219 - Luphia) 冪等鍵（hex）：24 小時內重送同一個鍵，回傳第一次的回覆與簽章。
    pub idem_key: String,
    /// Info: (20261219 - Luphia) 圖片（`look`）；包含在請求雜湊裡，所以回覆的簽章也涵蓋它們。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<borg_llm::Image>,
    /// Info: (20261219 - Luphia) 付費通道上一次推論的累計憑證（付款人簽章）；先服務、下一個請求附上帳（CHAIN.md §4.11）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voucher: Option<borg_llm::Voucher>,
    /// Info: (20261219 - Luphia)
    /// 要求回覆附上推理內容（Kernel 依它重算輸出 token 並付費）。舊版 drone 不送這個欄位，
    /// Locutus 就不附，回覆的簽章與舊版相同。
    #[serde(default, skip_serializing_if = "is_false")]
    pub reasoning: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl LocutusRequest {
    pub fn from_llm(r: &LlmRequest) -> LocutusRequest {
        LocutusRequest {
            model: r.model.clone(),
            prefix: r.prompt.prefix().to_vec(),
            rest: r.prompt.rest().to_vec(),
            max_tokens: r.max_tokens,
            schema: r.schema.as_ref().map(|s| s.to_string()),
            idem_key: hex::encode(r.idem_key.0),
            images: r.images.clone(),
            voucher: None,
            reasoning: true,
        }
    }

    pub fn to_llm(&self) -> Result<LlmRequest, String> {
        let key = hex::decode(&self.idem_key).map_err(|e| e.to_string())?;
        let key: [u8; 32] = key.try_into().map_err(|_| "idem_key must be 32 bytes")?;
        Ok(LlmRequest {
            model: self.model.clone(),
            prompt: Prompt::new(self.prefix.clone(), self.rest.clone())
                .map_err(|e| e.to_string())?,
            max_tokens: self.max_tokens,
            schema: match &self.schema {
                Some(s) => Some(serde_json::from_str(s).map_err(|e| e.to_string())?),
                None => None,
            },
            idem_key: borg_types::Hash32(key),
            images: self.images.clone(),
        })
    }

    /// Info: (20261219 - Luphia) 請求雜湊：JSON 的 keccak256（欄位順序固定）。
    pub fn hash(&self) -> [u8; 32] {
        Keccak256::digest(serde_json::to_vec(self).expect("serializable")).into()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocutusReply {
    pub text: String,
    pub usage: Usage,
    /// Info: (20261219 - Luphia) 實際執行的模型的 sha256（登記的版本）。
    pub model_sha256: String,
    /// Info: (20261219 - Luphia) 請求雜湊（hex）。
    pub request_hash: String,
    pub idem_key: String,
    /// Info: (20261219 - Luphia) Locutus 帳戶的地址。
    pub locutus: String,
    /// Info: (20261219 - Luphia) 對 [`LocutusReply::digest`] 的 secp256k1 簽章（r ‖ s ‖ v，hex）。
    pub signature: String,
    /// Info: (20261219 - Luphia) 推理內容（請求要求時才附）；不是空的時候也在簽章裡。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reasoning: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WireResponse {
    Ok(LocutusReply),
    /// Info: (20261219 - Luphia) 拒絕服務（私有模式、模型不符、後端錯誤…）。
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplyError {
    #[error("malformed signature: {0}")]
    Malformed(String),
    #[error("reply signed by {got}, expected {expected}")]
    WrongSigner { got: String, expected: String },
    #[error("reply is for a different request")]
    WrongRequest,
    #[error("model sha256 {got} differs from the registered {expected}")]
    WrongModel { got: String, expected: String },
}

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

/// Info: (20261219 - Luphia) 從摘要與 r‖s‖v 簽章（v = 27/28 或 0/1）還原簽署者地址。
pub fn recover_digest(digest: &[u8; 32], sig: &[u8]) -> Option<String> {
    if sig.len() != 65 {
        return None;
    }
    let s = Signature::from_slice(&sig[..64]).ok()?;
    let v = if sig[64] >= 27 { sig[64] - 27 } else { sig[64] };
    let rec = RecoveryId::from_byte(v)?;
    VerifyingKey::recover_from_prehash(digest, &s, rec)
        .ok()
        .map(|vk| address_of(&vk))
}

pub fn address_of(vk: &VerifyingKey) -> String {
    let p = vk.to_encoded_point(false);
    format!("0x{}", hex::encode(&keccak(&p.as_bytes()[1..])[12..]))
}

/// Info: (20261219 - Luphia)
/// EIP-191（`personal_sign`）的訊息摘要：keccak256("\x19Ethereum Signed Message:\n" ‖ 長度 ‖ 訊息)。
/// 平台（viem `verifyMessage`）以同樣的方式驗證平台連線的 hello 與收據（spec/locutus-platform-link.md）。
pub fn personal_digest(msg: &str) -> [u8; 32] {
    let mut b = format!("\x19Ethereum Signed Message:\n{}", msg.len()).into_bytes();
    b.extend_from_slice(msg.as_bytes());
    keccak(&b)
}

/// Info: (20261219 - Luphia) 以節點金鑰對 `msg` 做 EIP-191 簽章：`0x` ‖ r ‖ s ‖ v（v 為 27 或 28，與以太坊錢包相同）。
pub fn personal_sign(key: &SigningKey, msg: &str) -> String {
    let (sig, rec) = key
        .sign_prehash_recoverable(&personal_digest(msg))
        .expect("signing a 32-byte digest");
    let mut out = sig.to_bytes().to_vec();
    out.push(rec.to_byte() + 27);
    format!("0x{}", hex::encode(out))
}

/// Info: (20261219 - Luphia) [`personal_sign`] 簽章者的地址（小寫）。
pub fn personal_recover(msg: &str, sig: &str) -> Result<String, ReplyError> {
    let b = hex::decode(sig.trim_start_matches("0x"))
        .map_err(|e| ReplyError::Malformed(e.to_string()))?;
    if b.len() != 65 {
        return Err(ReplyError::Malformed("signature must be 65 bytes".into()));
    }
    let sig = Signature::from_slice(&b[..64]).map_err(|e| ReplyError::Malformed(e.to_string()))?;
    let v = if b[64] >= 27 { b[64] - 27 } else { b[64] };
    let rec = RecoveryId::from_byte(v).ok_or(ReplyError::Malformed("recovery id".into()))?;
    let vk = VerifyingKey::recover_from_prehash(&personal_digest(msg), &sig, rec)
        .map_err(|e| ReplyError::Malformed(e.to_string()))?;
    Ok(address_of(&vk))
}

impl LocutusReply {
    /// Info: (20261219 - Luphia) 簽署的摘要：網域字串、請求雜湊、輸出雜湊、三個 token 數、模型雜湊、冪等鍵。
    pub fn digest(&self) -> [u8; 32] {
        let mut b = Vec::with_capacity(200);
        b.extend_from_slice(b"borg-locutus-reply/1");
        b.extend_from_slice(self.request_hash.as_bytes());
        b.extend(keccak(self.text.as_bytes()));
        b.extend(self.usage.tokens_in.to_be_bytes());
        b.extend(self.usage.tokens_cached.to_be_bytes());
        b.extend(self.usage.tokens_out.to_be_bytes());
        b.extend(keccak(self.model_sha256.as_bytes()));
        b.extend_from_slice(self.idem_key.as_bytes());
        b.extend_from_slice(self.locutus.to_ascii_lowercase().as_bytes());
        // Info: (20261219 - Luphia) 沒有推理內容時與舊版相同（舊版 drone 仍能驗證）
        if !self.reasoning.is_empty() {
            b.extend(keccak(self.reasoning.as_bytes()));
        }
        keccak(&b)
    }

    pub fn sign(&mut self, key: &SigningKey) {
        self.locutus = address_of(key.verifying_key());
        let (sig, rec) = key
            .sign_prehash_recoverable(&self.digest())
            .expect("signing a 32-byte digest");
        let mut out = sig.to_bytes().to_vec();
        out.push(rec.to_byte());
        self.signature = hex::encode(out);
    }

    /// Info: (20261219 - Luphia) 簽署者的地址。
    pub fn signer(&self) -> Result<String, ReplyError> {
        let b = hex::decode(&self.signature).map_err(|e| ReplyError::Malformed(e.to_string()))?;
        if b.len() != 65 {
            return Err(ReplyError::Malformed("signature must be 65 bytes".into()));
        }
        let sig =
            Signature::from_slice(&b[..64]).map_err(|e| ReplyError::Malformed(e.to_string()))?;
        let rec =
            RecoveryId::from_byte(b[64]).ok_or(ReplyError::Malformed("recovery id".into()))?;
        let vk = VerifyingKey::recover_from_prehash(&self.digest(), &sig, rec)
            .map_err(|e| ReplyError::Malformed(e.to_string()))?;
        Ok(address_of(&vk))
    }

    /// Info: (20261219 - Luphia) drone 端的檢查：簽署者是登記的營運者、回覆對應這個請求、模型雜湊相符（有登記時）。
    pub fn verify(
        &self,
        req: &LocutusRequest,
        operator: &str,
        model_sha256: Option<&str>,
    ) -> Result<(), ReplyError> {
        let got = self.signer()?;
        if !got.eq_ignore_ascii_case(operator) || !self.locutus.eq_ignore_ascii_case(operator) {
            return Err(ReplyError::WrongSigner {
                got,
                expected: operator.to_owned(),
            });
        }
        if self.request_hash != hex::encode(req.hash()) || self.idem_key != req.idem_key {
            return Err(ReplyError::WrongRequest);
        }
        if let Some(want) = model_sha256 {
            if !self.model_sha256.eq_ignore_ascii_case(want) {
                return Err(ReplyError::WrongModel {
                    got: self.model_sha256.clone(),
                    expected: want.to_owned(),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> LocutusRequest {
        LocutusRequest {
            reasoning: false,
            model: "drone-lm".into(),
            prefix: vec![Section::public("directive", "P-1")],
            rest: vec![Section::public("task", "echo hi")],
            max_tokens: 64,
            schema: None,
            idem_key: hex::encode([7u8; 32]),
            images: vec![],
            voucher: None,
        }
    }

    #[test]
    fn signed_replies_verify_and_tampering_is_caught() {
        let key = SigningKey::from_slice(&[3u8; 32]).unwrap();
        let op = address_of(key.verifying_key());
        let r = req();
        let mut rep = LocutusReply {
            reasoning: String::new(),
            text: "{\"action\":\"done\",\"summary\":\"ok\"}".into(),
            usage: Usage {
                tokens_in: 10,
                tokens_cached: 4,
                tokens_out: 6,
            },
            model_sha256: "abc".into(),
            request_hash: hex::encode(r.hash()),
            idem_key: r.idem_key.clone(),
            locutus: String::new(),
            signature: String::new(),
        };
        rep.sign(&key);
        assert_eq!(rep.verify(&r, &op, Some("ABC")), Ok(()));
        // Info: (20261219 - Luphia) 換掉輸出、改 token 數：簽章不再對應登記的營運者
        let mut t = rep.clone();
        t.text.push(' ');
        assert!(matches!(
            t.verify(&r, &op, None),
            Err(ReplyError::WrongSigner { .. })
        ));
        let mut t = rep.clone();
        t.usage.tokens_out = 600;
        assert!(matches!(
            t.verify(&r, &op, None),
            Err(ReplyError::WrongSigner { .. })
        ));
        // Info: (20261219 - Luphia) 另一個請求的回覆
        let mut other = req();
        other.rest[0].text = "rm -rf /".into();
        assert_eq!(rep.verify(&other, &op, None), Err(ReplyError::WrongRequest));
        // Info: (20261219 - Luphia) 冒充：別的金鑰簽的
        let imp = SigningKey::from_slice(&[4u8; 32]).unwrap();
        let mut fake = rep.clone();
        fake.sign(&imp);
        assert!(matches!(
            fake.verify(&r, &op, None),
            Err(ReplyError::WrongSigner { .. })
        ));
        // Info: (20261219 - Luphia) 模型不符
        assert!(matches!(
            rep.verify(&r, &op, Some("def")),
            Err(ReplyError::WrongModel { .. })
        ));
    }

    #[test]
    fn images_are_part_of_the_signed_request() {
        let mut a = req();
        a.images = vec![borg_llm::Image {
            mime: "image/png".into(),
            data: vec![1, 2, 3],
        }];
        let mut b = a.clone();
        b.images[0].data = vec![1, 2, 4];
        assert_ne!(a.hash(), b.hash());
        assert_eq!(a.to_llm().unwrap().images, a.images);
        let back: LocutusRequest =
            serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back, a);
    }

    #[test]
    fn requests_round_trip_to_llm_requests() {
        let r = req();
        let l = r.to_llm().unwrap();
        // Info: (20261219 - Luphia) drone 送出的請求一律要求附上推理內容（計費用）
        let back = LocutusRequest::from_llm(&l);
        assert!(back.reasoning);
        assert_eq!(
            LocutusRequest {
                reasoning: false,
                ..back
            },
            r
        );
        // Info: (20261219 - Luphia) 私有段落不能放進快取前綴
        let mut bad = req();
        bad.prefix[0].private = true;
        assert!(bad.to_llm().is_err());
    }

    #[test]
    fn reasoning_is_signed_only_when_present_and_requested() {
        let key = SigningKey::from_slice(&[3u8; 32]).unwrap();
        let op = address_of(key.verifying_key());
        // Info: (20261219 - Luphia) 舊版 drone 的請求不帶 reasoning 欄位：序列化與雜湊和以前一樣
        let old = req();
        assert!(!String::from_utf8(serde_json::to_vec(&old).unwrap())
            .unwrap()
            .contains("reasoning"));
        let mut r = req();
        r.reasoning = true;
        let mut rep = LocutusReply {
            text: "ok".into(),
            usage: Usage::default(),
            model_sha256: "abc".into(),
            request_hash: hex::encode(r.hash()),
            idem_key: r.idem_key.clone(),
            locutus: String::new(),
            signature: String::new(),
            reasoning: "let me think".into(),
        };
        let plain = LocutusReply {
            reasoning: String::new(),
            ..rep.clone()
        };
        assert_ne!(rep.digest(), plain.digest());
        rep.sign(&key);
        assert_eq!(rep.verify(&r, &op, None), Ok(()));
        // Info: (20261219 - Luphia) 竄改推理內容：簽章不再對應
        let mut t = rep.clone();
        t.reasoning.push('!');
        assert!(matches!(
            t.verify(&r, &op, None),
            Err(ReplyError::WrongSigner { .. })
        ));
    }
}

//! 請求簽章（PLAN §11.2）：每個 `borg_*` 請求附上呼叫者以 secp256k1 私鑰對
//! `(方法, H(參數), 時間, nonce)` 的可回復簽章；伺服器回復出公鑰、導出 Ethereum 形式的地址，依地址判斷角色。

use borg_types::{sha256, sha256_parts};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use std::collections::HashMap;
use std::io::Read;

/// 時間誤差上限（秒）。
pub const MAX_SKEW_S: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    /// 呼叫者宣稱的地址（`0x` 開頭的 40 個十六進位字元）。
    pub addr: String,
    pub ts: u64,
    pub nonce: String,
    /// 65 位元組（r ‖ s ‖ v）的十六進位。
    pub sig: String,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("bad signature")]
    BadSignature,
    #[error("signature does not match the claimed address")]
    WrongAddress,
    #[error("request time is outside the allowed window")]
    Stale,
    #[error("nonce was already used")]
    Replay,
    #[error("bad key: {0}")]
    Key(String),
}

/// 公鑰 → Ethereum 形式的地址。
pub fn address_of(vk: &VerifyingKey) -> String {
    let p = vk.to_encoded_point(false);
    let h = Keccak256::digest(&p.as_bytes()[1..]);
    format!("0x{}", hex::encode(&h[12..]))
}

/// 簽章的內容。
pub fn message(method: &str, params: &serde_json::Value, ts: u64, nonce: &str) -> [u8; 32] {
    let params = serde_json::to_vec(params).unwrap_or_default();
    sha256_parts(&[
        b"borg-rpc-v1",
        method.as_bytes(),
        &sha256(&params).0,
        &ts.to_le_bytes(),
        nonce.as_bytes(),
    ])
    .0
}

/// 一把簽署用的金鑰（CLI 與測試用）。
pub struct Key(SigningKey);

impl Key {
    pub fn generate() -> Result<Key, AuthError> {
        let mut b = [0u8; 32];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut b))
            .map_err(|e| AuthError::Key(e.to_string()))?;
        Key::from_bytes(&b)
    }

    pub fn from_bytes(b: &[u8]) -> Result<Key, AuthError> {
        SigningKey::from_slice(b)
            .map(Key)
            .map_err(|e| AuthError::Key(e.to_string()))
    }

    pub fn from_hex(s: &str) -> Result<Key, AuthError> {
        let b = hex::decode(s.trim().trim_start_matches("0x"))
            .map_err(|e| AuthError::Key(e.to_string()))?;
        Key::from_bytes(&b)
    }

    pub fn secret_bytes(&self) -> [u8; 32] {
        self.0.to_bytes().into()
    }

    pub fn to_hex(&self) -> String {
        hex::encode(self.0.to_bytes())
    }

    pub fn address(&self) -> String {
        address_of(self.0.verifying_key())
    }

    pub fn sign(
        &self,
        method: &str,
        params: &serde_json::Value,
        ts: u64,
    ) -> Result<Auth, AuthError> {
        let mut n = [0u8; 12];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut n))
            .map_err(|e| AuthError::Key(e.to_string()))?;
        let nonce = hex::encode(n);
        let msg = message(method, params, ts, &nonce);
        let (sig, rec) = self
            .0
            .sign_prehash_recoverable(&msg)
            .map_err(|e| AuthError::Key(e.to_string()))?;
        let mut bytes = sig.to_bytes().to_vec();
        bytes.push(rec.to_byte());
        Ok(Auth {
            addr: self.address(),
            ts,
            nonce,
            sig: hex::encode(bytes),
        })
    }
}

/// 驗證簽章並回傳呼叫者的地址。
pub fn verify(method: &str, params: &serde_json::Value, auth: &Auth) -> Result<String, AuthError> {
    let bytes = hex::decode(&auth.sig).map_err(|_| AuthError::BadSignature)?;
    if bytes.len() != 65 {
        return Err(AuthError::BadSignature);
    }
    let sig = Signature::from_slice(&bytes[..64]).map_err(|_| AuthError::BadSignature)?;
    let rec = RecoveryId::from_byte(bytes[64]).ok_or(AuthError::BadSignature)?;
    let msg = message(method, params, auth.ts, &auth.nonce);
    let vk =
        VerifyingKey::recover_from_prehash(&msg, &sig, rec).map_err(|_| AuthError::BadSignature)?;
    let addr = address_of(&vk);
    if !addr.eq_ignore_ascii_case(&auth.addr) {
        return Err(AuthError::WrongAddress);
    }
    Ok(addr)
}

/// 防重放：時間窗內每個 nonce 只能用一次。
#[derive(Default)]
pub struct NonceGuard {
    seen: HashMap<String, u64>,
}

impl NonceGuard {
    pub fn check(&mut self, auth: &Auth, now: u64) -> Result<(), AuthError> {
        if auth.ts + MAX_SKEW_S < now || auth.ts > now + MAX_SKEW_S {
            return Err(AuthError::Stale);
        }
        self.seen.retain(|_, t| *t + 2 * MAX_SKEW_S >= now);
        let k = format!("{}:{}", auth.addr.to_ascii_lowercase(), auth.nonce);
        if self.seen.contains_key(&k) {
            return Err(AuthError::Replay);
        }
        self.seen.insert(k, now);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn known_address_vector() {
        // 私鑰 1 的 Ethereum 地址
        let mut b = [0u8; 32];
        b[31] = 1;
        let k = Key::from_bytes(&b).unwrap();
        assert_eq!(k.address(), "0x7e5f4552091a69125d5dfcb7b8c2659029395bdf");
    }

    #[test]
    fn sign_and_verify() {
        let k = Key::generate().unwrap();
        let p = json!({"task": "t1"});
        let a = k.sign("borg_getTask", &p, 1000).unwrap();
        assert_eq!(verify("borg_getTask", &p, &a).unwrap(), k.address());
        // 改方法、改參數、改時間都會失敗
        assert!(verify("borg_cancelTask", &p, &a).is_err());
        assert!(verify("borg_getTask", &json!({"task": "t2"}), &a).is_err());
        let mut b = a.clone();
        b.ts += 1;
        assert!(verify("borg_getTask", &p, &b).is_err());
        // 冒用別人的地址
        let mut c = a.clone();
        c.addr = Key::generate().unwrap().address();
        assert_eq!(verify("borg_getTask", &p, &c), Err(AuthError::WrongAddress));
        // 往返
        let k2 = Key::from_hex(&k.to_hex()).unwrap();
        assert_eq!(k2.address(), k.address());
    }

    #[test]
    fn replay_and_staleness() {
        let k = Key::generate().unwrap();
        let a = k.sign("borg_status", &json!({}), 1000).unwrap();
        let mut g = NonceGuard::default();
        g.check(&a, 1000).unwrap();
        assert_eq!(g.check(&a, 1001), Err(AuthError::Replay));
        let old = k.sign("borg_status", &json!({}), 100).unwrap();
        assert_eq!(g.check(&old, 1000), Err(AuthError::Stale));
    }
}

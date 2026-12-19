//! Info: (20261219 - Luphia)
//! 請求簽章（PLAN §11.2）：每個 `borg_*` 請求附上呼叫者以 secp256k1 私鑰對
//! `(方法, H(參數), 時間, nonce)` 的可回復簽章；伺服器回復出公鑰、導出 Ethereum 形式的地址，依地址判斷角色。
//!
//! 呼叫者的地址也可以是 BorgChain 上的智能合約（ERC-1271，2026-12-10 主人決定）：`sig` 不是這個地址的
//! secp256k1 簽章時，由合約的 `isValidSignature(訊息, sig)` 判斷（[`ContractSignatures`]）。`sig` 的長度不限，
//! 例如 Passkey（WebAuthn）的斷言。為了不讓任何人都能讓 drone 去查鏈，只替有角色的地址（主人、平台、雇主、
//! 宿主）查合約。

use borg_types::{sha256, sha256_parts};
use k256::ecdsa::{RecoveryId, Signature, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Keccak256};
use std::collections::HashMap;
use std::io::Read;

/// Info: (20261219 - Luphia) 時間誤差上限（秒）。
pub const MAX_SKEW_S: u64 = 300;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Auth {
    /// Info: (20261219 - Luphia) 呼叫者宣稱的地址（`0x` 開頭的 40 個十六進位字元）。
    pub addr: String,
    pub ts: u64,
    pub nonce: String,
    /// Info: (20261219 - Luphia) 65 位元組（r ‖ s ‖ v）的十六進位；合約地址則是合約接受的任何簽章（ERC-1271）。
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
    #[error("the contract did not accept the signature (ERC-1271)")]
    ContractRejected,
    #[error("could not ask the contract (ERC-1271): {0}")]
    ContractUnavailable(String),
}

/// Info: (20261219 - Luphia)
/// ERC-1271 的查詢：`account` 的 `isValidSignature(hash, sig)` 是否回傳 `0x1626ba7e`。
/// droned 以自己連的鏈節點實作（`eth_call`）；`Ok(false)` 包括地址沒有程式碼。
pub trait ContractSignatures: Send + Sync {
    fn is_valid(&self, account: &str, hash: [u8; 32], sig: &[u8]) -> Result<bool, String>;
}

/// Info: (20261219 - Luphia) ERC-1271 `isValidSignature(bytes32,bytes)` 的 selector，也是合約接受時的回傳值。
pub const ERC1271_MAGIC: [u8; 4] = [0x16, 0x26, 0xba, 0x7e];

/// Info: (20261219 - Luphia) `isValidSignature(hash, sig)` 的 calldata。
pub fn erc1271_calldata(hash: [u8; 32], sig: &[u8]) -> Vec<u8> {
    let mut d = ERC1271_MAGIC.to_vec();
    d.extend_from_slice(&hash);
    let word = |n: usize| {
        let mut w = [0u8; 32];
        w[24..].copy_from_slice(&(n as u64).to_be_bytes());
        w
    };
    d.extend_from_slice(&word(64));
    d.extend_from_slice(&word(sig.len()));
    d.extend_from_slice(sig);
    d.resize(d.len() + (32 - sig.len() % 32) % 32, 0);
    d
}

/// Info: (20261219 - Luphia) `isValidSignature` 的回傳是否表示接受（第一個 32 位元組字的前 4 個位元組是 magic）。
pub fn erc1271_accepted(out: &[u8]) -> bool {
    out.len() >= 32 && out[..4] == ERC1271_MAGIC && out[4..32].iter().all(|b| *b == 0)
}

/// Info: (20261219 - Luphia) 公鑰 → Ethereum 形式的地址。
pub fn address_of(vk: &VerifyingKey) -> String {
    let p = vk.to_encoded_point(false);
    let h = Keccak256::digest(&p.as_bytes()[1..]);
    format!("0x{}", hex::encode(&h[12..]))
}

/// Info: (20261219 - Luphia) 簽章的內容。
pub fn message(method: &str, params: &serde_json::Value, ts: u64, nonce: &str) -> [u8; 32] {
    message_in(DOMAIN, method, params, ts, nonce)
}

/// Info: (20261219 - Luphia) `borg_*` 請求的網域字串。
pub const DOMAIN: &str = "borg-rpc-v1";

/// Info: (20261219 - Luphia)
/// 同樣的簽章格式、不同的網域字串：drone 呼叫別的服務時用（例如 CAFECA 的 `cafeca-drone-v1`），
/// 簽給一個服務的請求不能拿到另一個服務重放。
pub fn message_in(
    domain: &str,
    method: &str,
    params: &serde_json::Value,
    ts: u64,
    nonce: &str,
) -> [u8; 32] {
    let params = serde_json::to_vec(params).unwrap_or_default();
    sha256_parts(&[
        domain.as_bytes(),
        method.as_bytes(),
        &sha256(&params).0,
        &ts.to_le_bytes(),
        nonce.as_bytes(),
    ])
    .0
}

/// Info: (20261219 - Luphia) 一把簽署用的金鑰（CLI 與測試用）。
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
        self.sign_in(DOMAIN, method, params, ts)
    }

    /// Info: (20261219 - Luphia) 以指定的網域字串簽章（[`message_in`]）。
    pub fn sign_in(
        &self,
        domain: &str,
        method: &str,
        params: &serde_json::Value,
        ts: u64,
    ) -> Result<Auth, AuthError> {
        let mut n = [0u8; 12];
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(&mut n))
            .map_err(|e| AuthError::Key(e.to_string()))?;
        let nonce = hex::encode(n);
        let msg = message_in(domain, method, params, ts, &nonce);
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

    /// Info: (20261219 - Luphia)
    /// 以這把金鑰簽章、宣稱 `account` 的身分：`account` 是接受這把金鑰的 ERC-1271 合約（例如主人的
    /// 合約帳戶裡登記的工作階段金鑰）。
    pub fn sign_as(
        &self,
        account: &str,
        method: &str,
        params: &serde_json::Value,
        ts: u64,
    ) -> Result<Auth, AuthError> {
        let mut a = self.sign(method, params, ts)?;
        a.addr = account.to_ascii_lowercase();
        Ok(a)
    }
}

/// Info: (20261219 - Luphia)
/// 先驗 secp256k1；不符時，`may_ask(地址)` 為真且有 `contracts` 就問合約（ERC-1271）。回傳呼叫者的地址
/// （小寫）。
pub fn verify_with(
    method: &str,
    params: &serde_json::Value,
    auth: &Auth,
    contracts: Option<&dyn ContractSignatures>,
    may_ask: impl Fn(&str) -> bool,
) -> Result<String, AuthError> {
    let e = match verify(method, params, auth) {
        Ok(a) => return Ok(a),
        Err(e @ (AuthError::BadSignature | AuthError::WrongAddress)) => e,
        Err(e) => return Err(e),
    };
    let addr = auth.addr.to_ascii_lowercase();
    let well_formed = addr.len() == 42
        && addr.starts_with("0x")
        && addr[2..].bytes().all(|b| b.is_ascii_hexdigit());
    let Some(c) = contracts.filter(|_| well_formed && may_ask(&addr)) else {
        return Err(e);
    };
    let sig =
        hex::decode(auth.sig.trim_start_matches("0x")).map_err(|_| AuthError::BadSignature)?;
    if sig.is_empty() || sig.len() > MAX_CONTRACT_SIG {
        return Err(AuthError::BadSignature);
    }
    let msg = message(method, params, auth.ts, &auth.nonce);
    match c.is_valid(&addr, msg, &sig) {
        Ok(true) => Ok(addr),
        Ok(false) => Err(AuthError::ContractRejected),
        Err(x) => Err(AuthError::ContractUnavailable(x)),
    }
}

/// Info: (20261219 - Luphia) 交給合約驗的簽章最長幾個位元組（WebAuthn 斷言約 300～700）。
pub const MAX_CONTRACT_SIG: usize = 4096;

/// Info: (20261219 - Luphia) 驗證 secp256k1 簽章並回傳呼叫者的地址。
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

/// Info: (20261219 - Luphia) 防重放：時間窗內每個 nonce 只能用一次。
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
        // Info: (20261219 - Luphia) 私鑰 1 的 Ethereum 地址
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
        // Info: (20261219 - Luphia) 改方法、改參數、改時間都會失敗
        assert!(verify("borg_cancelTask", &p, &a).is_err());
        assert!(verify("borg_getTask", &json!({"task": "t2"}), &a).is_err());
        let mut b = a.clone();
        b.ts += 1;
        assert!(verify("borg_getTask", &p, &b).is_err());
        // Info: (20261219 - Luphia) 冒用別人的地址
        let mut c = a.clone();
        c.addr = Key::generate().unwrap().address();
        assert_eq!(verify("borg_getTask", &p, &c), Err(AuthError::WrongAddress));
        // Info: (20261219 - Luphia) 往返
        let k2 = Key::from_hex(&k.to_hex()).unwrap();
        assert_eq!(k2.address(), k.address());
    }

    struct Fake(String, Vec<u8>);
    impl ContractSignatures for Fake {
        fn is_valid(&self, account: &str, _h: [u8; 32], sig: &[u8]) -> Result<bool, String> {
            Ok(account == self.0 && sig == self.1.as_slice())
        }
    }

    #[test]
    fn contract_accounts_verify_through_erc1271() {
        let k = Key::generate().unwrap();
        let account = "0x00000000000000000000000000000000000000aa";
        let p = json!({});
        let a = k.sign_as(account, "borg_status", &p, 1000).unwrap();
        let sig = hex::decode(&a.sig).unwrap();
        let c = Fake(account.into(), sig);
        // Info: (20261219 - Luphia) a role holder: asked, accepted
        assert_eq!(
            verify_with("borg_status", &p, &a, Some(&c), |_| true).unwrap(),
            account
        );
        // Info: (20261219 - Luphia) without a role nobody asks the chain
        assert_eq!(
            verify_with("borg_status", &p, &a, Some(&c), |_| false),
            Err(AuthError::WrongAddress)
        );
        assert_eq!(
            verify_with("borg_status", &p, &a, None, |_| true),
            Err(AuthError::WrongAddress)
        );
        // Info: (20261219 - Luphia) a signature of any length (a WebAuthn assertion)
        let mut w = a.clone();
        w.sig = hex::encode(vec![7u8; 300]);
        let c2 = Fake(account.into(), vec![7u8; 300]);
        assert_eq!(
            verify_with("borg_status", &p, &w, Some(&c2), |_| true).unwrap(),
            account
        );
        assert_eq!(
            verify_with("borg_status", &p, &w, Some(&c), |_| true),
            Err(AuthError::ContractRejected)
        );
        // Info: (20261219 - Luphia) a plain key still verifies without asking
        let own = k.sign("borg_status", &p, 1000).unwrap();
        assert_eq!(
            verify_with("borg_status", &p, &own, Some(&c), |_| panic!()).unwrap(),
            k.address()
        );
    }

    #[test]
    fn erc1271_abi() {
        let d = erc1271_calldata([1; 32], &[9; 33]);
        assert_eq!(d.len(), 4 + 32 * 3 + 64);
        assert_eq!(&d[..4], &ERC1271_MAGIC);
        assert_eq!(d[4 + 32 + 31], 64);
        assert_eq!(d[4 + 64 + 31], 33);
        let mut ok = [0u8; 32];
        ok[..4].copy_from_slice(&ERC1271_MAGIC);
        assert!(erc1271_accepted(&ok));
        assert!(!erc1271_accepted(&[0u8; 32]));
        assert!(!erc1271_accepted(&ERC1271_MAGIC));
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

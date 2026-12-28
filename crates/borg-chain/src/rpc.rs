//! Info: (20261219 - Luphia)
//! [`RpcChain`]: the body's [`Chain`] on a real Borg chain node over Ethereum JSON-RPC
//! (`docs/design/CHAIN-C0.md` §7).
//!
//! - Reads are `eth_call`s to the protocol precompile; writes are EIP-1559 transactions signed
//!   with the drone's key.
//! - Every write carries the Kernel's idempotency key as a calldata suffix. Before sending, the
//!   chain is asked whether the key was already used (`idemTx`); a duplicate returns the first
//!   transaction's receipt with `duplicate = true` and is not sent again.
//! - `register`, `activate` and `anchor` are sent as zero-fee system transactions first and as paid
//!   transactions when the free quota is used up.

use crate::eth::{self, Abi, Addr, Ret, Tx1559};
use crate::{Account, Chain, ChainError, DirectiveKind, DirectiveRecord, Receipt, Tx, TxKind};
use borg_types::{Hash32, MicroNanite};
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// Info: (20261219 - Luphia) Address of the protocol precompile.
pub const PROTOCOL: Addr = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xb0, 0x46,
];

/// Info: (20261219 - Luphia) Wei per micro-nanite (nanite has 18 decimals; the body counts in micro-nanite).
pub const WEI_PER_MICRO: u128 = 1_000_000_000_000;

/// Info: (20261219 - Luphia) Marker of the idempotency-key suffix.
pub const IDEM_MAGIC: &[u8; 8] = b"BORGIDEM";

/// Info: (20261219 - Luphia) Well-known development issuer key (Hardhat #1). Insecure: development chains only.
pub const DEV_ISSUER_KEY: &str = "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";
/// Info: (20261219 - Luphia) Well-known development platform key (Hardhat #0). Insecure: development chains only.
pub const DEV_PLATFORM_KEY: &str =
    "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

/// Info: (20261219 - Luphia) A protocol account as `accountOf` returns it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtocolAccount {
    pub kind: u8,
    pub status: u8,
    pub owner_id: u64,
    pub owner: Option<Addr>,
    pub controller: Option<Addr>,
    pub activated_epoch: u64,
    pub debt_wei: u128,
    pub floor_wei: u128,
    pub anchor_head: [u8; 32],
    pub anchor_events: u64,
}

/// Info: (20261219 - Luphia) A Locutus from the registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocutusEntry {
    pub operator: Addr,
    pub endpoint: String,
    pub private: bool,
    pub vision: bool,
    pub models: Vec<ModelEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelEntry {
    pub model: String,
    pub input_price: u128,
    pub cached_price: u128,
    pub output_price: u128,
    pub cache_ttl: u64,
}

/// Info: (20261219 - Luphia) The digest an owner-credential issuer signs (matches `borg_protocol::credential_digest`).
pub fn credential_digest(
    chain_id: u64,
    drone: &Addr,
    owner: &Addr,
    nullifier: &[u8; 32],
) -> [u8; 32] {
    let mut b = b"borg-owner-credential".to_vec();
    b.extend_from_slice(&eth::word_u128(chain_id as u128));
    b.extend_from_slice(drone);
    b.extend_from_slice(owner);
    b.extend_from_slice(nullifier);
    eth::keccak(&b)
}

/// Info: (20261219 - Luphia) Signs an owner credential (65 bytes, v = 27/28).
pub fn sign_credential(
    issuer: &SigningKey,
    chain_id: u64,
    drone: &Addr,
    owner: &Addr,
    nullifier: &[u8; 32],
) -> Result<Vec<u8>, String> {
    let d = credential_digest(chain_id, drone, owner, nullifier);
    let (sig, rec) = issuer
        .sign_prehash_recoverable(&d)
        .map_err(|e| e.to_string())?;
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rec.to_byte());
    Ok(out)
}

/// Info: (20261219 - Luphia) Version 2 of the credential digest (with an expiry block; pairing step 2).
pub fn credential_digest_v2(
    chain_id: u64,
    drone: &Addr,
    owner: &Addr,
    nullifier: &[u8; 32],
    expires_block: u64,
) -> [u8; 32] {
    let mut b = b"borg-owner-credential-v2".to_vec();
    b.extend_from_slice(&eth::word_u128(chain_id as u128));
    b.extend_from_slice(drone);
    b.extend_from_slice(owner);
    b.extend_from_slice(nullifier);
    b.extend_from_slice(&expires_block.to_be_bytes());
    eth::keccak(&b)
}

/// Info: (20261219 - Luphia)
/// A version-2 credential as `register` and `claimOwner` take it: 65 bytes of signature, then the
/// expiry block (8 bytes, big-endian).
pub fn sign_credential_v2(
    issuer: &SigningKey,
    chain_id: u64,
    drone: &Addr,
    owner: &Addr,
    nullifier: &[u8; 32],
    expires_block: u64,
) -> Result<Vec<u8>, String> {
    let d = credential_digest_v2(chain_id, drone, owner, nullifier, expires_block);
    let (sig, rec) = issuer
        .sign_prehash_recoverable(&d)
        .map_err(|e| e.to_string())?;
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rec.to_byte());
    out.extend_from_slice(&expires_block.to_be_bytes());
    Ok(out)
}

/// Info: (20261219 - Luphia) The expiry block of a version-2 credential (73 bytes); `None` for version 1.
pub fn credential_expiry(sig: &[u8]) -> Option<u64> {
    (sig.len() == 73).then(|| u64::from_be_bytes(sig[65..].try_into().expect("8 bytes")))
}

/// Info: (20261219 - Luphia)
/// The issuer that signed an owner credential: version 1 (65 bytes, v = 27/28 or 0/1) or version 2
/// (73 bytes, the signature and the expiry block).
pub fn credential_signer(
    chain_id: u64,
    drone: &Addr,
    owner: &Addr,
    nullifier: &[u8; 32],
    sig: &[u8],
) -> Result<Addr, String> {
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
    let d = match credential_expiry(sig) {
        Some(exp) => credential_digest_v2(chain_id, drone, owner, nullifier, exp),
        None if sig.len() == 65 => credential_digest(chain_id, drone, owner, nullifier),
        None => {
            return Err(format!(
                "credential: {} bytes, expected 65 or 73",
                sig.len()
            ))
        }
    };
    let s = Signature::from_slice(&sig[..64]).map_err(|e| format!("credential: {e}"))?;
    let v = if sig[64] >= 27 { sig[64] - 27 } else { sig[64] };
    let rec = RecoveryId::from_byte(v).ok_or("credential: bad recovery id")?;
    let vk =
        VerifyingKey::recover_from_prehash(&d, &s, rec).map_err(|e| format!("credential: {e}"))?;
    let p = vk.to_encoded_point(false);
    Ok(eth::keccak(&p.as_bytes()[1..])[12..]
        .try_into()
        .expect("20 bytes"))
}

/// Info: (20261219 - Luphia) 推論通道憑證的摘要（與協定 `locutus::voucher_digest` 相同）：`累計` 以 wei 計。
pub fn voucher_digest(chain_id: u64, channel: u64, cumulative_wei: u128) -> [u8; 32] {
    let mut b = b"BORG-VOUCHER\0".to_vec();
    b.extend_from_slice(&chain_id.to_be_bytes());
    b.extend_from_slice(&channel.to_be_bytes());
    b.extend_from_slice(&eth::word_u128(cumulative_wei));
    eth::keccak(&b)
}

/// Info: (20261219 - Luphia) 分項憑證的摘要（`redeemSplit`）：另含 Collective 模型的累計。
pub fn split_voucher_digest(
    chain_id: u64,
    channel: u64,
    cumulative_wei: u128,
    collective_wei: u128,
) -> [u8; 32] {
    let mut b = b"BORG-VOUCHER2\0".to_vec();
    b.extend_from_slice(&chain_id.to_be_bytes());
    b.extend_from_slice(&channel.to_be_bytes());
    b.extend_from_slice(&eth::word_u128(cumulative_wei));
    b.extend_from_slice(&eth::word_u128(collective_wei));
    eth::keccak(&b)
}

/// Info: (20261219 - Luphia) 簽一個摘要（r‖s‖v，v = 27 + recovery id）。
pub fn sign_digest(key: &SigningKey, d: &[u8; 32]) -> Result<Vec<u8>, String> {
    let (sig, rec) = key.sign_prehash_recoverable(d).map_err(|e| e.to_string())?;
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rec.to_byte());
    Ok(out)
}

/// Info: (20261219 - Luphia) 推論通道的狀態（`channelOf`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChannelInfo {
    pub payer: Addr,
    pub operator: Addr,
    pub locked_wei: u128,
    pub redeemed_wei: u128,
    pub credit_wei: u128,
    /// Info: (20261219 - Luphia) 1 開啟、2 關閉中、3 已關閉。
    pub status: u8,
}

/// Info: (20261219 - Luphia) 雇用的狀態（協定 `hire.rs`）。
pub const HIRE_OFFERED: u8 = 1;
pub const HIRE_ACTIVE: u8 = 2;
pub const HIRE_ENDED: u8 = 3;
pub const HIRE_WITHDRAWN: u8 = 4;

/// Info: (20261219 - Luphia) 按天雇用（`hireOf`；CHAIN.md §4.12）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HireInfo {
    pub id: u64,
    pub employer: Addr,
    pub drone: Addr,
    pub days: u64,
    pub paid: u64,
    pub daily_wei: u128,
    pub budget_wei: u128,
    pub status: u8,
    pub end_at: u64,
}

/// Info: (20261219 - Luphia) 委託的狀態（協定 `commission.rs`）。
pub const CM_OPEN: u8 = 1;
pub const CM_ASSIGNED: u8 = 2;
pub const CM_DELIVERED: u8 = 3;
pub const CM_COMPLETED: u8 = 4;
pub const CM_REJECTED: u8 = 5;
pub const CM_DISPUTED: u8 = 6;
pub const CM_CANCELLED: u8 = 7;
pub const CM_RESOLVED: u8 = 8;

/// Info: (20261219 - Luphia) 委託（`commissionOf`；CHAIN.md §4.1）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommissionInfo {
    pub id: u64,
    pub client: Addr,
    pub provider: Addr,
    pub assignee: Addr,
    pub reward_wei: u128,
    pub deposit_wei: u128,
    pub status: u8,
    /// Info: (20261219 - Luphia) 說明的內容雜湊（Vinculum 物件）。
    pub spec: [u8; 32],
    /// Info: (20261219 - Luphia) 交付的信封（Vinculum 物件）。
    pub result: [u8; 32],
    pub case_id: u64,
    pub award_pct: u8,
}

/// Info: (20261219 - Luphia) 單元的認領紀錄：(貢獻者, 資料集倉庫, commit)。
pub type UnitClaim = (Addr, [u8; 32], [u8; 32]);

/// Info: (20261219 - Luphia) 陪審案件的種類（協定 `jury.rs` 的 `KIND_*`）。
pub const CASE_AUDIT: u8 = 1;
pub const CASE_COMMISSION: u8 = 2;
pub const CASE_BAD_FAITH: u8 = 3;
pub const CASE_REPORT: u8 = 4;
pub const CASE_LOCUTUS: u8 = 5;
/// Info: (20261219 - Luphia) 抽樣審核的選項。
pub const AUDIT_ACCEPT: u8 = 1;
pub const AUDIT_REJECT: u8 = 2;
pub const AUDIT_FLAG: u8 = 3;

/// Info: (20261219 - Luphia) 陪審案件（`caseOf`；CHAIN.md §4.10）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaseInfo {
    pub id: u64,
    pub kind: u8,
    /// Info: (20261219 - Luphia) 1：k=3、2：k=7、3：平台終審。
    pub level: u8,
    /// Info: (20261219 - Luphia) 1 開放、2 已決定、3 結案。
    pub status: u8,
    /// Info: (20261219 - Luphia) 審核的單元、檢舉的對象…（依種類）。
    pub subject: [u8; 32],
    pub jurors: Vec<Addr>,
    pub votes: Vec<u8>,
    /// Info: (20261219 - Luphia) 區塊高度。
    pub deadline: u64,
    pub outcome: u8,
    pub final_outcome: u8,
}

impl CaseInfo {
    /// Info: (20261219 - Luphia) `who` 在這個案件的席次與是否已投票。
    pub fn seat(&self, who: &Addr) -> Option<(usize, bool)> {
        self.jurors
            .iter()
            .position(|j| j == who)
            .map(|i| (i, self.votes.get(i).copied().unwrap_or(0) != 0))
    }
}

pub fn key_from_hex(h: &str) -> Result<SigningKey, String> {
    let b = hex::decode(h.trim().trim_start_matches("0x")).map_err(|e| e.to_string())?;
    SigningKey::from_slice(&b).map_err(|e| e.to_string())
}

/// Info: (20261219 - Luphia) JSON-RPC client of a Borg chain node, signing as one account.
pub struct RpcChain {
    url: String,
    key: SigningKey,
    address: Addr,
    chain_id: u64,
    agent: ureq::Agent,
    /// Info: (20261219 - Luphia) How long to wait for a receipt.
    pub receipt_timeout: Duration,
}

fn err(e: impl std::fmt::Display) -> ChainError {
    ChainError::State(e.to_string())
}

fn hex_u128(v: &Value) -> Result<u128, ChainError> {
    let s = v
        .as_str()
        .ok_or_else(|| err(format!("expected a hex number, got {v}")))?;
    u128::from_str_radix(s.trim_start_matches("0x"), 16).map_err(err)
}

fn hex_bytes(v: &Value) -> Result<Vec<u8>, ChainError> {
    let s = v
        .as_str()
        .ok_or_else(|| err(format!("expected hex data, got {v}")))?;
    hex::decode(s.trim_start_matches("0x")).map_err(err)
}

fn h32(s: &str) -> Option<[u8; 32]> {
    hex::decode(s.trim_start_matches("0x"))
        .ok()?
        .try_into()
        .ok()
}

impl RpcChain {
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into()
    }

    fn read_chain_id(agent: &ureq::Agent, url: &str) -> Result<u64, ChainError> {
        let id = Self::call(agent, url, "eth_chainId", json!([]))?;
        let digits = id
            .as_str()
            .and_then(|s| s.strip_prefix("0x"))
            .filter(|s| {
                !s.is_empty()
                    && s.bytes().all(|b| b.is_ascii_hexdigit())
                    && (s.len() == 1 || !s.starts_with('0'))
            })
            .ok_or_else(|| err("invalid chain id quantity"))?;
        u64::from_str_radix(digits, 16).map_err(|_| err("chain id exceeds u64"))
    }

    /// Info: (20261228 - Luphia) Identify a network before creating a local key. The signing connection checks again.
    pub fn probe_chain_id(url: &str) -> Result<u64, ChainError> {
        Self::read_chain_id(&Self::agent(), url.trim_end_matches('/'))
    }

    /// Info: (20261219 - Luphia) Connects to `url` and signs as `key`.
    pub fn connect(url: &str, key: SigningKey) -> Result<RpcChain, ChainError> {
        let agent = Self::agent();
        let url = url.trim_end_matches('/');
        let chain_id = Self::read_chain_id(&agent, url)?;
        let address = eth::address_of(&key);
        Ok(RpcChain {
            url: url.to_owned(),
            key,
            address,
            chain_id,
            agent,
            receipt_timeout: Duration::from_secs(60),
        })
    }

    /// Info: (20261219 - Luphia)
    /// Whether `a` may sign owner credentials: the protocol's issuer (`roles()`) or one added with
    /// `setIssuer` (`isIssuer`).
    pub fn is_issuer(&self, a: &Addr) -> Result<bool, ChainError> {
        let r = self.call_contract(&PROTOCOL, eth::selector("roles()").to_vec())?;
        if r.len() >= 64 && r[44..64] == a[..] {
            return Ok(true);
        }
        let mut data = eth::selector("isIssuer(address)").to_vec();
        data.extend_from_slice(&eth::word_addr(a));
        let r = self.call_contract(&PROTOCOL, data)?;
        Ok(r.len() >= 32 && r[31] == 1)
    }

    pub fn address(&self) -> Addr {
        self.address
    }

    pub fn address_hex(&self) -> String {
        eth::addr_hex(&self.address)
    }

    pub fn chain_id(&self) -> u64 {
        self.chain_id
    }

    /// Info: (20261219 - Luphia) One JSON-RPC call. A node error becomes `ChainError::State(message)`.
    pub fn rpc(&self, method: &str, params: Value) -> Result<Value, ChainError> {
        Self::call(&self.agent, &self.url, method, params)
    }

    fn call(
        agent: &ureq::Agent,
        url: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, ChainError> {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let mut resp = agent
            .post(url)
            .header("Content-Type", "application/json")
            .send(body.to_string().as_bytes())
            .map_err(|e| err(format!("{url}: {e}")))?;
        let text = resp.body_mut().read_to_string().map_err(err)?;
        let v: Value = serde_json::from_str(&text).map_err(|e| err(format!("{e}: {text}")))?;
        if let Some(e) = v.get("error") {
            let mut msg = e["message"].as_str().unwrap_or("error").to_owned();
            if let Some(reason) = e.get("data").and_then(|d| d.as_str()).and_then(|d| {
                hex::decode(d.trim_start_matches("0x"))
                    .ok()
                    .and_then(|b| eth::revert_reason(&b))
            }) {
                msg = format!("{msg}: {reason}");
            }
            return Err(ChainError::State(msg));
        }
        Ok(v["result"].clone())
    }

    /// Info: (20261219 - Luphia) `eth_call` to the protocol precompile from this account.
    pub fn view(&self, data: Vec<u8>) -> Result<Vec<u8>, ChainError> {
        let r = self.rpc(
            "eth_call",
            json!([{"from": self.address_hex(), "to": eth::addr_hex(&PROTOCOL), "data": format!("0x{}", hex::encode(data))}, "latest"]),
        )?;
        hex_bytes(&r)
    }

    /// Info: (20261219 - Luphia) `eth_call` to any contract from this account (read-only).
    pub fn call_contract(&self, to: &Addr, data: Vec<u8>) -> Result<Vec<u8>, ChainError> {
        let r = self.rpc(
            "eth_call",
            json!([{"from": self.address_hex(), "to": eth::addr_hex(to), "data": format!("0x{}", hex::encode(data))}, "latest"]),
        )?;
        hex_bytes(&r)
    }

    pub fn balance_wei(&self, a: &Addr) -> Result<u128, ChainError> {
        hex_u128(&self.rpc("eth_getBalance", json!([eth::addr_hex(a), "latest"]))?)
    }

    pub fn protocol_account(&self, a: &Addr) -> Result<ProtocolAccount, ChainError> {
        let out = self.view(eth::call("accountOf(address)", &[Abi::addr(a)]))?;
        let r = Ret(&out);
        let opt = |x: Addr| (x != [0u8; 20]).then_some(x);
        Ok(ProtocolAccount {
            kind: r.u64(0).map_err(err)? as u8,
            status: r.u64(1).map_err(err)? as u8,
            owner_id: r.u64(2).map_err(err)?,
            owner: opt(r.addr(3).map_err(err)?),
            controller: opt(r.addr(4).map_err(err)?),
            activated_epoch: r.u64(5).map_err(err)?,
            debt_wei: r.u128(6).map_err(err)?,
            floor_wei: r.u128(7).map_err(err)?,
            anchor_head: r.word(8).map_err(err)?,
            anchor_events: r.u64(9).map_err(err)?,
        })
    }

    pub fn param(&self, name: &str) -> Result<u128, ChainError> {
        let out = self.view(eth::call("param(string)", &[Abi::str(name)]))?;
        Ret(&out).u128(0).map_err(err)
    }

    /// Info: (20261219 - Luphia) Every registered Locutus with its models.
    pub fn locutus_registry(&self) -> Result<Vec<LocutusEntry>, ChainError> {
        let n = Ret(&self.view(eth::call("locutusCount()", &[]))?)
            .u64(0)
            .map_err(err)?;
        let mut out = Vec::new();
        for i in 0..n {
            let b = self.view(eth::call("locutusAt(uint256)", &[Abi::uint(i as u128)]))?;
            let r = Ret(&b);
            let operator = r.addr(0).map_err(err)?;
            let count = r.u64(4).map_err(err)?;
            let mut models = Vec::new();
            for j in 0..count {
                let m = self.view(eth::call(
                    "modelAt(address,uint256)",
                    &[Abi::addr(&operator), Abi::uint(j as u128)],
                ))?;
                let m = Ret(&m);
                models.push(ModelEntry {
                    model: m.string(0).map_err(err)?,
                    input_price: m.u128(1).map_err(err)?,
                    cached_price: m.u128(2).map_err(err)?,
                    output_price: m.u128(3).map_err(err)?,
                    cache_ttl: m.u64(4).map_err(err)?,
                });
            }
            out.push(LocutusEntry {
                operator,
                endpoint: r.string(1).map_err(err)?,
                private: r.bool(2).map_err(err)?,
                vision: r.bool(3).map_err(err)?,
                models,
            });
        }
        Ok(out)
    }

    fn idem_tx(&self, key: &Hash32) -> Result<Option<[u8; 32]>, ChainError> {
        let out = self.view(eth::call(
            "idemTx(address,bytes32)",
            &[Abi::addr(&self.address), Abi::Word(key.0)],
        ))?;
        let h = Ret(&out).word(0).map_err(err)?;
        Ok((h != [0u8; 32]).then_some(h))
    }

    fn receipt(&self, hash: &[u8; 32]) -> Result<Option<Value>, ChainError> {
        let r = self.rpc(
            "eth_getTransactionReceipt",
            json!([format!("0x{}", hex::encode(hash))]),
        )?;
        Ok((!r.is_null()).then_some(r))
    }

    fn wait_receipt(&self, hash: &[u8; 32]) -> Result<Value, ChainError> {
        let t0 = Instant::now();
        loop {
            if let Some(r) = self.receipt(hash)? {
                return Ok(r);
            }
            if t0.elapsed() > self.receipt_timeout {
                return Err(err(format!("no receipt for 0x{} yet", hex::encode(hash))));
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn to_receipt(
        &self,
        hash: &[u8; 32],
        r: &Value,
        data: &[u8],
        to: &Addr,
        duplicate: bool,
    ) -> Result<Receipt, ChainError> {
        let ok = r["status"] == "0x1";
        let block = hex_u128(&r["blockNumber"])? as u64;
        let mut detail = format!("0x{}", hex::encode(hash));
        if !ok && !duplicate {
            // Info: (20261219 - Luphia) Replay as a call to learn the revert reason.
            let why = self
                .rpc(
                    "eth_call",
                    json!([{"from": self.address_hex(), "to": eth::addr_hex(to), "data": format!("0x{}", hex::encode(data))}, format!("{:#x}", block.saturating_sub(1))]),
                )
                .err()
                .map(|e| e.to_string());
            if let Some(w) = why {
                detail = format!("{detail}: {w}");
            }
        }
        Ok(Receipt {
            block,
            ok,
            detail,
            duplicate,
        })
    }

    /// Info: (20261219 - Luphia) Sends a transaction with an idempotency key and waits for its receipt.
    pub fn send(
        &self,
        to: Addr,
        value_wei: u128,
        data: Vec<u8>,
        idem: Hash32,
        try_free: bool,
    ) -> Result<Receipt, ChainError> {
        if let Some(h) = self.idem_tx(&idem)? {
            let r = self.wait_receipt(&h)?;
            return self.to_receipt(&h, &r, &data, &to, true);
        }
        let mut full = data.clone();
        full.extend_from_slice(IDEM_MAGIC);
        full.extend_from_slice(&idem.0);
        let nonce = hex_u128(&self.rpc(
            "eth_getTransactionCount",
            json!([self.address_hex(), "pending"]),
        )?)? as u64;
        let call = json!({"from": self.address_hex(), "to": eth::addr_hex(&to), "value": format!("{value_wei:#x}"), "data": format!("0x{}", hex::encode(&full))});
        let gas = match self.rpc("eth_estimateGas", json!([call])) {
            Ok(g) => (hex_u128(&g)? as u64).saturating_mul(12) / 10 + 10_000,
            Err(_) => 1_000_000, // Info: (20261219 - Luphia) let the chain record the failure and its reason
        };
        let mut tx = Tx1559 {
            chain_id: self.chain_id,
            nonce,
            max_priority_fee: 0,
            max_fee: 0,
            gas,
            to,
            value: value_wei,
            data: full,
        };
        let attempt = |tx: &Tx1559| -> Result<[u8; 32], ChainError> {
            let (raw, hash) = tx.sign(&self.key).map_err(err)?;
            self.rpc(
                "eth_sendRawTransaction",
                json!([format!("0x{}", hex::encode(raw))]),
            )?;
            Ok(hash)
        };
        let paid = |tx: &mut Tx1559| -> Result<(), ChainError> {
            let price = hex_u128(&self.rpc("eth_gasPrice", json!([]))?)?;
            tx.max_fee = price.saturating_mul(2).max(1);
            Ok(())
        };
        let free = try_free && gas <= 1_000_000;
        if !free {
            paid(&mut tx)?;
        }
        let hash = match attempt(&tx) {
            Ok(h) => h,
            Err(ChainError::State(m)) if free && m.contains("fee too low") => {
                paid(&mut tx)?;
                attempt(&tx)?
            }
            Err(ChainError::State(m)) if m.contains("duplicate idempotency key") => {
                let h = m
                    .rsplit(' ')
                    .next()
                    .and_then(h32)
                    .ok_or_else(|| err(m.clone()))?;
                let r = self.wait_receipt(&h)?;
                return self.to_receipt(&h, &r, &data, &to, true);
            }
            Err(e) => return Err(e),
        };
        let r = self.wait_receipt(&hash)?;
        self.to_receipt(&hash, &r, &data, &to, false)
    }

    /// Info: (20261219 - Luphia) Registers this account as a drone with an owner credential (zero-fee system transaction).
    pub fn register(
        &self,
        owner: Option<&Addr>,
        nullifier: [u8; 32],
        credential: &[u8],
        node_id: &[u8],
    ) -> Result<Receipt, ChainError> {
        let owner = owner.copied().unwrap_or([0u8; 20]);
        let data = eth::call(
            "register(address,bytes32,bytes,bytes)",
            &[
                Abi::addr(&owner),
                Abi::Word(nullifier),
                Abi::Bytes(credential.to_vec()),
                Abi::Bytes(node_id.to_vec()),
            ],
        );
        // Info: (20261219 - Luphia) 憑證也是鍵的一部分：登記失敗（例如憑證簽錯）後換一張憑證要能重送，不能被當成同一筆
        let idem = borg_types::sha256_parts(&[b"register", &self.address, credential]);
        self.send(PROTOCOL, 0, data, idem, true)
    }

    /// Info: (20261219 - Luphia) Registers this account as a Locutus and declares one model.
    pub fn register_locutus(
        &self,
        endpoint: &str,
        private: bool,
        vision: bool,
        model: &ModelEntry,
    ) -> Result<(), ChainError> {
        let r = self.send(
            PROTOCOL,
            0,
            eth::call(
                "registerLocutus(string,bool,bool)",
                &[Abi::str(endpoint), Abi::bool(private), Abi::bool(vision)],
            ),
            borg_types::sha256_parts(&[b"locutus", &self.address, endpoint.as_bytes()]),
            false,
        )?;
        if !r.ok {
            return Err(err(r.detail));
        }
        let r = self.send(
            PROTOCOL,
            0,
            eth::call(
                "setModel(string,uint256,uint256,uint256,uint64)",
                &[
                    Abi::str(&model.model),
                    Abi::uint(model.input_price),
                    Abi::uint(model.cached_price),
                    Abi::uint(model.output_price),
                    Abi::uint(model.cache_ttl as u128),
                ],
            ),
            // Info: (20261219 - Luphia) 價格也是鍵的一部分：改價要送新的交易（只用模型名稱的話，改價會被當成重送而沒有送出）
            borg_types::sha256_parts(&[
                b"model",
                &self.address,
                model.model.as_bytes(),
                &model.input_price.to_be_bytes(),
                &model.cached_price.to_be_bytes(),
                &model.output_price.to_be_bytes(),
                &model.cache_ttl.to_be_bytes(),
            ]),
            false,
        )?;
        if r.ok {
            Ok(())
        } else {
            Err(err(r.detail))
        }
    }

    fn sender_is_me(&self, from: &str) -> Result<(), ChainError> {
        match eth::parse_addr(from) {
            Ok(a) if a == self.address => Ok(()),
            _ => Err(err(format!(
                "this node signs only as {} (not {from})",
                self.address_hex()
            ))),
        }
    }
}

fn dkind(k: DirectiveKind) -> u128 {
    match k {
        DirectiveKind::Platform => 0,
        DirectiveKind::Owner => 1,
    }
}

impl RpcChain {
    /// Info: (20261219 - Luphia) 生命狀態（`accountOf`、`epoch`、`scoreOf`、`creditOf`、`pauseOf`、`goodStanding`、參數）。
    pub fn life_of(&self, a: &Addr) -> Result<crate::Life, ChainError> {
        let p = self.protocol_account(a)?;
        let e = self.view(eth::call("epoch()", &[]))?;
        let er = Ret(&e);
        let epoch = er.u64(0).map_err(err)?;
        let slots = er.u64(1).map_err(err)?;
        let score = Ret(&self.view(eth::call(
            "scoreOf(address,uint64)",
            &[Abi::addr(a), Abi::uint(epoch as u128)],
        ))?)
        .u64(0)
        .map_err(err)?;
        let credit = Ret(&self.view(eth::call("creditOf(address)", &[Abi::addr(a)]))?)
            .u128(0)
            .map_err(err)?;
        let missed = Ret(&self.view(eth::call("pauseOf(address)", &[Abi::addr(a)]))?)
            .u64(2)
            .map_err(err)?;
        let good = Ret(&self.view(eth::call("goodStanding(address)", &[Abi::addr(a)]))?)
            .bool(0)
            .map_err(err)?;
        let micro = |w: u128| (w / WEI_PER_MICRO).min(MicroNanite::MAX as u128) as MicroNanite;
        // Info: (20261219 - Luphia) 主人（與平台）累計的撥款與提領（CHAIN.md §4.8，v0.40）；還沒升級的節點沒有這個檢視，當作 0
        let funding = self
            .view(eth::call("fundingOf(address)", &[Abi::addr(a)]))
            .ok()
            .and_then(|out| {
                let r = Ret(&out);
                Some((r.u128(0).ok()?, r.u128(1).ok()?))
            })
            .unwrap_or((0, 0));
        Ok(crate::Life {
            balance: micro(self.balance_wei(a)?),
            debt: micro(p.debt_wei),
            floor: micro(p.floor_wei),
            status: p.status,
            activated_epoch: p.activated_epoch,
            epoch,
            epoch_slots: slots,
            height: self.height(),
            regen_fee: micro(self.param("regen.fee")?),
            maturation: self.param("regen.maturation")? as u64,
            score_half: score,
            // Info: (20261219 - Luphia) 門檻以分計（每天 3 分），得分以半分計
            score_needed_half: (self.param("reward.min_score")? as u64) * 2,
            missed,
            credit_available: micro(credit),
            good_standing: good,
            funded: micro(funding.0),
            withdrawn: micro(funding.1),
        })
    }
}

impl RpcChain {
    /// Info: (20261219 - Luphia) 付款人對 Locutus 的通道編號（沒有是 0）。
    pub fn channel_id(&self, payer: &Addr, operator: &Addr) -> Result<u64, ChainError> {
        Ret(&self.view(eth::call(
            "channelId(address,address)",
            &[Abi::addr(payer), Abi::addr(operator)],
        ))?)
        .u64(0)
        .map_err(err)
    }

    pub fn channel_of(&self, id: u64) -> Result<ChannelInfo, ChainError> {
        let out = self.view(eth::call("channelOf(uint64)", &[Abi::uint(id as u128)]))?;
        let r = Ret(&out);
        Ok(ChannelInfo {
            payer: r.addr(0).map_err(err)?,
            operator: r.addr(1).map_err(err)?,
            locked_wei: r.u128(2).map_err(err)?,
            redeemed_wei: r.u128(3).map_err(err)?,
            credit_wei: r.u128(4).map_err(err)?,
            status: r.u64(5).map_err(err)? as u8,
        })
    }

    fn proto_tx(&self, data: Vec<u8>, idem: &[&[u8]]) -> Result<(), ChainError> {
        self.proto_tx_with(data, idem, false)
    }

    fn proto_tx_with(
        &self,
        data: Vec<u8>,
        idem: &[&[u8]],
        try_free: bool,
    ) -> Result<(), ChainError> {
        let r = self.send(PROTOCOL, 0, data, borg_types::sha256_parts(idem), try_free)?;
        if r.ok {
            Ok(())
        } else {
            Err(ChainError::State(r.detail))
        }
    }

    /// Info: (20261219 - Luphia) 開推論通道：鎖 `amount`（wei），其中可用成熟期預支 `credit`（wei）。
    pub fn open_channel(
        &self,
        operator: &Addr,
        amount_wei: u128,
        credit_wei: u128,
    ) -> Result<u64, ChainError> {
        // Info: (20261219 - Luphia) 免費配額內（CHAIN.md §4.3）：低於轉出下限的 drone 付不出手續費，仍要能以成熟期預支開通道
        self.proto_tx_with(
            eth::call(
                "openChannel(address,uint256,uint256)",
                &[
                    Abi::addr(operator),
                    Abi::uint(amount_wei),
                    Abi::uint(credit_wei),
                ],
            ),
            &[b"ch.open", operator, &self.height().to_be_bytes()],
            true,
        )?;
        self.channel_id(&self.address(), operator)
    }

    pub fn top_up_channel(&self, id: u64, amount_wei: u128) -> Result<(), ChainError> {
        self.proto_tx(
            eth::call(
                "topUpChannel(uint64,uint256)",
                &[Abi::uint(id as u128), Abi::uint(amount_wei)],
            ),
            &[b"ch.topup", &id.to_be_bytes(), &self.height().to_be_bytes()],
        )
    }

    /// Info: (20261219 - Luphia) Locutus 兌付最新的憑證（有 Collective 部分時用 `redeemSplit`）。
    pub fn redeem(
        &self,
        id: u64,
        cumulative_wei: u128,
        collective_wei: u128,
        sig: &[u8],
    ) -> Result<(), ChainError> {
        let data = if collective_wei == 0 {
            eth::call(
                "redeem(uint64,uint256,bytes)",
                &[
                    Abi::uint(id as u128),
                    Abi::uint(cumulative_wei),
                    Abi::Bytes(sig.to_vec()),
                ],
            )
        } else {
            eth::call(
                "redeemSplit(uint64,uint256,uint256,bytes)",
                &[
                    Abi::uint(id as u128),
                    Abi::uint(cumulative_wei),
                    Abi::uint(collective_wei),
                    Abi::Bytes(sig.to_vec()),
                ],
            )
        };
        self.proto_tx(
            data,
            &[
                b"ch.redeem",
                &id.to_be_bytes(),
                &eth::word_u128(cumulative_wei),
            ],
        )
    }
}

impl RpcChain {
    /// Info: (20261219 - Luphia) 陪審案件；不存在時 None。
    pub fn case_of(&self, id: u64) -> Result<Option<CaseInfo>, ChainError> {
        let out = self.view(eth::call("caseOf(uint64)", &[Abi::uint(id as u128)]))?;
        let r = Ret(&out);
        let level = r.u64(1).map_err(err)? as u8;
        if level == 0 {
            return Ok(None);
        }
        let jurors = r
            .bytes(4)
            .map_err(err)?
            .chunks(20)
            .filter_map(|c| c.try_into().ok())
            .collect();
        Ok(Some(CaseInfo {
            id,
            kind: r.u64(0).map_err(err)? as u8,
            level,
            status: r.u64(2).map_err(err)? as u8,
            subject: r.word(3).map_err(err)?,
            jurors,
            votes: r.bytes(5).map_err(err)?,
            deadline: r.u64(6).map_err(err)?,
            outcome: r.u64(7).map_err(err)? as u8,
            final_outcome: r.u64(9).map_err(err)? as u8,
        }))
    }

    /// Info: (20261219 - Luphia) 投票（押 `jury.bond`）。
    pub fn attest(&self, case: u64, option: u8) -> Result<(), ChainError> {
        self.proto_tx(
            eth::call(
                "attest(uint64,uint8)",
                &[Abi::uint(case as u128), Abi::uint(option as u128)],
            ),
            &[b"jury.attest", &case.to_be_bytes()],
        )
    }

    /// Info: (20261219 - Luphia) 委託；不存在時 None。
    pub fn commission_of(&self, id: u64) -> Result<Option<CommissionInfo>, ChainError> {
        let out = self.view(eth::call("commissionOf(uint64)", &[Abi::uint(id as u128)]))?;
        let r = Ret(&out);
        let status = r.u64(5).map_err(err)? as u8;
        if status == 0 {
            return Ok(None);
        }
        Ok(Some(CommissionInfo {
            id,
            client: r.addr(0).map_err(err)?,
            provider: r.addr(1).map_err(err)?,
            assignee: r.addr(2).map_err(err)?,
            reward_wei: r.u128(3).map_err(err)?,
            deposit_wei: r.u128(4).map_err(err)?,
            status,
            spec: r.word(6).map_err(err)?,
            result: r.word(7).map_err(err)?,
            case_id: r.u64(8).map_err(err)?,
            award_pct: r.u64(9).map_err(err)? as u8,
        }))
    }

    /// Info: (20261219 - Luphia)
    /// 發布委託（報酬鎖進協定）；`deposit_wei` 為 None 時用預設（`commission.deposit`）；`idem` 區分同一份說明的
    /// 不同發布。回傳編號。
    pub fn post_commission(
        &self,
        spec: &[u8; 32],
        reward_wei: u128,
        deposit_wei: Option<u128>,
        assignee: Option<&Addr>,
        deliver_blocks: u64,
        idem: &[u8],
    ) -> Result<u64, ChainError> {
        let deposit = match deposit_wei {
            Some(d) => Abi::uint(d),
            None => Abi::Word([0xff; 32]),
        };
        self.proto_tx(
            eth::call(
                "postCommission(bytes32,uint256,uint256,address,uint64,bool)",
                &[
                    Abi::Word(*spec),
                    Abi::uint(reward_wei),
                    deposit,
                    Abi::addr(assignee.unwrap_or(&[0u8; 20])),
                    Abi::uint(deliver_blocks as u128),
                    Abi::uint(0),
                ],
            ),
            &[b"cm.post", spec, idem],
        )?;
        let mine = self.commissions_posted(0, Some(&self.address()))?;
        let id = mine
            .iter()
            .rev()
            .map(|(id, _)| *id)
            .find(|id| {
                self.commission_of(*id)
                    .ok()
                    .flatten()
                    .is_some_and(|c| c.spec == *spec)
            })
            .ok_or_else(|| err("the posted commission was not found"))?;
        Ok(id)
    }

    /// Info: (20261219 - Luphia) `CommissionPosted` 事件：(編號, 區塊)，從 `from_block` 起；`client` 只看這位委託方的。
    pub fn commissions_posted(
        &self,
        from_block: u64,
        client: Option<&Addr>,
    ) -> Result<Vec<(u64, u64)>, ChainError> {
        let topic = eth::keccak(b"CommissionPosted(uint64,address,uint256,address)");
        let mut topics = vec![
            serde_json::json!(format!("0x{}", hex::encode(topic))),
            serde_json::Value::Null,
        ];
        if let Some(c) = client {
            topics.push(serde_json::json!(format!(
                "0x{}",
                hex::encode(eth::word_addr(c))
            )));
        }
        let logs = self.rpc(
            "eth_getLogs",
            serde_json::json!([{
                "fromBlock": format!("0x{from_block:x}"),
                "toBlock": "latest",
                "address": eth::addr_hex(&PROTOCOL),
                "topics": topics,
            }]),
        )?;
        let mut out = Vec::new();
        for l in logs.as_array().into_iter().flatten() {
            let id = l["topics"][1]
                .as_str()
                .and_then(h32)
                .map(|w| u64::from_be_bytes(w[24..].try_into().expect("8 bytes")));
            let block = hex_u128(&l["blockNumber"]).unwrap_or(0) as u64;
            if let Some(id) = id {
                out.push((id, block));
            }
        }
        Ok(out)
    }

    fn cm(&self, sig: &str, id: u64, extra: Option<&[u8; 32]>) -> Result<(), ChainError> {
        let mut args = vec![Abi::uint(id as u128)];
        if let Some(w) = extra {
            args.push(Abi::Word(*w));
        }
        self.proto_tx(eth::call(sig, &args), &[sig.as_bytes(), &id.to_be_bytes()])
    }

    /// Info: (20261219 - Luphia) 承接（押保證金）。
    pub fn accept_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("acceptCommission(uint64)", id, None)
    }
    pub fn decline_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("declineCommission(uint64)", id, None)
    }
    /// Info: (20261219 - Luphia) 交付：`result` 是信封的內容雜湊。
    pub fn deliver_commission(&self, id: u64, result: &[u8; 32]) -> Result<(), ChainError> {
        self.cm("deliverCommission(uint64,bytes32)", id, Some(result))
    }
    pub fn approve_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("approveCommission(uint64)", id, None)
    }
    pub fn reject_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("rejectCommission(uint64)", id, None)
    }
    pub fn dispute_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("disputeCommission(uint64)", id, None)
    }
    pub fn cancel_commission(&self, id: u64) -> Result<(), ChainError> {
        self.cm("cancelCommission(uint64)", id, None)
    }

    /// Info: (20261219 - Luphia) 期限推進（驗收期過後完成、逾期重開、不爭議的退件結算）：可以時才送出。
    pub fn advance_commission(&self, id: u64, status: u8) -> Result<bool, ChainError> {
        let sig = match status {
            CM_DELIVERED => "completeCommission(uint64)",
            CM_ASSIGNED => "reopenCommission(uint64)",
            CM_REJECTED => "settleRejected(uint64)",
            _ => return Ok(false),
        };
        self.try_proto(
            eth::call(sig, &[Abi::uint(id as u128)]),
            &[
                sig.as_bytes(),
                &id.to_be_bytes(),
                &self.height().to_be_bytes(),
            ],
        )
    }

    /// Info: (20261219 - Luphia) 委託的時間（區塊）：(發布, 交付期限的區塊數, 承接, 交付, 退件)。
    pub fn commission_times(&self, id: u64) -> Result<(u64, u64, u64, u64, u64), ChainError> {
        let out = self.view(eth::call(
            "commissionTimesOf(uint64)",
            &[Abi::uint(id as u128)],
        ))?;
        let r = Ret(&out);
        let g = |i| r.u64(i).map_err(err);
        Ok((g(0)?, g(1)?, g(2)?, g(3)?, g(4)?))
    }

    /// Info: (20261219 - Luphia) 帳戶有沒有成立的事件（`flag`、`bad_faith`、詐欺；`incidentsOf` 不是空的）。
    pub fn has_incidents(&self, a: &Addr) -> Result<bool, ChainError> {
        let out = self.view(eth::call("incidentsOf(address)", &[Abi::addr(a)]))?;
        Ok(!Ret(&out).bytes(0).map_err(err)?.is_empty())
    }

    /// Info: (20261219 - Luphia) 雇用（`hireOf`）：(雇主, drone, 天數, 已付天數, 日薪 wei, 剩下的推論預算 wei, 狀態, 結束的期)；不存在時 None。
    pub fn hire_of(&self, id: u64) -> Result<Option<HireInfo>, ChainError> {
        let out = self.view(eth::call("hireOf(uint64)", &[Abi::uint(id as u128)]))?;
        let r = Ret(&out);
        let status = r.u64(6).map_err(err)? as u8;
        if status == 0 {
            return Ok(None);
        }
        Ok(Some(HireInfo {
            id,
            employer: r.addr(0).map_err(err)?,
            drone: r.addr(1).map_err(err)?,
            days: r.u64(2).map_err(err)?,
            paid: r.u64(3).map_err(err)?,
            daily_wei: r.u128(4).map_err(err)?,
            budget_wei: r.u128(5).map_err(err)?,
            status,
            end_at: r.u64(7).map_err(err)?,
        }))
    }

    /// Info: (20261219 - Luphia) 雇用的工作範圍（內容雜湊）與開始的期。
    pub fn hire_scope(&self, id: u64) -> Result<([u8; 32], u64), ChainError> {
        let out = self.view(eth::call("hireScopeOf(uint64)", &[Abi::uint(id as u128)]))?;
        let r = Ret(&out);
        Ok((r.word(0).map_err(err)?, r.u64(1).map_err(err)?))
    }

    /// Info: (20261219 - Luphia) `HireState` 事件裡出現過的雇用編號（從 `from_block` 起，不重複、由小到大）。
    pub fn hires_seen(&self, from_block: u64) -> Result<Vec<u64>, ChainError> {
        let topic = eth::keccak(b"HireState(uint64,uint8)");
        let logs = self.rpc(
            "eth_getLogs",
            serde_json::json!([{
                "fromBlock": format!("0x{from_block:x}"),
                "toBlock": "latest",
                "address": eth::addr_hex(&PROTOCOL),
                "topics": [format!("0x{}", hex::encode(topic))],
            }]),
        )?;
        let mut out: Vec<u64> = logs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|l| l["topics"][1].as_str().and_then(h32))
            .map(|w| u64::from_be_bytes(w[24..].try_into().expect("8 bytes")))
            .collect();
        out.sort();
        out.dedup();
        Ok(out)
    }

    pub fn accept_hire(&self, id: u64) -> Result<(), ChainError> {
        self.cm("acceptHire(uint64)", id, None)
    }

    pub fn end_hire(&self, id: u64) -> Result<(), ChainError> {
        self.cm("endHire(uint64)", id, None)
    }

    /// Info: (20261219 - Luphia) 以雇用的推論預算開（或補）到 `operator` 的雇用通道；回傳通道編號。
    pub fn hire_channel(
        &self,
        id: u64,
        operator: &Addr,
        amount_wei: u128,
    ) -> Result<u64, ChainError> {
        self.proto_tx(
            eth::call(
                "hireChannel(uint64,address,uint256)",
                &[
                    Abi::uint(id as u128),
                    Abi::addr(operator),
                    Abi::uint(amount_wei),
                ],
            ),
            &[
                b"hire.ch",
                &id.to_be_bytes(),
                operator,
                &eth::word_u128(amount_wei),
                &self.height().to_be_bytes(),
            ],
        )?;
        self.hire_channel_id(&self.address(), operator)
    }

    /// Info: (20261219 - Luphia) drone 到 `operator` 的雇用通道（沒有是 0）。
    pub fn hire_channel_id(&self, drone: &Addr, operator: &Addr) -> Result<u64, ChainError> {
        Ret(&self.view(eth::call(
            "hireChannelId(address,address)",
            &[Abi::addr(drone), Abi::addr(operator)],
        ))?)
        .u64(0)
        .map_err(err)
    }

    /// Info: (20261219 - Luphia) 要求關閉通道（延遲後 `finishClose`）。
    pub fn request_close(&self, channel: u64) -> Result<(), ChainError> {
        self.cm("requestClose(uint64)", channel, None)
    }

    /// Info: (20261219 - Luphia) 帳戶的節點 id（drone 是目前簽署金鑰的壓縮公鑰，交付以它加密）。
    pub fn node_id_of(&self, a: &Addr) -> Result<Vec<u8>, ChainError> {
        Ret(&self.view(eth::call("nodeIdOf(address)", &[Abi::addr(a)]))?)
            .bytes(0)
            .map_err(err)
    }

    /// Info: (20261219 - Luphia) 發布自己的節點 id（免費配額內）。
    pub fn set_node_id(&self, id: &[u8]) -> Result<(), ChainError> {
        self.proto_tx_with(
            eth::call("setNodeId(bytes)", &[Abi::Bytes(id.to_vec())]),
            &[b"node-id", id],
            true,
        )
    }

    /// Info: (20261219 - Luphia) 工作紀錄：近 30 期完成的付費委託數與銷毀的手續費（wei）。
    pub fn work_record(&self, a: &Addr) -> Result<(u64, u128), ChainError> {
        let out = self.view(eth::call("workRecord(address)", &[Abi::addr(a)]))?;
        let r = Ret(&out);
        Ok((r.u64(0).map_err(err)?, r.u128(1).map_err(err)?))
    }

    /// Info: (20261219 - Luphia) 投票期限已到或全部投完時決定案件；可以決定時才送出（先以 `eth_call` 試算）。
    pub fn finalize_case(&self, case: u64) -> Result<bool, ChainError> {
        self.try_proto(
            eth::call("finalizeCase(uint64)", &[Abi::uint(case as u128)]),
            &[b"jury.finalize", &case.to_be_bytes()],
        )
    }

    /// Info: (20261219 - Luphia) 上訴期過後結案（押金退回、計分）；可以結案時才送出。
    pub fn close_case(&self, case: u64) -> Result<bool, ChainError> {
        self.try_proto(
            eth::call("closeCase(uint64)", &[Abi::uint(case as u128)]),
            &[b"jury.close", &case.to_be_bytes()],
        )
    }

    /// Info: (20261219 - Luphia) 先以 `eth_call` 試算；會成功才送出。回傳是否送出且成功。
    fn try_proto(&self, data: Vec<u8>, idem: &[&[u8]]) -> Result<bool, ChainError> {
        let probe = self.rpc(
            "eth_call",
            serde_json::json!([{
                "from": eth::addr_hex(&self.address()),
                "to": eth::addr_hex(&PROTOCOL),
                "data": format!("0x{}", hex::encode(&data)),
            }, "latest"]),
        );
        if probe.is_err() {
            return Ok(false);
        }
        self.proto_tx(data, idem).map(|_| true)
    }

    /// Info: (20261219 - Luphia) 單元的認領紀錄（`UnitClaimed` 事件）：(貢獻者, 倉庫, commit)；沒有認領過是 None。
    pub fn unit_claim(&self, unit: &[u8; 32]) -> Result<Option<UnitClaim>, ChainError> {
        let topic = eth::keccak(b"UnitClaimed(bytes32,address,bytes32,bytes32)");
        let logs = self.rpc(
            "eth_getLogs",
            serde_json::json!([{
                "fromBlock": "0x0",
                "toBlock": "latest",
                "address": eth::addr_hex(&PROTOCOL),
                "topics": [format!("0x{}", hex::encode(topic)), format!("0x{}", hex::encode(unit))],
            }]),
        )?;
        let Some(last) = logs.as_array().and_then(|a| a.last()) else {
            return Ok(None);
        };
        let who = last["topics"][2]
            .as_str()
            .and_then(h32)
            .ok_or_else(|| err("UnitClaimed without a contributor"))?;
        let data = hex_bytes(&last["data"])?;
        if data.len() < 64 {
            return Err(err("UnitClaimed data is too short"));
        }
        let mut addr = [0u8; 20];
        addr.copy_from_slice(&who[12..]);
        let (mut repo, mut commit) = ([0u8; 32], [0u8; 32]);
        repo.copy_from_slice(&data[..32]);
        commit.copy_from_slice(&data[32..64]);
        Ok(Some((addr, repo, commit)))
    }

    /// Info: (20261219 - Luphia) 迴避（免費配額內；協定重抽一位補上，CHAIN.md §4.10 v0.43）。
    pub fn recuse(&self, case: u64) -> Result<(), ChainError> {
        self.proto_tx_with(
            eth::call("recuse(uint64)", &[Abi::uint(case as u128)]),
            &[b"jury.recuse", &case.to_be_bytes()],
            true,
        )
    }
}

impl Chain for RpcChain {
    fn life(&self, addr: &str) -> Result<Option<crate::Life>, ChainError> {
        let a = eth::parse_addr(addr).map_err(|e| ChainError::State(e.to_string()))?;
        self.life_of(&a).map(Some)
    }

    fn height(&self) -> u64 {
        self.rpc("eth_blockNumber", json!([]))
            .ok()
            .and_then(|v| hex_u128(&v).ok())
            .unwrap_or(0) as u64
    }

    fn account(&self, addr: &str) -> Option<Account> {
        let a = eth::parse_addr(addr).ok()?;
        let p = self.protocol_account(&a).ok()?;
        let balance = self.balance_wei(&a).ok()?;
        Some(Account {
            balance: (balance / WEI_PER_MICRO).min(MicroNanite::MAX as u128) as MicroNanite,
            owner: p.owner.map(|o| eth::addr_hex(&o)),
            last_anchor: (p.anchor_events > 0).then_some((Hash32(p.anchor_head), p.anchor_events)),
        })
    }

    fn submit(&mut self, tx: Tx, _now_s: u64) -> Result<Receipt, ChainError> {
        self.sender_is_me(&tx.from)?;
        let p = PROTOCOL;
        let (to, value, data, free) = match &tx.kind {
            TxKind::Anchor { head, events } => (
                p,
                0,
                eth::call(
                    "anchor(bytes32,uint64)",
                    &[Abi::Word(head.0), Abi::uint(*events as u128)],
                ),
                true,
            ),
            TxKind::Activate => (p, 0, eth::call("activate()", &[]), true),
            TxKind::SetController { controller } => {
                let c = match controller {
                    Some(c) => eth::parse_addr(c).map_err(err)?,
                    None => [0u8; 20],
                };
                (
                    p,
                    0,
                    eth::call("setController(address)", &[Abi::addr(&c)]),
                    false,
                )
            }
            TxKind::Transfer { to, amount } => (
                eth::parse_addr(to).map_err(err)?,
                *amount as u128 * WEI_PER_MICRO,
                Vec::new(),
                false,
            ),
            TxKind::PublishDirective {
                kind,
                drone,
                version,
                text,
            } => {
                let d = match drone {
                    Some(d) => eth::parse_addr(d).map_err(err)?,
                    None => [0u8; 20],
                };
                (
                    p,
                    0,
                    eth::call(
                        "publishDirective(uint8,address,uint64,string)",
                        &[
                            Abi::uint(dkind(*kind)),
                            Abi::addr(&d),
                            Abi::uint(*version as u128),
                            Abi::str(text),
                        ],
                    ),
                    false,
                )
            }
            TxKind::RevokeDirective { kind, drone } => {
                let d = match drone {
                    Some(d) => eth::parse_addr(d).map_err(err)?,
                    None => [0u8; 20],
                };
                (
                    p,
                    0,
                    eth::call(
                        "revokeDirective(uint8,address)",
                        &[Abi::uint(dkind(*kind)), Abi::addr(&d)],
                    ),
                    false,
                )
            }
            TxKind::RegisterSelf {
                owner,
                nullifier,
                credential,
                node_id,
            } => {
                let o = match owner {
                    Some(o) => eth::parse_addr(o).map_err(err)?,
                    None => [0u8; 20],
                };
                let cred = hex::decode(credential.trim_start_matches("0x")).map_err(err)?;
                (
                    p,
                    0,
                    eth::call(
                        "register(address,bytes32,bytes,bytes)",
                        &[
                            Abi::addr(&o),
                            Abi::Word(nullifier.0),
                            Abi::Bytes(cred),
                            Abi::Bytes(node_id.as_bytes().to_vec()),
                        ],
                    ),
                    true,
                )
            }
            TxKind::ClaimOwner {
                owner,
                nullifier,
                credential,
            } => {
                let o = eth::parse_addr(owner).map_err(err)?;
                let cred = hex::decode(credential.trim_start_matches("0x")).map_err(err)?;
                if cred.len() != 73 {
                    return Err(err(format!(
                        "claimOwner takes a version-2 credential (73 bytes), got {}",
                        cred.len()
                    )));
                }
                let exp = u64::from_be_bytes(cred[65..].try_into().expect("8 bytes"));
                (
                    p,
                    0,
                    eth::call(
                        "claimOwner(address,bytes32,uint64,bytes)",
                        &[
                            Abi::addr(&o),
                            Abi::Word(nullifier.0),
                            Abi::Word(eth::word_u128(exp as u128)),
                            Abi::Bytes(cred[..65].to_vec()),
                        ],
                    ),
                    true,
                )
            }
            TxKind::ReassignOwner {
                drone,
                new_owner,
                nullifier,
                credential,
            } => {
                let o = match new_owner {
                    Some(o) => eth::parse_addr(o).map_err(err)?,
                    None => [0u8; 20],
                };
                let cred = hex::decode(credential.trim_start_matches("0x")).map_err(err)?;
                (
                    p,
                    0,
                    eth::call(
                        "reassignOwner(address,address,bytes32,bytes)",
                        &[
                            Abi::addr(&eth::parse_addr(drone).map_err(err)?),
                            Abi::addr(&o),
                            Abi::Word(nullifier.0),
                            Abi::Bytes(cred),
                        ],
                    ),
                    false,
                )
            }
            TxKind::Register { .. } | TxKind::Mint { .. } => {
                return Err(err(
                    "Register and Mint exist only on the mock chain; use RegisterSelf",
                ));
            }
        };
        self.send(to, value, data, tx.idem_key, free)
    }

    fn directive(
        &self,
        kind: DirectiveKind,
        drone: Option<&str>,
    ) -> Result<Option<DirectiveRecord>, ChainError> {
        let bad = |e: String| ChainError::State(format!("directive: {e}"));
        let d = match drone {
            Some(d) => eth::parse_addr(d).map_err(bad)?,
            None => [0u8; 20],
        };
        // Info: (20261219 - Luphia) 連不上節點是錯誤（呼叫者保留已同步的指令），不是「沒有指令」
        let out = self
            .view(eth::call(
                "directive(uint8,address)",
                &[Abi::uint(dkind(kind)), Abi::addr(&d)],
            ))
            .map_err(|e| bad(e.to_string()))?;
        let r = Ret(&out);
        let version = r.u64(0).map_err(bad)?;
        if version == 0 {
            return Ok(None);
        }
        Ok(Some(DirectiveRecord {
            version: u32::try_from(version).map_err(|e| bad(e.to_string()))?,
            block: r.u64(1).map_err(bad)?,
            text: r.string(2).map_err(bad)?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_credential_names_its_signer() {
        let k = key_from_hex(DEV_ISSUER_KEY).unwrap();
        let (d, o, n) = ([1u8; 20], [2u8; 20], [3u8; 32]);
        let sig = sign_credential(&k, 7, &d, &o, &n).unwrap();
        assert_eq!(
            credential_signer(7, &d, &o, &n, &sig).unwrap(),
            eth::address_of(&k)
        );
        assert_ne!(
            credential_signer(8, &d, &o, &n, &sig).unwrap(),
            eth::address_of(&k)
        );
        assert!(credential_signer(7, &d, &o, &n, &sig[..64]).is_err());
        let v2 = sign_credential_v2(&k, 7, &d, &o, &n, 500).unwrap();
        assert_eq!(credential_expiry(&v2), Some(500));
        assert_eq!(
            credential_signer(7, &d, &o, &n, &v2).unwrap(),
            eth::address_of(&k)
        );
        let mut later = v2.clone();
        later[72] = 0xff; // Info: (20261219 - Luphia) 改了到期區塊，簽章就對不上
        assert_ne!(
            credential_signer(7, &d, &o, &n, &later).unwrap(),
            eth::address_of(&k)
        );
    }
}

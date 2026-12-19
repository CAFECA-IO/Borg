//! Info: (20261219 - Luphia)
//! Locutus 用戶端的核心邏輯（LOCUTUS §3–§6）：
//!
//! - 請求組裝：固定順序的段落與快取標記，私有段落只能放在標記之後；
//! - 報價驗證：快取讀取價 ≤ 輸入價的 50%，快取保留 ≥ 5 分鐘；
//! - Kernel 自己重算的計費（不採用 Locutus 回報的數字）；
//! - 推論付款通道的累計憑證，同一冪等鍵重送不重複計費；
//! - 隱私路由：主人資料預設可送公開 Locutus，主人可禁止。
//!
//! 推論請求的選擇、故障轉移與送出在 [`pool`]；開發用的 HTTP 後端在 [`http`]。

pub mod bpe;
pub mod http;
#[cfg(feature = "offline-llama")]
pub mod llama;
pub mod pool;

use borg_types::{sha256, sha256_parts, Hash32, MicroNanite};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Info: (20261219 - Luphia)
/// 請求中的一段。段落順序固定（指令 → 創世信條 → 工具說明 → 劇本 → 任務 → 對話），
/// 讓前面的段落成為可以共用快取的前綴。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub name: String,
    pub text: String,
    /// Info: (20261219 - Luphia) 含主人或雇主資料（或其他不能放進共用前綴的內容）。
    pub private: bool,
}

impl Section {
    pub fn public(name: impl Into<String>, text: impl Into<String>) -> Section {
        Section {
            name: name.into(),
            text: text.into(),
            private: false,
        }
    }

    pub fn private(name: impl Into<String>, text: impl Into<String>) -> Section {
        Section {
            name: name.into(),
            text: text.into(),
            private: true,
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum LlmError {
    #[error("private section '{0}' must come after the cache mark")]
    PrivateInPrefix(String),
    #[error("cache read price {cached} exceeds 50% of input price {input}")]
    CachePriceTooHigh { cached: u64, input: u64 },
    #[error("cache TTL {0}s is below the 300s minimum")]
    CacheTtlTooShort(u64),
    #[error("voucher signing failed: {0}")]
    Signing(String),
    #[error("channel deposit exhausted: need {need}, left {left}")]
    ChannelExhausted {
        need: MicroNanite,
        left: MicroNanite,
    },
}

/// Info: (20261219 - Luphia) 一次推論請求：快取標記之前是共用前綴。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt {
    prefix: Vec<Section>,
    rest: Vec<Section>,
}

impl Prompt {
    pub fn new(prefix: Vec<Section>, rest: Vec<Section>) -> Result<Prompt, LlmError> {
        if let Some(s) = prefix.iter().find(|s| s.private) {
            return Err(LlmError::PrivateInPrefix(s.name.clone()));
        }
        Ok(Prompt { prefix, rest })
    }

    fn hash_of(sections: &[Section]) -> Hash32 {
        let mut parts: Vec<&[u8]> = Vec::with_capacity(sections.len() * 2);
        for s in sections {
            parts.push(s.name.as_bytes());
            parts.push(s.text.as_bytes());
        }
        sha256_parts(&parts)
    }

    /// Info: (20261219 - Luphia) 前綴的雜湊：快取命中與否以它判斷。
    pub fn prefix_hash(&self) -> Hash32 {
        Self::hash_of(&self.prefix)
    }

    /// Info: (20261219 - Luphia) 整個輸入的雜湊（記在事件日誌的 `ModelRequest`）。
    pub fn input_hash(&self) -> Hash32 {
        sha256_parts(&[&self.prefix_hash().0, &Self::hash_of(&self.rest).0])
    }

    pub fn has_private(&self) -> bool {
        self.rest.iter().any(|s| s.private)
    }

    pub fn prefix(&self) -> &[Section] {
        &self.prefix
    }

    pub fn rest(&self) -> &[Section] {
        &self.rest
    }

    /// Info: (20261219 - Luphia) 把私有段落換成遮蔽標記（送公開 Locutus 裁決時用）。
    pub fn masked(&self) -> Prompt {
        let rest = self
            .rest
            .iter()
            .map(|s| {
                if s.private {
                    Section::public(
                        s.name.clone(),
                        format!("[masked {}]", &sha256(s.text.as_bytes()).to_hex()[..12]),
                    )
                } else {
                    s.clone()
                }
            })
            .collect();
        Prompt {
            prefix: self.prefix.clone(),
            rest,
        }
    }
}

/// Info: (20261219 - Luphia) 一張圖片（`look` 用，PLAN §3.3）。序列化時資料以 base64 表示。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// Info: (20261219 - Luphia) `image/png`、`image/jpeg`、`image/webp`、`image/gif`。
    pub mime: String,
    #[serde(with = "b64")]
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}, {} bytes)", self.mime, self.data.len())
    }
}

impl Image {
    pub fn data_url(&self) -> String {
        use base64::Engine;
        format!(
            "data:{};base64,{}",
            self.mime,
            base64::engine::general_purpose::STANDARD.encode(&self.data)
        )
    }
}

mod b64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let t = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(t)
            .map_err(serde::de::Error::custom)
    }
}

/// Info: (20261219 - Luphia) Kernel 對一張圖片計的輸入 token 數（視覺模型的圖片 token 約數百；正式值由 `ModelRegistry` 登記）。
pub const IMAGE_TOKENS: u64 = 280;

/// Info: (20261219 - Luphia) Locutus 的報價，單位是每百萬 token 的 micro-nanite。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub input_per_mtok: u64,
    pub cached_per_mtok: u64,
    pub output_per_mtok: u64,
    pub cache_ttl_s: u64,
}

/// Info: (20261219 - Luphia) 報價規則（LOCUTUS §5.2）。
pub const MIN_CACHE_TTL_S: u64 = 300;

impl Price {
    pub fn validate(&self) -> Result<(), LlmError> {
        if self.cached_per_mtok * 2 > self.input_per_mtok {
            return Err(LlmError::CachePriceTooHigh {
                cached: self.cached_per_mtok,
                input: self.input_per_mtok,
            });
        }
        if self.cache_ttl_s < MIN_CACHE_TTL_S {
            return Err(LlmError::CacheTtlTooShort(self.cache_ttl_s));
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 依 token 數計價，無條件進位到 1 micro-nanite。
    pub fn cost(&self, u: &Usage) -> MicroNanite {
        let fresh = u.tokens_in.saturating_sub(u.tokens_cached);
        let micro = (fresh as u128) * (self.input_per_mtok as u128)
            + (u.tokens_cached as u128) * (self.cached_per_mtok as u128)
            + (u.tokens_out as u128) * (self.output_per_mtok as u128);
        micro.div_ceil(1_000_000) as MicroNanite
    }
}

/// Info: (20261219 - Luphia) token 用量。`tokens_cached` 包含在 `tokens_in` 之內。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub tokens_in: u64,
    pub tokens_cached: u64,
    pub tokens_out: u64,
}

/// Info: (20261219 - Luphia) Kernel 重算的 token 數：前綴、整個輸入（含前綴）、輸出。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenCount {
    pub prefix: u64,
    pub total_in: u64,
    pub out: u64,
}

/// Info: (20261219 - Luphia)
/// Kernel 端的快取追蹤：同一個 Locutus、同一個前綴，在報價的保留時間內再次送出就算命中。
/// 計費一律用 Kernel 自己數的 token 與這裡的判斷，不採用 Locutus 回報的數字。
#[derive(Default)]
pub struct CacheTracker {
    last_seen: HashMap<(String, Hash32), u64>,
}

impl CacheTracker {
    pub fn new() -> CacheTracker {
        CacheTracker::default()
    }

    /// Info: (20261219 - Luphia) 記錄一次送出並回傳 Kernel 認定的用量。`n` 是 Kernel 用同一個分詞器重算的 token 數。
    pub fn account(
        &mut self,
        locutus: &str,
        price: &Price,
        prompt: &Prompt,
        n: TokenCount,
        now: u64,
    ) -> Usage {
        let key = (locutus.to_owned(), prompt.prefix_hash());
        let warm = self
            .last_seen
            .get(&key)
            .is_some_and(|t| now.saturating_sub(*t) <= price.cache_ttl_s);
        self.last_seen.insert(key, now);
        Usage {
            tokens_in: n.total_in,
            tokens_cached: if warm { n.prefix.min(n.total_in) } else { 0 },
            tokens_out: n.out,
        }
    }
}

/// Info: (20261219 - Luphia) 推論付款通道送給 Locutus 的累計憑證（CHAIN §InferChannel）。Locutus 只需保留最新一張。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voucher {
    pub channel: String,
    pub seq: u64,
    pub cumulative: MicroNanite,
    /// Info: (20261219 - Luphia) 累計中付給 Collective 模型（`ask_remote`、前沿檢查）的部分；兌付時其中 10% 進訓練基金（`redeemSplit`）。
    #[serde(default)]
    pub collective: MicroNanite,
    /// Info: (20261219 - Luphia) 付款人對鏈上憑證摘要的簽章（hex，r‖s‖v）；開發用的免費模式沒有。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sig: String,
}

/// Info: (20261219 - Luphia) 憑證簽章：由 drone 以帳戶金鑰簽鏈上的憑證摘要（`borg-chain` 的 `sign_voucher`）。
pub type VoucherSigner = std::sync::Arc<dyn Fn(&Voucher) -> Result<String, String> + Send + Sync>;

/// Info: (20261219 - Luphia) drone 端的通道狀態。
pub struct Channel {
    id: String,
    deposit: MicroNanite,
    cumulative: MicroNanite,
    collective: MicroNanite,
    seq: u64,
    signer: Option<VoucherSigner>,
    /// Info: (20261219 - Luphia) 冪等鍵 → 當時簽出的憑證。重送同一個請求時回傳同一張，不重複計費。
    charged: HashMap<Hash32, Voucher>,
}

impl Channel {
    pub fn open(id: impl Into<String>, deposit: MicroNanite) -> Channel {
        Channel {
            id: id.into(),
            deposit,
            cumulative: 0,
            collective: 0,
            seq: 0,
            signer: None,
            charged: HashMap::new(),
        }
    }

    /// Info: (20261219 - Luphia) 鏈上的通道：每張憑證由付款人簽章。
    pub fn with_signer(mut self, s: VoucherSigner) -> Channel {
        self.signer = Some(s);
        self
    }

    /// Info: (20261219 - Luphia) 接著已兌付或已簽出的累計（重新啟動時從日誌或鏈上恢復）。
    pub fn resume(mut self, cumulative: MicroNanite, collective: MicroNanite) -> Channel {
        self.cumulative = cumulative.min(self.deposit);
        self.collective = collective.min(self.cumulative);
        self
    }

    pub fn remaining(&self) -> MicroNanite {
        self.deposit - self.cumulative
    }

    /// Info: (20261219 - Luphia) 鏈上補了押金（雇用通道從推論預算補錢）。
    pub fn add_deposit(&mut self, amount: MicroNanite) {
        self.deposit += amount;
    }

    pub fn cumulative(&self) -> MicroNanite {
        self.cumulative
    }

    /// Info: (20261219 - Luphia) 為一次推論付費（`collective`：付給 Collective 模型）。同一個冪等鍵只收一次。
    pub fn charge(
        &mut self,
        idem_key: Hash32,
        cost: MicroNanite,
        collective: bool,
    ) -> Result<Voucher, LlmError> {
        if let Some(v) = self.charged.get(&idem_key) {
            return Ok(v.clone());
        }
        if cost > self.remaining() {
            return Err(LlmError::ChannelExhausted {
                need: cost,
                left: self.remaining(),
            });
        }
        self.cumulative += cost;
        if collective {
            self.collective += cost;
        }
        self.seq += 1;
        let mut v = Voucher {
            channel: self.id.clone(),
            seq: self.seq,
            cumulative: self.cumulative,
            collective: self.collective,
            sig: String::new(),
        };
        if let Some(s) = &self.signer {
            v.sig = s(&v).map_err(LlmError::Signing)?;
        }
        self.charged.insert(idem_key, v.clone());
        Ok(v)
    }
}

/// Info: (20261219 - Luphia) 推論送往哪裡（LOCUTUS §6）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Public,
    Private,
    /// Info: (20261219 - Luphia) 設備上的離線後備模型（只做低風險步驟，不能裁決）。
    Offline,
}

/// Info: (20261219 - Luphia) 路由所需的狀態。
#[derive(Clone, Copy, Debug, Default)]
pub struct RouteInput {
    pub has_private_data: bool,
    pub private_locutus_available: bool,
    /// Info: (20261219 - Luphia) 主人指令禁止把主人資料送公開 Locutus。
    pub owner_forbids_public: bool,
    pub public_reachable: bool,
}

/// Info: (20261219 - Luphia)
/// 依資料分類與可用的 Locutus 決定送往哪一類。主人資料預設可送公開 Locutus；主人禁止時改用私有 Locutus，
/// 沒有私有的就用離線模型。
pub fn route(r: RouteInput) -> Result<Route, LlmError> {
    if r.has_private_data && r.private_locutus_available {
        return Ok(Route::Private);
    }
    if r.has_private_data && r.owner_forbids_public {
        // Info: (20261219 - Luphia) 沒有私有 Locutus、主人又禁止送公開 Locutus：改用離線模型（LOCUTUS §7）。
        return Ok(Route::Offline);
    }
    if r.public_reachable {
        Ok(Route::Public)
    } else if r.private_locutus_available {
        Ok(Route::Private)
    } else {
        Ok(Route::Offline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn price() -> Price {
        Price {
            input_per_mtok: 1_000_000,
            cached_per_mtok: 400_000,
            output_per_mtok: 4_000_000,
            cache_ttl_s: 600,
        }
    }

    fn prompt(task: &str) -> Prompt {
        Prompt::new(
            vec![
                Section::public("directive", "rules"),
                Section::public("creed", "be useful"),
            ],
            vec![Section::private("task", task)],
        )
        .unwrap()
    }

    #[test]
    fn private_section_cannot_be_in_prefix() {
        let e = Prompt::new(vec![Section::private("owner", "x")], vec![]).unwrap_err();
        assert_eq!(e, LlmError::PrivateInPrefix("owner".into()));
    }

    #[test]
    fn same_prefix_different_task() {
        let a = prompt("one");
        let b = prompt("two");
        assert_eq!(a.prefix_hash(), b.prefix_hash());
        assert_ne!(a.input_hash(), b.input_hash());
        assert!(a.has_private());
        let m = a.masked();
        assert!(!m.has_private());
        assert!(!m.rest()[0].text.contains("one"));
    }

    #[test]
    fn price_rules() {
        assert!(price().validate().is_ok());
        let mut p = price();
        p.cached_per_mtok = 600_000;
        assert!(matches!(
            p.validate(),
            Err(LlmError::CachePriceTooHigh { .. })
        ));
        let mut p = price();
        p.cache_ttl_s = 60;
        assert_eq!(p.validate(), Err(LlmError::CacheTtlTooShort(60)));
    }

    const N: TokenCount = TokenCount {
        prefix: 800,
        total_in: 1000,
        out: 100,
    };

    #[test]
    fn kernel_bills_cache_hits_within_ttl() {
        let p = price();
        let mut t = CacheTracker::new();
        let u1 = t.account("loc-a", &p, &prompt("x"), N, 0);
        assert_eq!(u1.tokens_cached, 0);
        let u2 = t.account("loc-a", &p, &prompt("y"), N, 300);
        assert_eq!(u2.tokens_cached, 800);
        // Info: (20261219 - Luphia) 另一個 Locutus 沒有這個前綴的快取
        let u3 = t.account("loc-b", &p, &prompt("y"), N, 300);
        assert_eq!(u3.tokens_cached, 0);
        // Info: (20261219 - Luphia) 超過保留時間
        let u4 = t.account("loc-a", &p, &prompt("z"), N, 300 + 601);
        assert_eq!(u4.tokens_cached, 0);
        // Info: (20261219 - Luphia) 1000 輸入 + 100 輸出，未命中：1000*1 + 100*4 = 1400 micro… 以百萬 token 計
        assert_eq!(p.cost(&u1), 1400);
        // Info: (20261219 - Luphia) 命中：200*1 + 800*0.4 + 100*4 = 920
        assert_eq!(p.cost(&u2), 920);
    }

    #[test]
    fn cost_rounds_up() {
        let p = Price {
            input_per_mtok: 1,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        };
        let u = Usage {
            tokens_in: 1,
            ..Usage::default()
        };
        assert_eq!(p.cost(&u), 1);
    }

    #[test]
    fn channel_is_idempotent_and_bounded() {
        let mut c = Channel::open("ch1", 1000);
        let k1 = sha256(b"req-1");
        let v1 = c.charge(k1, 300, false).unwrap();
        let again = c.charge(k1, 300, false).unwrap();
        assert_eq!(v1, again);
        assert_eq!(c.cumulative(), 300);
        let v2 = c.charge(sha256(b"req-2"), 500, false).unwrap();
        assert_eq!(v2.seq, 2);
        assert_eq!(v2.cumulative, 800);
        assert!(matches!(
            c.charge(sha256(b"req-3"), 500, false),
            Err(LlmError::ChannelExhausted {
                need: 500,
                left: 200
            })
        ));
        // Info: (20261219 - Luphia) Collective 的部分另外累計；簽章者為每張憑證簽名
        let mut c = Channel::open("ch2", 1000).with_signer(std::sync::Arc::new(|v: &Voucher| {
            Ok(format!("sig-{}", v.cumulative))
        }));
        c.charge(sha256(b"a"), 100, false).unwrap();
        let v = c.charge(sha256(b"b"), 50, true).unwrap();
        assert_eq!(
            (v.cumulative, v.collective, v.sig.as_str()),
            (150, 50, "sig-150")
        );
        let c = Channel::open("ch3", 1000).resume(400, 100);
        assert_eq!((c.cumulative(), c.remaining()), (400, 600));
    }

    #[test]
    fn routing() {
        let base = RouteInput {
            public_reachable: true,
            ..RouteInput::default()
        };
        assert_eq!(route(base), Ok(Route::Public));
        // Info: (20261219 - Luphia) 預設：主人資料可以送公開 Locutus
        assert_eq!(
            route(RouteInput {
                has_private_data: true,
                ..base
            }),
            Ok(Route::Public)
        );
        assert_eq!(
            route(RouteInput {
                has_private_data: true,
                private_locutus_available: true,
                ..base
            }),
            Ok(Route::Private)
        );
        assert_eq!(
            route(RouteInput {
                has_private_data: true,
                owner_forbids_public: true,
                ..base
            }),
            Ok(Route::Offline)
        );
        assert_eq!(route(RouteInput::default()), Ok(Route::Offline));
    }
}

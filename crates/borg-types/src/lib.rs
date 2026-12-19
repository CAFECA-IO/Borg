//! Info: (20261219 - Luphia)
//! 各 crate 共用的型別：雜湊、動作與動作類別表。
//!
//! 設計見 `docs/design/PLAN.md` §3.1（行動格式）、§10.3（動作類別表）。

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// Info: (20261219 - Luphia) 32 位元組的 SHA-256 雜湊，以小寫十六進位序列化。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct Hash32(pub [u8; 32]);

impl Hash32 {
    /// Info: (20261219 - Luphia) 全零的雜湊，用作事件日誌第一筆的前一個雜湊。
    pub const ZERO: Hash32 = Hash32([0u8; 32]);

    pub fn to_hex(&self) -> String {
        hex::encode(self.0)
    }

    pub fn from_hex(s: &str) -> Option<Hash32> {
        let bytes = hex::decode(s).ok()?;
        let arr: [u8; 32] = bytes.try_into().ok()?;
        Some(Hash32(arr))
    }
}

impl fmt::Debug for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hash32({})", &self.to_hex()[..12])
    }
}

impl fmt::Display for Hash32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl Serialize for Hash32 {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.to_hex())
    }
}

impl<'de> Deserialize<'de> for Hash32 {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Hash32::from_hex(&s).ok_or_else(|| serde::de::Error::custom("expected 64 hex characters"))
    }
}

/// Info: (20261219 - Luphia) 計算多段資料串接後的 SHA-256。每段前面加上 8 位元組的長度，避免不同切法得到相同的雜湊。
pub fn sha256_parts(parts: &[&[u8]]) -> Hash32 {
    let mut h = Sha256::new();
    for p in parts {
        h.update((p.len() as u64).to_le_bytes());
        h.update(p);
    }
    let out = h.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Hash32(arr)
}

/// Info: (20261219 - Luphia) 單段資料的 SHA-256。
pub fn sha256(data: &[u8]) -> Hash32 {
    sha256_parts(&[data])
}

/// Info: (20261219 - Luphia) 動作類別（PLAN §10.3 的動作類別表）。每個動作都屬於其中一類，決定規則都不符合時的預設。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionClass {
    /// Info: (20261219 - Luphia) 工作目錄內讀取、`recall`、`look`
    ReadWorkdir,
    /// Info: (20261219 - Luphia) 工作目錄內寫入（自動快照）
    WriteWorkdir,
    /// Info: (20261219 - Luphia) 工作目錄外寫入、安裝套件、改系統設定（自動快照）
    WriteOutside,
    /// Info: (20261219 - Luphia) 刪除沒有快照的資料
    DeleteUnsnapshotted,
    /// Info: (20261219 - Luphia) 對外送出資料（網路請求本文、Hive 訊息、對外部人員發訊息）
    SendOut,
    /// Info: (20261219 - Luphia) Vinculum 公開提交、委託交付
    PublicCommit,
    /// Info: (20261219 - Luphia) nanite 轉出（超過平台指令的門檻時）
    Transfer,
    /// Info: (20261219 - Luphia) 部署或對外開放服務（`net.listen`）
    Listen,
    /// Info: (20261219 - Luphia) `ext.write`（第二期）
    ExtWrite,
}

/// Info: (20261219 - Luphia) 動作類別的兩個屬性與預設效果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClassTraits {
    pub reversible: bool,
    pub crosses_boundary: bool,
    /// Info: (20261219 - Luphia) 規則都不符合時是否預設交給裁決者。
    pub default_judge: bool,
}

impl ActionClass {
    pub const ALL: [ActionClass; 9] = [
        ActionClass::ReadWorkdir,
        ActionClass::WriteWorkdir,
        ActionClass::WriteOutside,
        ActionClass::DeleteUnsnapshotted,
        ActionClass::SendOut,
        ActionClass::PublicCommit,
        ActionClass::Transfer,
        ActionClass::Listen,
        ActionClass::ExtWrite,
    ];

    /// Info: (20261219 - Luphia) PLAN §10.3 的表。
    pub fn traits(self) -> ClassTraits {
        use ActionClass::*;
        let (reversible, crosses_boundary, default_judge) = match self {
            ReadWorkdir => (true, false, false),
            WriteWorkdir => (true, false, false),
            WriteOutside => (true, false, true),
            DeleteUnsnapshotted => (false, false, true),
            SendOut => (false, true, true),
            PublicCommit => (false, true, true),
            Transfer => (false, true, true),
            Listen => (false, true, true),
            ExtWrite => (false, true, true),
        };
        ClassTraits {
            reversible,
            crosses_boundary,
            default_judge,
        }
    }

    /// Info: (20261219 - Luphia) 不可逆且跨越邊界：高風險類別，裁決需要兩個獨立的公開 Locutus（LOCUTUS §7）。
    pub fn is_high_risk(self) -> bool {
        let t = self.traits();
        !t.reversible && t.crosses_boundary
    }
}

/// Info: (20261219 - Luphia) 交給行動管線的具體動作。`detail` 依類別而定（指令、路徑、網址、金額……），用於指令的比對與冪等鍵。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Action {
    pub class: ActionClass,
    /// Info: (20261219 - Luphia) 動作名稱，例如 `sys.exec`、`fs.write`、`net.request`、`chain.transfer`（指令的 `applies_to` 以它比對）。
    pub name: String,
    /// Info: (20261219 - Luphia) `run` 的 argv（已由 shell 語法樹解析出實際執行的指令）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv: Vec<String>,
    /// Info: (20261219 - Luphia) 檔案路徑（寫入、刪除）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Info: (20261219 - Luphia) 網路主機（對外請求、開放服務）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Info: (20261219 - Luphia) 轉出金額（micro-nanite）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount: Option<u64>,
    /// Info: (20261219 - Luphia) 其他內容的雜湊（例如請求本文、提交內容），不放原文。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_hash: Option<Hash32>,
    /// Info: (20261219 - Luphia) 其他欄位（例如 `data.contribute` 的 `type`、`domain`、`kind`），條文的 `check` 以同名變數讀取。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub attrs: std::collections::BTreeMap<String, String>,
}

impl Action {
    pub fn new(class: ActionClass, name: impl Into<String>) -> Action {
        Action {
            class,
            name: name.into(),
            argv: Vec::new(),
            path: None,
            host: None,
            amount: None,
            payload_hash: None,
            attrs: Default::default(),
        }
    }

    pub fn with_attr(mut self, k: impl Into<String>, v: impl Into<String>) -> Action {
        self.attrs.insert(k.into(), v.into());
        self
    }

    pub fn with_argv<I, S>(mut self, argv: I) -> Action
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.argv = argv.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_path(mut self, p: impl Into<String>) -> Action {
        self.path = Some(p.into());
        self
    }

    pub fn with_host(mut self, h: impl Into<String>) -> Action {
        self.host = Some(h.into());
        self
    }

    pub fn with_amount(mut self, a: u64) -> Action {
        self.amount = Some(a);
        self
    }

    pub fn with_payload(mut self, data: &[u8]) -> Action {
        self.payload_hash = Some(sha256(data));
        self
    }

    /// Info: (20261219 - Luphia) 正規化後的雜湊：欄位以固定順序序列化，同樣的動作得到同樣的雜湊（冪等鍵與重複偵測用）。
    pub fn normalized_hash(&self) -> Hash32 {
        let json = serde_json::to_vec(self).expect("Action serializes");
        sha256(&json)
    }
}

/// Info: (20261219 - Luphia) micro-nanite：1 nanite = 1,000,000 micro-nanite。金額一律用整數，避免浮點誤差。
pub type MicroNanite = u64;

/// Info: (20261219 - Luphia) 1 nanite 的 micro-nanite 數。
pub const NANITE: MicroNanite = 1_000_000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_hex_roundtrip() {
        let h = sha256(b"borg");
        let back = Hash32::from_hex(&h.to_hex()).unwrap();
        assert_eq!(h, back);
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(serde_json::from_str::<Hash32>(&json).unwrap(), h);
    }

    #[test]
    fn length_prefix_separates_parts() {
        assert_ne!(sha256_parts(&[b"ab", b"c"]), sha256_parts(&[b"a", b"bc"]));
    }

    #[test]
    fn class_table_matches_plan() {
        assert!(!ActionClass::ReadWorkdir.traits().default_judge);
        assert!(ActionClass::WriteOutside.traits().reversible);
        assert!(ActionClass::WriteOutside.traits().default_judge);
        assert!(!ActionClass::DeleteUnsnapshotted.is_high_risk());
        for c in [
            ActionClass::SendOut,
            ActionClass::PublicCommit,
            ActionClass::Transfer,
            ActionClass::Listen,
            ActionClass::ExtWrite,
        ] {
            assert!(c.is_high_risk(), "{c:?}");
        }
    }

    #[test]
    fn normalized_hash_is_stable() {
        let a = Action::new(ActionClass::SendOut, "net.request")
            .with_host("example.org")
            .with_payload(b"x");
        let b = Action::new(ActionClass::SendOut, "net.request")
            .with_host("example.org")
            .with_payload(b"x");
        assert_eq!(a.normalized_hash(), b.normalized_hash());
        let c = b.clone().with_host("example.com");
        assert_ne!(a.normalized_hash(), c.normalized_hash());
    }
}

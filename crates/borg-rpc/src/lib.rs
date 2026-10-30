//! 在鏈節點上註冊 `borg_*` JSON-RPC 方法與 libp2p 協定 `/borg/rpc/1.0`、簽章驗證與角色授權（含 `employer`、`host`）。
//!
//! 狀態：**尚未實作**，排在 M1。設計見 `docs/design/PLAN.md` §11。

/// 這個 crate 預定實作的階段。
pub const PLANNED_MILESTONE: &str = "M1";

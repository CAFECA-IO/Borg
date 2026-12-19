//! Info: (20261219 - Luphia)
//! Locutus 節點 L1（LOCUTUS §3、§9；主計劃 §13 的 Locutus 工作 L1）。
//!
//! - [`proto`]：`/borg/locutus/1` 的請求、回覆與回覆簽章。
//! - [`server`]：節點的處理邏輯：模型檢查、私有模式、冪等鍵 24 小時、計量。後端是任何
//!   `borg_llm::pool::Locutus`（例如接 Strata 或 llama.cpp 的 OpenAI 相容端點）。
//! - [`p2p`]：libp2p 傳輸。
//! - [`client`]：drone 端的 `P2pLocutus`。
//! - [`link`]：平台連線，讓節點成為平台模型轉接的供應節點。
//! - `locutusd`：節點執行檔（`init`、`register`、`run`）。

pub mod audit;
pub mod client;
pub mod link;
pub mod ondemand;
pub mod p2p;
pub mod proto;
pub mod server;

pub use client::P2pLocutus;

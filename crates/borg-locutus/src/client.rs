//! Info: (20261219 - Luphia)
//! drone 端：經 `/borg/locutus/1` 使用登記的 Locutus（實作 `borg_llm::pool::Locutus`）。
//!
//! 每個回覆都檢查：簽署者是 `LocutusRegistry` 上的營運者地址、回覆對應這個請求、模型 sha256 相符（有登記時）。
//! 不符的回覆當成這個 Locutus 失敗（池會換下一個並記一次懷疑），內容不交給 Kernel。

use crate::p2p;
use crate::proto::{LocutusRequest, WireResponse};
use borg_llm::pool::{LlmReply, LlmRequest, Locutus, LocutusError};
use borg_llm::{Price, Route};
use borg_rpc::auth::Key;
use libp2p::Multiaddr;
use std::time::Duration;

pub struct P2pLocutus {
    id: String,
    kind: Route,
    addr: Multiaddr,
    /// Info: (20261219 - Luphia) 登記的營運者地址：回覆必須由它簽署。
    operator: String,
    key: Key,
    price: Price,
    model_sha256: Option<String>,
    /// Info: (20261219 - Luphia) 送出的模型 id（登記的名稱）；沒有就用 Kernel 請求中的名稱。
    model: Option<String>,
    /// Info: (20261219 - Luphia) 登記為視覺 Locutus。
    vision: bool,
    /// Info: (20261219 - Luphia) 付費通道上最新的憑證，隨下一個請求送出。
    voucher: Option<borg_llm::Voucher>,
}

impl P2pLocutus {
    pub fn new(
        id: impl Into<String>,
        kind: Route,
        addr: Multiaddr,
        operator: impl Into<String>,
        key: &Key,
        price: Price,
    ) -> Result<P2pLocutus, String> {
        Ok(P2pLocutus {
            id: id.into(),
            kind,
            addr,
            operator: operator.into(),
            key: Key::from_bytes(&key.secret_bytes()).map_err(|e| e.to_string())?,
            price,
            model_sha256: None,
            model: None,
            vision: false,
            voucher: None,
        })
    }

    /// Info: (20261219 - Luphia) 登記為視覺 Locutus（`LocutusRegistry` 的 `vision`）。
    pub fn with_vision(mut self, v: bool) -> P2pLocutus {
        self.vision = v;
        self
    }

    /// Info: (20261219 - Luphia) 以登記的模型 id 送出（和 `HttpLocutus` 一樣，由 Locutus 端的設定決定模型）。
    pub fn with_model(mut self, model: impl Into<String>) -> P2pLocutus {
        self.model = Some(model.into());
        self
    }

    /// Info: (20261219 - Luphia) 要求回覆的模型 sha256 等於這個值（`ModelRegistry` 登記的版本）。
    pub fn with_model_sha256(mut self, sha: impl Into<String>) -> P2pLocutus {
        self.model_sha256 = Some(sha.into());
        self
    }
}

impl Locutus for P2pLocutus {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> Route {
        self.kind
    }
    fn price(&self) -> Price {
        self.price
    }
    fn vision(&self) -> bool {
        self.vision
    }
    fn model(&self) -> &str {
        self.model.as_deref().unwrap_or("")
    }
    fn operator(&self) -> &str {
        &self.operator
    }
    fn set_voucher(&mut self, v: &borg_llm::Voucher) {
        self.voucher = Some(v.clone());
    }
    fn complete(&mut self, req: &LlmRequest, timeout: Duration) -> Result<LlmReply, LocutusError> {
        let mut wire = LocutusRequest::from_llm(req);
        if let Some(m) = &self.model {
            wire.model = m.clone();
        }
        wire.voucher = self.voucher.clone();
        let resp = p2p::call(&self.key, &self.addr, &wire, timeout).map_err(|e| {
            if e.contains("timed out") {
                LocutusError::Timeout
            } else {
                LocutusError::Unreachable(e)
            }
        })?;
        match resp {
            WireResponse::Refused(why) => Err(LocutusError::Rejected(why)),
            WireResponse::Ok(r) => {
                r.verify(&wire, &self.operator, self.model_sha256.as_deref())
                    .map_err(|e| LocutusError::Rejected(format!("invalid reply: {e}")))?;
                Ok(LlmReply {
                    text: r.text,
                    reported: r.usage,
                    reasoning: r.reasoning,
                })
            }
        }
    }
}

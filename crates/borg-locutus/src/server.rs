//! Info: (20261219 - Luphia) Locutus 節點的處理邏輯（與傳輸無關）。

use crate::proto::{LocutusReply, LocutusRequest, WireResponse};
use borg_llm::pool::Locutus;
use borg_llm::Usage;
use k256::ecdsa::SigningKey;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

/// Info: (20261219 - Luphia) 冪等鍵保留回覆的時間（LOCUTUS §3.2）。
pub const IDEM_TTL_S: u64 = 24 * 3600;

/// Info: (20261219 - Luphia) 每個送出者的用量（計量；付費模式下用來對帳兌付的憑證）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meter {
    pub requests: u64,
    pub tokens_in: u64,
    pub tokens_cached: u64,
    pub tokens_out: u64,
    /// Info: (20261219 - Luphia) 以冪等鍵回傳舊回覆的次數（不另計算、不另計費）。
    pub replays: u64,
    /// Info: (20261219 - Luphia) 付費模式下依登記價格與回報用量算出的應付（micro-nanite），和收到的憑證對帳。
    #[serde(default)]
    pub billed: u64,
}

/// Info: (20261219 - Luphia) 付費模式的付款檢查：送出者要有對這個 Locutus 開啟的推論通道，而且應付減去已收的憑證不能超過額度。
#[derive(Clone, Copy, Debug)]
pub struct Payment {
    /// Info: (20261219 - Luphia) 登記的價格（`LocutusRegistry`）；應付依這個價格與回報的用量計算。
    pub price: borg_llm::Price,
    /// Info: (20261219 - Luphia) 可以先用後付的額度（micro-nanite）。drone 每次請求附上前一次的憑證，所以至少要容得下一次請求。
    pub unpaid_limit: u64,
    /// Info: (20261219 - Luphia) 容許 drone 以自己重算的 token 數付得比回報少的比例（%）：應付打這個折扣後再和憑證比。
    pub tolerance_pct: u8,
}

impl Default for Payment {
    fn default() -> Payment {
        Payment {
            price: borg_llm::Price {
                input_per_mtok: 0,
                cached_per_mtok: 0,
                output_per_mtok: 0,
                cache_ttl_s: 300,
            },
            unpaid_limit: 200_000,
            tolerance_pct: 20,
        }
    }
}

/// Info: (20261219 - Luphia) 送出者對這個 Locutus 的推論通道（鏈上的 `channelId`、`channelOf`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelState {
    pub id: u64,
    /// Info: (20261219 - Luphia) 押在通道裡的金額（micro-nanite）。
    pub locked: u64,
    pub open: bool,
}

/// Info: (20261219 - Luphia) 查送出者的通道（沒有是 `None`；查詢失敗也是 `None`，之後再查）。
pub type ChannelOf = Box<dyn Fn(&str) -> Option<ChannelState> + Send>;

/// Info: (20261219 - Luphia) 通道查詢結果的快取時間：有開啟的通道 5 分鐘，沒有 30 秒（剛開的通道很快就能用）。
const CHANNEL_TTL_S: u64 = 300;
const NO_CHANNEL_TTL_S: u64 = 30;

pub struct Config {
    /// Info: (20261219 - Luphia) 服務的模型 id（`ModelRegistry` 的名稱）。
    pub model: String,
    /// Info: (20261219 - Luphia) 模型檔的 sha256（簽進每個回覆）。
    pub model_sha256: String,
    /// Info: (20261219 - Luphia) 能看圖片（`LocutusRegistry` 的 `vision`）；不是的話，帶圖片的請求一律拒絕。
    pub vision: bool,
    /// Info: (20261219 - Luphia) 私有模式：只服務帳戶登錄上主人為這個地址的 drone（LOCUTUS §9）。
    pub private_owner: Option<String>,
    /// Info: (20261219 - Luphia)
    /// 送出者白名單（Noise 驗證過的地址，不分大小寫）；空的話不限制。
    /// 給沒有鏈可查主人、又不想公開服務的節點用（例如共用機器上的試用節點）。
    pub allow: Vec<String>,
    pub timeout: Duration,
    /// Info: (20261219 - Luphia) 用量寫到這個檔案（JSON）；沒有就只在記憶體。
    pub meter_file: Option<PathBuf>,
    /// Info: (20261219 - Luphia) 付費模式的鏈 id：收下請求附的憑證（驗證是送出者簽的），留下每個通道最新的一張等兌付。
    pub chain_id: Option<u64>,
    /// Info: (20261219 - Luphia) 收下的憑證寫到這個檔案（JSON）。
    pub voucher_file: Option<PathBuf>,
}

/// Info: (20261219 - Luphia) 查詢某個地址在帳戶登錄上的主人（私有模式用；通常接開發鏈）。
pub type OwnerOf = Box<dyn Fn(&str) -> Option<String> + Send>;

pub struct LocutusServer {
    cfg: Config,
    key: SigningKey,
    backend: Box<dyn Locutus>,
    owner_of: Option<OwnerOf>,
    idem: HashMap<String, (u64, LocutusReply)>,
    meters: HashMap<String, Meter>,
    /// Info: (20261219 - Luphia) 通道編號 → (付款人, 最新的憑證)。
    vouchers: HashMap<u64, (String, borg_llm::Voucher)>,
    payment: Option<(Payment, ChannelOf)>,
    /// Info: (20261219 - Luphia) 送出者 → (查詢時間, 通道)。
    channels: HashMap<String, (u64, Option<ChannelState>)>,
}

/// Info: (20261219 - Luphia) 憑證的鏈上摘要（Collective 部分不是 0 時是分項憑證，`redeemSplit`）。
pub fn voucher_digest(chain_id: u64, v: &borg_llm::Voucher) -> Option<(u64, [u8; 32])> {
    let ch: u64 = v.channel.parse().ok()?;
    let wei = |m: u64| m as u128 * borg_chain::rpc::WEI_PER_MICRO;
    Some((
        ch,
        if v.collective == 0 {
            borg_chain::rpc::voucher_digest(chain_id, ch, wei(v.cumulative))
        } else {
            borg_chain::rpc::split_voucher_digest(
                chain_id,
                ch,
                wei(v.cumulative),
                wei(v.collective),
            )
        },
    ))
}

impl LocutusServer {
    pub fn new(
        cfg: Config,
        key: SigningKey,
        backend: Box<dyn Locutus>,
        owner_of: Option<OwnerOf>,
    ) -> LocutusServer {
        let meters = cfg
            .meter_file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let vouchers = cfg
            .voucher_file
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        LocutusServer {
            cfg,
            key,
            backend,
            owner_of,
            idem: HashMap::new(),
            meters,
            vouchers,
            payment: None,
            channels: HashMap::new(),
        }
    }

    /// Info: (20261219 - Luphia) 付費模式：服務前檢查送出者的通道與未付金額（`locutusd` 在有鏈、價格不是 0 時開啟）。
    pub fn with_payment(mut self, p: Payment, channel_of: ChannelOf) -> LocutusServer {
        self.payment = Some((p, channel_of));
        self
    }

    /// Info: (20261219 - Luphia) 送出者的通道（快取；憑證的累計超過快取的押金時重查，可能補了押金）。
    fn channel(&mut self, sender: &str, now_s: u64, need: u64) -> Option<ChannelState> {
        let (_, f) = self.payment.as_ref()?;
        let fresh = |(t, c): &(u64, Option<ChannelState>)| {
            let ttl = if c.is_some() {
                CHANNEL_TTL_S
            } else {
                NO_CHANNEL_TTL_S
            };
            now_s.saturating_sub(*t) < ttl && c.is_none_or(|c| c.locked >= need)
        };
        if let Some(e) = self.channels.get(sender).filter(|e| fresh(e)) {
            return e.1;
        }
        let c = f(sender);
        self.channels.insert(sender.to_owned(), (now_s, c));
        c
    }

    /// Info: (20261219 - Luphia) 付款檢查；`Err` 是拒絕的理由。
    fn check_payment(&mut self, sender: &str, now_s: u64) -> Result<(), String> {
        let Some((p, _)) = self.payment.as_ref() else {
            return Ok(());
        };
        let p = *p;
        let paid_on = |srv: &LocutusServer, id: u64| {
            srv.vouchers
                .get(&id)
                .filter(|(payer, _)| payer == sender)
                .map_or(0, |(_, v)| v.cumulative)
        };
        let known = self.channels.get(sender).and_then(|e| e.1).map(|c| c.id);
        let need = known.map_or(0, |id| paid_on(self, id));
        let ch =
            match self.channel(sender, now_s, need) {
                Some(c) if c.open && c.locked > 0 => c,
                _ => return Err(
                    "paid Locutus: open an inference channel to this operator first (openChannel)"
                        .into(),
                ),
            };
        let paid = paid_on(self, ch.id).min(ch.locked);
        let billed = self.meters.get(sender).map_or(0, |m| m.billed);
        let owed = billed - billed * p.tolerance_pct.min(100) as u64 / 100;
        if owed > paid + p.unpaid_limit {
            return Err(format!(
                "paid Locutus: {billed} micro-nanite used, vouchers cover {paid}; attach a voucher for channel {}",
                ch.id
            ));
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 收下的憑證：通道編號 → (付款人, 最新的憑證)。
    pub fn vouchers(&self) -> &HashMap<u64, (String, borg_llm::Voucher)> {
        &self.vouchers
    }

    /// Info: (20261219 - Luphia) 收下一張憑證：必須是送出者簽的、累計不能倒退。回傳是否收下。
    pub fn accept_voucher(&mut self, sender: &str, v: &borg_llm::Voucher) -> bool {
        let Some(chain_id) = self.cfg.chain_id else {
            return false;
        };
        let Some((ch, d)) = voucher_digest(chain_id, v) else {
            return false;
        };
        let Ok(sig) = hex::decode(v.sig.trim_start_matches("0x")) else {
            return false;
        };
        if !crate::proto::recover_digest(&d, &sig).is_some_and(|a| a.eq_ignore_ascii_case(sender)) {
            return false;
        }
        if self
            .vouchers
            .get(&ch)
            .is_some_and(|(_, old)| old.cumulative >= v.cumulative)
        {
            return false;
        }
        self.vouchers
            .insert(ch, (sender.to_ascii_lowercase(), v.clone()));
        if let Some(p) = &self.cfg.voucher_file {
            if let Ok(b) = serde_json::to_vec_pretty(&self.vouchers) {
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, b).is_ok() {
                    let _ = std::fs::rename(tmp, p);
                }
            }
        }
        true
    }

    pub fn address(&self) -> String {
        crate::proto::address_of(self.key.verifying_key())
    }

    pub fn meters(&self) -> &HashMap<String, Meter> {
        &self.meters
    }

    /// Info: (20261219 - Luphia) 記下經平台連線服務的請求（計量的鍵是 `platform:<集線器位址>`）。
    pub fn meter_platform(&mut self, hub: &str, tokens_in: u64, tokens_out: u64) {
        let m = self.meters.entry(format!("platform:{hub}")).or_default();
        m.requests += 1;
        m.tokens_in += tokens_in;
        m.tokens_out += tokens_out;
        self.save_meters();
    }

    fn save_meters(&self) {
        if let Some(p) = &self.cfg.meter_file {
            if let Ok(b) = serde_json::to_vec_pretty(&self.meters) {
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, b).is_ok() {
                    let _ = std::fs::rename(tmp, p);
                }
            }
        }
    }

    /// Info: (20261219 - Luphia) 處理一個請求。`sender` 是 Noise 驗證過的送出者地址。
    pub fn handle(&mut self, sender: &str, req: &LocutusRequest, now_s: u64) -> WireResponse {
        if req.model != self.cfg.model {
            return WireResponse::Refused(format!(
                "this Locutus serves {}, not {}",
                self.cfg.model, req.model
            ));
        }
        if !req.images.is_empty() && !self.cfg.vision {
            return WireResponse::Refused("this Locutus does not serve images".into());
        }
        if !self.cfg.allow.is_empty()
            && !self
                .cfg
                .allow
                .iter()
                .any(|a| a.eq_ignore_ascii_case(sender))
        {
            return WireResponse::Refused("this Locutus serves only allowlisted senders".into());
        }
        if let Some(owner) = &self.cfg.private_owner {
            let theirs = self.owner_of.as_ref().and_then(|f| f(sender));
            if !theirs.is_some_and(|o| o.eq_ignore_ascii_case(owner)) {
                return WireResponse::Refused(
                    "private Locutus: serves only drones of its owner".into(),
                );
            }
        }
        let sender = sender.to_ascii_lowercase();
        let sender = sender.as_str();
        if let Some(v) = &req.voucher {
            self.accept_voucher(sender, v);
        }
        // Info: (20261219 - Luphia) 冪等鍵：24 小時內同一個送出者重送同一個鍵，回傳第一次的回覆（不另計算、不另計費）
        self.idem
            .retain(|_, (t, _)| now_s.saturating_sub(*t) < IDEM_TTL_S);
        let idem = format!("{}:{}", sender.to_ascii_lowercase(), req.idem_key);
        if let Some((_, r)) = self.idem.get(&idem) {
            if r.request_hash == hex::encode(req.hash()) {
                self.meters
                    .entry(sender.to_ascii_lowercase())
                    .or_default()
                    .replays += 1;
                return WireResponse::Ok(r.clone());
            }
            return WireResponse::Refused("idempotency key reused for a different request".into());
        }
        if let Err(e) = self.check_payment(sender, now_s) {
            return WireResponse::Refused(e);
        }
        let llm = match req.to_llm() {
            Ok(r) => r,
            Err(e) => return WireResponse::Refused(format!("bad request: {e}")),
        };
        let out = match self.backend.complete(&llm, self.cfg.timeout) {
            Ok(o) => o,
            Err(e) => return WireResponse::Refused(format!("backend: {e}")),
        };
        let mut reply = LocutusReply {
            text: out.text,
            usage: out.reported,
            model_sha256: self.cfg.model_sha256.clone(),
            request_hash: hex::encode(req.hash()),
            idem_key: req.idem_key.clone(),
            locutus: String::new(),
            signature: String::new(),
            reasoning: if req.reasoning {
                out.reasoning
            } else {
                String::new()
            },
        };
        reply.sign(&self.key);
        let m = self.meters.entry(sender.to_ascii_lowercase()).or_default();
        m.requests += 1;
        add(m, reply.usage);
        if let Some((p, _)) = &self.payment {
            m.billed += p.price.cost(&reply.usage);
        }
        self.save_meters();
        self.idem.insert(idem, (now_s, reply.clone()));
        WireResponse::Ok(reply)
    }
}

fn add(m: &mut Meter, u: Usage) {
    m.tokens_in += u.tokens_in;
    m.tokens_cached += u.tokens_cached;
    m.tokens_out += u.tokens_out;
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_llm::pool::{LlmReply, LlmRequest, LocutusError};
    use borg_llm::{Price, Route, Section};
    use std::sync::{Arc, Mutex};

    struct Echo(Arc<Mutex<u32>>);
    impl Locutus for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn kind(&self) -> Route {
            Route::Public
        }
        fn price(&self) -> Price {
            Price {
                input_per_mtok: 0,
                cached_per_mtok: 0,
                output_per_mtok: 0,
                cache_ttl_s: 300,
            }
        }
        fn complete(&mut self, r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
            *self.0.lock().unwrap() += 1;
            Ok(LlmReply {
                reasoning: "hmm".into(),
                text: format!("seen {}", r.prompt.rest()[0].text),
                reported: Usage {
                    tokens_in: 12,
                    tokens_cached: 0,
                    tokens_out: 3,
                },
            })
        }
    }

    fn req(text: &str, key: u8) -> LocutusRequest {
        LocutusRequest {
            reasoning: false,
            model: "drone-lm".into(),
            prefix: vec![],
            rest: vec![Section::public("task", text)],
            max_tokens: 16,
            schema: None,
            idem_key: hex::encode([key; 32]),
            images: vec![],
            voucher: None,
        }
    }

    fn server(private_owner: Option<&str>) -> (LocutusServer, Arc<Mutex<u32>>) {
        server_with(private_owner, vec![])
    }

    fn server_with(
        private_owner: Option<&str>,
        allow: Vec<String>,
    ) -> (LocutusServer, Arc<Mutex<u32>>) {
        let calls = Arc::new(Mutex::new(0));
        let owners: OwnerOf = Box::new(|a: &str| (a == "0xd1").then(|| "0xa11ce".to_owned()));
        (
            LocutusServer::new(
                Config {
                    model: "drone-lm".into(),
                    model_sha256: "sha".into(),
                    vision: false,
                    private_owner: private_owner.map(str::to_owned),
                    allow,
                    timeout: Duration::from_secs(5),
                    meter_file: None,
                    chain_id: Some(28222),
                    voucher_file: None,
                },
                SigningKey::from_slice(&[9u8; 32]).unwrap(),
                Box::new(Echo(calls.clone())),
                Some(owners),
            ),
            calls,
        )
    }

    #[test]
    fn vouchers_must_be_signed_by_the_sender_and_increase() {
        let (mut s, _) = server(None);
        let payer = SigningKey::from_slice(&[5u8; 32]).unwrap();
        let me = crate::proto::address_of(payer.verifying_key());
        let signed = |cum: u64, col: u64| {
            let mut v = borg_llm::Voucher {
                channel: "4".into(),
                seq: 1,
                cumulative: cum,
                collective: col,
                sig: String::new(),
            };
            let (_, d) = voucher_digest(28222, &v).unwrap();
            v.sig = hex::encode(borg_chain::rpc::sign_digest(&payer, &d).unwrap());
            v
        };
        assert!(s.accept_voucher(&me, &signed(100, 0)));
        // Info: (20261219 - Luphia) 同一張或更小的累計不收
        assert!(!s.accept_voucher(&me, &signed(100, 0)));
        assert!(!s.accept_voucher(&me, &signed(50, 0)));
        // Info: (20261219 - Luphia) 分項憑證
        assert!(s.accept_voucher(&me, &signed(300, 120)));
        // Info: (20261219 - Luphia) 簽章者不是送出請求的人
        assert!(!s.accept_voucher(
            "0x0000000000000000000000000000000000000001",
            &signed(400, 0)
        ));
        // Info: (20261219 - Luphia) 竄改累計
        let mut v = signed(500, 0);
        v.cumulative = 900;
        assert!(!s.accept_voucher(&me, &v));
        assert_eq!(s.vouchers().get(&4).unwrap().1.cumulative, 300);
    }

    #[test]
    fn idempotent_replays_are_free_and_identical() {
        let (mut s, calls) = server(None);
        let a = s.handle("0xd1", &req("hi", 1), 100);
        let b = s.handle("0xd1", &req("hi", 1), 200);
        assert_eq!(a, b);
        assert_eq!(*calls.lock().unwrap(), 1);
        let m = s.meters()["0xd1"];
        assert_eq!(
            (m.requests, m.replays, m.tokens_in, m.tokens_out),
            (1, 1, 12, 3)
        );
        // Info: (20261219 - Luphia) 同一個鍵換了內容：拒絕
        assert!(matches!(
            s.handle("0xd1", &req("other", 1), 300),
            WireResponse::Refused(_)
        ));
        // Info: (20261219 - Luphia) 超過 24 小時：重新計算
        s.handle("0xd1", &req("hi", 1), 100 + IDEM_TTL_S + 1);
        assert_eq!(*calls.lock().unwrap(), 2);
        // Info: (20261219 - Luphia) 回覆有簽章、對應請求
        let WireResponse::Ok(r) = a else { panic!() };
        r.verify(&req("hi", 1), &s.address(), Some("sha")).unwrap();
    }

    #[test]
    fn private_mode_serves_only_the_owners_drones_and_models_must_match() {
        let (mut s, _) = server(Some("0xA11CE"));
        assert!(matches!(
            s.handle("0xd1", &req("hi", 1), 0),
            WireResponse::Ok(_)
        ));
        assert!(matches!(
            s.handle("0xd2", &req("hi", 2), 0),
            WireResponse::Refused(_)
        ));
        let mut pic = req("hi", 4);
        pic.images = vec![borg_llm::Image {
            mime: "image/png".into(),
            data: vec![1],
        }];
        assert!(
            matches!(s.handle("0xd1", &pic, 0), WireResponse::Refused(e) if e.contains("images"))
        );
        let mut wrong = req("hi", 3);
        wrong.model = "other".into();
        assert!(matches!(
            s.handle("0xd1", &wrong, 0),
            WireResponse::Refused(_)
        ));
    }

    #[test]
    fn allowlist_refuses_other_senders_before_any_work() {
        let (mut s, calls) = server_with(None, vec!["0xD1".into()]);
        assert!(matches!(
            s.handle("0xd1", &req("hi", 1), 0),
            WireResponse::Ok(_)
        ));
        assert!(
            matches!(s.handle("0xd2", &req("hi", 2), 0), WireResponse::Refused(e) if e.contains("allowlisted"))
        );
        assert_eq!(*calls.lock().unwrap(), 1);
        assert!(!s.meters().contains_key("0xd2"));
    }

    #[test]
    fn paid_mode_needs_a_channel_and_vouchers_that_keep_up() {
        let payer = SigningKey::from_slice(&[5u8; 32]).unwrap();
        let me = crate::proto::address_of(payer.verifying_key());
        let who = me.to_ascii_lowercase();
        let (s, calls) = server(None);
        let mut s = s.with_payment(
            Payment {
                price: borg_llm::Price {
                    input_per_mtok: 10_000_000,
                    cached_per_mtok: 0,
                    output_per_mtok: 0,
                    cache_ttl_s: 300,
                },
                unpaid_limit: 100,
                tolerance_pct: 0,
            },
            Box::new(move |a: &str| {
                (a == who).then_some(ChannelState {
                    id: 7,
                    locked: 1_000,
                    open: true,
                })
            }),
        );
        let voucher = |cum: u64| {
            let mut v = borg_llm::Voucher {
                channel: "7".into(),
                seq: 1,
                cumulative: cum,
                collective: 0,
                sig: String::new(),
            };
            let (_, d) = voucher_digest(28222, &v).unwrap();
            v.sig = hex::encode(borg_chain::rpc::sign_digest(&payer, &d).unwrap());
            v
        };
        // Info: (20261219 - Luphia) 沒有通道：不做事
        assert!(
            matches!(s.handle("0xd2", &req("hi", 1), 0), WireResponse::Refused(e) if e.contains("channel"))
        );
        assert_eq!(*calls.lock().unwrap(), 0);
        // Info: (20261219 - Luphia) 第一次請求先用後付：每次 12 token × 10 nanite／百萬 = 120 micro-nanite
        assert!(matches!(
            s.handle(&me, &req("a", 2), 0),
            WireResponse::Ok(_)
        ));
        // Info: (20261219 - Luphia) 沒附憑證、欠款超過額度：拒絕
        assert!(
            matches!(s.handle(&me, &req("b", 3), 0), WireResponse::Refused(e) if e.contains("voucher"))
        );
        // Info: (20261219 - Luphia) 同一個冪等鍵重送不另計費，也不檢查
        assert!(matches!(
            s.handle(&me, &req("a", 2), 0),
            WireResponse::Ok(_)
        ));
        // Info: (20261219 - Luphia) 附上前一次的憑證就繼續服務
        let mut r = req("b", 3);
        r.voucher = Some(voucher(120));
        assert!(matches!(s.handle(&me, &r, 0), WireResponse::Ok(_)));
        assert_eq!(s.meters()[&me.to_ascii_lowercase()].billed, 240);
        assert_eq!(*calls.lock().unwrap(), 2);
    }

    #[test]
    fn reasoning_goes_back_only_when_asked() {
        let (mut s, _) = server(None);
        let WireResponse::Ok(old) = s.handle("0xd1", &req("hi", 1), 0) else {
            panic!()
        };
        assert!(old.reasoning.is_empty());
        let mut r = req("hi", 2);
        r.reasoning = true;
        let WireResponse::Ok(new) = s.handle("0xd1", &r, 0) else {
            panic!()
        };
        assert_eq!(new.reasoning, "hmm");
        new.verify(&r, &s.address(), Some("sha")).unwrap();
    }
}

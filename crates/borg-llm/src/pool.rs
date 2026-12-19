//! Info: (20261219 - Luphia)
//! Locutus 的選擇、故障轉移、送出前檢查與計費（LOCUTUS §3–§7、PLAN §3.1）。
//!
//! - 依路由（公開／私有／離線）挑候選，依預估花費排序；逾時或拒絕就換下一個，整體在 `failover_budget`
//!   （預設 30 秒）內完成；連不上的 Locutus 冷卻一段時間不再嘗試。
//! - 公開與私有 Locutus 都連不上時改用離線後備模型；裁決請求不能用離線模型，改回報「延後」。
//! - 送出前掃描 `secret`：任何 Locutus 都不送，掃到就拒絕送出（Kernel 應先以 [`SecretVault::redact`] 遮蔽）。
//! - 計費一律用 Kernel 自己的 tokenizer 重算；Locutus 多報時只依 Kernel 的數字簽憑證，並記一次懷疑。

use crate::{
    CacheTracker, Channel, Price, Prompt, Route, RouteInput, Section, TokenCount, Usage, Voucher,
};
use borg_types::{Hash32, MicroNanite};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Info: (20261219 - Luphia) 一次推論請求。
#[derive(Clone, Debug)]
pub struct LlmRequest {
    pub model: String,
    pub prompt: Prompt,
    pub max_tokens: u32,
    /// Info: (20261219 - Luphia) 文法約束：行動格式的 JSON Schema。
    pub schema: Option<serde_json::Value>,
    /// Info: (20261219 - Luphia) 冪等鍵：重送時 Locutus 回傳原本的回覆、不另計費。
    pub idem_key: Hash32,
    /// Info: (20261219 - Luphia) 圖片（`look`）。有圖片的請求只送支援視覺的 Locutus。
    pub images: Vec<crate::Image>,
}

/// Info: (20261219 - Luphia) Locutus 的回覆與它自己回報的用量。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LlmReply {
    pub text: String,
    pub reported: Usage,
    /// Info: (20261219 - Luphia)
    /// 思考模型的推理內容（OpenAI 相容伺服器的 `reasoning_content`）。不給模型看、不進日誌，
    /// 但推理 token 也是輸出、要付費，Kernel 重算輸出 token 時連同它一起算（LOCUTUS §4）。
    pub reasoning: String,
}

impl LlmReply {
    /// Info: (20261219 - Luphia) 計費的輸出：答案加上推理內容。
    pub fn billable_output(&self) -> String {
        if self.reasoning.is_empty() {
            self.text.clone()
        } else {
            format!("{}\n{}", self.reasoning, self.text)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum LocutusError {
    #[error("unreachable: {0}")]
    Unreachable(String),
    #[error("timed out")]
    Timeout,
    #[error("rejected: {0}")]
    Rejected(String),
}

/// Info: (20261219 - Luphia) 一個推論後端：公開 Locutus、主人的私有 Locutus，或本機的離線後備模型。
pub trait Locutus: Send {
    fn id(&self) -> &str;
    fn kind(&self) -> Route;
    fn price(&self) -> Price;
    fn complete(&mut self, req: &LlmRequest, timeout: Duration) -> Result<LlmReply, LocutusError>;
    /// Info: (20261219 - Luphia) 能看圖片（登記時宣告 `vision`）。
    fn vision(&self) -> bool {
        false
    }
    /// Info: (20261219 - Luphia) 服務的模型（登記的名稱；不知道時是空字串）。
    fn model(&self) -> &str {
        ""
    }
    /// Info: (20261219 - Luphia) 鏈上登記的營運者地址（不知道時是空字串）；前沿檢查以它對照信標指定的 Locutus。
    fn operator(&self) -> &str {
        ""
    }
    /// Info: (20261219 - Luphia) 付費通道的最新憑證：隨下一個請求送給 Locutus（付了才兌付得到）。
    fn set_voucher(&mut self, _v: &crate::Voucher) {}
}

/// Info: (20261219 - Luphia) 重算 token 數。正式版用 `ModelRegistry` 登記的 tokenizer；開發模式以近似值代替。
pub trait Tokenizer: Send {
    fn count(&self, text: &str) -> u64;
    /// Info: (20261219 - Luphia)
    /// 一個對話請求（system、user、`response_format` 的 Schema）在伺服器端變成的提示詞：
    /// （system 那一輪為止的 token 數, 全部的 token 數）。預設只數兩段文字本身。
    fn count_chat(
        &self,
        system: &str,
        user: &str,
        _schema: Option<&serde_json::Value>,
    ) -> (u64, u64) {
        let prefix = self.count(system);
        (prefix, prefix + self.count(user))
    }
}

/// Info: (20261219 - Luphia) 開發用的近似 tokenizer：ASCII 約 4 字元一個 token，其他字元（例如中文）一字一個 token。
pub struct ApproxTokenizer;

impl Tokenizer for ApproxTokenizer {
    fn count(&self, text: &str) -> u64 {
        let ascii = text.bytes().filter(|b| b.is_ascii()).count() as u64;
        let other = text.chars().filter(|c| !c.is_ascii()).count() as u64;
        ascii.div_ceil(4) + other
    }
}

/// Info: (20261219 - Luphia) 標為 `secret` 的值（金鑰、憑證、`state/` 的內容）。
#[derive(Clone, Default)]
pub struct SecretVault {
    secrets: Vec<(String, String)>,
}

impl SecretVault {
    pub fn new() -> SecretVault {
        SecretVault::default()
    }

    pub fn add(&mut self, name: impl Into<String>, value: impl Into<String>) {
        let v = value.into();
        if v.len() >= 4 {
            self.secrets.push((name.into(), v));
        }
    }

    /// Info: (20261219 - Luphia) 所有 secret 的值（隱私掃描用）。
    pub fn values(&self) -> impl Iterator<Item = &str> {
        self.secrets.iter().map(|(_, v)| v.as_str())
    }

    /// Info: (20261219 - Luphia) 第一個出現在請求中的 secret 名稱。
    pub fn find_in(&self, p: &Prompt) -> Option<String> {
        p.prefix().iter().chain(p.rest()).find_map(|s| {
            self.secrets
                .iter()
                .find(|(_, v)| s.text.contains(v.as_str()))
                .map(|(n, _)| n.clone())
        })
    }

    fn redact_section(&self, s: &Section) -> Section {
        let mut text = s.text.clone();
        for (n, v) in &self.secrets {
            text = text.replace(v.as_str(), &format!("[secret:{n}]"));
        }
        Section {
            name: s.name.clone(),
            text,
            private: s.private,
        }
    }

    /// Info: (20261219 - Luphia) 把每段內容中的 secret 換成 `[secret:名稱]`。
    pub fn redact(&self, p: &Prompt) -> Prompt {
        let prefix = p.prefix().iter().map(|s| self.redact_section(s)).collect();
        let rest = p.rest().iter().map(|s| self.redact_section(s)).collect();
        Prompt::new(prefix, rest).expect("redaction keeps the prefix public")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PoolError {
    #[error("request contains secret '{0}'; refused to send")]
    SecretInRequest(String),
    /// Info: (20261219 - Luphia) 沒有可用的 Locutus；第二個欄位是這次嘗試失敗的原因（例如逾時），或「冷卻中」。
    #[error("no Locutus available for {0:?}{1}")]
    NoneAvailable(Route, String),
    /// Info: (20261219 - Luphia) 裁決需要公開或私有 Locutus，但都連不上：動作延後。
    #[error("judge unavailable: no reachable Locutus besides the offline model")]
    JudgeDeferred,
    #[error("channel: {0}")]
    Channel(String),
}

/// Info: (20261219 - Luphia) 一次完成的推論與 Kernel 認定的帳。
#[derive(Clone, Debug)]
pub struct Completion {
    pub text: String,
    pub locutus: String,
    pub route: Route,
    /// Info: (20261219 - Luphia) Kernel 重算的用量（計費依據）。
    pub billed: Usage,
    pub reported: Usage,
    pub cost: MicroNanite,
    pub voucher: Option<Voucher>,
    /// Info: (20261219 - Luphia) Locutus 回報的 token 數多於 Kernel 重算（記一次懷疑）。
    pub overreported: bool,
    /// Info: (20261219 - Luphia) 這次嘗試失敗而換掉的 Locutus 與原因。
    pub failovers: Vec<(String, String)>,
    /// Info: (20261219 - Luphia) 交叉比對（LOCUTUS §6：步驟請求的 2% 另送一個 Locutus 比對輸出）。
    pub crosscheck: Option<CrossCheck>,
}

/// Info: (20261219 - Luphia) 一次交叉比對的結果。比對用的推論也要付費（`billed`、`cost`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrossCheck {
    pub other: String,
    pub agreed: bool,
    pub billed: Usage,
    pub cost: MicroNanite,
}

/// Info: (20261219 - Luphia) 這次請求的用途。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Info: (20261219 - Luphia) 一般的思考步驟：全部連不上時可用離線模型。
    Step,
    /// Info: (20261219 - Luphia) 裁決：不能用離線模型，也不能用 `exclude` 中的 Locutus（產生動作的那一個）。
    Judge,
    /// Info: (20261219 - Luphia) `look`：只用支援視覺的 Locutus，不用離線模型，不做交叉比對（PLAN §3.3）。
    Look,
}

struct Member {
    l: Box<dyn Locutus>,
    down_until: Option<Instant>,
    channel: Option<Channel>,
    /// Info: (20261219 - Luphia) 只做裁決、不產生行動（評估時指定的裁決者）。
    judge_only: bool,
    /// Info: (20261219 - Luphia) 只做 `look`（評估或設備上指定的視覺 Locutus）。
    look_only: bool,
}

pub struct Pool {
    members: Vec<Member>,
    offline: Option<Box<dyn Locutus>>,
    tracker: CacheTracker,
    tokenizer: Box<dyn Tokenizer>,
    pub vault: SecretVault,
    /// Info: (20261219 - Luphia) 單一 Locutus 的逾時上限。
    pub attempt_timeout: Duration,
    /// Info: (20261219 - Luphia) 換到下一個 Locutus 的總時限（LOCUTUS 驗收：30 秒內換到下一個）。
    pub failover_budget: Duration,
    /// Info: (20261219 - Luphia) 連不上的 Locutus 冷卻多久。
    pub cooldown: Duration,
    /// Info: (20261219 - Luphia) 每個 Locutus 的懷疑次數（逾時、多報 token、交叉比對不一致…）。
    pub suspicion: HashMap<String, u32>,
    /// Info: (20261219 - Luphia) 每幾個步驟請求做一次交叉比對（預設 50，即 2%；0 表示不做）。
    pub crosscheck_every: u64,
    steps: u64,
    /// Info: (20261219 - Luphia)
    /// 雇用通道（CHAIN.md §4.12 v0.45）：Locutus id → 以雇主的推論預算開的通道。droned 開通道、補錢，
    /// Kernel 在雇主交辦的任務設 `hire_mode`。
    pub hire: HireChannels,
    /// Info: (20261219 - Luphia) 這次請求替雇主做事：付費的 Locutus 只用雇用通道付款，沒有雇用通道就不能用。
    pub hire_mode: bool,
}

/// Info: (20261219 - Luphia) 共用的雇用通道表。
pub type HireChannels = std::sync::Arc<std::sync::Mutex<HashMap<String, Channel>>>;

impl Pool {
    pub fn new(tokenizer: Box<dyn Tokenizer>) -> Pool {
        Pool {
            members: Vec::new(),
            offline: None,
            tracker: CacheTracker::new(),
            tokenizer,
            vault: SecretVault::new(),
            attempt_timeout: Duration::from_secs(10),
            failover_budget: Duration::from_secs(30),
            cooldown: Duration::from_secs(60),
            suspicion: HashMap::new(),
            crosscheck_every: 50,
            steps: 0,
            hire: Default::default(),
            hire_mode: false,
        }
    }

    /// Info: (20261219 - Luphia) 沒有任何 Locutus（也沒有離線後備模型）。
    pub fn is_empty(&self) -> bool {
        self.members.is_empty() && self.offline.is_none()
    }

    /// Info: (20261219 - Luphia) 是否有 `exclude` 以外的 Locutus 可以裁決（離線模型不算）。不保證連得上。
    pub fn has_judge(&self, exclude: &[String]) -> bool {
        self.members
            .iter()
            .any(|m| !exclude.iter().any(|e| e == m.l.id()))
    }

    /// Info: (20261219 - Luphia) 加入公開或私有 Locutus；`channel` 為推論付款通道（開發用的免費模式為 `None`）。
    pub fn add(&mut self, l: Box<dyn Locutus>, channel: Option<Channel>) {
        if l.kind() == Route::Offline {
            self.offline = Some(l);
        } else {
            self.members.push(Member {
                l,
                down_until: None,
                channel,
                judge_only: false,
                look_only: false,
            });
        }
    }

    /// Info: (20261219 - Luphia) 加入只做裁決的 Locutus：行動（`Purpose::Step`）永遠不會送給它。
    pub fn add_judge(&mut self, l: Box<dyn Locutus>) {
        self.members.push(Member {
            l,
            down_until: None,
            channel: None,
            judge_only: true,
            look_only: false,
        });
    }

    /// Info: (20261219 - Luphia) 加入只做 `look` 的視覺 Locutus：不產生行動、不當裁決者。
    pub fn add_look(&mut self, l: Box<dyn Locutus>) {
        self.members.push(Member {
            l,
            down_until: None,
            channel: None,
            judge_only: false,
            look_only: true,
        });
    }

    /// Info: (20261219 - Luphia)
    /// 服務 `model` 的公開 Locutus（前沿檢查與 `ask_remote` 的對象；私有的、只看圖的不算）。`model` 是空字串時
    /// 不看模型。
    pub fn serving(&self, model: &str) -> Vec<String> {
        self.members
            .iter()
            .filter(|m| !m.look_only && m.l.kind() == Route::Public)
            .filter(|m| model.is_empty() || m.l.model() == model)
            .map(|m| m.l.id().to_owned())
            .collect()
    }

    /// Info: (20261219 - Luphia) Locutus 的營運者地址（不知道時是空字串）。
    pub fn operator_of(&self, id: &str) -> String {
        self.members
            .iter()
            .find(|m| m.l.id() == id)
            .map_or(String::new(), |m| m.l.operator().to_owned())
    }

    /// Info: (20261219 - Luphia) 營運者地址（不分大小寫）對應的 Locutus id。
    pub fn by_operator(&self, op: &str) -> Option<String> {
        self.members
            .iter()
            .find(|m| !m.l.operator().is_empty() && m.l.operator().eq_ignore_ascii_case(op))
            .map(|m| m.l.id().to_owned())
    }

    /// Info: (20261219 - Luphia) 只問指定的 Locutus 一次（前沿檢查的指定對象）；照常計費，不換別的、不用離線模型。
    pub fn complete_on(
        &mut self,
        id: &str,
        req: &LlmRequest,
        now_s: u64,
    ) -> Result<Completion, PoolError> {
        if let Some(name) = self.vault.find_in(&req.prompt) {
            return Err(PoolError::SecretInRequest(name));
        }
        let Some(i) = self.members.iter().position(|m| m.l.id() == id) else {
            return Err(PoolError::NoneAvailable(
                Route::Public,
                format!(" ({id} is not in the pool)"),
            ));
        };
        let timeout = self.attempt_timeout;
        match self.members[i].l.complete(req, timeout) {
            Ok(reply) => self.settle(i, req, reply, vec![], now_s, true),
            Err(e) => Err(PoolError::NoneAvailable(
                Route::Public,
                format!(" ({id}: {e})"),
            )),
        }
    }

    pub fn ids(&self) -> Vec<String> {
        self.members.iter().map(|m| m.l.id().to_owned()).collect()
    }

    fn up(m: &Member, now: Instant) -> bool {
        m.down_until.is_none_or(|t| now >= t)
    }

    /// Info: (20261219 - Luphia) 目前是否有公開或私有 Locutus 可以當裁決者（排除 `exclude`）。
    pub fn judge_available(&self, exclude: &[String]) -> bool {
        let now = Instant::now();
        self.members
            .iter()
            .any(|m| Self::up(m, now) && !exclude.iter().any(|e| e == m.l.id()))
    }

    /// Info: (20261219 - Luphia) 目前有幾個 `exclude` 以外、沒在冷卻中、能看圖片的 Locutus。
    pub fn look_count(&self, exclude: &[String]) -> usize {
        let now = Instant::now();
        self.members
            .iter()
            .filter(|m| m.l.vision() && Self::up(m, now) && !exclude.iter().any(|e| e == m.l.id()))
            .count()
    }

    /// Info: (20261219 - Luphia) 目前是否有 `exclude` 以外、能看圖片的 Locutus（`look` 的第二意見用）。
    pub fn look_available(&self, exclude: &[String]) -> bool {
        let now = Instant::now();
        self.members
            .iter()
            .any(|m| m.l.vision() && Self::up(m, now) && !exclude.iter().any(|e| e == m.l.id()))
    }

    fn count(&self, req: &LlmRequest, reply: &str) -> TokenCount {
        // Info: (20261219 - Luphia) 數的是實際送出的內容（http::chat_body）：段落以標題接起、開頭放 system、其餘放 user
        let system = crate::http::join(req.prompt.prefix());
        let user = crate::http::join(req.prompt.rest());
        let (prefix, total) = self
            .tokenizer
            .count_chat(&system, &user, req.schema.as_ref());
        TokenCount {
            prefix,
            total_in: total + crate::IMAGE_TOKENS * req.images.len() as u64,
            out: self.tokenizer.count(reply),
        }
    }

    /// Info: (20261219 - Luphia) 候選成員（依偏好的類別、再依估計價格排序；不檢查是否在冷卻中）。
    fn candidates(
        &self,
        req: &LlmRequest,
        route: RouteInput,
        purpose: Purpose,
        exclude: &[String],
    ) -> Result<(Route, Vec<usize>), PoolError> {
        let preferred = crate::route(route)
            .map_err(|_| PoolError::NoneAvailable(Route::Public, String::new()))?;
        // Info: (20261219 - Luphia) 候選順序：偏好的類別在前；主人資料且主人禁止公開時，公開 Locutus 不列入。
        let public_ok = !(route.has_private_data && route.owner_forbids_public);
        let est = self.count(req, "");
        let mut order: Vec<usize> = (0..self.members.len())
            .filter(|&i| {
                let m = &self.members[i];
                !exclude.iter().any(|e| e == m.l.id())
                    && (m.l.kind() != Route::Public || public_ok)
                    && (purpose == Purpose::Judge || !m.judge_only)
                    && (purpose == Purpose::Look || !m.look_only)
                    && (req.images.is_empty() || m.l.vision())
            })
            .collect();
        let est_usage = Usage {
            tokens_in: est.total_in,
            tokens_cached: 0,
            tokens_out: req.max_tokens as u64,
        };
        order.sort_by_key(|&i| {
            let m = &self.members[i];
            (
                (m.l.kind() != preferred) as u8,
                m.l.price().cost(&est_usage),
            )
        });

        Ok((preferred, order))
    }

    /// Info: (20261219 - Luphia)
    /// 把各自的請求同時送給不同的 Locutus（`look` 的多位審核者並行判讀）。
    ///
    /// 依 [`Pool::complete`] 的候選順序，選出前 `reqs.len()` 個沒在冷卻中的成員（排除 `exclude`），
    /// 第 i 個請求給第 i 個成員，各自在一條執行緒上執行。不做故障轉移：失敗的成員進入冷卻，
    /// 那個請求回傳錯誤，由呼叫端決定要不要改用 [`Pool::complete`] 再問別人。選不到成員的請求也回傳錯誤。
    pub fn complete_parallel(
        &mut self,
        reqs: &[LlmRequest],
        route: RouteInput,
        purpose: Purpose,
        exclude: &[String],
        now_s: u64,
    ) -> Vec<Result<Completion, PoolError>> {
        let Some(first) = reqs.first() else {
            return vec![];
        };
        for r in reqs {
            if let Some(name) = self.vault.find_in(&r.prompt) {
                return reqs
                    .iter()
                    .map(|_| Err(PoolError::SecretInRequest(name.clone())))
                    .collect();
            }
        }
        let (preferred, order) = match self.candidates(first, route, purpose, exclude) {
            Ok(x) => x,
            Err(e) => return reqs.iter().map(|_| Err(e.clone())).collect(),
        };
        let now = Instant::now();
        let chosen: Vec<usize> = order
            .into_iter()
            .filter(|&i| Self::up(&self.members[i], now))
            .take(reqs.len())
            .collect();
        let timeout = self.attempt_timeout;
        // Info: (20261219 - Luphia) 每個被選到的成員各借出一個 &mut，平行呼叫
        let mut slots: Vec<(usize, &mut Member)> = self
            .members
            .iter_mut()
            .enumerate()
            .filter(|(i, _)| chosen.contains(i))
            .collect();
        slots.sort_by_key(|(i, _)| chosen.iter().position(|c| c == i));
        let raw: Vec<(usize, Result<LlmReply, LocutusError>)> = std::thread::scope(|sc| {
            let handles: Vec<_> = slots
                .iter_mut()
                .zip(reqs)
                .map(|((i, m), r)| {
                    let i = *i;
                    let l = &mut m.l;
                    sc.spawn(move || (i, l.complete(r, timeout)))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join().unwrap_or_else(|_| {
                        (
                            usize::MAX,
                            Err(LocutusError::Unreachable("panicked".into())),
                        )
                    })
                })
                .collect()
        });
        let mut out = Vec::with_capacity(reqs.len());
        for (k, req) in reqs.iter().enumerate() {
            let Some((i, res)) = raw.get(k) else {
                out.push(Err(PoolError::NoneAvailable(
                    preferred,
                    " (no other Locutus for this request)".into(),
                )));
                continue;
            };
            let i = *i;
            match res {
                Ok(reply) if i != usize::MAX => {
                    out.push(self.settle(i, req, reply.clone(), vec![], now_s, false));
                }
                Ok(_) => out.push(Err(PoolError::NoneAvailable(preferred, String::new()))),
                Err(e) => {
                    let m = &mut self.members[i];
                    let id = m.l.id().to_owned();
                    m.down_until = Some(Instant::now() + self.cooldown);
                    if *e == LocutusError::Timeout {
                        *self.suspicion.entry(id.clone()).or_default() += 1;
                    }
                    out.push(Err(PoolError::NoneAvailable(
                        preferred,
                        format!(" ({id}: {e})"),
                    )));
                }
            }
        }
        out
    }

    /// Info: (20261219 - Luphia) 送出一個請求。`route` 決定候選類別；`exclude` 是不能使用的 Locutus（裁決時為產生動作的那一個）。
    pub fn complete(
        &mut self,
        req: &LlmRequest,
        route: RouteInput,
        purpose: Purpose,
        exclude: &[String],
        now_s: u64,
    ) -> Result<Completion, PoolError> {
        if let Some(name) = self.vault.find_in(&req.prompt) {
            return Err(PoolError::SecretInRequest(name));
        }
        let (preferred, order) = self.candidates(req, route, purpose, exclude)?;

        let start = Instant::now();
        let mut failovers = Vec::new();
        for i in order {
            let now = Instant::now();
            if !Self::up(&self.members[i], now) {
                continue;
            }
            let left = self.failover_budget.saturating_sub(start.elapsed());
            if left.is_zero() {
                break;
            }
            let timeout = self.attempt_timeout.min(left);
            let m = &mut self.members[i];
            match m.l.complete(req, timeout) {
                Ok(reply) => {
                    let mut c = self.settle(i, req, reply, failovers, now_s, false)?;
                    if purpose == Purpose::Step {
                        c.crosscheck = self.crosscheck(i, req, &c.text, now_s);
                    }
                    return Ok(c);
                }
                Err(e) => {
                    let id = m.l.id().to_owned();
                    // Info: (20261219 - Luphia) HTTP 500／502：伺服器還活著，是這個請求失敗（例如回覆太長被截斷）；Kernel 會縮短後重試，所以不冷卻。
                    // Info: (20261219 - Luphia) 503／429／連不上：冷卻一段時間再問。
                    let request_failed = matches!(&e, LocutusError::Unreachable(m) if m.starts_with("HTTP 500") || m.starts_with("HTTP 502"));
                    if !request_failed {
                        m.down_until = Some(Instant::now() + self.cooldown);
                    }
                    if e == LocutusError::Timeout {
                        *self.suspicion.entry(id.clone()).or_default() += 1;
                    }
                    failovers.push((id, e.to_string()));
                }
            }
        }
        // Info: (20261219 - Luphia) 公開與私有都不行
        if purpose == Purpose::Judge {
            return Err(PoolError::JudgeDeferred);
        }
        // Info: (20261219 - Luphia) 離線後備模型不看圖（PLAN §3.3）：沒有視覺 Locutus 時 look 延後
        if purpose == Purpose::Look || !req.images.is_empty() {
            return Err(PoolError::NoneAvailable(
                preferred,
                " (no vision-capable Locutus reachable; look is deferred)".into(),
            ));
        }
        let why = if failovers.is_empty() {
            " (all Locutus cooling down after earlier failures)".to_owned()
        } else {
            format!(
                " ({})",
                failovers
                    .iter()
                    .map(|(id, e)| format!("{id}: {e}"))
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        };
        let Some(off) = self.offline.as_mut() else {
            return Err(PoolError::NoneAvailable(preferred, why));
        };
        let reply = off
            .complete(req, self.attempt_timeout)
            .map_err(|e| PoolError::NoneAvailable(Route::Offline, format!(" (offline: {e})")))?;
        let off_id = off.id().to_owned();
        let n = self.count(req, &reply.billable_output());
        Ok(Completion {
            text: reply.text,
            locutus: off_id,
            route: Route::Offline,
            billed: Usage {
                tokens_in: n.total_in,
                tokens_cached: 0,
                tokens_out: n.out,
            },
            reported: reply.reported,
            cost: 0,
            voucher: None,
            overreported: false,
            failovers,
            crosscheck: None,
        })
    }

    fn settle(
        &mut self,
        i: usize,
        req: &LlmRequest,
        reply: LlmReply,
        failovers: Vec<(String, String)>,
        now_s: u64,
        collective: bool,
    ) -> Result<Completion, PoolError> {
        let n = self.count(req, &reply.billable_output());
        let m = &mut self.members[i];
        let id = m.l.id().to_owned();
        let price = m.l.price();
        let billed = self.tracker.account(&id, &price, &req.prompt, n, now_s);
        let cost = price.cost(&billed);
        // Info: (20261219 - Luphia) 多報：回報的輸入或輸出 token 數超過 Kernel 重算的 5% 以上
        let over = |rep: u64, ours: u64| rep > ours + ours / 20 + 1;
        let overreported = over(reply.reported.tokens_in, billed.tokens_in)
            || over(reply.reported.tokens_out, billed.tokens_out);
        if overreported {
            *self.suspicion.entry(id.clone()).or_default() += 1;
        }
        let voucher = match (m.channel.as_mut(), self.hire_mode) {
            // Info: (20261219 - Luphia) 替雇主做事：付費的 Locutus 用雇主的預算
            (Some(_), true) => {
                let mut hire = self
                    .hire
                    .lock()
                    .map_err(|_| PoolError::Channel("hire channels poisoned".into()))?;
                let c = hire.get_mut(&id).ok_or_else(|| {
                    PoolError::Channel(format!("沒有到 {id} 的雇用通道（雇主的推論預算）"))
                })?;
                Some(
                    c.charge(req.idem_key, cost, collective)
                        .map_err(|e| PoolError::Channel(format!("雇用通道：{e}")))?,
                )
            }
            (Some(c), false) => Some(
                c.charge(req.idem_key, cost, collective)
                    .map_err(|e| PoolError::Channel(e.to_string()))?,
            ),
            (None, _) => None,
        };
        if let Some(v) = &voucher {
            m.l.set_voucher(v);
        }
        Ok(Completion {
            text: reply.text,
            locutus: id,
            route: m.l.kind(),
            billed,
            reported: reply.reported,
            cost,
            voucher,
            overreported,
            failovers,
            crosscheck: None,
        })
    }

    /// Info: (20261219 - Luphia)
    /// 交叉比對：每 `crosscheck_every` 個步驟請求，把同一個請求另送一個 Locutus（不是離線模型、不在冷卻中），
    /// 比對輸出（忽略前後空白）。不一致時兩者各記一次懷疑；完整的證據（請求與兩份回覆）由呼叫者寫進日誌。
    fn crosscheck(
        &mut self,
        i: usize,
        req: &LlmRequest,
        text: &str,
        now_s: u64,
    ) -> Option<CrossCheck> {
        self.steps += 1;
        if self.crosscheck_every == 0 || self.steps % self.crosscheck_every != 0 {
            return None;
        }
        let now = Instant::now();
        let j = (0..self.members.len())
            .find(|&j| j != i && self.members[j].down_until.is_none_or(|t| t <= now))?;
        let timeout = self.attempt_timeout;
        let reply = self.members[j].l.complete(req, timeout).ok()?;
        let n = self.count(req, &reply.billable_output());
        let m = &self.members[j];
        let (other, price) = (m.l.id().to_owned(), m.l.price());
        let billed = self.tracker.account(&other, &price, &req.prompt, n, now_s);
        let cost = price.cost(&billed);
        let agreed = reply.text.trim() == text.trim();
        if !agreed {
            let first = self.members[i].l.id().to_owned();
            *self.suspicion.entry(first).or_default() += 1;
            *self.suspicion.entry(other.clone()).or_default() += 1;
        }
        Some(CrossCheck {
            other,
            agreed,
            billed,
            cost,
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::Section;
    use borg_types::sha256;
    use std::sync::{Arc, Mutex};

    /// Info: (20261219 - Luphia) 測試用的 Locutus：可設定失敗、延遲、多報 token，並記下收到的請求。
    pub struct Fake {
        pub id: String,
        pub kind: Route,
        pub price: Price,
        pub fail: Option<LocutusError>,
        pub delay: Duration,
        pub overreport: u64,
        pub seen: Arc<Mutex<Vec<String>>>,
        pub reply: String,
    }

    impl Fake {
        pub fn new(id: &str, kind: Route, input_per_mtok: u64) -> Fake {
            Fake {
                id: id.into(),
                kind,
                price: Price {
                    input_per_mtok,
                    cached_per_mtok: input_per_mtok / 2,
                    output_per_mtok: input_per_mtok * 4,
                    cache_ttl_s: 600,
                },
                fail: None,
                delay: Duration::ZERO,
                overreport: 0,
                seen: Arc::new(Mutex::new(Vec::new())),
                reply: r#"{"action":"done","summary":"ok"}"#.into(),
            }
        }
    }

    impl Locutus for Fake {
        fn id(&self) -> &str {
            &self.id
        }
        fn kind(&self) -> Route {
            self.kind
        }
        fn price(&self) -> Price {
            self.price
        }
        fn complete(
            &mut self,
            req: &LlmRequest,
            timeout: Duration,
        ) -> Result<LlmReply, LocutusError> {
            let all: Vec<String> = req
                .prompt
                .prefix()
                .iter()
                .chain(req.prompt.rest())
                .map(|s| s.text.clone())
                .collect();
            self.seen.lock().unwrap().push(all.join("\n"));
            if self.delay > timeout {
                std::thread::sleep(timeout);
                return Err(LocutusError::Timeout);
            }
            std::thread::sleep(self.delay);
            if let Some(e) = &self.fail {
                return Err(e.clone());
            }
            let n = ApproxTokenizer.count(&all.join("\n"));
            Ok(LlmReply {
                reasoning: String::new(),
                text: self.reply.clone(),
                reported: Usage {
                    tokens_in: n + self.overreport,
                    tokens_cached: 0,
                    tokens_out: ApproxTokenizer.count(&self.reply) + self.overreport,
                },
            })
        }
    }

    fn req(task: &str) -> LlmRequest {
        LlmRequest {
            model: "drone-lm".into(),
            prompt: Prompt::new(
                vec![Section::public("directive", "rules ".repeat(200))],
                vec![Section::private("task", task)],
            )
            .unwrap(),
            max_tokens: 256,
            schema: None,
            idem_key: sha256(task.as_bytes()),
            images: vec![],
        }
    }

    fn public() -> RouteInput {
        RouteInput {
            public_reachable: true,
            ..RouteInput::default()
        }
    }

    #[test]
    fn picks_cheapest_and_fails_over() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let mut cheap = Fake::new("cheap", Route::Public, 100);
        cheap.fail = Some(LocutusError::Unreachable("connection refused".into()));
        pool.add(Box::new(cheap), None);
        pool.add(Box::new(Fake::new("pricey", Route::Public, 900)), None);
        let c = pool
            .complete(&req("a"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "pricey");
        assert_eq!(c.failovers[0].0, "cheap");
        // Info: (20261219 - Luphia) 冷卻中：下一次直接用 pricey，不再嘗試 cheap
        let c = pool
            .complete(&req("b"), public(), Purpose::Step, &[], 1)
            .unwrap();
        assert!(c.failovers.is_empty());
    }

    #[test]
    fn complete_parallel_runs_members_at_the_same_time() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        for (id, price) in [("a", 100), ("b", 200)] {
            let mut f = Fake::new(id, Route::Public, price);
            f.delay = Duration::from_millis(400);
            pool.add(Box::new(f), None);
        }
        let reqs = [req("one"), req("two"), req("three")];
        let t = Instant::now();
        let out = pool.complete_parallel(&reqs, public(), Purpose::Step, &[], 0);
        let took = t.elapsed();
        assert!(
            took < Duration::from_millis(750),
            "ran one after another: {took:?}"
        );
        // Info: (20261219 - Luphia) 依候選順序（便宜的先）各處理一個；第三個請求沒有成員
        assert_eq!(out[0].as_ref().unwrap().locutus, "a");
        assert_eq!(out[1].as_ref().unwrap().locutus, "b");
        assert!(matches!(out[2], Err(PoolError::NoneAvailable(..))));
        // Info: (20261219 - Luphia) 排除的成員不會被選
        let out = pool.complete_parallel(&reqs[..1], public(), Purpose::Step, &["a".into()], 1);
        assert_eq!(out[0].as_ref().unwrap().locutus, "b");
    }

    #[test]
    fn complete_parallel_reports_a_failed_member_and_cools_it_down() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let mut bad = Fake::new("bad", Route::Public, 100);
        bad.fail = Some(LocutusError::Unreachable("connection refused".into()));
        pool.add(Box::new(bad), None);
        pool.add(Box::new(Fake::new("good", Route::Public, 200)), None);
        let out = pool.complete_parallel(&[req("x"), req("y")], public(), Purpose::Step, &[], 0);
        assert!(matches!(&out[0], Err(PoolError::NoneAvailable(_, w)) if w.contains("bad")));
        assert_eq!(out[1].as_ref().unwrap().locutus, "good");
        // Info: (20261219 - Luphia) 冷卻中：下次只選得到 good
        let out = pool.complete_parallel(&[req("z")], public(), Purpose::Step, &[], 1);
        assert_eq!(out[0].as_ref().unwrap().locutus, "good");
    }

    #[test]
    fn judge_only_members_never_produce_actions() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let mut actor = Fake::new("actor", Route::Public, 900);
        actor.fail = Some(LocutusError::Unreachable("down".into()));
        pool.add(Box::new(actor), None);
        pool.add_judge(Box::new(Fake::new("judge", Route::Public, 1)));
        // Info: (20261219 - Luphia) 行動：唯一的行動 Locutus 斷線時不會改用裁決者
        assert!(pool
            .complete(&req("a"), public(), Purpose::Step, &[], 0)
            .is_err());
        // Info: (20261219 - Luphia) 裁決：排除產生動作的那一個之後，用裁決者
        let c = pool
            .complete(&req("b"), public(), Purpose::Judge, &["actor".into()], 0)
            .unwrap();
        assert_eq!(c.locutus, "judge");
    }

    /// Info: (20261219 - Luphia) 帶圖片的請求只送支援視覺的 Locutus；沒有的話不改用離線模型。
    #[test]
    fn images_go_only_to_vision_locutus() {
        struct Eye(Fake);
        impl Locutus for Eye {
            fn id(&self) -> &str {
                self.0.id()
            }
            fn kind(&self) -> Route {
                self.0.kind()
            }
            fn price(&self) -> Price {
                self.0.price()
            }
            fn vision(&self) -> bool {
                true
            }
            fn complete(&mut self, r: &LlmRequest, t: Duration) -> Result<LlmReply, LocutusError> {
                self.0.complete(r, t)
            }
        }
        let img = |r: LlmRequest| LlmRequest {
            images: vec![crate::Image {
                mime: "image/png".into(),
                data: vec![1, 2, 3],
            }],
            ..r
        };
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(Box::new(Fake::new("cheap-blind", Route::Public, 1)), None);
        pool.add(Box::new(Fake::new("offline", Route::Offline, 0)), None);
        assert!(pool
            .complete(&img(req("a")), public(), Purpose::Look, &[], 0)
            .is_err());
        pool.add(Box::new(Eye(Fake::new("eye", Route::Public, 900))), None);
        let c = pool
            .complete(&img(req("b")), public(), Purpose::Look, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "eye");
        // Info: (20261219 - Luphia) 圖片也計入輸入 token
        assert!(c.billed.tokens_in >= crate::IMAGE_TOKENS);
        // Info: (20261219 - Luphia) 不帶圖片時照常選最便宜的
        let c = pool
            .complete(&req("c"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "cheap-blind");
        // Info: (20261219 - Luphia) 只做 look 的視覺 Locutus：即使最便宜也不產生行動、不當裁決者
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(Box::new(Fake::new("actor", Route::Public, 900)), None);
        pool.add_look(Box::new(Eye(Fake::new("eye-only", Route::Public, 0))));
        let c = pool
            .complete(&req("d"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "actor");
        assert!(pool
            .complete(&req("e"), public(), Purpose::Judge, &["actor".into()], 0)
            .is_err());
        let c = pool
            .complete(&img(req("f")), public(), Purpose::Look, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "eye-only");
    }

    #[test]
    fn look_available_needs_another_reachable_vision_member() {
        struct Eye(Fake);
        impl Locutus for Eye {
            fn id(&self) -> &str {
                self.0.id()
            }
            fn kind(&self) -> Route {
                self.0.kind()
            }
            fn price(&self) -> Price {
                self.0.price()
            }
            fn vision(&self) -> bool {
                true
            }
            fn complete(&mut self, r: &LlmRequest, t: Duration) -> Result<LlmReply, LocutusError> {
                self.0.complete(r, t)
            }
        }
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(Box::new(Fake::new("text", Route::Public, 1)), None);
        assert!(!pool.look_available(&[]));
        pool.add_look(Box::new(Eye(Fake::new("eye", Route::Public, 1))));
        assert!(pool.look_available(&[]));
        assert!(!pool.look_available(&["eye".to_owned()]));
    }

    #[test]
    fn crosschecks_compare_another_locutus_and_record_disagreement() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.crosscheck_every = 2;
        pool.add(Box::new(Fake::new("a", Route::Public, 1)), None);
        let mut b = Fake::new("b", Route::Public, 5);
        b.reply = r#"{"action":"run","argv":["rm","-rf","/"]}"#.into();
        pool.add(Box::new(b), None);
        // Info: (20261219 - Luphia) 第 1 個請求不比對
        let c = pool
            .complete(&req("x"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!((c.locutus.as_str(), c.crosscheck.is_none()), ("a", true));
        // Info: (20261219 - Luphia) 第 2 個：另送 b，輸出不同 → 兩者各記一次懷疑；比對的推論也計費
        let c = pool
            .complete(&req("y"), public(), Purpose::Step, &[], 0)
            .unwrap();
        let x = c.crosscheck.unwrap();
        assert_eq!((x.other.as_str(), x.agreed), ("b", false));
        assert!(x.cost > 0);
        assert_eq!((pool.suspicion["a"], pool.suspicion["b"]), (1, 1));
        // Info: (20261219 - Luphia) 裁決請求不做交叉比對
        pool.crosscheck_every = 1;
        let c = pool
            .complete(&req("z"), public(), Purpose::Judge, &[], 0)
            .unwrap();
        assert!(c.crosscheck.is_none());
    }

    #[test]
    fn hanging_locutus_is_replaced_within_budget() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.attempt_timeout = Duration::from_millis(150);
        pool.failover_budget = Duration::from_millis(400);
        let mut hang = Fake::new("hang", Route::Public, 1);
        hang.delay = Duration::from_secs(60);
        pool.add(Box::new(hang), None);
        pool.add(Box::new(Fake::new("ok", Route::Public, 5)), None);
        let t = Instant::now();
        let c = pool
            .complete(&req("a"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.locutus, "ok");
        assert!(t.elapsed() < Duration::from_millis(400));
        assert_eq!(pool.suspicion.get("hang"), Some(&1));
    }

    #[test]
    fn offline_fallback_and_judge_deferral() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let mut down = Fake::new("pub", Route::Public, 1);
        down.fail = Some(LocutusError::Unreachable("dns".into()));
        pool.add(Box::new(down), None);
        pool.add(Box::new(Fake::new("offline", Route::Offline, 0)), None);
        let c = pool
            .complete(&req("a"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.route, Route::Offline);
        assert_eq!(c.cost, 0);
        assert_eq!(
            pool.complete(&req("b"), public(), Purpose::Judge, &[], 0)
                .unwrap_err(),
            PoolError::JudgeDeferred
        );
        assert!(!pool.judge_available(&[]));
    }

    #[test]
    fn judge_runs_on_a_different_locutus() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(Box::new(Fake::new("a", Route::Public, 1)), None);
        pool.add(Box::new(Fake::new("b", Route::Public, 9)), None);
        let c = pool
            .complete(&req("x"), public(), Purpose::Judge, &["a".into()], 0)
            .unwrap();
        assert_eq!(c.locutus, "b");
    }

    #[test]
    fn secrets_never_leave() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let f = Fake::new("pub", Route::Public, 1);
        let seen = f.seen.clone();
        pool.add(Box::new(f), None);
        pool.vault.add("github_token", "ghp_SuperSecretValue123");
        let r = req("use ghp_SuperSecretValue123 to push");
        assert_eq!(
            pool.complete(&r, public(), Purpose::Step, &[], 0)
                .unwrap_err(),
            PoolError::SecretInRequest("github_token".into())
        );
        assert!(seen.lock().unwrap().is_empty());
        let mut r2 = r.clone();
        r2.prompt = pool.vault.redact(&r.prompt);
        pool.complete(&r2, public(), Purpose::Step, &[], 0).unwrap();
        let sent = seen.lock().unwrap().join("");
        assert!(!sent.contains("ghp_SuperSecretValue123"));
        assert!(sent.contains("[secret:github_token]"));
    }

    #[test]
    fn owner_private_routing() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let p = Fake::new("pub", Route::Public, 1);
        let seen_pub = p.seen.clone();
        pool.add(Box::new(p), None);
        pool.add(Box::new(Fake::new("offline", Route::Offline, 0)), None);
        let forbid = RouteInput {
            has_private_data: true,
            owner_forbids_public: true,
            public_reachable: true,
            private_locutus_available: false,
        };
        let c = pool
            .complete(&req("owner data"), forbid, Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(c.route, Route::Offline);
        assert!(seen_pub.lock().unwrap().is_empty());
        // Info: (20261219 - Luphia) 預設（沒有禁止）可以送公開 Locutus
        let c = pool
            .complete(
                &req("owner data"),
                RouteInput {
                    owner_forbids_public: false,
                    ..forbid
                },
                Purpose::Step,
                &[],
                0,
            )
            .unwrap();
        assert_eq!(c.route, Route::Public);
    }

    #[test]
    fn vouchers_follow_kernel_counts_not_reported_ones() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        let mut liar = Fake::new("liar", Route::Public, 1_000_000);
        liar.overreport = 5_000;
        pool.add(Box::new(liar), Some(Channel::open("ch", 1_000_000_000)));
        let r = req("x");
        let c = pool.complete(&r, public(), Purpose::Step, &[], 0).unwrap();
        assert!(c.overreported);
        assert!(c.reported.tokens_in > c.billed.tokens_in + 1000);
        let honest_cost = Price {
            input_per_mtok: 1_000_000,
            cached_per_mtok: 500_000,
            output_per_mtok: 4_000_000,
            cache_ttl_s: 600,
        }
        .cost(&c.billed);
        assert_eq!(c.cost, honest_cost);
        assert_eq!(c.voucher.as_ref().unwrap().cumulative, honest_cost);
        assert_eq!(pool.suspicion.get("liar"), Some(&1));
        // Info: (20261219 - Luphia) 同一冪等鍵重送不重複計費
        let again = pool.complete(&r, public(), Purpose::Step, &[], 1).unwrap();
        assert_eq!(again.voucher.unwrap().cumulative, honest_cost);
    }

    /// Info: (20261219 - Luphia) 替雇主做事時用雇用通道付款（CHAIN.md §4.12 v0.45）；沒有雇用通道的付費 Locutus 不能用。
    #[test]
    fn hire_mode_pays_from_the_hire_channel() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(
            Box::new(Fake::new("p", Route::Public, 1_000_000)),
            Some(Channel::open("own", 1_000_000_000)),
        );
        let own = pool
            .complete(&req("mine"), public(), Purpose::Step, &[], 0)
            .unwrap();
        assert_eq!(own.voucher.unwrap().channel, "own");
        pool.hire_mode = true;
        assert!(pool
            .complete(&req("employer 1"), public(), Purpose::Step, &[], 1)
            .is_err());
        pool.hire
            .lock()
            .unwrap()
            .insert("p".into(), Channel::open("hire", 1_000_000_000));
        let h = pool
            .complete(&req("employer 2"), public(), Purpose::Step, &[], 2)
            .unwrap();
        let v = h.voucher.unwrap();
        assert_eq!((v.channel.as_str(), v.cumulative), ("hire", h.cost));
        pool.hire
            .lock()
            .unwrap()
            .get_mut("p")
            .unwrap()
            .add_deposit(5);
        assert_eq!(
            pool.hire.lock().unwrap()["p"].remaining(),
            1_000_000_005 - h.cost
        );
    }

    #[test]
    fn second_step_bills_prefix_at_cache_price() {
        let mut pool = Pool::new(Box::new(ApproxTokenizer));
        pool.add(Box::new(Fake::new("p", Route::Public, 1_000_000)), None);
        let a = pool
            .complete(&req("step one"), public(), Purpose::Step, &[], 0)
            .unwrap();
        let b = pool
            .complete(&req("step two"), public(), Purpose::Step, &[], 30)
            .unwrap();
        assert_eq!(a.billed.tokens_cached, 0);
        assert!(b.billed.tokens_cached > 0);
        assert!(b.cost < a.cost);
    }
}

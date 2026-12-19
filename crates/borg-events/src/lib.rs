//! Info: (20261219 - Luphia)
//! 事件日誌：只能附加、以雜湊鏈串接的型別化事件（PLAN §10.4），以及冪等鍵與意圖事件（PLAN §3.2）。
//!
//! - 每筆事件的雜湊 = SHA-256(前一筆雜湊 ‖ 序號 ‖ 時間 ‖ 任務 ‖ 事件內容的 JSON)。改動任何一筆，之後的雜湊全部對不上。
//! - 跨越邊界的動作先寫 [`EventBody::Intent`] 並落盤，再送出；收到結果寫 [`EventBody::Outcome`]。
//!   續跑時 [`EventLog::pending_intents`] 列出有意圖、沒有結果的動作。
//! - 磁碟格式：一行一筆 JSON（JSONL），每次附加後 `sync_data`。
//! - 大段內容（模型輸入的每一段、模型輸出、工具結果）存在內容定址的 [`blob::BlobStore`]，事件只記雜湊。
//! - [`model::record_request`] 在送出前把輸入寫進日誌並以日誌重建、比對，不符就拒絕送出（PLAN §10.4）。

pub mod blob;
pub mod model;

use borg_types::{sha256_parts, ActionClass, Hash32, MicroNanite};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 事件格式版本；結構改變時遞增（PLAN §10.4）。
pub const EVENT_FORMAT_VERSION: u32 = 1;

/// Info: (20261219 - Luphia) 主人交辦任務的優先級（PLAN §6.1：Kernel 比較繼續、轉向、放棄的價值時，主人交辦的任務以優先級換算價值）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    #[default]
    Normal,
    High,
}

impl Priority {
    pub fn parse(s: &str) -> Option<Priority> {
        Some(match s.trim() {
            "low" | "低" => Priority::Low,
            "normal" | "中" | "" => Priority::Normal,
            "high" | "高" => Priority::High,
            _ => return None,
        })
    }
}

/// Info: (20261219 - Luphia) 任務的結果類型（PLAN §6.1「任務預算與結果類型」）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcome {
    Success,
    /// Info: (20261219 - Luphia) 判斷無法完成（v0.54 任務自檢）
    Abandoned,
    StepsExhausted,
    BudgetExhausted,
    DirectiveStopped,
    SandboxUnavailable,
    ExecutionError,
    Cancelled,
}

/// Info: (20261219 - Luphia)
/// `EventBody` 以 `type` 標記（internally tagged），serde 先把欄位緩衝成 `Content` 再交給欄位，而 `Content`
/// 不支援 `deserialize_i128`：i128 欄位直接解析會失敗（「i128 is not supported」）。2026-12-07 Caloud 的 drone
/// 重啟時讀不回自己寫的 `Survival` 事件而無法啟動。改以 `deserialize_any` 接受 JSON 的整數。
fn de_i128<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i128, D::Error> {
    struct V;
    impl serde::de::Visitor<'_> for V {
        type Value = i128;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an integer")
        }
        fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<i128, E> {
            Ok(v.into())
        }
        fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<i128, E> {
            Ok(v.into())
        }
        fn visit_i128<E: serde::de::Error>(self, v: i128) -> Result<i128, E> {
            Ok(v)
        }
        fn visit_u128<E: serde::de::Error>(self, v: u128) -> Result<i128, E> {
            i128::try_from(v).map_err(E::custom)
        }
        fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<i128, E> {
            if v.fract() == 0.0 && v.abs() < 1e30 {
                Ok(v as i128)
            } else {
                Err(E::custom("not an integer"))
            }
        }
    }
    d.deserialize_any(V)
}

/// Info: (20261219 - Luphia) 事件內容。只記 id 與雜湊，不複製大段原文。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventBody {
    Heartbeat,
    /// Info: (20261219 - Luphia) 任務開始。請求原文在 blob（`request_hash` 即其雜湊）。
    TaskStart {
        request_hash: Hash32,
        #[serde(default)]
        max_steps: u32,
        #[serde(default)]
        budget: MicroNanite,
        /// Info: (20261219 - Luphia) 交辦者：owner、employer、user…
        #[serde(default)]
        from: String,
        #[serde(default, skip_serializing_if = "is_normal")]
        priority: Priority,
    },
    Step {
        n: u32,
    },
    /// Info: (20261219 - Luphia) 送進模型的請求。每段內容以雜湊指向 blob 儲存，完整輸入可由日誌重建（PLAN §10.4 的不變式）。
    ModelRequest {
        input_hash: Hash32,
        model: String,
        locutus: Option<String>,
        sections: Vec<SectionRef>,
    },
    /// Info: (20261219 - Luphia) 模型的回覆（重播時以它取代真正的模型）。
    ModelReply {
        input_hash: Hash32,
        output: Hash32,
        locutus: Option<String>,
        /// Info: (20261219 - Luphia) Locutus 對回覆的簽章（M1 開發模式為空）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    /// Info: (20261219 - Luphia) 工具或指令的執行結果（`ExecReport` 的 JSON 存在 blob）。
    ToolResult {
        step: u32,
        key: Hash32,
        report: Hash32,
    },
    /// Info: (20261219 - Luphia) 一步的觀察（動作的結果，給下一步的模型看）；內容在 blob。
    Observation {
        step: u32,
        content: Hash32,
    },
    /// Info: (20261219 - Luphia) 交辦者補充的指示；內容在 blob。
    Steer {
        content: Hash32,
    },
    /// Info: (20261219 - Luphia) Kernel 能力修改檔案前的快照（PLAN §10.4）；`before` 為 None 表示原本不存在。
    Snapshot {
        path: String,
        before: Option<Hash32>,
    },
    /// Info: (20261219 - Luphia) 指令狀態改變：讀到新版本、無效或撤銷（PLAN §10.5）。
    DirectiveState {
        kind: String,
        valid: bool,
        version: Option<u32>,
        reason: String,
    },
    /// Info: (20261219 - Luphia) 事件日誌錨定到鏈上（PLAN §10.4）。
    Anchor {
        head: Hash32,
        events: u64,
        block: u64,
    },
    /// Info: (20261219 - Luphia) 注入的外部內容（網頁、Hive 訊息、委託內容…），標記來源，一律視為不可信。
    External {
        source: String,
        content: Hash32,
    },
    /// Info: (20261219 - Luphia)
    /// 交叉比對（LOCUTUS §6）：同一個請求（`input_hash`）另送 `other`，輸出是否和 `locutus` 相同。
    /// 不一致時，這個請求（可由日誌重建）連同兩份回覆是送稽核的證據。
    CrossCheck {
        input_hash: Hash32,
        locutus: String,
        other: String,
        agreed: bool,
    },
    /// Info: (20261219 - Luphia) Locutus 推論的計費紀錄。
    Infer {
        locutus: String,
        tokens_in: u64,
        tokens_cached: u64,
        tokens_out: u64,
        cost: MicroNanite,
    },
    DirectiveCheck {
        action_hash: Hash32,
        verdict: String,
        rule: Option<String>,
    },
    /// Info: (20261219 - Luphia) 跨越邊界的動作送出前的意圖。
    Intent {
        key: Hash32,
        class: ActionClass,
        action_hash: Hash32,
    },
    /// Info: (20261219 - Luphia) 意圖的結果。
    Outcome {
        key: Hash32,
        ok: bool,
        detail: String,
    },
    /// Info: (20261219 - Luphia) 續跑時無法確認是否已送達、又不支援冪等鍵的動作，等主人或雇主確認。
    NeedsConfirmation {
        key: Hash32,
    },
    Failure {
        step: u32,
        reason: String,
    },
    /// Info: (20261219 - Luphia) 失敗管線的歸因結果；`earliest_step` 是最早的錯誤步驟（PLAN §9.7.1 第 7 步）。
    Attribution {
        layer: String,
        earliest_step: Option<u32>,
    },
    /// Info: (20261219 - Luphia) 任務自檢的規則訊號或決定（PLAN §6.1）。
    SelfCheck {
        signal: String,
        decision: Option<String>,
    },
    /// Info: (20261219 - Luphia) 任務開始時 Kernel 以規則選定的 playbook（PLAN §6.3）；內容在 blob，續跑與重播都用同一份。
    Playbook {
        id: String,
        content: Hash32,
    },
    /// Info: (20261219 - Luphia) 進度評估與 Kernel 的決定（PLAN §6.1）：評估的原文在 blob，`choice` 是 Kernel 比較價值後的選擇。
    Assessment {
        step: u32,
        report: Hash32,
        p_continue: f64,
        choice: String,
    },
    /// Info: (20261219 - Luphia) 任務工作目錄在第 `step` 步之前的內容（每個檔案的路徑與 blob 雜湊，JSON 存在 blob）；與前一個不同時才記。
    Checkpoint {
        step: u32,
        manifest: Hash32,
    },
    /// Info: (20261219 - Luphia)
    /// 從最早的錯誤步驟重跑（PLAN §6.1、§9.7.1 第 7 步）：工作目錄回到 `to_step` 之前的檢查點，
    /// `to_step` 之後的步驟不再放進上下文（仍計入步數）。
    Rewind {
        to_step: u32,
        reason: String,
    },
    /// Info: (20261219 - Luphia) 這一步派出 fresh 子任務 `child`（PLAN §6.1；只有一層）。
    Delegated {
        child: String,
    },
    /// Info: (20261219 - Luphia)
    /// 子任務結束：消毒後注入父任務的摘要（blob）、狀態與花費（計入父任務）。父任務之後的上下文
    /// 視為含不可信內容。
    DelegateResult {
        child: String,
        status: String,
        summary: Hash32,
        spent: MicroNanite,
    },
    /// Info: (20261219 - Luphia) 任務開始時放進上下文的經驗條目（PLAN §9；段落原文在 blob，每一步相同）。
    ExperienceUsed {
        ids: Vec<String>,
        content: Hash32,
    },
    /// Info: (20261219 - Luphia) 任務結束時萃取的經驗草稿（試用）。
    ExperienceDraft {
        id: String,
    },
    /// Info: (20261219 - Luphia)
    /// 正式的經驗依強度路由（PLAN §9「教訓結構化」）：`route` 是 `tool:<名稱>`、`playbook:<id>`、
    /// `directive`、`knowledge`…；機制類寫成 `mind/proposals/` 的提案。
    LessonRouted {
        id: String,
        route: String,
    },
    /// Info: (20261219 - Luphia)
    /// 認知循環的一個階段（PLAN §6）：理解目的、思考策略、判斷可行性、指令檢驗、計畫、反思、創新；
    /// `report` 是模型的回覆或 Kernel 的決定（blob）。
    Stage {
        name: String,
        report: Hash32,
    },
    /// Info: (20261219 - Luphia) 學習議程的一次練習（PLAN §9.1）：任務成功而且題目的檢查指令通過才算 `passed`。
    Practice {
        ability: String,
        exercise: String,
        passed: bool,
    },
    /// Info: (20261219 - Luphia)
    /// 與某個對象的一次往來（PLAN §6.5；只有交易一個角色）：`outcome` 是 `success`、`failure`、`bad_faith`
    /// 或 `suspect`；`amount` 是這筆的金額、`paid` 是對方實際付給自己的（micro-nanite）。
    Interaction {
        peer: String,
        outcome: String,
        amount: MicroNanite,
        paid: MicroNanite,
    },
    /// Info: (20261219 - Luphia)
    /// 生存監視器（PLAN §5.3）：等級、續航、理由、冬眠與當時的餘額（micro-nanite）與期數。等級、冬眠或期數
    /// 改變時記一筆；紅色就是 `survival_alert`。
    Survival {
        level: String,
        runway_days: f64,
        reasons: Vec<String>,
        hibernate: bool,
        #[serde(deserialize_with = "de_i128")]
        balance: i128,
        epoch: u64,
        /// Info: (20261219 - Luphia) 主人累計的撥款與提領（micro-nanite）：淨變化扣掉這些才是 drone 自己的盈虧。
        #[serde(default, deserialize_with = "de_i128")]
        funded: i128,
        #[serde(default, deserialize_with = "de_i128")]
        withdrawn: i128,
    },
    /// Info: (20261219 - Luphia)
    /// 財務反思（PLAN §7.4）：睡眠時由 Kernel 對帳。`report` 是報告全文（blob）；`net` 是當時的餘額 − 負債，
    /// `funded`、`withdrawn` 是主人累計的撥款與提領（下一次反思的起點）；`own_net` 是這段期間扣掉主人撥款
    /// 與提領後自己的盈虧，`spent` 是推論花費；`tighten`：自己的盈虧為負而且有主動花費，下一天的主動額度減半。
    Finance {
        report: Hash32,
        epoch: u64,
        #[serde(deserialize_with = "de_i128")]
        net: i128,
        #[serde(deserialize_with = "de_i128")]
        funded: i128,
        #[serde(deserialize_with = "de_i128")]
        withdrawn: i128,
        #[serde(deserialize_with = "de_i128")]
        own_net: i128,
        spent: MicroNanite,
        tighten: bool,
    },
    /// Info: (20261219 - Luphia) 通過貢獻條件與前沿檢查、放進 `state/outbox/` 的訓練資料單元（PLAN §9.6.2）。
    Contribution {
        unit: String,
        kind: String,
        template: String,
    },
    /// Info: (20261219 - Luphia) 按天雇用（PLAN §7.6；CHAIN.md §4.12）：`accepting`、`declined`、`active`、`report`（每日工作報告）、`ended`。
    Hire {
        id: u64,
        action: String,
        detail: String,
    },
    /// Info: (20261219 - Luphia)
    /// 委託（PLAN §7.6；CHAIN.md §4.1）：承接方 `declined`、`accepting`、`working`（工作任務）、`delivering`、
    /// `failed`、`disputing`、`conceded`；委託方 `posting`、`posted`、`received`、`approving`、`rejecting`；
    /// 雙方 `closed`（`detail` 是結果）。`id` 在發布前是 0。
    Commission {
        id: u64,
        action: String,
        detail: String,
    },
    /// Info: (20261219 - Luphia)
    /// 陪審（PLAN §9.6.4；CHAIN.md §4.10）：`assigned`（開了陪審任務）、`recused`（迴避，`detail` 是原因）、
    /// `verdict`（結論，`detail` 是選項、`findings` 是結論檔）、`closed`（結案，`detail` 是自己的票與最終結論）。
    Jury {
        case: u64,
        action: String,
        detail: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        findings: Option<Hash32>,
    },
    /// Info: (20261219 - Luphia) 經過修正閘門的基因組修改（PLAN §9.7.8）：修改前（沒有是 None）、後的內容與判斷指標的範圍。
    GenomeChange {
        id: String,
        path: String,
        before: Option<Hash32>,
        after: Hash32,
        scope: String,
        reason: String,
    },
    /// Info: (20261219 - Luphia) 修改後的判斷：`kept` 或 `reverted`（指標變差，退回修改前）。
    GenomeReview {
        id: String,
        verdict: String,
        detail: String,
    },
    /// Info: (20261219 - Luphia) 決策紀錄（PLAN §6.4）：由 Kernel 從日誌推導的表格（blob）與列數；委託交付時附上 `content`。
    DecisionLog {
        content: Hash32,
        rows: u32,
    },
    /// Info: (20261219 - Luphia) 同類錯誤 30 天內出現在 3 個任務：自動升級為修改建議（PLAN §9「自動升級」）；`events` 是證據。
    Escalated {
        key: String,
        route: String,
        events: Vec<u64>,
    },
    /// Info: (20261219 - Luphia)
    /// 睡眠反思（PLAN §9 ⓪）：成長報告（blob）與三張清單的數量；引用的事件不存在或不屬於當天任務
    /// 的項目不採用（`bad_citations`）。
    Sleep {
        report: Hash32,
        adopted: u32,
        rejected: u32,
        todo: u32,
        bad_citations: u32,
    },
    TaskEnd {
        outcome: TaskOutcome,
    },
}

fn is_normal(p: &Priority) -> bool {
    *p == Priority::Normal
}

/// Info: (20261219 - Luphia) 請求中一段內容的參照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SectionRef {
    pub name: String,
    pub private: bool,
    pub blob: Hash32,
}

/// Info: (20261219 - Luphia) 一筆事件。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub v: u32,
    pub seq: u64,
    /// Info: (20261219 - Luphia) Unix 秒；由呼叫者提供，日誌本身不讀時鐘，方便測試與重播。
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    pub prev: Hash32,
    pub hash: Hash32,
    pub body: EventBody,
}

impl Event {
    fn compute_hash(
        prev: &Hash32,
        seq: u64,
        ts: u64,
        task: Option<&str>,
        body: &EventBody,
    ) -> Hash32 {
        let body_json = serde_json::to_vec(body).expect("EventBody serializes");
        sha256_parts(&[
            &prev.0,
            &seq.to_le_bytes(),
            &ts.to_le_bytes(),
            task.unwrap_or("").as_bytes(),
            &body_json,
        ])
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LogError {
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("line {line}: invalid event: {msg}")]
    Parse { line: usize, msg: String },
    #[error("event {seq}: hash chain broken ({what})")]
    Chain { seq: u64, what: &'static str },
    #[error("event format version {0} is newer than this build ({EVENT_FORMAT_VERSION})")]
    Version(u32),
}

/// Info: (20261219 - Luphia) 冪等鍵 = H(任務, 步驟, 正規化後的動作)（PLAN §3.2）。
pub fn idempotency_key(task: &str, step: u32, action_hash: &Hash32) -> Hash32 {
    sha256_parts(&[
        b"borg-idem-v1",
        task.as_bytes(),
        &step.to_le_bytes(),
        &action_hash.0,
    ])
}

/// Info: (20261219 - Luphia) 事件日誌。可以只在記憶體中（測試），或附加到一個 JSONL 檔。
pub struct EventLog {
    events: Vec<Event>,
    file: Option<File>,
    path: Option<PathBuf>,
}

impl EventLog {
    pub fn in_memory() -> EventLog {
        EventLog {
            events: Vec::new(),
            file: None,
            path: None,
        }
    }

    /// Info: (20261219 - Luphia) 開啟（不存在就建立）並驗證整條雜湊鏈。
    pub fn open(path: impl AsRef<Path>) -> Result<EventLog, LogError> {
        let path = path.as_ref().to_path_buf();
        let mut events = Vec::new();
        if path.exists() {
            let reader = BufReader::new(File::open(&path)?);
            for (i, line) in reader.lines().enumerate() {
                let line = line?;
                if line.trim().is_empty() {
                    continue;
                }
                let ev: Event = serde_json::from_str(&line).map_err(|e| LogError::Parse {
                    line: i + 1,
                    msg: e.to_string(),
                })?;
                events.push(ev);
            }
        }
        verify_chain(&events)?;
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        Ok(EventLog {
            events,
            file: Some(file),
            path: Some(path),
        })
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn len(&self) -> usize {
        self.events.len()
    }

    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    pub fn head(&self) -> Hash32 {
        self.events.last().map(|e| e.hash).unwrap_or(Hash32::ZERO)
    }

    /// Info: (20261219 - Luphia) 附加一筆事件；有檔案時寫入並 `sync_data` 後才回傳。
    pub fn append(
        &mut self,
        ts: u64,
        task: Option<&str>,
        body: EventBody,
    ) -> Result<&Event, LogError> {
        let seq = self.events.len() as u64;
        let prev = self.head();
        let hash = Event::compute_hash(&prev, seq, ts, task, &body);
        let ev = Event {
            v: EVENT_FORMAT_VERSION,
            seq,
            ts,
            task: task.map(str::to_owned),
            prev,
            hash,
            body,
        };
        if let Some(f) = self.file.as_mut() {
            let mut line = serde_json::to_vec(&ev).expect("Event serializes");
            line.push(b'\n');
            f.write_all(&line)?;
            f.sync_data()?;
        }
        self.events.push(ev);
        Ok(self.events.last().expect("just pushed"))
    }

    /// Info: (20261219 - Luphia) 某個冪等鍵已經有結果時回傳它（續跑時同一個鍵只採用第一次的結果）。
    pub fn outcome_of(&self, key: &Hash32) -> Option<(bool, &str)> {
        self.events.iter().find_map(|e| match &e.body {
            EventBody::Outcome { key: k, ok, detail } if k == key => Some((*ok, detail.as_str())),
            _ => None,
        })
    }

    pub fn has_intent(&self, key: &Hash32) -> bool {
        self.events
            .iter()
            .any(|e| matches!(&e.body, EventBody::Intent { key: k, .. } if k == key))
    }

    /// Info: (20261219 - Luphia) 有意圖、沒有結果、也還沒標為待確認的動作（續跑時要處理的）。
    pub fn pending_intents(&self) -> Vec<&Event> {
        let mut closed: HashSet<Hash32> = HashSet::new();
        for e in &self.events {
            match &e.body {
                EventBody::Outcome { key, .. } | EventBody::NeedsConfirmation { key } => {
                    closed.insert(*key);
                }
                _ => {}
            }
        }
        self.events
            .iter()
            .filter(|e| matches!(&e.body, EventBody::Intent { key, .. } if !closed.contains(key)))
            .collect()
    }

    /// Info: (20261219 - Luphia) 某個任務目前的推論花費總和。
    pub fn infer_cost(&self, task: &str) -> MicroNanite {
        self.events
            .iter()
            .filter(|e| e.task.as_deref() == Some(task))
            .map(|e| match &e.body {
                EventBody::Infer { cost, .. } => *cost,
                _ => 0,
            })
            .sum()
    }

    /// Info: (20261219 - Luphia) 依任務統計事件數（成長報告與測試用）。
    pub fn count_by_task(&self) -> HashMap<String, usize> {
        let mut m = HashMap::new();
        for e in &self.events {
            if let Some(t) = &e.task {
                *m.entry(t.clone()).or_insert(0) += 1;
            }
        }
        m
    }
}

/// Info: (20261219 - Luphia) 驗證一串事件的版本、序號與雜湊鏈。
pub fn verify_chain(events: &[Event]) -> Result<(), LogError> {
    let mut prev = Hash32::ZERO;
    for (i, e) in events.iter().enumerate() {
        if e.v > EVENT_FORMAT_VERSION {
            return Err(LogError::Version(e.v));
        }
        if e.seq != i as u64 {
            return Err(LogError::Chain {
                seq: e.seq,
                what: "sequence",
            });
        }
        if e.prev != prev {
            return Err(LogError::Chain {
                seq: e.seq,
                what: "prev",
            });
        }
        let h = Event::compute_hash(&e.prev, e.seq, e.ts, e.task.as_deref(), &e.body);
        if h != e.hash {
            return Err(LogError::Chain {
                seq: e.seq,
                what: "hash",
            });
        }
        prev = e.hash;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_types::sha256;

    fn tmp(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("borg-events-{}-{}.jsonl", name, std::process::id()));
        let _ = std::fs::remove_file(&p);
        p
    }

    #[test]
    fn chain_survives_reopen() {
        let p = tmp("reopen");
        {
            let mut log = EventLog::open(&p).unwrap();
            log.append(1, None, EventBody::Heartbeat).unwrap();
            log.append(2, Some("t1"), EventBody::Step { n: 1 }).unwrap();
        }
        let mut log = EventLog::open(&p).unwrap();
        assert_eq!(log.len(), 2);
        log.append(3, Some("t1"), EventBody::Step { n: 2 }).unwrap();
        drop(log);
        assert_eq!(EventLog::open(&p).unwrap().len(), 3);
        std::fs::remove_file(&p).unwrap();
    }

    /// Info: (20261219 - Luphia) i128 欄位在 `type` 標記的事件裡要讀得回來（2026-12-07：drone 重啟時讀不回 `Survival` 而無法啟動）。
    #[test]
    fn events_with_i128_fields_survive_reopen() {
        let p = tmp("i128");
        {
            let mut log = EventLog::open(&p).unwrap();
            log.append(
                1,
                None,
                EventBody::Survival {
                    level: "green".into(),
                    runway_days: 30.0,
                    reasons: vec![],
                    hibernate: false,
                    balance: -200_000_000,
                    epoch: 3,
                    funded: 200_000_000,
                    withdrawn: 0,
                },
            )
            .unwrap();
            log.append(
                2,
                None,
                EventBody::Finance {
                    report: crate::Hash32([0; 32]),
                    epoch: 3,
                    net: 1 << 70,
                    funded: 5,
                    withdrawn: 0,
                    own_net: -5,
                    spent: 7,
                    tighten: false,
                },
            )
            .unwrap();
        }
        let log = EventLog::open(&p).unwrap();
        assert_eq!(log.len(), 2);
        assert!(matches!(
            &log.events()[0].body,
            EventBody::Survival {
                balance: -200_000_000,
                funded: 200_000_000,
                ..
            }
        ));
    }

    #[test]
    fn tampering_is_detected() {
        let p = tmp("tamper");
        {
            let mut log = EventLog::open(&p).unwrap();
            log.append(
                1,
                Some("t"),
                EventBody::Failure {
                    step: 1,
                    reason: "a".into(),
                },
            )
            .unwrap();
            log.append(2, Some("t"), EventBody::Step { n: 2 }).unwrap();
        }
        let text = std::fs::read_to_string(&p)
            .unwrap()
            .replace("\"a\"", "\"b\"");
        std::fs::write(&p, text).unwrap();
        match EventLog::open(&p) {
            Err(LogError::Chain {
                seq: 0,
                what: "hash",
            }) => {}
            other => panic!("expected chain error, got {:?}", other.err()),
        }
        std::fs::remove_file(&p).unwrap();
    }

    #[test]
    fn deleting_an_event_is_detected() {
        let mut log = EventLog::in_memory();
        for n in 0..3 {
            log.append(n, None, EventBody::Step { n: n as u32 })
                .unwrap();
        }
        let mut evs = log.events().to_vec();
        evs.remove(1);
        assert!(verify_chain(&evs).is_err());
    }

    #[test]
    fn pending_intents_are_found_after_crash() {
        let mut log = EventLog::in_memory();
        let k1 = idempotency_key("t", 1, &sha256(b"pay 5"));
        let k2 = idempotency_key("t", 2, &sha256(b"post"));
        log.append(
            1,
            Some("t"),
            EventBody::Intent {
                key: k1,
                class: ActionClass::Transfer,
                action_hash: sha256(b"pay 5"),
            },
        )
        .unwrap();
        log.append(
            2,
            Some("t"),
            EventBody::Outcome {
                key: k1,
                ok: true,
                detail: "tx 0xabc".into(),
            },
        )
        .unwrap();
        log.append(
            3,
            Some("t"),
            EventBody::Intent {
                key: k2,
                class: ActionClass::SendOut,
                action_hash: sha256(b"post"),
            },
        )
        .unwrap();
        // Info: (20261219 - Luphia) 在這裡當機：k2 沒有結果
        let pending = log.pending_intents();
        assert_eq!(pending.len(), 1);
        assert!(matches!(&pending[0].body, EventBody::Intent { key, .. } if *key == k2));
        assert_eq!(log.outcome_of(&k1), Some((true, "tx 0xabc")));
        log.append(4, Some("t"), EventBody::NeedsConfirmation { key: k2 })
            .unwrap();
        assert!(log.pending_intents().is_empty());
    }

    #[test]
    fn idempotency_key_depends_on_task_step_and_action() {
        let a = sha256(b"a");
        assert_eq!(idempotency_key("t", 1, &a), idempotency_key("t", 1, &a));
        assert_ne!(idempotency_key("t", 1, &a), idempotency_key("t", 2, &a));
        assert_ne!(idempotency_key("t", 1, &a), idempotency_key("u", 1, &a));
        assert_ne!(
            idempotency_key("t", 1, &a),
            idempotency_key("t", 1, &sha256(b"b"))
        );
    }

    #[test]
    fn infer_cost_sums_per_task() {
        let mut log = EventLog::in_memory();
        for (t, c) in [("a", 5), ("b", 7), ("a", 3)] {
            log.append(
                0,
                Some(t),
                EventBody::Infer {
                    locutus: "L".into(),
                    tokens_in: 1,
                    tokens_cached: 0,
                    tokens_out: 1,
                    cost: c,
                },
            )
            .unwrap();
        }
        assert_eq!(log.infer_cost("a"), 8);
        assert_eq!(log.count_by_task()["b"], 1);
    }
}

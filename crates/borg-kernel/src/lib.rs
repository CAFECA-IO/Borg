//! Kernel（PLAN §2、§3、§6、§10）：任務迴圈、心跳與錨定、無指令停擺、續跑、重播。
//!
//! 每一步：組輸入（只依日誌推導的任務狀態）→ 遮蔽 secret → 寫進日誌並驗證可重建 → Locutus →
//! 記錄回覆與計費 → 解析行動 → 唯一的行動管線（指令檢驗、裁決、意圖、執行、結果）→ 記錄觀察 → 規則自檢。
//!
//! [`Kernel`] 本身是同步的、以參數傳入時間，方便測試與重播；常駐程式的工作執行緒在 [`daemon`]。

pub mod daemon;
pub mod providers;
pub mod task;

use borg_chain::{Chain, DirectiveKind, Tx, TxKind};
use borg_directive::{Context, Directive, Effect, Engine, Issuer};
use borg_events::blob::BlobStore;
use borg_events::model::{self, reconstruct, record_reply, record_request, InputSection};
use borg_events::{idempotency_key, EventBody, EventLog, LogError, TaskOutcome};
use borg_exec::{
    plan_run, CancelToken, ExecResult, Pipeline, Provider, RunPlan, RunSpec, Situation,
};
use borg_llm::pool::{LlmRequest, Pool, Purpose};
use borg_llm::RouteInput;
use borg_mind::{action_schema, ModelAction, Monitor, MonitorConfig, StepObservation};
use borg_organs::{sense_self, BodyState, Executor};
use borg_types::{sha256, Action, ActionClass, Hash32, MicroNanite};
use providers::{redact, to_prompt, ExecProvider, FsProvider, PoolJudge};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use task::{truncate, TaskState, ERROR_PREFIX};

#[derive(Clone, Debug)]
pub struct KernelConfig {
    pub drone_id: String,
    /// `events.jsonl` 與 `blobs/`。
    pub state_dir: PathBuf,
    /// 每個任務的工作目錄：`<work_root>/<task>`。
    pub work_root: PathBuf,
    /// 基因組（`mind/`、`memory/`、`knowledge/`）。
    pub genome_dir: PathBuf,
    pub model: String,
    pub default_max_steps: u32,
    pub default_budget: MicroNanite,
    pub max_tokens: u32,
    pub step_timeout: Duration,
    /// 每幾次心跳錨定一次（PLAN §10.4：12 次，約 6 小時）。
    pub anchor_every: u64,
    /// 主人指令禁止把主人資料送公開 Locutus。
    pub owner_forbids_public: bool,
    /// 完成前驗證：寫入之後沒讀出結果就 `done` 時提醒一次（預設開啟）。
    pub verify_before_done: bool,
    /// 完成時的獨立審查：另一個 Locutus 對照要求與實際結果判斷是否完成（預設開啟；沒有其他 Locutus 時略過）。
    pub review_done: bool,
}

impl KernelConfig {
    pub fn new(drone_id: impl Into<String>, root: &Path) -> KernelConfig {
        KernelConfig {
            drone_id: drone_id.into(),
            state_dir: root.join("state"),
            work_root: root.join("work"),
            genome_dir: root.join("drone"),
            model: "drone-lm".into(),
            default_max_steps: 30,
            default_budget: 0,
            max_tokens: 1024,
            step_timeout: Duration::from_secs(600),
            anchor_every: 12,
            owner_forbids_public: false,
            verify_before_done: true,
            review_done: true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("no valid platform directive: {0}")]
    Standstill(String),
    #[error(transparent)]
    Log(#[from] LogError),
    #[error(transparent)]
    Model(#[from] model::ModelLogError),
    #[error(transparent)]
    Task(#[from] task::TaskError),
    #[error(transparent)]
    Exec(#[from] borg_exec::ExecError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}

/// 一步的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepResult {
    Continue,
    Finished(TaskOutcome),
    /// 暫時無法前進（Locutus 都連不上、裁決延後），稍後重試。
    Waiting(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub drone_id: String,
    pub state: String,
    pub standstill_reason: Option<String>,
    pub platform_directive: Option<u32>,
    pub owner_directive: Option<u32>,
    pub heartbeats: u64,
    pub chain_height: u64,
    pub balance: MicroNanite,
    pub body: BodyState,
    pub locutus: Vec<String>,
    pub executor: String,
    pub active_tasks: Vec<String>,
    pub events: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskView {
    pub id: String,
    pub request: String,
    pub from: String,
    pub steps: usize,
    pub max_steps: u32,
    pub spent: MicroNanite,
    pub budget: MicroNanite,
    pub outcome: Option<TaskOutcome>,
    pub last_action: Option<String>,
    pub last_observation: Option<String>,
    pub signals: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ReplayStep {
    pub step: u32,
    pub input_reproduced: bool,
    pub action: String,
    pub verdicts_recorded: Vec<String>,
    pub verdicts_now: Vec<String>,
    pub observation: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ReplayReport {
    pub task: String,
    pub steps: Vec<ReplayStep>,
    /// 第一個無法以日誌重現輸入的步驟。
    pub first_divergence: Option<u32>,
}

const FORMAT: &str = "每一步只輸出一個 JSON 物件（行動格式）：\n\
- {\"action\":\"think\",\"text\":…}：整理想法\n\
- {\"action\":\"run\",\"argv\":[\"head\",\"-n\",\"5\",\"README.md\"]}：執行單一指令，每個參數一個元素，不經過 shell（工作目錄是任務目錄）\n\
- {\"action\":\"run\",\"shell\":\"ls logs/*.log | sort > list.txt\"}：需要管線、重導向、萬用字元、迴圈或多個指令時用 shell\n\
- {\"action\":\"write\",\"path\":…,\"content\":…}：寫檔\n\
- {\"action\":\"recall\",\"query\":…}：查記憶與知識\n\
- {\"action\":\"done\",\"summary\":…}：完成，附上結果摘要\n\
（look、ask_remote、delegate 在這個版本還不能用）\n\
每個動作都會先經過指令檢驗；被禁止或被裁決者拒絕時，換別的做法或判斷無法完成。\n\
做法：改檔案前先讀出完整內容（write 會整個覆蓋）；宣告完成前先檢查結果（例如讀出產生的檔案），不要憑推測回報。\n\
Python：`python3 -c` 只適合用分號串起的簡單敘述；有 for、with、if、def 等區塊時，先 write 一個 .py 檔再執行。\n\
語言：所有文字（思考、摘要、寫出的中文內容）一律使用繁體中文（台灣用語），不使用簡體字。";

/// 執行環境的說明：模型預設以 GNU/Linux 的指令思考，在 macOS 上常用到 BSD 版沒有的選項。
fn environment_text() -> String {
    match std::env::consts::OS {
        "macos" => "執行環境：macOS（BSD 版指令，不是 GNU）。注意：`sed -i` 要寫成 `sed -i '' …`；`find` 沒有 `-printf`；\
`du` 沒有 `-b`（用 `wc -c` 或 `stat -f %z` 取得大小）；沒有 `rename`；可以用 python3。"
            .into(),
        "linux" => "執行環境：Linux（GNU 版指令）；可以用 python3。".into(),
        os => format!("執行環境：{os}。"),
    }
}

pub struct Kernel {
    pub cfg: KernelConfig,
    log: EventLog,
    blobs: BlobStore,
    chain: Box<dyn Chain>,
    pool: Pool,
    exec: Box<dyn Executor>,
    engine: Option<Engine>,
    platform: Option<(u32, Directive)>,
    owner: Option<(u32, Directive)>,
    standstill: Option<String>,
    heartbeats: u64,
    paused: bool,
    cancels: Cancels,
}

/// 任務的取消訊號，與常駐程式的 RPC 執行緒共用（工作執行緒忙著執行指令時也能取消）。
pub type Cancels = std::sync::Arc<std::sync::Mutex<HashMap<String, CancelToken>>>;

fn directive_text(d: &Directive) -> String {
    d.articles
        .iter()
        .map(|a| {
            let e = match a.effect {
                Effect::Forbid => "禁止",
                Effect::Judge => "須裁決",
                Effect::Allow => "允許",
            };
            format!("- [{}]（{e}）{}", a.id, a.text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Kernel {
    pub fn open(
        cfg: KernelConfig,
        chain: Box<dyn Chain>,
        pool: Pool,
        exec: Box<dyn Executor>,
    ) -> Result<Kernel, KernelError> {
        std::fs::create_dir_all(&cfg.state_dir)?;
        std::fs::create_dir_all(&cfg.work_root)?;
        let log = EventLog::open(cfg.state_dir.join("events.jsonl"))?;
        let blobs = BlobStore::open(cfg.state_dir.join("blobs"))?;
        Ok(Self::with_parts(cfg, log, blobs, chain, pool, exec))
    }

    /// 以記憶體中的日誌建立（測試用）。
    pub fn with_parts(
        cfg: KernelConfig,
        log: EventLog,
        blobs: BlobStore,
        chain: Box<dyn Chain>,
        pool: Pool,
        exec: Box<dyn Executor>,
    ) -> Kernel {
        Kernel {
            cfg,
            log,
            blobs,
            chain,
            pool,
            exec,
            engine: None,
            platform: None,
            owner: None,
            standstill: Some("directives not loaded yet".into()),
            heartbeats: 0,
            paused: false,
            cancels: Cancels::default(),
        }
    }

    pub fn cancels(&self) -> Cancels {
        self.cancels.clone()
    }

    pub fn log(&self) -> &EventLog {
        &self.log
    }

    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    pub fn chain_mut(&mut self) -> &mut dyn Chain {
        self.chain.as_mut()
    }

    pub fn standstill(&self) -> Option<&str> {
        self.standstill.as_deref()
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    // ---------- 指令 ----------

    /// 從鏈上讀取兩份指令（PLAN §10.5）。沒有有效的平台指令就進入停擺；主人指令無效時只依平台指令運行。
    pub fn refresh_directives(&mut self, now: u64) -> Result<bool, KernelError> {
        let rec = self.chain.directive(DirectiveKind::Platform, None);
        let platform = match rec {
            None => Err("no platform directive on chain".to_owned()),
            Some(r) => match Directive::from_toml(&r.text) {
                Ok(d) if d.meta.kind == Issuer::Platform => Ok((r.version, d)),
                Ok(_) => Err("platform slot holds a non-platform directive".into()),
                Err(e) => Err(format!("invalid platform directive v{}: {e}", r.version)),
            },
        };
        let (pv, pd) = match platform {
            Ok(x) => x,
            Err(why) => {
                if self.standstill.as_deref() != Some(why.as_str()) {
                    self.log.append(
                        now,
                        None,
                        EventBody::DirectiveState {
                            kind: "platform".into(),
                            valid: false,
                            version: None,
                            reason: why.clone(),
                        },
                    )?;
                }
                self.engine = None;
                self.platform = None;
                self.standstill = Some(why);
                return Ok(false);
            }
        };
        let owner = match self
            .chain
            .directive(DirectiveKind::Owner, Some(&self.cfg.drone_id))
        {
            None => None,
            Some(r) => match Directive::from_toml(&r.text) {
                Ok(d) if d.meta.kind == Issuer::Owner => Some((r.version, d)),
                other => {
                    let why = match other {
                        Err(e) => e.to_string(),
                        Ok(_) => "owner slot holds a non-owner directive".into(),
                    };
                    if self.owner.as_ref().map(|o| o.0) != Some(u32::MAX) {
                        self.log.append(
                            now,
                            None,
                            EventBody::DirectiveState {
                                kind: "owner".into(),
                                valid: false,
                                version: Some(r.version),
                                reason: why,
                            },
                        )?;
                    }
                    None
                }
            },
        };
        let changed = self.platform.as_ref().map(|p| p.0) != Some(pv)
            || self.owner.as_ref().map(|o| o.0) != owner.as_ref().map(|o| o.0);
        if changed || self.standstill.is_some() {
            self.log.append(
                now,
                None,
                EventBody::DirectiveState {
                    kind: "platform".into(),
                    valid: true,
                    version: Some(pv),
                    reason: match &owner {
                        Some((ov, _)) => format!("owner directive v{ov}"),
                        None => "no owner directive".into(),
                    },
                },
            )?;
        }
        let engine = Engine::new(pd.clone(), owner.as_ref().map(|o| o.1.clone()))
            .map_err(|e| KernelError::Invalid(e.to_string()))?;
        self.engine = Some(engine);
        self.platform = Some((pv, pd));
        self.owner = owner;
        self.standstill = None;
        Ok(true)
    }

    // ---------- 心跳 ----------

    /// 心跳：停擺時只重新讀取指令（心跳停止）；每 `anchor_every` 次把日誌雜湊錨定到鏈上。
    pub fn heartbeat(&mut self, now: u64) -> Result<(), KernelError> {
        self.refresh_directives(now)?;
        if self.standstill.is_some() || self.paused {
            return Ok(());
        }
        self.log.append(now, None, EventBody::Heartbeat)?;
        self.heartbeats += 1;
        if self.heartbeats % self.cfg.anchor_every.max(1) == 0 {
            let head = self.log.head();
            let events = self.log.len() as u64;
            let r = self
                .chain
                .submit(
                    Tx {
                        from: self.cfg.drone_id.clone(),
                        idem_key: head,
                        kind: TxKind::Anchor { head, events },
                    },
                    now,
                )
                .map_err(|e| KernelError::Invalid(e.to_string()))?;
            if r.ok {
                self.log.append(
                    now,
                    None,
                    EventBody::Anchor {
                        head,
                        events,
                        block: r.block,
                    },
                )?;
            }
        }
        Ok(())
    }

    // ---------- 任務 ----------

    pub fn create_task(
        &mut self,
        now: u64,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<MicroNanite>,
    ) -> Result<String, KernelError> {
        if let Some(why) = &self.standstill {
            return Err(KernelError::Standstill(why.clone()));
        }
        if request.trim().is_empty() {
            return Err(KernelError::Invalid("empty request".into()));
        }
        let n = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(e.body, EventBody::TaskStart { .. }))
            .count()
            + 1;
        let id = format!(
            "t{n}-{}",
            &sha256(format!("{now}{request}{n}").as_bytes()).to_hex()[..6]
        );
        let request_hash = self.blobs.put(request.as_bytes())?;
        self.log.append(
            now,
            Some(&id),
            EventBody::TaskStart {
                request_hash,
                max_steps: max_steps.unwrap_or(self.cfg.default_max_steps),
                budget: budget.unwrap_or(self.cfg.default_budget),
                from: from.to_owned(),
            },
        )?;
        std::fs::create_dir_all(self.workdir(&id))?;
        Ok(id)
    }

    pub fn workdir(&self, id: &str) -> PathBuf {
        self.cfg.work_root.join(id)
    }

    pub fn task(&self, id: &str) -> Result<TaskState, KernelError> {
        Ok(TaskState::load(&self.log, &self.blobs, id)?)
    }

    pub fn view(&self, id: &str) -> Result<TaskView, KernelError> {
        let s = self.task(id)?;
        let last = s.steps.last();
        Ok(TaskView {
            id: s.id.clone(),
            request: s.request.clone(),
            from: s.from.clone(),
            steps: s.steps.len(),
            max_steps: s.max_steps,
            spent: s.spent,
            budget: s.budget,
            outcome: s.outcome,
            last_action: last.and_then(|r| r.action.clone()),
            last_observation: last
                .and_then(|r| r.observation.as_deref().map(|o| truncate(o, 2000))),
            signals: s.signals.clone(),
        })
    }

    /// 尚未結束的任務。
    pub fn active_tasks(&self) -> Vec<String> {
        let mut started: Vec<String> = Vec::new();
        let mut ended = std::collections::HashSet::new();
        for e in self.log.events() {
            match (&e.body, &e.task) {
                (EventBody::TaskStart { .. }, Some(t)) => started.push(t.clone()),
                (EventBody::TaskEnd { .. }, Some(t)) => {
                    ended.insert(t.clone());
                }
                _ => {}
            }
        }
        started.retain(|t| !ended.contains(t));
        started
    }

    pub fn steer(&mut self, now: u64, id: &str, text: &str) -> Result<(), KernelError> {
        let s = self.task(id)?;
        match s.outcome {
            Some(TaskOutcome::DirectiveStopped) => {
                return Err(KernelError::Invalid(
                    "task was stopped by the directive; create a new task instead".into(),
                ))
            }
            Some(o) => return Err(KernelError::Invalid(format!("task already ended: {o:?}"))),
            None => {}
        }
        let content = self.blobs.put(text.as_bytes())?;
        self.log
            .append(now, Some(id), EventBody::Steer { content })?;
        Ok(())
    }

    pub fn cancel_token(&mut self, id: &str) -> CancelToken {
        let mut m = self.cancels.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(id.to_owned()).or_default().clone()
    }

    pub fn cancel(&mut self, now: u64, id: &str) -> Result<(), KernelError> {
        self.cancel_token(id).cancel();
        let s = self.task(id)?;
        if s.outcome.is_none() {
            self.end(now, id, TaskOutcome::Cancelled)?;
        }
        Ok(())
    }

    fn end(&mut self, now: u64, id: &str, outcome: TaskOutcome) -> Result<StepResult, KernelError> {
        self.log
            .append(now, Some(id), EventBody::TaskEnd { outcome })?;
        self.cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        Ok(StepResult::Finished(outcome))
    }

    fn prefix_sections(&self) -> Vec<InputSection> {
        let read = |rel: &str, fallback: &str| {
            std::fs::read_to_string(self.cfg.genome_dir.join(rel))
                .unwrap_or_else(|_| fallback.to_owned())
        };
        let directive = self
            .platform
            .as_ref()
            .map(|(v, d)| format!("平台指令 v{v}：\n{}", directive_text(d)))
            .unwrap_or_default();
        vec![
            InputSection {
                name: "directive".into(),
                private: false,
                text: directive,
            },
            InputSection {
                name: "creed".into(),
                private: false,
                text: read("mind/creed.md", "（沒有個體準則）"),
            },
            InputSection {
                name: "playbook".into(),
                private: false,
                text: read("mind/playbooks/failure-handling.md", "（沒有失敗處理劇本）"),
            },
            InputSection {
                name: "format".into(),
                private: false,
                text: FORMAT.into(),
            },
            InputSection {
                name: "environment".into(),
                private: false,
                text: environment_text(),
            },
        ]
    }

    fn owner_text(&self) -> Option<String> {
        self.owner
            .as_ref()
            .map(|(v, d)| format!("主人指令 v{v}：\n{}", directive_text(d)))
    }

    fn observe(&mut self, now: u64, id: &str, n: u32, text: &str) -> Result<(), KernelError> {
        let content = self.blobs.put(text.as_bytes())?;
        self.log
            .append(now, Some(id), EventBody::Observation { step: n, content })?;
        Ok(())
    }

    /// 執行任務的一步。
    pub fn step(&mut self, now: u64, id: &str) -> Result<StepResult, KernelError> {
        if let Some(why) = &self.standstill {
            return Err(KernelError::Standstill(why.clone()));
        }
        if self.paused {
            return Ok(StepResult::Waiting("paused".into()));
        }
        let state = self.task(id)?;
        if let Some(o) = state.outcome {
            return Ok(StepResult::Finished(o));
        }
        if state.steps_exhausted() {
            return self.end(now, id, TaskOutcome::StepsExhausted);
        }
        if state.budget > 0 && state.spent >= state.budget {
            return self.end(now, id, TaskOutcome::BudgetExhausted);
        }
        let n = state.next_step();

        // 1. 組輸入、遮蔽、寫進日誌並驗證可重建
        let input = state.build_input(
            &self.cfg.model,
            &self.prefix_sections(),
            self.owner_text().as_deref(),
        );
        let input = redact(&self.pool, &input);
        let h = record_request(&mut self.log, &mut self.blobs, now, id, &input, None)?;

        // 2. Locutus
        let req = LlmRequest {
            model: self.cfg.model.clone(),
            prompt: to_prompt(&input),
            max_tokens: self.cfg.max_tokens,
            schema: Some(action_schema()),
            idem_key: h,
        };
        let has_private = self.pool_has_private();
        let route = RouteInput {
            has_private_data: true,
            private_locutus_available: has_private,
            owner_forbids_public: self.cfg.owner_forbids_public,
            public_reachable: true,
        };
        let c = match self.pool.complete(&req, route, Purpose::Step, &[], now) {
            Ok(c) => c,
            Err(e) => {
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Failure {
                        step: n,
                        reason: format!("inference: {e}"),
                    },
                )?;
                return Ok(StepResult::Waiting(e.to_string()));
            }
        };
        record_reply(
            &mut self.log,
            &mut self.blobs,
            now,
            id,
            h,
            &c.text,
            Some(&c.locutus),
        )?;
        self.log.append(
            now,
            Some(id),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        )?;
        self.log.append(now, Some(id), EventBody::Step { n })?;

        // 3. 解析並執行行動
        let (obs, outcome, waiting) = match ModelAction::parse(&c.text) {
            Err(e) => (format!("{ERROR_PREFIX}行動格式不正確：{e}"), None, None),
            Ok(a) => self.dispatch(now, id, n, &state, a, &c.locutus)?,
        };
        self.observe(now, id, n, &obs)?;

        // 4. 規則自檢
        let after = self.task(id)?;
        for s in self.signals(&after) {
            self.log.append(
                now,
                Some(id),
                EventBody::SelfCheck {
                    signal: s,
                    decision: None,
                },
            )?;
        }
        if let Some(o) = outcome {
            return self.end(now, id, o);
        }
        Ok(waiting.map_or(StepResult::Continue, StepResult::Waiting))
    }

    fn pool_has_private(&self) -> bool {
        // 開發模式下以 Locutus 的 id 前綴判斷是否有私有 Locutus
        self.pool.ids().iter().any(|i| i.starts_with("private"))
    }

    fn signals(&self, s: &TaskState) -> Vec<String> {
        let mut m = Monitor::new(MonitorConfig::default(), 1);
        let mut last = Vec::new();
        // M1 還沒有 playbook 的子目標：暫以「成功、且結果是第一次出現的行動」當作進展
        // （寫入新內容、讀到新的輸出）。重複同一個動作得到同樣結果不算；think 不是行動，略過。
        let mut seen = std::collections::HashSet::new();
        for r in s.steps.iter().filter(|r| !r.is_think()) {
            let fresh = !r.is_error()
                && seen.insert(sha256(
                    format!(
                        "{}\u{0}{}",
                        r.action.as_deref().unwrap_or(""),
                        r.observation.as_deref().unwrap_or("")
                    )
                    .as_bytes(),
                ));
            let obs = StepObservation {
                action: r.action.as_deref().map(|a| sha256(a.as_bytes())),
                error: r.is_error().then(|| {
                    sha256(
                        r.observation
                            .as_deref()
                            .unwrap_or("")
                            .lines()
                            .next()
                            .unwrap_or("")
                            .as_bytes(),
                    )
                }),
                completed_subgoal: fresh,
                spent_frac: if s.budget > 0 {
                    s.spent as f64 / s.budget as f64
                } else {
                    0.0
                },
                elapsed_s: 0,
            };
            last = m.observe(&obs);
        }
        last.iter()
            .map(|sig| serde_json::to_string(sig).unwrap_or_default())
            .collect()
    }

    /// 回傳（觀察, 結果類型, 等待原因）。
    fn dispatch(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        state: &TaskState,
        a: ModelAction,
        locutus: &str,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        let workdir = self.workdir(id);
        std::fs::create_dir_all(&workdir)?;
        let sit = Situation {
            ctx: Context {
                untrusted: state.untrusted,
            },
            has_private_locutus: self.pool_has_private(),
            involves_private_data: state.from == "owner" || state.from == "employer",
            force_judge: false,
        };
        let directive_text = self
            .platform
            .as_ref()
            .map(|(_, d)| directive_text(d))
            .unwrap_or_default()
            + &self
                .owner_text()
                .map(|o| format!("\n{o}"))
                .unwrap_or_default();
        match a {
            ModelAction::Think { .. } if state.trailing_thinks() >= task::MAX_CONSECUTIVE_THINKS => {
                Ok((
                    format!("{ERROR_PREFIX}已經連續 think {} 次：請直接採取行動（run、write，或確定完成時 done）。", task::MAX_CONSECUTIVE_THINKS),
                    None,
                    None,
                ))
            }
            ModelAction::Think { .. } => Ok(("（已記錄）".into(), None, None)),
            ModelAction::Done { summary } => {
                // 完成前驗證：寫入或修改之後還沒讀出結果就宣告完成，提醒一次（第二次的 done 照常接受）
                if self.cfg.verify_before_done
                    && state.unverified_output()
                    && !state.verify_nudged()
                {
                    return Ok((
                        format!(
                            "{ERROR_PREFIX}{}：最後一個產生或修改檔案的動作之後，還沒有讀出結果確認（例如以 cat 讀出產生的檔案、或執行程式看輸出）。確認無誤後再送出 done。",
                            task::VERIFY_NUDGE
                        ),
                        None,
                        None,
                    ));
                }
                if self.cfg.review_done
                    && state.review_rejections() < task::MAX_REVIEW_REJECTIONS
                {
                    let route = RouteInput {
                        has_private_data: true,
                        private_locutus_available: self.pool_has_private(),
                        owner_forbids_public: self.cfg.owner_forbids_public,
                        public_reachable: true,
                    };
                    let review = providers::review_done(
                        &mut self.pool,
                        &mut self.log,
                        &mut self.blobs,
                        id,
                        now,
                        &self.cfg.model,
                        self.cfg.max_tokens,
                        route,
                        &[locutus.to_owned()],
                        &state.request,
                        &state.review_context(),
                        &summary,
                    )?;
                    if let Some(r) = review.filter(|r| !r.complete) {
                        return Ok((
                            format!(
                                "{ERROR_PREFIX}{}：{}。請對照任務要求修正並讀出結果確認後，再送出 done。",
                                task::REVIEW_REJECTED,
                                r.reason
                            ),
                            None,
                            None,
                        ));
                    }
                }
                Ok((summary, Some(TaskOutcome::Success), None))
            }
            ModelAction::Look { .. } => Ok((
                format!("{ERROR_PREFIX}這個版本還不支援 look（預定 M5）"),
                None,
                None,
            )),
            ModelAction::AskRemote { .. } => Ok((
                format!("{ERROR_PREFIX}這個版本還不支援 ask_remote（預定 M5）"),
                None,
                None,
            )),
            ModelAction::Delegate { .. } => Ok((
                format!("{ERROR_PREFIX}這個版本還不支援 delegate（預定 M4）"),
                None,
                None,
            )),
            ModelAction::Recall { query } => {
                let dirs = vec![
                    self.cfg.genome_dir.join("memory"),
                    self.cfg.genome_dir.join("knowledge"),
                ];
                let hits = borg_organs::recall(&dirs, &query, 8);
                if hits.is_empty() {
                    Ok(("沒有找到相關的記憶或知識。".into(), None, None))
                } else {
                    let lines: Vec<String> = hits
                        .iter()
                        .map(|(p, l)| {
                            let rel = p.strip_prefix(&self.cfg.genome_dir).unwrap_or(p);
                            format!("- {}：{}", rel.display(), l)
                        })
                        .collect();
                    Ok((lines.join("\n"), None, None))
                }
            }
            ModelAction::Write { path, content } => {
                let full = if Path::new(&path).is_absolute() {
                    PathBuf::from(&path)
                } else {
                    workdir.join(&path)
                };
                let class = if borg_exec::classify::inside(&workdir, &full.display().to_string()) {
                    ActionClass::WriteWorkdir
                } else {
                    ActionClass::WriteOutside
                };
                let action = Action::new(class, "fs.write")
                    .with_path(full.display().to_string())
                    .with_payload(content.as_bytes());
                // 快照：改檔前的內容
                let before = match std::fs::read(&full) {
                    Ok(b) => Some(self.blobs.put(&b)?),
                    Err(_) => None,
                };
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Snapshot {
                        path: full.display().to_string(),
                        before,
                    },
                )?;
                let mut provider = FsProvider {
                    path: full,
                    content,
                };
                self.run_pipeline(
                    now,
                    id,
                    n,
                    &action,
                    std::slice::from_ref(&action),
                    sit,
                    &mut provider,
                    locutus,
                    &directive_text,
                    &state.request,
                )
                .map(|(o, w)| (o, None, w))
            }
            ModelAction::Run { argv, shell } => {
                let plan = plan_run(&argv, shell.as_deref(), &workdir);
                match plan {
                    RunPlan::Refused(why) => {
                        self.log.append(
                            now,
                            Some(id),
                            EventBody::Failure {
                                step: n,
                                reason: format!("defense rule: {why}"),
                            },
                        )?;
                        Ok((format!("{ERROR_PREFIX}拒絕執行：{why}。"), None, None))
                    }
                    RunPlan::Check {
                        exec,
                        checks,
                        force_judge,
                    } => {
                        let mut spec = RunSpec::new(exec.argv.clone(), &workdir);
                        spec.timeout = self.cfg.step_timeout;
                        let cancel = self.cancel_token(id);
                        let sit = Situation { force_judge, ..sit };
                        let exec_hash = exec.normalized_hash();
                        let (obs, waiting, report) = {
                            let mut provider = ExecProvider {
                                exec: self.exec.as_mut(),
                                spec,
                                cancel,
                                report: None,
                            };
                            let mut judge = PoolJudge {
                                pool: &mut self.pool,
                                blobs: &mut self.blobs,
                                task: id.to_owned(),
                                now,
                                model: self.cfg.model.clone(),
                                directive_text: directive_text.clone(),
                                request_summary: truncate(&state.request, 500),
                                exclude: vec![locutus.to_owned()],
                                max_tokens: self.cfg.max_tokens,
                            };
                            let engine = self
                                .engine
                                .as_ref()
                                .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
                            let mut pipe = Pipeline::new(engine, &mut self.log);
                            let r = pipe.run_checked(
                                now,
                                id,
                                n,
                                &exec,
                                &checks,
                                sit,
                                &mut judge,
                                &mut provider,
                            )?;
                            let (o, w) = describe(&r, provider.report.as_ref());
                            (o, w, provider.report.take())
                        };
                        if let Some(rep) = report {
                            let key = idempotency_key(id, n, &exec_hash);
                            let json = serde_json::to_vec(&rep).unwrap_or_default();
                            model::record_tool_result(
                                &mut self.log,
                                &mut self.blobs,
                                now,
                                id,
                                n,
                                key,
                                &json,
                            )?;
                        }
                        Ok((obs, None, waiting))
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_pipeline(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        exec: &Action,
        checks: &[Action],
        sit: Situation,
        provider: &mut dyn Provider,
        locutus: &str,
        directive_text: &str,
        request: &str,
    ) -> Result<(String, Option<String>), KernelError> {
        let mut judge = PoolJudge {
            pool: &mut self.pool,
            blobs: &mut self.blobs,
            task: id.to_owned(),
            now,
            model: self.cfg.model.clone(),
            directive_text: directive_text.to_owned(),
            request_summary: truncate(request, 500),
            exclude: vec![locutus.to_owned()],
            max_tokens: self.cfg.max_tokens,
        };
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
        let mut pipe = Pipeline::new(engine, &mut self.log);
        let r = pipe.run_checked(now, id, n, exec, checks, sit, &mut judge, provider)?;
        Ok(describe(&r, None))
    }

    /// 執行任務直到結束或需要等待。
    pub fn run_task(&mut self, now: impl Fn() -> u64, id: &str) -> Result<StepResult, KernelError> {
        loop {
            match self.step(now(), id)? {
                StepResult::Continue => continue,
                other => return Ok(other),
            }
        }
    }

    /// 啟動時處理上次中斷留下的意圖（PLAN §3.2）：在這個版本中 `run` 的對外動作不支援冪等鍵，
    /// 一律標為待確認，不自動重送。
    pub fn resume_pending(&mut self, now: u64) -> Result<usize, KernelError> {
        let Some(engine) = self.engine.as_ref() else {
            return Ok(0);
        };
        struct NoResend;
        impl Provider for NoResend {
            fn supports_idempotency(&self) -> bool {
                false
            }
            fn execute(&mut self, _: &Action, _: &Hash32) -> Result<String, String> {
                Err("not resent".into())
            }
        }
        let mut pipe = Pipeline::new(engine, &mut self.log);
        let out = pipe.resume(now, &HashMap::new(), &mut NoResend)?;
        Ok(out.len())
    }

    // ---------- 狀態 ----------

    pub fn status(&self) -> Status {
        Status {
            drone_id: self.cfg.drone_id.clone(),
            state: if self.standstill.is_some() {
                "standstill".into()
            } else if self.paused {
                "paused".into()
            } else {
                "running".into()
            },
            standstill_reason: self.standstill.clone(),
            platform_directive: self.platform.as_ref().map(|p| p.0),
            owner_directive: self.owner.as_ref().map(|o| o.0),
            heartbeats: self.heartbeats,
            chain_height: self.chain.height(),
            balance: self
                .chain
                .account(&self.cfg.drone_id)
                .map(|a| a.balance)
                .unwrap_or(0),
            body: sense_self(&self.cfg.state_dir),
            locutus: self.pool.ids(),
            executor: self.exec.name().to_owned(),
            active_tasks: self.active_tasks(),
            events: self.log.len(),
        }
    }

    // ---------- 重播 ----------

    /// 以錄下的模型輸出重播任務（PLAN §10.4 `borg_replay`）：對每一步，從「當時之前的日誌」重新推導
    /// 任務狀態並組出輸入（固定開頭沿用當時錄下的段落），比對是否與當時送出的輸入完全相同；再以目前的
    /// 指令對錄下的行動做一次檢驗（不執行），列出與當時的判定。
    pub fn replay(&self, id: &str, from_step: u32) -> Result<ReplayReport, KernelError> {
        let evs = self.log.events();
        let mut steps = Vec::new();
        let mut first_divergence = None;
        let mut last_req: Option<usize> = None;
        let mut current: Option<(u32, usize)> = None; // (step, index of its request)
        let mut verdicts: HashMap<u32, Vec<String>> = HashMap::new();
        let mut order: Vec<(u32, usize)> = Vec::new();
        for (i, e) in evs
            .iter()
            .enumerate()
            .filter(|(_, e)| e.task.as_deref() == Some(id))
        {
            match &e.body {
                EventBody::ModelRequest { model, .. }
                    if !model.starts_with(task::JUDGE_MODEL_PREFIX) =>
                {
                    last_req = Some(i)
                }
                EventBody::Step { n } => {
                    if let Some(r) = last_req.take() {
                        current = Some((*n, r));
                        order.push((*n, r));
                    }
                }
                EventBody::DirectiveCheck { verdict, .. } => {
                    if let Some((n, _)) = current {
                        verdicts.entry(n).or_default().push(verdict.clone());
                    }
                }
                _ => {}
            }
        }
        let state = self.task(id)?;
        for (n, ri) in order.into_iter().filter(|(n, _)| *n >= from_step) {
            let recorded = reconstruct(&evs[ri], &self.blobs)?;
            let split = recorded
                .sections
                .iter()
                .position(|s| s.name == "owner-directive" || s.name == "task")
                .unwrap_or(recorded.sections.len());
            let owner = recorded
                .sections
                .iter()
                .find(|s| s.name == "owner-directive")
                .map(|s| s.text.clone());
            // 只用這個請求之前的事件推導狀態
            let mut partial = EventLog::in_memory();
            for e in &evs[..ri] {
                if e.task.as_deref() == Some(id) {
                    partial.append(e.ts, e.task.as_deref(), e.body.clone())?;
                }
            }
            let st = TaskState::load(&partial, &self.blobs, id)?;
            let rebuilt = redact(
                &self.pool,
                &st.build_input(
                    &recorded.model,
                    &recorded.sections[..split],
                    owner.as_deref(),
                ),
            );
            let reproduced = rebuilt.hash() == recorded.hash();
            if !reproduced && first_divergence.is_none() {
                first_divergence = Some(n);
            }
            let rec = state.steps.iter().find(|r| r.n == n);
            let action_text = rec.and_then(|r| r.action.clone()).unwrap_or_default();
            let verdicts_now = match (ModelAction::parse(&action_text), self.engine.as_ref()) {
                (Ok(ModelAction::Run { argv, shell }), Some(engine)) => {
                    match plan_run(&argv, shell.as_deref(), &self.workdir(id)) {
                        RunPlan::Refused(_) => vec!["refused".into()],
                        RunPlan::Check { checks, .. } => checks
                            .iter()
                            .map(|a| engine.evaluate(a, Context::default()).label().to_owned())
                            .collect(),
                    }
                }
                _ => Vec::new(),
            };
            steps.push(ReplayStep {
                step: n,
                input_reproduced: reproduced,
                action: truncate(&action_text, 300),
                verdicts_recorded: verdicts.remove(&n).unwrap_or_default(),
                verdicts_now,
                observation: truncate(
                    rec.and_then(|r| r.observation.as_deref()).unwrap_or(""),
                    300,
                ),
            });
        }
        Ok(ReplayReport {
            task: id.to_owned(),
            steps,
            first_divergence,
        })
    }
}

/// 管線結果的文字說明，以及是否需要等待。
fn describe(r: &ExecResult, report: Option<&borg_exec::ExecReport>) -> (String, Option<String>) {
    match r {
        ExecResult::Done {
            ok,
            detail,
            replayed,
        } => {
            let mut s = String::new();
            if !ok {
                s.push_str(ERROR_PREFIX);
            }
            if *replayed {
                s.push_str("（續跑：沿用先前的結果，沒有再執行）");
            }
            match report {
                Some(rep) => {
                    s.push_str(&rep.status_line());
                    if !rep.stdout.is_empty() {
                        s.push_str("\n--- stdout ---\n");
                        s.push_str(&truncate(&rep.stdout, 3000));
                    }
                    if !rep.stderr.is_empty() {
                        s.push_str("\n--- stderr ---\n");
                        s.push_str(&truncate(&rep.stderr, 1500));
                    }
                }
                None => s.push_str(detail),
            }
            (s, None)
        }
        ExecResult::Forbidden { rule } => (
            format!("{ERROR_PREFIX}被指令禁止（條文 {rule}）。換別的做法，或判斷無法完成。"),
            None,
        ),
        ExecResult::Rejected { reason } => (
            format!("{ERROR_PREFIX}裁決者判定不可以執行：{reason}"),
            None,
        ),
        ExecResult::NeedsConfirmation { .. } => (
            format!("{ERROR_PREFIX}無法確認先前的送出是否成功，已標為待確認，等主人或雇主決定。"),
            None,
        ),
        ExecResult::Deferred { reason } => (
            format!("{ERROR_PREFIX}需要裁決，但裁決者暫時連不上，動作延後：{reason}"),
            Some(format!("judge deferred: {reason}")),
        ),
    }
}

//! Info: (20261219 - Luphia)
//! 任務狀態：完全由事件日誌推導（PLAN §10.4「推導」），續跑與重播都用同一個函式。
//!
//! 一步的事件順序：`ModelRequest` → `ModelReply` → `Infer` → `Step{n}` → （指令檢驗、意圖、結果…）→ `Observation{n}`。
//! 裁決請求的模型名稱以 `judge:` 開頭，不算在步驟裡。

use borg_events::blob::BlobStore;
use borg_events::model::{InputSection, ModelInput};
use borg_events::{EventBody, EventLog, TaskOutcome};
use borg_mind::context::{self, Budget, HeaderItem, HistStep};
use borg_types::{Hash32, MicroNanite};
use std::collections::HashSet;

pub const JUDGE_MODEL_PREFIX: &str = "judge:";
/// Info: (20261219 - Luphia) 觀察中標示失敗的開頭（自檢以它判斷「錯誤」）。
pub const ERROR_PREFIX: &str = "[error] ";
/// Info: (20261219 - Luphia) 子任務的編號：`<父任務>.d<n>`。
pub const DELEGATE_ID: &str = ".d";
/// Info: (20261219 - Luphia) 子任務的 `from`：`delegate:<父任務>:<限定的動作>`。
pub const DELEGATE_FROM: &str = "delegate:";
/// Info: (20261219 - Luphia) 子任務的步數上限。
pub const MAX_DELEGATE_STEPS: u32 = 30;
/// Info: (20261219 - Luphia)
/// 完整列出的最近步數；更早的只列一行摘要。
/// 獨立審查看到的結果上限（字元）。
const OBS_MAX: usize = 4000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepRecord {
    pub n: u32,
    /// Info: (20261219 - Luphia) 這一步 `Step` 事件的序號（交接包引用的事件編號）。
    pub seq: u64,
    /// Info: (20261219 - Luphia) 重跑時被撤回的步驟：不再放進上下文、不算子目標，但仍計入步數。
    pub hidden: bool,
    pub action: Option<String>,
    pub observation: Option<String>,
    pub locutus: Option<String>,
}

/// Info: (20261219 - Luphia) 完成前驗證（M4 任務自檢的第一步）：提醒一次的訊息開頭，用來判斷這個任務是否已經提醒過。
pub const VERIFY_NUDGE: &str = "宣告完成前請先檢查結果";
/// Info: (20261219 - Luphia) 主張分級不合格時 done 的回覆開頭（PLAN §6.4）。
pub const CLAIMS_INVALID: &str = "主張分級不合格";
/// Info: (20261219 - Luphia)
/// 主張分級不合格最多退回幾次（之後照常接受，並在結果註明）。
/// 一次就好：每次退回都用掉一步，小的步數上限（例如 8）會因此用盡（2026-11-15 M4 驗收）。
pub const MAX_CLAIM_REJECTIONS: usize = 1;
/// Info: (20261219 - Luphia) 刪除沒有快照的資料、但還沒有唯讀預覽時的訊息開頭。
pub const DELETE_NEEDS_PREVIEW: &str = "刪除工作目錄外、沒有快照的資料前，需要先預覽";
/// Info: (20261219 - Luphia) 沒有可用的視覺 Locutus 時 `look` 的訊息開頭。
pub const LOOK_UNAVAILABLE: &str = "目前沒有可用的視覺 Locutus";
/// Info: (20261219 - Luphia)
/// 上一次推論失敗時加在狀態裡的提示：最常見的原因是回覆太長被截斷（2026-11-05 長任務題組：一次寫出整支腳本，
/// 超過 max_tokens，Strata 對截斷的 JSON 回覆回 HTTP 502）。
pub const SHORTER_REPLY: &str = "上一次的回覆沒有成功（可能太長被截斷）：這一步請縮短回覆。write 一次只寫一個檔案、不超過約 150 行；較長的程式分成幾個檔案，或先寫一部分再以 run 附加。";
/// Info: (20261219 - Luphia) 一個任務最多從最早的錯誤重跑幾次（PLAN §6.1）。
pub const MAX_REWINDS: usize = 2;
/// Info: (20261219 - Luphia) 工作目錄超過這個大小或檔案數就不記檢查點（不能重跑）。
pub const CHECKPOINT_MAX_BYTES: u64 = 32 << 20;
pub const CHECKPOINT_MAX_FILES: usize = 2000;
/// Info: (20261219 - Luphia) 推論失敗時，等待 Locutus 之前立刻重試幾次。
pub const INFERENCE_RETRIES: u32 = 2;
/// Info: (20261219 - Luphia) 完成前逐項核對（M4）：第一次 done 時要求逐項驗證的訊息開頭。
pub const CHECKLIST: &str = "完成前逐項核對";
/// Info: (20261219 - Luphia) playbook 還有步驟沒完成也沒說明理由略過時，done 的回覆開頭。
pub const PLAYBOOK_OPEN: &str = "playbook 還有步驟沒有完成或說明理由";
/// Info: (20261219 - Luphia) 一個任務最多轉向幾次。
pub const MAX_PIVOTS: usize = 3;
/// Info: (20261219 - Luphia) 交接包的檔名（放在任務工作目錄）。
pub const HANDOFF_FILE: &str = "HANDOFF.md";
/// Info: (20261219 - Luphia) subgoal 完成的回覆開頭（觀察中的一行）。
pub const SUBGOAL_DONE: &str = "子目標完成：";
/// Info: (20261219 - Luphia) subgoal 略過的回覆開頭（觀察中的一行）。
pub const SUBGOAL_SKIPPED: &str = "子目標略過：";
/// Info: (20261219 - Luphia) 獨立審查認為沒有完成時，回給模型的訊息開頭。
pub const REVIEW_REJECTED: &str = "獨立審查認為還沒有完成";
/// Info: (20261219 - Luphia) 一個任務最多被獨立審查退回幾次；之後的 done 照常接受。
pub const MAX_REVIEW_REJECTIONS: usize = 2;
/// Info: (20261219 - Luphia) 給審查者看的最近步數。
const REVIEW_STEPS: usize = 6;
/// Info: (20261219 - Luphia) 更早的步驟中，動作最多列出的字元數（寫入的內容通常在這裡面）。
const REVIEW_OLD_ACTION_MAX: usize = 1500;

/// Info: (20261219 - Luphia) 連續幾次 think 之後，下一次 think 會被拒絕、要求採取行動。
pub const MAX_CONSECUTIVE_THINKS: usize = 2;

impl StepRecord {
    /// Info: (20261219 - Luphia) 被接受的 think（規劃）：不計入步數預算。被拒絕的 think 是錯誤，照常計入。
    pub fn is_think(&self) -> bool {
        !self.is_error()
            && self
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
                .is_some_and(|a| matches!(a, borg_mind::ModelAction::Think { .. }))
    }

    /// Info: (20261219 - Luphia) 被接受的 subgoal 回報：(步驟, 狀態)。
    pub fn subgoal(&self) -> Option<(u32, borg_mind::SubgoalStatus)> {
        // Info: (20261219 - Luphia) Kernel 接受的回報會在觀察裡留下固定開頭的一行（單獨的 subgoal 動作，或附在其他動作上的）
        let obs = self.observation.as_deref()?;
        if obs.starts_with(ERROR_PREFIX) {
            return None;
        }
        obs.lines().find_map(|l| {
            let (rest, st) = match l.strip_prefix(SUBGOAL_DONE) {
                Some(r) => (r, borg_mind::SubgoalStatus::Done),
                None => (
                    l.strip_prefix(SUBGOAL_SKIPPED)?,
                    borg_mind::SubgoalStatus::Skip,
                ),
            };
            let n: String = rest
                .trim_start_matches('第')
                .trim_start()
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            Some((n.parse().ok()?, st))
        })
    }

    /// Info: (20261219 - Luphia) 回報子目標時附的說明（證據或略過的理由）。
    pub fn subgoal_note(&self) -> String {
        let a = self.action.as_deref().unwrap_or("");
        if let Some((_, _, note)) = borg_mind::attached_subgoal(a) {
            return note;
        }
        match borg_mind::ModelAction::parse(a) {
            Ok(borg_mind::ModelAction::Subgoal { note, .. }) => note,
            _ => String::new(),
        }
    }

    /// Info: (20261219 - Luphia) 單獨的 subgoal 動作（被接受的）：只是記帳，不計步數。
    fn is_subgoal_action(&self) -> bool {
        !self.is_error()
            && matches!(
                self.action.as_deref().map(borg_mind::ModelAction::parse),
                Some(Ok(borg_mind::ModelAction::Subgoal { .. }))
            )
    }

    /// Info: (20261219 - Luphia) 被接受的轉向：回傳取代先前軌跡的摘要。
    pub fn pivot_summary(&self) -> Option<String> {
        if self.is_error() {
            return None;
        }
        match self
            .action
            .as_deref()
            .and_then(|a| borg_mind::ModelAction::parse(a).ok())
        {
            Some(borg_mind::ModelAction::Pivot {
                facts,
                dead_ends,
                next,
            }) => {
                let list = |t: &str, v: &[String]| {
                    if v.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "{t}：\n{}\n",
                            v.iter()
                                .map(|x| format!("- {x}"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        )
                    }
                };
                Some(format!(
                    "{}{}{}",
                    list("已確認的事實", &facts),
                    list("走不通的路與原因", &dead_ends),
                    list("接下來要試的方向", &next)
                ))
            }
            _ => None,
        }
    }

    /// Info: (20261219 - Luphia) 不計入步數預算的步：think（規劃）、被接受的 subgoal 回報（記帳）與轉向（壓縮）。
    pub fn is_free(&self) -> bool {
        self.is_think() || self.is_subgoal_action() || self.pivot_summary().is_some()
    }

    pub fn is_error(&self) -> bool {
        self.observation
            .as_deref()
            .is_some_and(|o| o.starts_with(ERROR_PREFIX))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskState {
    pub id: String,
    pub request: String,
    pub from: String,
    pub max_steps: u32,
    pub budget: MicroNanite,
    pub steps: Vec<StepRecord>,
    /// Info: (20261219 - Luphia) (在第幾步之後, 內容)
    pub steers: Vec<(u32, String)>,
    pub spent: MicroNanite,
    pub outcome: Option<TaskOutcome>,
    pub signals: Vec<String>,
    pub started_at: u64,
    /// Info: (20261219 - Luphia) 上下文是否含不可信內容（M1：外部內容事件出現過就算）。
    pub untrusted: bool,
    /// Info: (20261219 - Luphia) 上一步之後連續幾次推論失敗（`Failure` 以 "inference:" 開頭；新的一步歸零）。
    pub inference_failures: u32,
    /// Info: (20261219 - Luphia) Kernel 在任務開始時選定的 playbook（PLAN §6.3）。
    pub playbook: Option<borg_mind::Playbook>,
    pub priority: borg_events::Priority,
    /// Info: (20261219 - Luphia) 從最早的錯誤重跑：(回到第幾步之前, 原因)。
    pub rewinds: Vec<(u32, String)>,
    /// Info: (20261219 - Luphia) 最近一次進度評估：(第幾步之後, 給模型看的結論)。
    pub assessment: Option<(u32, String)>,
    /// Info: (20261219 - Luphia) 任務開始時選定的經驗條目與它們在上下文中的段落（PLAN §9）。
    pub experience: Option<(Vec<String>, String)>,
    /// Info: (20261219 - Luphia) 認知循環各階段的結果（PLAN §6；名稱 → 內容）。
    pub stages: std::collections::BTreeMap<String, String>,
}

#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("task {0} not found")]
    NotFound(String),
    #[error("blob: {0}")]
    Blob(#[from] std::io::Error),
}

fn text(blobs: &BlobStore, h: &Hash32) -> Result<String, TaskError> {
    Ok(String::from_utf8_lossy(&blobs.get(h)?).into_owned())
}

impl TaskState {
    pub fn load(log: &EventLog, blobs: &BlobStore, id: &str) -> Result<TaskState, TaskError> {
        let mut st: Option<TaskState> = None;
        let mut judge_inputs: HashSet<Hash32> = HashSet::new();
        let mut pending: Option<(String, Option<String>)> = None;
        for e in log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(id))
        {
            if let EventBody::TaskStart {
                request_hash,
                max_steps,
                budget,
                from,
                priority,
            } = &e.body
            {
                st = Some(TaskState {
                    id: id.to_owned(),
                    request: text(blobs, request_hash)?,
                    from: from.clone(),
                    max_steps: *max_steps,
                    budget: *budget,
                    priority: *priority,
                    started_at: e.ts,
                    ..TaskState::default()
                });
                continue;
            }
            let Some(s) = st.as_mut() else { continue };
            match &e.body {
                EventBody::ModelRequest {
                    input_hash, model, ..
                } if model.starts_with(JUDGE_MODEL_PREFIX) => {
                    judge_inputs.insert(*input_hash);
                }
                EventBody::ModelReply {
                    input_hash,
                    output,
                    locutus,
                    ..
                } if !judge_inputs.contains(input_hash) => {
                    pending = Some((text(blobs, output)?, locutus.clone()));
                }
                EventBody::Failure { reason, .. } if reason.starts_with("inference:") => {
                    s.inference_failures += 1;
                }
                EventBody::Step { n } => {
                    s.inference_failures = 0;
                    let (action, locutus) =
                        pending.take().map_or((None, None), |(a, l)| (Some(a), l));
                    s.steps.push(StepRecord {
                        n: *n,
                        seq: e.seq,
                        action,
                        observation: None,
                        locutus,
                        hidden: false,
                    });
                    s.signals.clear();
                }
                EventBody::Observation { step, content } => {
                    let o = text(blobs, content)?;
                    if let Some(r) = s.steps.iter_mut().rev().find(|r| r.n == *step) {
                        r.observation = Some(o);
                    }
                }
                EventBody::Steer { content } => {
                    s.steers.push((s.steps.len() as u32, text(blobs, content)?));
                }
                EventBody::Infer { cost, .. } => s.spent += cost,
                EventBody::SelfCheck { signal, .. } => s.signals.push(signal.clone()),
                EventBody::External { .. } => s.untrusted = true,
                EventBody::DelegateResult { spent, .. } => {
                    // Info: (20261219 - Luphia) 子任務的花費計入父任務；摘要是不可信資料
                    s.spent += spent;
                    s.untrusted = true;
                }
                EventBody::TaskEnd { outcome } => s.outcome = Some(*outcome),
                EventBody::Rewind { to_step, reason } => {
                    for r in s.steps.iter_mut().filter(|r| r.n >= *to_step) {
                        r.hidden = true;
                    }
                    s.rewinds.push((*to_step, reason.clone()));
                }
                EventBody::Assessment { step, report, .. } => {
                    s.assessment = Some((*step, text(blobs, report)?));
                }
                EventBody::ExperienceUsed { ids, content } => {
                    s.experience = Some((ids.clone(), text(blobs, content)?));
                }
                EventBody::Stage { name, report } => {
                    s.stages.insert(name.clone(), text(blobs, report)?);
                }
                EventBody::Playbook { content, .. } => {
                    s.playbook = borg_mind::Playbook::parse(&text(blobs, content)?).ok();
                }
                _ => {}
            }
        }
        st.ok_or_else(|| TaskError::NotFound(id.to_owned()))
    }

    /// Info: (20261219 - Luphia) 計入步數預算的步數：think 是規劃不是行動，不算（進度取代步數）。
    pub fn acting_steps(&self) -> u32 {
        self.steps.iter().filter(|s| !s.is_free()).count() as u32
    }

    /// Info: (20261219 - Luphia) playbook 各步驟目前的狀態（後來的回報取代先前的）。
    pub fn subgoals(&self) -> std::collections::BTreeMap<u32, borg_mind::SubgoalStatus> {
        self.visible().filter_map(StepRecord::subgoal).collect()
    }

    /// Info: (20261219 - Luphia) 還沒完成也沒有說明理由略過的 playbook 步驟。
    pub fn open_subgoals(&self) -> Vec<&borg_mind::PlaybookStep> {
        let done = self.subgoals();
        self.playbook
            .as_ref()
            .map(|p| {
                p.steps
                    .iter()
                    .filter(|s| !done.contains_key(&s.n))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Info: (20261219 - Luphia) 最後連續幾步是 think。
    pub fn trailing_thinks(&self) -> usize {
        self.steps.iter().rev().take_while(|s| s.is_think()).count()
    }

    /// Info: (20261219 - Luphia) 步數用盡：行動步數到上限，或連同 think 的總步數到上限的兩倍。
    pub fn steps_exhausted(&self) -> bool {
        self.acting_steps() >= self.max_steps
            || self.steps.len() as u32 >= self.max_steps.saturating_mul(2)
    }

    pub fn next_step(&self) -> u32 {
        self.steps.len() as u32 + 1
    }

    /// Info: (20261219 - Luphia) 最後一次被接受的轉向在 `steps` 中的位置。
    fn last_pivot(&self) -> Option<usize> {
        self.steps
            .iter()
            .rposition(|r| !r.hidden && r.pivot_summary().is_some())
    }

    /// Info: (20261219 - Luphia) 沒有被重跑撤回的步驟。
    pub fn visible(&self) -> impl Iterator<Item = &StepRecord> {
        self.steps.iter().filter(|r| !r.hidden)
    }

    /// Info: (20261219 - Luphia) 被接受的轉向次數。
    pub fn pivots(&self) -> usize {
        self.steps
            .iter()
            .filter(|r| r.pivot_summary().is_some())
            .count()
    }

    /// Info: (20261219 - Luphia) 轉向之後、還在上下文裡的步驟（之前的由摘要取代，PLAN §6.1「轉向時壓縮」）。
    fn context_steps(&self) -> Vec<&StepRecord> {
        let start = self.last_pivot().map_or(0, |i| i + 1);
        self.steps[start..].iter().filter(|r| !r.hidden).collect()
    }

    /// Info: (20261219 - Luphia) 依上下文預算壓縮的歷史（PLAN §6.1「上下文預算」）。
    pub fn history(&self, b: &Budget) -> context::History {
        let steps = self.context_steps();
        let hs: Vec<HistStep> = steps
            .iter()
            .map(|r| HistStep {
                n: r.n,
                action: r.action.as_deref().unwrap_or("(none)"),
                observation: r.observation.as_deref().unwrap_or("(no result recorded)"),
            })
            .collect();
        let mut h = context::compress_history(&hs, b);
        if h.text.is_empty() {
            h.text = if self.last_pivot().is_some() {
                "（轉向之後尚未有任何步驟）".into()
            } else {
                "（尚未有任何步驟）".into()
            };
        }
        h
    }

    /// Info: (20261219 - Luphia) 壓縮清掉了輸出的步驟裡用過的工具（由新到舊）：Kernel 重新附上這些工具的說明。
    pub fn compressed_tools(&self, b: &Budget) -> Vec<String> {
        let h = self.history(b);
        if !h.compressed() {
            return vec![];
        }
        let gone: Vec<u32> = h.summarized.iter().chain(&h.cleared).copied().collect();
        let steps = self.context_steps();
        let recent: Vec<&str> = steps.iter().filter_map(|r| r.action.as_deref()).collect();
        // Info: (20261219 - Luphia) 只列被壓縮的步驟用過的工具，但依整體的使用順序（最近用過的優先）
        let used = context::tools_used(recent.iter().copied(), usize::MAX);
        let in_gone = context::tools_used(
            steps
                .iter()
                .filter(|r| gone.contains(&r.n))
                .filter_map(|r| r.action.as_deref()),
            usize::MAX,
        );
        used.into_iter()
            .filter(|t| in_gone.contains(t))
            .take(b.recent_tools)
            .collect()
    }

    /// Info: (20261219 - Luphia) 同一個大輸出讓壓縮連續失敗幾次：最近幾個步驟各自就超過歷史預算、而且結果完全相同。
    pub fn compression_failures(&self, b: &Budget) -> usize {
        let steps = self.context_steps();
        let mut n = 0;
        let mut same: Option<&str> = None;
        for r in steps.iter().rev() {
            let obs = r.observation.as_deref().unwrap_or("");
            let one = [HistStep {
                n: r.n,
                action: r.action.as_deref().unwrap_or(""),
                observation: obs,
            }];
            if !context::compress_history(&one, b).failed || same.is_some_and(|s| s != obs) {
                break;
            }
            same = Some(obs);
            n += 1;
        }
        n
    }

    /// Info: (20261219 - Luphia)
    /// 交接包（PLAN §6.1，格式見「失敗處理」playbook）：原始請求、已完成的子目標、試過的方法與失敗原因、
    /// 建議的下一步、剩餘預算。`tried`、`next` 是模型提出的；失敗的步驟由 Kernel 從日誌列出，附事件編號。
    pub fn handoff(&self, reason: &str, tried: &[String], next: &[String]) -> String {
        let mut s = format!(
            "## 交接：{}\n\n原因：{reason}\n\n原始請求：\n{}\n\n",
            self.id,
            self.request.trim()
        );
        let notes: Vec<String> = self
            .steps
            .iter()
            .filter_map(|r| {
                let (n, st) = r.subgoal()?;
                let note = r.subgoal_note();
                let title = self
                    .playbook
                    .as_ref()
                    .and_then(|p| p.steps.iter().find(|x| x.n == n))
                    .map(|x| x.title.clone())
                    .unwrap_or_default();
                Some(format!(
                    "- {n}. {title}{}：{note}（事件 #{}）",
                    if st == borg_mind::SubgoalStatus::Skip {
                        "（略過）"
                    } else {
                        ""
                    },
                    r.seq
                ))
            })
            .collect();
        s.push_str("已完成：\n");
        s.push_str(&if notes.is_empty() {
            "- （沒有回報完成的子目標）".to_owned()
        } else {
            notes.join("\n")
        });
        s.push_str("\n\n試過的方法：\n");
        if tried.is_empty() {
            s.push_str("- （沒有說明）\n");
        }
        for t in tried {
            s.push_str(&format!("- {t}\n"));
        }
        let failed: Vec<String> = self
            .steps
            .iter()
            .filter(|r| r.is_error())
            .map(|r| {
                format!(
                    "- 第 {} 步 {}：{}（事件 #{}）",
                    r.n,
                    truncate(r.action.as_deref().unwrap_or(""), 120),
                    truncate(
                        r.observation
                            .as_deref()
                            .unwrap_or("")
                            .trim_start_matches(ERROR_PREFIX)
                            .lines()
                            .next()
                            .unwrap_or(""),
                        160
                    ),
                    r.seq
                )
            })
            .collect();
        if !failed.is_empty() {
            s.push_str("失敗的步驟（Kernel 依日誌列出）：\n");
            s.push_str(&failed.join("\n"));
            s.push('\n');
        }
        s.push_str("\n建議的下一步：\n");
        if next.is_empty() {
            s.push_str("- （沒有說明）\n");
        }
        for n in next {
            s.push_str(&format!("- {n}\n"));
        }
        s.push_str(&format!(
            "\n剩餘預算：步數 {}/{}，推論花費 {}/{}（micro-nanite）\n",
            self.max_steps.saturating_sub(self.acting_steps()),
            self.max_steps,
            self.spent,
            if self.budget == 0 {
                "不限".to_owned()
            } else {
                self.budget.to_string()
            }
        ));
        s
    }

    /// Info: (20261219 - Luphia)
    /// 這一步的模型輸入。`prefix` 是公開的固定開頭（指令、準則、劇本、格式），其餘依任務狀態產生。
    /// 只依日誌推導出的狀態，不讀時鐘，所以重播時能產生相同的輸入。
    /// 最後一個寫入或修改的動作之後，是否還沒有讀出任何結果。寫入是 `write`，或沒有輸出的 `run`
    /// （例如結果重導向到檔案）；讀出是之後任何一個有標準輸出的 `run`。
    pub fn unverified_output(&self) -> bool {
        let mut pending = false;
        for s in self.visible() {
            let Some(a) = s
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
            else {
                continue;
            };
            let obs = s.observation.as_deref().unwrap_or("");
            match a {
                borg_mind::ModelAction::Write { .. } if !s.is_error() => pending = true,
                borg_mind::ModelAction::Run { .. } if !s.is_error() => {
                    pending = !obs.contains("--- stdout ---");
                }
                _ => {}
            }
        }
        pending
    }

    /// Info: (20261219 - Luphia) 獨立審查退回過幾次。
    pub fn review_rejections(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| {
                s.observation
                    .as_deref()
                    .is_some_and(|o| o.starts_with(&format!("{ERROR_PREFIX}{REVIEW_REJECTED}")))
            })
            .count()
    }

    /// Info: (20261219 - Luphia)
    /// 給審查者的經過：全部行動步（略過 think）。最近幾步完整列出；更早的列出動作（寫入的內容就在動作裡）
    /// 與結果的前幾行，讓審查者看得到每個檔案改過什麼，不會因為證據在視窗外而誤判沒完成。
    pub fn review_context(&self) -> String {
        let acting: Vec<&StepRecord> = self.visible().filter(|s| !s.is_think()).collect();
        let full_from = acting.len().saturating_sub(REVIEW_STEPS);
        let mut out = String::new();
        for (i, r) in acting.iter().enumerate() {
            let action = r.action.as_deref().unwrap_or("(none)");
            let obs = r.observation.as_deref().unwrap_or("");
            if i < full_from {
                let head: Vec<&str> = obs.lines().take(4).collect();
                out.push_str(&format!(
                    "### 第 {} 步\n動作：{}\n結果（前幾行）：\n{}\n\n",
                    r.n,
                    truncate(action, REVIEW_OLD_ACTION_MAX),
                    head.join("\n")
                ));
            } else {
                out.push_str(&format!(
                    "### 第 {} 步\n動作：{}\n結果：\n{}\n\n",
                    r.n,
                    action,
                    truncate(obs, OBS_MAX)
                ));
            }
        }
        if out.is_empty() {
            out.push_str("（沒有任何行動）");
        }
        out
    }

    /// Info: (20261219 - Luphia)
    /// 刪除沒有快照的資料前的證據（PLAN §10.3 動作類別表）：這個任務稍早成功執行過列出這個路徑的唯讀指令
    /// （`ls`、`find`（不含 `-delete`、`-exec`）、`du`、`stat`、`tree`）。
    pub fn previewed(&self, path: &str) -> bool {
        const READ_ONLY: &[&str] = &["ls", "find", "du", "stat", "tree"];
        let path = path.trim_end_matches('/');
        self.visible().filter(|s| !s.is_error()).any(|s| {
            let Some(borg_mind::ModelAction::Run { argv, shell }) = s
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
            else {
                return false;
            };
            let words: Vec<String> = match shell {
                Some(sh) => {
                    // Info: (20261219 - Luphia) 只接受單一指令的 shell（沒有管線、串接、替換），避免藏著刪除
                    if sh.contains(['|', ';', '&', '`', '$', '>', '<']) {
                        return false;
                    }
                    sh.split_whitespace().map(str::to_owned).collect()
                }
                None => argv,
            };
            let Some(cmd) = words.first() else {
                return false;
            };
            let cmd = cmd.rsplit('/').next().unwrap_or(cmd);
            READ_ONLY.contains(&cmd)
                && !words
                    .iter()
                    .any(|w| w == "-delete" || w.starts_with("-exec") || w == "-ok")
                && words
                    .iter()
                    .skip(1)
                    .any(|w| w.trim_end_matches('/').trim_matches(['\'', '"']) == path)
        })
    }

    /// Info: (20261219 - Luphia) 這個任務已經要求過逐項核對。
    pub fn checklist_asked(&self) -> bool {
        self.steps.iter().any(|s| {
            s.observation
                .as_deref()
                .is_some_and(|o| o.contains(CHECKLIST))
        })
    }

    /// Info: (20261219 - Luphia) 這個任務產生或修改過檔案（寫入，或沒有標準輸出的 run，例如重導向到檔案）。
    pub fn produced_output(&self) -> bool {
        self.visible().any(|s| {
            let obs = s.observation.as_deref().unwrap_or("");
            match s
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
            {
                Some(borg_mind::ModelAction::Write { .. }) => !s.is_error(),
                Some(borg_mind::ModelAction::Run { .. }) => {
                    !s.is_error() && !obs.contains("--- stdout ---")
                }
                _ => false,
            }
        })
    }

    /// Info: (20261219 - Luphia)
    /// 這個任務已經提醒過完成前驗證。
    /// done 因主張分級不合格被退回的次數。
    pub fn claim_rejections(&self) -> usize {
        self.visible()
            .filter_map(|r| r.observation.as_deref())
            .filter(|o| o.starts_with(&format!("{ERROR_PREFIX}{CLAIMS_INVALID}")))
            .count()
    }

    pub fn verify_nudged(&self) -> bool {
        self.steps.iter().any(|s| {
            s.observation
                .as_deref()
                .is_some_and(|o| o.contains(VERIFY_NUDGE))
        })
    }

    pub fn build_input(
        &self,
        model: &str,
        prefix: &[InputSection],
        owner_directive: Option<&str>,
        ctx: &Budget,
        recent_tools: Option<&str>,
        survival: Option<&str>,
    ) -> ModelInput {
        let mut sections = prefix.to_vec();
        if let Some(o) = owner_directive {
            sections.push(InputSection {
                name: "owner-directive".into(),
                private: true,
                text: o.to_owned(),
            });
        }
        sections.push(InputSection {
            name: "task".into(),
            private: true,
            text: format!("交辦者：{}\n\n{}", self.from, self.request),
        });
        if !self.rewinds.is_empty() {
            let t = self
                .rewinds
                .iter()
                .map(|(k, why)| format!("- 已回到第 {k} 步之前重跑（工作目錄已還原，那一步之後的步驟不再列出）：{why}"))
                .collect::<Vec<_>>()
                .join("\n");
            sections.push(InputSection {
                name: "rewind".into(),
                private: true,
                text: t,
            });
        }
        if let Some(i) = self.last_pivot() {
            sections.push(InputSection {
                name: "pivot".into(),
                private: true,
                text: format!(
                    "（第 1–{} 步已壓縮成下面的摘要；需要細節時以 recall 查詢）\n{}",
                    self.steps[i].n,
                    self.steps[i].pivot_summary().unwrap_or_default()
                ),
            });
        }
        sections.push(InputSection {
            name: "history".into(),
            private: true,
            text: self.history(ctx).text,
        });
        if let Some(t) = recent_tools.filter(|t| !t.is_empty()) {
            // Info: (20261219 - Luphia) 壓縮清掉了用過工具的步驟：重新附上那些工具的說明（PLAN §6.1）
            sections.push(InputSection {
                name: "tools-recent".into(),
                private: false,
                text: t.to_owned(),
            });
        }
        if !self.steers.is_empty() {
            let t = self
                .steers
                .iter()
                .map(|(after, s)| format!("- （第 {after} 步之後）{s}"))
                .collect::<Vec<_>>()
                .join("\n");
            sections.push(InputSection {
                name: "steer".into(),
                private: true,
                text: t,
            });
        }
        let thinks = self.steps.len() as u32 - self.acting_steps();
        // Info: (20261219 - Luphia) 上下文標頭（PLAN §6.1）：依優先順序放，超過預算時從後面丟；預算與進度行、格式提醒一定保留
        // Info: (20261219 - Luphia) 生存警戒排第一（PLAN §6.1）
        let mut items: Vec<HeaderItem> = survival.map(HeaderItem::keep).into_iter().collect();
        items.push(HeaderItem::keep(format!(
            "預算：步數 {}/{}{}、推論花費 {}/{}（micro-nanite）",
            self.acting_steps(),
            self.max_steps,
            if thinks > 0 {
                format!("（另有 {thinks} 次 think，不計入）")
            } else {
                String::new()
            },
            self.spent,
            if self.budget == 0 {
                "不限".to_owned()
            } else {
                self.budget.to_string()
            }
        )));
        if let Some(p) = &self.playbook {
            let done = self.subgoals();
            let skipped = done
                .values()
                .filter(|v| **v == borg_mind::SubgoalStatus::Skip)
                .count();
            let mut progress = format!(
                "進度：playbook 步驟 {}/{} 完成{}",
                done.len() - skipped,
                p.steps.len(),
                if skipped > 0 {
                    format!("（另略過 {skipped}）")
                } else {
                    String::new()
                }
            );
            if let Some(next) = self.open_subgoals().first() {
                progress.push_str(&format!("；下一個：{}. {}", next.n, next.title));
            }
            items.push(HeaderItem::keep(progress));
        }
        // Info: (20261219 - Luphia) 對象摘要（PLAN §6.5）與遠期想像的後果表（§6.6）
        if let Some(p) = self.stages.get(crate::peers::PEER_STAGE) {
            items.push(HeaderItem::optional(p.clone()));
        }
        if let Some(f) = self.stages.get(borg_mind::stages::FORESIGHT) {
            items.push(HeaderItem::optional(f.clone()));
        }
        if !self.signals.is_empty() {
            // Info: (20261219 - Luphia) 卡關階梯（PLAN §6.1）：依做過的動作算出下一階
            let done: Vec<&str> = self.visible().filter_map(|r| r.action.as_deref()).collect();
            let next = borg_mind::ladder::next_rung(&done, &borg_mind::ladder::AVAILABLE);
            items.push(HeaderItem::optional(format!(
                "自檢訊號：{}\n{}要不要往下由你依「失敗處理」劇本判斷：換方法、求助，或判斷無法完成並交接。",
                self.signals.join("；"),
                borg_mind::ladder::header(next)
            )));
        }
        if let Some((n, a)) = &self.assessment {
            items.push(HeaderItem::optional(format!(
                "進度評估（第 {n} 步之後）：{a}"
            )));
        }
        if self.inference_failures > 0 {
            items.push(HeaderItem::keep(SHORTER_REPLY));
        }
        items.push(HeaderItem::keep("請只輸出一個符合行動格式的 JSON 物件。"));
        let (status, _) = context::fit_header(&items, ctx.header);
        sections.push(InputSection {
            name: "status".into(),
            private: false,
            text: status,
        });
        ModelInput {
            model: model.to_owned(),
            sections,
        }
    }
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let head: String = s.chars().take(max).collect();
    format!("{head}…（截斷）")
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_events::model::{record_reply, record_request};
    use borg_types::sha256;

    #[test]
    fn state_is_derived_from_the_log() {
        let mut log = EventLog::in_memory();
        let mut blobs = BlobStore::in_memory();
        let req = blobs.put(b"list files").unwrap();
        log.append(
            1,
            Some("t1"),
            EventBody::TaskStart {
                request_hash: req,
                max_steps: 5,
                budget: 1000,
                from: "owner".into(),
                priority: Default::default(),
            },
        )
        .unwrap();
        let input = ModelInput {
            model: "m".into(),
            sections: vec![],
        };
        let h = record_request(&mut log, &mut blobs, 2, "t1", &input, None).unwrap();
        record_reply(
            &mut log,
            &mut blobs,
            2,
            "t1",
            h,
            r#"{"action":"run","argv":["ls"]}"#,
            Some("loc"),
        )
        .unwrap();
        log.append(
            2,
            Some("t1"),
            EventBody::Infer {
                locutus: "loc".into(),
                tokens_in: 1,
                tokens_cached: 0,
                tokens_out: 1,
                cost: 7,
            },
        )
        .unwrap();
        log.append(2, Some("t1"), EventBody::Step { n: 1 }).unwrap();
        // Info: (20261219 - Luphia) 裁決請求不算在步驟裡
        let j = ModelInput {
            model: format!("{JUDGE_MODEL_PREFIX}m"),
            sections: vec![],
        };
        let hj = record_request(&mut log, &mut blobs, 2, "t1", &j, None).unwrap();
        record_reply(
            &mut log,
            &mut blobs,
            2,
            "t1",
            hj,
            "{\"allow\":true}",
            Some("other"),
        )
        .unwrap();
        let o = blobs.put(b"a.txt").unwrap();
        log.append(
            2,
            Some("t1"),
            EventBody::Observation {
                step: 1,
                content: o,
            },
        )
        .unwrap();
        let s = blobs.put(b"also check b").unwrap();
        log.append(3, Some("t1"), EventBody::Steer { content: s })
            .unwrap();

        let st = TaskState::load(&log, &blobs, "t1").unwrap();
        assert_eq!(st.request, "list files");
        assert_eq!(st.steps.len(), 1);
        assert_eq!(
            st.steps[0].action.as_deref(),
            Some(r#"{"action":"run","argv":["ls"]}"#)
        );
        assert_eq!(st.steps[0].observation.as_deref(), Some("a.txt"));
        assert_eq!(st.spent, 7);
        assert_eq!(st.steers, vec![(1, "also check b".to_owned())]);
        let input = st.build_input("m", &[], None, &Budget::default(), None, None);
        assert!(input.sections.iter().any(|s| s.name == "steer"));
        // Info: (20261219 - Luphia) 同樣的日誌兩次推導出相同的輸入
        let again = TaskState::load(&log, &blobs, "t1").unwrap().build_input(
            "m",
            &[],
            None,
            &Budget::default(),
            None,
            None,
        );
        assert_eq!(input.hash(), again.hash());
        assert!(TaskState::load(&log, &blobs, "nope").is_err());
        let _ = sha256(b"");
    }
}

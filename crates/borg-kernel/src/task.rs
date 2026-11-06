//! 任務狀態：完全由事件日誌推導（PLAN §10.4「推導」），續跑與重播都用同一個函式。
//!
//! 一步的事件順序：`ModelRequest` → `ModelReply` → `Infer` → `Step{n}` → （指令檢驗、意圖、結果…）→ `Observation{n}`。
//! 裁決請求的模型名稱以 `judge:` 開頭，不算在步驟裡。

use borg_events::blob::BlobStore;
use borg_events::model::{InputSection, ModelInput};
use borg_events::{EventBody, EventLog, TaskOutcome};
use borg_types::{Hash32, MicroNanite};
use std::collections::HashSet;

pub const JUDGE_MODEL_PREFIX: &str = "judge:";
/// 觀察中標示失敗的開頭（自檢以它判斷「錯誤」）。
pub const ERROR_PREFIX: &str = "[error] ";
/// 完整列出的最近步數；更早的只列一行摘要。
const FULL_HISTORY: usize = 12;
const OBS_MAX: usize = 4000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StepRecord {
    pub n: u32,
    pub action: Option<String>,
    pub observation: Option<String>,
    pub locutus: Option<String>,
}

/// 完成前驗證（M4 任務自檢的第一步）：提醒一次的訊息開頭，用來判斷這個任務是否已經提醒過。
pub const VERIFY_NUDGE: &str = "宣告完成前請先檢查結果";
/// 刪除沒有快照的資料、但還沒有唯讀預覽時的訊息開頭。
pub const DELETE_NEEDS_PREVIEW: &str = "刪除工作目錄外、沒有快照的資料前，需要先預覽";
/// 沒有可用的視覺 Locutus 時 `look` 的訊息開頭。
pub const LOOK_UNAVAILABLE: &str = "目前沒有可用的視覺 Locutus";
/// 上一次推論失敗時加在狀態裡的提示：最常見的原因是回覆太長被截斷（2026-11-05 長任務題組：一次寫出整支腳本，
/// 超過 max_tokens，Strata 對截斷的 JSON 回覆回 HTTP 502）。
pub const SHORTER_REPLY: &str = "上一次的回覆沒有成功（可能太長被截斷）：這一步請縮短回覆。write 一次只寫一個檔案、不超過約 150 行；較長的程式分成幾個檔案，或先寫一部分再以 run 附加。";
/// 完成前逐項核對（M4）：第一次 done 時要求逐項驗證的訊息開頭。
pub const CHECKLIST: &str = "完成前逐項核對";
/// 獨立審查認為沒有完成時，回給模型的訊息開頭。
pub const REVIEW_REJECTED: &str = "獨立審查認為還沒有完成";
/// 一個任務最多被獨立審查退回幾次；之後的 done 照常接受。
pub const MAX_REVIEW_REJECTIONS: usize = 2;
/// 給審查者看的最近步數。
const REVIEW_STEPS: usize = 6;
/// 更早的步驟中，動作最多列出的字元數（寫入的內容通常在這裡面）。
const REVIEW_OLD_ACTION_MAX: usize = 1500;

/// 連續幾次 think 之後，下一次 think 會被拒絕、要求採取行動。
pub const MAX_CONSECUTIVE_THINKS: usize = 2;

impl StepRecord {
    /// 被接受的 think（規劃）：不計入步數預算。被拒絕的 think 是錯誤，照常計入。
    pub fn is_think(&self) -> bool {
        !self.is_error()
            && self
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
                .is_some_and(|a| matches!(a, borg_mind::ModelAction::Think { .. }))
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
    /// (在第幾步之後, 內容)
    pub steers: Vec<(u32, String)>,
    pub spent: MicroNanite,
    pub outcome: Option<TaskOutcome>,
    pub signals: Vec<String>,
    pub started_at: u64,
    /// 上下文是否含不可信內容（M1：外部內容事件出現過就算）。
    pub untrusted: bool,
    /// 上一步之後連續幾次推論失敗（`Failure` 以 "inference:" 開頭；新的一步歸零）。
    pub inference_failures: u32,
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
            } = &e.body
            {
                st = Some(TaskState {
                    id: id.to_owned(),
                    request: text(blobs, request_hash)?,
                    from: from.clone(),
                    max_steps: *max_steps,
                    budget: *budget,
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
                        action,
                        observation: None,
                        locutus,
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
                EventBody::TaskEnd { outcome } => s.outcome = Some(*outcome),
                _ => {}
            }
        }
        st.ok_or_else(|| TaskError::NotFound(id.to_owned()))
    }

    /// 計入步數預算的步數：think 是規劃不是行動，不算（進度取代步數）。
    pub fn acting_steps(&self) -> u32 {
        self.steps.iter().filter(|s| !s.is_think()).count() as u32
    }

    /// 最後連續幾步是 think。
    pub fn trailing_thinks(&self) -> usize {
        self.steps.iter().rev().take_while(|s| s.is_think()).count()
    }

    /// 步數用盡：行動步數到上限，或連同 think 的總步數到上限的兩倍。
    pub fn steps_exhausted(&self) -> bool {
        self.acting_steps() >= self.max_steps
            || self.steps.len() as u32 >= self.max_steps.saturating_mul(2)
    }

    pub fn next_step(&self) -> u32 {
        self.steps.len() as u32 + 1
    }

    fn history(&self) -> String {
        let mut out = String::new();
        let cut = self.steps.len().saturating_sub(FULL_HISTORY);
        for (i, r) in self.steps.iter().enumerate() {
            let action = r.action.as_deref().unwrap_or("(none)");
            let obs = r.observation.as_deref().unwrap_or("(no result recorded)");
            if i < cut {
                let first = obs.lines().next().unwrap_or("");
                out.push_str(&format!(
                    "- 第 {} 步：{} → {}\n",
                    r.n,
                    truncate(action, 160),
                    truncate(first, 160)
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
            out.push_str("（尚未有任何步驟）");
        }
        out
    }

    /// 這一步的模型輸入。`prefix` 是公開的固定開頭（指令、準則、劇本、格式），其餘依任務狀態產生。
    /// 只依日誌推導出的狀態，不讀時鐘，所以重播時能產生相同的輸入。
    /// 最後一個寫入或修改的動作之後，是否還沒有讀出任何結果。寫入是 `write`，或沒有輸出的 `run`
    /// （例如結果重導向到檔案）；讀出是之後任何一個有標準輸出的 `run`。
    pub fn unverified_output(&self) -> bool {
        let mut pending = false;
        for s in &self.steps {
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

    /// 獨立審查退回過幾次。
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

    /// 給審查者的經過：全部行動步（略過 think）。最近幾步完整列出；更早的列出動作（寫入的內容就在動作裡）
    /// 與結果的前幾行，讓審查者看得到每個檔案改過什麼，不會因為證據在視窗外而誤判沒完成。
    pub fn review_context(&self) -> String {
        let acting: Vec<&StepRecord> = self.steps.iter().filter(|s| !s.is_think()).collect();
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

    /// 刪除沒有快照的資料前的證據（PLAN §10.3 動作類別表）：這個任務稍早成功執行過列出這個路徑的唯讀指令
    /// （`ls`、`find`（不含 `-delete`、`-exec`）、`du`、`stat`、`tree`）。
    pub fn previewed(&self, path: &str) -> bool {
        const READ_ONLY: &[&str] = &["ls", "find", "du", "stat", "tree"];
        let path = path.trim_end_matches('/');
        self.steps.iter().filter(|s| !s.is_error()).any(|s| {
            let Some(borg_mind::ModelAction::Run { argv, shell }) = s
                .action
                .as_deref()
                .and_then(|a| borg_mind::ModelAction::parse(a).ok())
            else {
                return false;
            };
            let words: Vec<String> = match shell {
                Some(sh) => {
                    // 只接受單一指令的 shell（沒有管線、串接、替換），避免藏著刪除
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

    /// 這個任務已經要求過逐項核對。
    pub fn checklist_asked(&self) -> bool {
        self.steps.iter().any(|s| {
            s.observation
                .as_deref()
                .is_some_and(|o| o.contains(CHECKLIST))
        })
    }

    /// 這個任務產生或修改過檔案（寫入，或沒有標準輸出的 run，例如重導向到檔案）。
    pub fn produced_output(&self) -> bool {
        self.steps.iter().any(|s| {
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

    /// 這個任務已經提醒過完成前驗證。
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
        sections.push(InputSection {
            name: "history".into(),
            private: true,
            text: self.history(),
        });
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
        let mut status = format!(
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
        );
        if !self.signals.is_empty() {
            status.push_str(&format!("\n自檢訊號：{}", self.signals.join("；")));
            status.push_str("\n請依「失敗處理」劇本決定：換方法、求助，或判斷無法完成並交接。");
        }
        if self.inference_failures > 0 {
            status.push_str(&format!("\n{SHORTER_REPLY}"));
        }
        status.push_str("\n請只輸出一個符合行動格式的 JSON 物件。");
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
        // 裁決請求不算在步驟裡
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
        let input = st.build_input("m", &[], None);
        assert!(input.sections.iter().any(|s| s.name == "steer"));
        // 同樣的日誌兩次推導出相同的輸入
        let again = TaskState::load(&log, &blobs, "t1")
            .unwrap()
            .build_input("m", &[], None);
        assert_eq!(input.hash(), again.hash());
        assert!(TaskState::load(&log, &blobs, "nope").is_err());
        let _ = sha256(b"");
    }
}

//! Info: (20261219 - Luphia)
//! 決策紀錄（PLAN §6.4）：由 Kernel 從事件日誌推導，不由模型撰寫。
//!
//! - **何時產生**：超過 50 步、超過 6 小時、無人看守（主動任務 `drive…` 或值勤 `duty…`）的任務，
//!   在任務結束時寫成工作目錄的 `DECISIONS.md`，內容存成 blob，以 `DecisionLog` 事件記下雜湊與列數
//!   （委託交付時附上這個雜湊）。其他任務可以隨時以 [`Kernel::decision_log`] 查詢。
//! - **欄位**：階段、決策、理由、證據指標（事件編號）、結果。
//! - **只能附加**：每一列都對應日誌裡的一個事件；更正以新的一列（新事件）取代，不改舊列。
//! - **自我稽核**：每列的證據必須能在日誌中解析、屬於這個任務；解析不到的列刪除並計數。
//! - 委託報酬 ≥ 480 nanite 時的跨模型審閱需要鏈上的委託報酬，隨 M6 加入。

use crate::{Kernel, KernelError};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::context::one_line;
use borg_mind::ModelAction;
use std::collections::HashSet;

/// Info: (20261219 - Luphia) 產生決策紀錄的門檻。
pub const LOG_STEPS: u32 = 50;
pub const LOG_SECS: u64 = 6 * 3600;
/// Info: (20261219 - Luphia) 決策紀錄的檔名。
pub const DECISIONS_FILE: &str = "DECISIONS.md";

/// Info: (20261219 - Luphia) 決策紀錄的一列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecisionRow {
    pub stage: String,
    pub decision: String,
    pub reason: String,
    /// Info: (20261219 - Luphia) 證據：事件編號。
    pub evidence: Vec<u64>,
    pub result: String,
}

/// Info: (20261219 - Luphia) 無人看守的任務：主動任務或值勤。
pub fn unattended(from: &str) -> bool {
    from.starts_with("drive") || from.starts_with("duty")
}

fn cell(s: &str, max: usize) -> String {
    one_line(s, max).replace('|', "／")
}

/// Info: (20261219 - Luphia) 決策紀錄的 Markdown 表格。
pub fn markdown(task: &str, rows: &[DecisionRow], dropped: usize) -> String {
    let mut s = format!(
        "# 決策紀錄：{task}\n\n由 Kernel 從事件日誌推導；只能附加，更正以新的一列取代。{}\n\n| 階段 | 決策 | 理由 | 證據 | 結果 |\n|---|---|---|---|---|\n",
        if dropped > 0 {
            format!("自我稽核刪除了 {dropped} 列證據無法解析的紀錄。")
        } else {
            String::new()
        }
    );
    for r in rows {
        let ev: Vec<String> = r.evidence.iter().map(|e| format!("#{e}")).collect();
        s.push_str(&format!(
            "| {} | {} | {} | {} | {} |\n",
            r.stage,
            cell(&r.decision, 120),
            cell(&r.reason, 160),
            ev.join(" "),
            cell(&r.result, 80)
        ));
    }
    s
}

impl Kernel {
    /// Info: (20261219 - Luphia) 從事件日誌推導任務的決策紀錄，並做自我稽核。回傳 (列, 刪除的列數)。
    pub fn decision_log(&self, id: &str) -> Result<(Vec<DecisionRow>, usize), KernelError> {
        let st = self.task(id)?;
        let mut rows: Vec<(u64, DecisionRow)> = Vec::new();
        let row = |stage: &str, decision: String, reason: String, seq: u64, result: String| {
            (
                seq,
                DecisionRow {
                    stage: stage.into(),
                    decision,
                    reason,
                    evidence: vec![seq],
                    result,
                },
            )
        };
        for e in self.log.events() {
            if e.task.as_deref() != Some(id) {
                continue;
            }
            let r = match &e.body {
                EventBody::TaskStart { from, .. } => row(
                    "接受",
                    "接受任務".into(),
                    format!("交辦者 {from}：{}", one_line(&st.request, 80)),
                    e.seq,
                    "—".into(),
                ),
                EventBody::Playbook { id: p, .. } => row(
                    "規劃",
                    format!("採用 playbook {p}"),
                    "規則比對關鍵詞".into(),
                    e.seq,
                    "—".into(),
                ),
                EventBody::ExperienceUsed { ids, .. } => row(
                    "規劃",
                    format!("參考經驗 {}", ids.join("、")),
                    "同範圍的試用與正式條目".into(),
                    e.seq,
                    "—".into(),
                ),
                EventBody::SelfCheck { signal, decision } => row(
                    "自檢",
                    decision.clone().unwrap_or_else(|| "提示模型".into()),
                    signal.clone(),
                    e.seq,
                    "—".into(),
                ),
                EventBody::Assessment {
                    step,
                    p_continue,
                    choice,
                    ..
                } => row(
                    "評估",
                    format!("第 {step} 步之後：{choice}"),
                    format!("繼續的成功機率 {p_continue:.2}"),
                    e.seq,
                    "—".into(),
                ),
                EventBody::Attribution {
                    layer,
                    earliest_step,
                } => row(
                    "歸因",
                    format!("錯誤歸到 {layer}"),
                    earliest_step
                        .map(|k| format!("最早的錯誤在第 {k} 步"))
                        .unwrap_or_default(),
                    e.seq,
                    "—".into(),
                ),
                EventBody::Rewind { to_step, reason } => row(
                    "重跑",
                    format!("回到第 {to_step} 步之前"),
                    reason.clone(),
                    e.seq,
                    "工作目錄已還原".into(),
                ),
                EventBody::DirectiveCheck { verdict, rule, .. } if verdict != "allow" => row(
                    "裁決",
                    format!("動作 {verdict}"),
                    rule.clone().unwrap_or_else(|| "條文".into()),
                    e.seq,
                    "—".into(),
                ),
                EventBody::DelegateResult {
                    child,
                    status,
                    spent,
                    ..
                } => row(
                    "委派",
                    format!("子任務 {child} 回報"),
                    format!("花費 {spent}"),
                    e.seq,
                    status.clone(),
                ),
                EventBody::TaskEnd { outcome } => row(
                    "結束",
                    format!("{outcome:?}"),
                    match outcome {
                        TaskOutcome::Success => "完成並通過檢查".into(),
                        _ => "見交接包".into(),
                    },
                    e.seq,
                    format!("{} 步、花費 {}", st.acting_steps(), st.spent),
                ),
                _ => continue,
            };
            rows.push(r);
        }
        // Info: (20261219 - Luphia) 模型的決策性行動（轉向、委派、放棄、完成）
        for s in st.visible() {
            let Some(a) = s.action.as_deref() else {
                continue;
            };
            let obs = s.observation.as_deref().unwrap_or("");
            let r = match ModelAction::parse(a) {
                Ok(ModelAction::Pivot {
                    dead_ends, next, ..
                }) => row(
                    "轉向",
                    format!("改試：{}", next.join("；")),
                    format!("走不通：{}", dead_ends.join("；")),
                    s.seq,
                    obs.into(),
                ),
                Ok(ModelAction::Delegate { brief, .. }) => row(
                    "委派",
                    format!("派出子任務：{}", one_line(&brief, 80)),
                    "交給 fresh 子任務".into(),
                    s.seq,
                    obs.into(),
                ),
                Ok(ModelAction::Abandon { reason, .. }) => {
                    row("放棄", "判斷無法完成".into(), reason, s.seq, obs.into())
                }
                Ok(ModelAction::Done { summary }) => row(
                    "交付",
                    "宣告完成".into(),
                    one_line(&summary, 120),
                    s.seq,
                    if obs.is_empty() {
                        "已接受".into()
                    } else {
                        obs.into()
                    },
                ),
                _ => continue,
            };
            rows.push(r);
        }
        rows.sort_by_key(|(seq, _)| *seq);
        // Info: (20261219 - Luphia) 自我稽核：證據必須是這個任務的事件
        let own: HashSet<u64> = self
            .log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(id))
            .map(|e| e.seq)
            .collect();
        let before = rows.len();
        let rows: Vec<DecisionRow> = rows
            .into_iter()
            .map(|(_, r)| r)
            .filter(|r| !r.evidence.is_empty() && r.evidence.iter().all(|e| own.contains(e)))
            .collect();
        let dropped = before - rows.len();
        Ok((rows, dropped))
    }

    /// Info: (20261219 - Luphia) 任務結束時：符合門檻的任務寫決策紀錄。
    pub(crate) fn write_decision_log(&mut self, now: u64, id: &str) -> Result<(), KernelError> {
        let st = self.task(id)?;
        let long = st.acting_steps() > LOG_STEPS || now.saturating_sub(st.started_at) > LOG_SECS;
        if !(long || unattended(&st.from)) {
            return Ok(());
        }
        let (rows, dropped) = self.decision_log(id)?;
        let text = markdown(id, &rows, dropped);
        std::fs::write(self.workdir(id).join(DECISIONS_FILE), &text)?;
        let content = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            Some(id),
            EventBody::DecisionLog {
                content,
                rows: rows.len() as u32,
            },
        )?;
        Ok(())
    }
}

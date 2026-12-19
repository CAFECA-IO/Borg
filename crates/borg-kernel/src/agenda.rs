//! Info: (20261219 - Luphia)
//! 驅力與主動議程（PLAN §5；主人決定 2026-11-14：第一版只開「維護」與「成長」，一天 1 nanite，預設開啟）。
//!
//! 心跳時、沒有進行中的任務才看議程，分兩層（PLAN §5「議程決定分兩層」）：
//! 1. **規則**（不呼叫模型、不花錢）：
//!    - 維護：先做不必思考的整理（重建檢索索引、清掉失敗重現的暫存）；磁碟剩不到 1 GB → 清理任務；
//!      有過期或有爭議的 knowledge 頁 → 重新驗證一頁。
//!    - 成長：`mind/proposals/` 有待處理的提案（教訓、升級、創新）→ 落實一個。
//! 2. 規則認為值得做時才發起主動任務（`from = drive:<驅力>`），由模型執行；同時只有一個。
//!
//! - **花費上限**：當天（UTC）所有主動任務的推論花費合計不超過 `agenda_daily`；任務的預算是當天剩下的額度。
//! - **成長任務的產出要過修正閘門**：工具經 `tool save`；playbook、knowledge、提示詞的修改寫在工作目錄的
//!   `PROPOSED/<基因組內的路徑>`，任務成功結束時 Kernel 逐一以 [`Kernel::apply_change`] 套用。
//! - 提案的狀態：`pending` → `in_progress`（`task:` 記任務）→ `applied` 或 `failed`。

use crate::{Kernel, KernelError};
use borg_events::{EventBody, Priority, TaskOutcome};
use borg_mind::lessons::field;

/// Info: (20261219 - Luphia) 主動任務的 `from` 前綴。
pub const DRIVE_FROM: &str = "drive:";
/// Info: (20261219 - Luphia) 成長任務放待套用檔案的目錄（工作目錄內）。
pub const PROPOSED_DIR: &str = "PROPOSED";
/// Info: (20261219 - Luphia) 剩下的磁碟空間低於這個值（MB）就發起清理。
const DISK_LOW_MB: u64 = 1024;
/// Info: (20261219 - Luphia) 同一頁的重新驗證，隔多久才再排一次。
const RETRY_SECS: u64 = 7 * 86_400;

/// Info: (20261219 - Luphia) 一次議程的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Agenda {
    /// Info: (20261219 - Luphia) 沒有值得做的事。
    Idle,
    /// Info: (20261219 - Luphia) 今天的主動花費已達上限。
    OverBudget,
    /// Info: (20261219 - Luphia) 發起了主動任務。
    Started { task: String, drive: String },
}

fn set_field(md: &str, key: &str, value: &str) -> String {
    let Some(rest) = md.strip_prefix("---\n") else {
        return md.to_owned();
    };
    let Some(end) = rest.find("\n---") else {
        return md.to_owned();
    };
    let mut lines: Vec<String> = rest[..end]
        .lines()
        .filter(|l| l.split(':').next().map(str::trim) != Some(key))
        .map(str::to_owned)
        .collect();
    lines.push(format!("{key}: {value}"));
    format!("---\n{}{}", lines.join("\n"), &rest[end..])
}

impl Kernel {
    /// Info: (20261219 - Luphia) 今天（UTC）主動任務的推論花費（micro-nanite；生存任務另計）。
    pub fn proactive_spent_today(&self, now: u64) -> u64 {
        self.drive_spent_today(now, |f| {
            f.starts_with(DRIVE_FROM) && f != crate::survival::SURVIVAL_FROM
        })
    }

    /// Info: (20261219 - Luphia) 今天的主動額度：上一次財務反思判定要收緊時減半（PLAN §7.4「調整驅力權重」）。
    pub fn agenda_daily_now(&self) -> u64 {
        let tighten = self
            .log
            .events()
            .iter()
            .rev()
            .find_map(|e| match &e.body {
                EventBody::Finance { tighten, .. } => Some(*tighten),
                _ => None,
            })
            .unwrap_or(false);
        if tighten {
            self.cfg.agenda_daily / 2
        } else {
            self.cfg.agenda_daily
        }
    }

    /// Info: (20261219 - Luphia) 今天（UTC）`from` 符合條件的任務的推論花費。
    pub(crate) fn drive_spent_today(&self, now: u64, pick: impl Fn(&str) -> bool) -> u64 {
        let day = now - now % 86_400;
        let drive: std::collections::HashSet<&str> = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(&e.body, EventBody::TaskStart { from, .. } if pick(from)))
            .filter_map(|e| e.task.as_deref())
            .collect();
        self.log
            .events()
            .iter()
            .filter(|e| e.ts >= day)
            .filter(|e| {
                e.task.as_deref().is_some_and(|t| {
                    drive
                        .iter()
                        .any(|d| t == *d || t.starts_with(&format!("{d}.")))
                })
            })
            .filter_map(|e| match &e.body {
                EventBody::Infer { cost, .. } => Some(*cost),
                _ => None,
            })
            .sum()
    }

    /// Info: (20261219 - Luphia) 心跳時（閒置才呼叫）：依驅力挑一件主動工作。
    pub fn agenda(&mut self, now: u64) -> Result<Agenda, KernelError> {
        if !self.cfg.agenda
            || self.standstill.is_some()
            || self.paused
            || !self.active_tasks().is_empty()
        {
            return Ok(Agenda::Idle);
        }
        // Info: (20261219 - Luphia) 維護：不必思考的整理
        let _ = self.memory_index();
        let _ = std::fs::remove_dir_all(self.cfg.state_dir.join("repro"));
        // Info: (20261219 - Luphia) 生存驅力（PLAN §5.3）：權重最高，花費另計在 `survival_daily` 之內
        if let Some(request) = self.survival_candidate(now) {
            let used = self.drive_spent_today(now, |f| f == crate::survival::SURVIVAL_FROM);
            let left = self.cfg.survival_daily.saturating_sub(used);
            if left > 0 {
                let id = self.create_task_with_priority(
                    now,
                    &request,
                    crate::survival::SURVIVAL_FROM,
                    None,
                    Some(left),
                    Priority::High,
                )?;
                return Ok(Agenda::Started {
                    task: id,
                    drive: "survival".into(),
                });
            }
        }
        let left = self
            .agenda_daily_now()
            .saturating_sub(self.proactive_spent_today(now));
        if left == 0 {
            return Ok(Agenda::OverBudget);
        }
        let candidates = self.agenda_candidates(now);
        let Some((drive, request, proposal)) = candidates.into_iter().next() else {
            return Ok(Agenda::Idle);
        };
        let from = format!("{DRIVE_FROM}{drive}");
        // Info: (20261219 - Luphia) 學習的練習：步數照題目，預算不超過議程剩下的
        let steps = self.practice_steps(&drive);
        let id =
            self.create_task_with_priority(now, &request, &from, steps, Some(left), Priority::Low)?;
        self.prepare_practice(&id, &from)?;
        if let Some(p) = proposal {
            let path = self.cfg.genome_dir.join("mind/proposals").join(&p);
            if let Ok(md) = std::fs::read_to_string(&path) {
                let md = set_field(&set_field(&md, "status", "in_progress"), "task", &id);
                std::fs::write(&path, md)?;
            }
        }
        Ok(Agenda::Started { task: id, drive })
    }

    /// Info: (20261219 - Luphia) 規則層：(驅力, 任務說明, 提案檔名)，依優先順序。
    fn agenda_candidates(&self, now: u64) -> Vec<(String, String, Option<String>)> {
        let mut out = Vec::new();
        if self.cfg.drives.iter().any(|d| d == "maintenance") {
            let body = borg_organs::sense_self(&self.cfg.work_root);
            if body.disk_free_mb.is_some_and(|f| f < DISK_LOW_MB) {
                out.push((
                    "maintenance".into(),
                    "維護身體：磁碟剩不到 1 GB。找出佔用最多空間、可以安全刪除的暫存檔與舊的任務工作目錄（先列出清單確認，不刪基因組與 state/），清出空間後回報清了多少。".into(),
                    None,
                ));
            }
            // Info: (20261219 - Luphia) 7 天內已經處理過的頁不再排（避免查不到來源時每次心跳都重來）
            let recent: Vec<String> = self
                .log
                .events()
                .iter()
                .filter(|e| now.saturating_sub(e.ts) < RETRY_SECS)
                .filter(|e| matches!(&e.body, EventBody::TaskStart { from, .. } if from == "drive:maintenance"))
                .filter_map(|e| e.task.as_deref())
                .filter_map(|t| self.task(t).ok().map(|s| s.request))
                .collect();
            let stale: Vec<String> = self
                .knowledge_needing_check()
                .into_iter()
                .filter(|p| !recent.iter().any(|r| r.contains(p.as_str())))
                .collect();
            if let Some(p) = stale.first() {
                out.push((
                    "maintenance".into(),
                    format!(
                        "維護知識：{p} 標為過期或有爭議（PLAN §9.7.2）。查原始來源重新驗證這一頁；確認正確就把修正後的整頁（frontmatter 的 status 改為 verified、附 sources 與實測主張）寫到工作目錄的 {PROPOSED_DIR}/{p}，查不到就在回報中說明。"
                    ),
                    None,
                ));
            }
        }
        // Info: (20261219 - Luphia) 冬眠（PLAN §7.4）：會花 nanite 的成長與學習暫停
        if self.hibernating() {
            return out;
        }
        if self.cfg.drives.iter().any(|d| d == "learning") {
            if let Some((drive, request)) = self.learning_candidate() {
                out.push((drive, request, None));
            }
        }
        if self.cfg.drives.iter().any(|d| d == "growth") {
            for (name, md) in self.proposals() {
                if field(&md, "status") != Some("pending") {
                    continue;
                }
                let route = field(&md, "route").unwrap_or("");
                let how = if route.starts_with("tool:") {
                    "以 tool new 建立或修改工具，tool test 通過後 tool save 存入（存入時會再跑一次自我測試）。"
                } else {
                    "要修改的 playbook、knowledge 或提示詞，把修改後的整個檔案寫到工作目錄的 PROPOSED/<基因組內的路徑>（例如 PROPOSED/mind/playbooks/data.md）；任務成功結束時由 Kernel 經修正閘門套用。"
                };
                let body = md
                    .strip_prefix("---\n")
                    .and_then(|r| r.split_once("\n---").map(|(_, b)| b.trim().to_owned()))
                    .unwrap_or(md.clone());
                out.push((
                    "growth".into(),
                    format!("成長：落實提案 {name}（去處 {route}）。\n\n{body}\n\n做法：{how}不需要落實或做不到時說明理由。"),
                    Some(name),
                ));
                break;
            }
        }
        out
    }

    /// Info: (20261219 - Luphia) 過期或有爭議的 knowledge 頁。
    fn knowledge_needing_check(&self) -> Vec<String> {
        let mut v = Vec::new();
        let mut stack = vec![self.cfg.genome_dir.join("knowledge")];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "md") {
                    let md = std::fs::read_to_string(&p).unwrap_or_default();
                    if matches!(field(&md, "status"), Some("stale" | "disputed")) {
                        if let Ok(rel) = p.strip_prefix(&self.cfg.genome_dir) {
                            v.push(rel.display().to_string());
                        }
                    }
                }
            }
        }
        v.sort();
        v
    }

    /// Info: (20261219 - Luphia) 主動任務結束：套用 `PROPOSED/` 的檔案（成功時）、更新提案狀態。
    pub(crate) fn finish_drive(
        &mut self,
        now: u64,
        id: &str,
        outcome: TaskOutcome,
    ) -> Result<(), KernelError> {
        let state = self.task(id)?;
        if !state.from.starts_with(DRIVE_FROM) {
            return Ok(());
        }
        if crate::learning::is_practice(&state.from) {
            return self.finish_practice(now, id, outcome);
        }
        let mut applied = Vec::new();
        let mut errors = Vec::new();
        if outcome == TaskOutcome::Success {
            let root = self.workdir(id).join(PROPOSED_DIR);
            let mut stack = vec![root.clone()];
            let mut files = Vec::new();
            while let Some(d) = stack.pop() {
                for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        stack.push(p);
                    } else if let Ok(rel) = p.strip_prefix(&root) {
                        files.push((rel.display().to_string(), p.clone()));
                    }
                }
            }
            files.sort();
            for (rel, p) in files {
                let content = std::fs::read_to_string(&p).unwrap_or_default();
                let scope = if rel.starts_with("knowledge/") {
                    format!("knowledge:{rel}")
                } else if let Some(pb) = rel
                    .strip_prefix("mind/playbooks/")
                    .and_then(|x| x.strip_suffix(".md"))
                {
                    let pid = borg_mind::Playbook::parse(&content)
                        .map(|p| p.id)
                        .unwrap_or_else(|_| pb.to_owned());
                    format!("playbook:{pid}")
                } else {
                    "mind".into()
                };
                match self.apply_change(now, &rel, &content, &scope, &format!("主動任務 {id}"))
                {
                    Ok(c) => applied.push(format!("{rel}（{c}）")),
                    Err(e) => errors.push(e.to_string()),
                }
            }
            for e in &errors {
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Failure {
                        step: 0,
                        reason: format!("correction gate: {e}"),
                    },
                )?;
            }
        }
        // Info: (20261219 - Luphia) 提案的狀態
        for (name, md) in self.proposals() {
            if field(&md, "task") != Some(id) {
                continue;
            }
            let status = if outcome == TaskOutcome::Success && errors.is_empty() {
                "applied"
            } else {
                "failed"
            };
            let md = set_field(&md, "status", status);
            std::fs::write(self.cfg.genome_dir.join("mind/proposals").join(name), md)?;
        }
        let _ = applied;
        Ok(())
    }
}

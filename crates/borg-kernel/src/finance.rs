//! Info: (20261219 - Luphia)
//! 財務反思在 Kernel 的部分（PLAN §7.4、§7.5；規則在 `borg_mind::finance`）：睡眠時對帳，不呼叫模型。
//!
//! - 期間：上一次 `Finance` 事件之後到現在；期初的餘額與主人累計的撥款、提領取自上一次的事件。
//! - 每個在這段期間結束的任務：來源、成功與否、推論花費（含子任務）、別人實際付的（`Interaction`）、
//!   放進 outbox 的單元數（`Contribution`）。
//! - 結果：接在成長報告後面、寫進 `memory/notes/finance.md`（drone 平時讀得到）、記一筆 `Finance` 事件；
//!   自己的盈虧為負而且有主動花費時，下一天的主動額度減半（`Kernel::agenda_daily_now`）。
//! - 沒有鏈上生命狀態（模擬鏈沒設定、鏈連不上而且沒有上一次的狀態）時不做。

use crate::task::DELEGATE_FROM;
use crate::{Kernel, KernelError};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::finance::{self as fin, Period, TaskLine};
use std::collections::HashMap;

pub const FINANCE_NOTE: &str = "memory/notes/finance.md";

impl Kernel {
    pub(crate) fn finance_reflect(
        &mut self,
        now: u64,
        since_sleep: u64,
    ) -> Result<Option<String>, KernelError> {
        let life = match self.chain.life(&self.cfg.drone_id) {
            Ok(Some(l)) => l,
            _ => match &self.last_life {
                Some(l) => l.clone(),
                None => return Ok(None),
            },
        };
        // Info: (20261219 - Luphia) 上一次的對帳
        let prev = self.log.events().iter().rev().find_map(|e| match &e.body {
            EventBody::Finance {
                epoch,
                net,
                funded,
                withdrawn,
                ..
            } => Some((e.seq + 1, *epoch, *net, *funded, *withdrawn)),
            _ => None,
        });
        let since = prev.map_or(since_sleep, |p| p.0);
        // Info: (20261219 - Luphia) 任務 → 來源；子任務的花費記在最上層的任務
        let mut from: HashMap<String, String> = HashMap::new();
        for e in self.log.events() {
            if let (Some(t), EventBody::TaskStart { from: f, .. }) = (e.task.as_deref(), &e.body) {
                from.insert(t.to_owned(), f.clone());
            }
        }
        let root = |t: &str| -> String {
            let mut cur = t.to_owned();
            loop {
                let is_child = from.get(&cur).is_some_and(|f| {
                    f.starts_with(DELEGATE_FROM) && !f.starts_with("delegate:sleep")
                });
                match (is_child, cur.rsplit_once('.')) {
                    (true, Some((parent, _))) if from.contains_key(parent) => {
                        cur = parent.to_owned()
                    }
                    _ => return cur,
                }
            }
        };
        let mut lines: HashMap<String, TaskLine> = HashMap::new();
        let mut ended: Vec<String> = Vec::new();
        for e in self.log.events().iter().filter(|e| e.seq >= since) {
            let Some(t) = e.task.as_deref() else { continue };
            // Info: (20261219 - Luphia) 階段、檢查等標籤（`<任務>.frontier`…）也歸到那個任務
            let owner = if from.contains_key(t) {
                root(t)
            } else {
                match t.split_once('.') {
                    Some((head, _)) if from.contains_key(head) => root(head),
                    _ => continue,
                }
            };
            let l = lines.entry(owner.clone()).or_default();
            match &e.body {
                EventBody::Infer { cost, .. } => l.cost += *cost,
                EventBody::Interaction { paid, .. } => l.paid += *paid,
                EventBody::Contribution { .. } => l.units += 1,
                EventBody::TaskEnd { outcome } if t == owner => {
                    l.ok = *outcome == TaskOutcome::Success;
                    ended.push(owner);
                }
                _ => {}
            }
        }
        let tasks: Vec<TaskLine> = lines
            .into_iter()
            .filter(|(t, l)| ended.contains(t) || l.cost > 0)
            .map(|(t, l)| TaskLine {
                from: match from.get(&t).map(String::as_str) {
                    Some(f) if f.starts_with("delegate:sleep") => "sleep".into(),
                    Some(f) => f.to_owned(),
                    None => String::new(),
                },
                ..l
            })
            .collect();
        let net_to = life.balance as i128 - life.debt as i128;
        let (funded_total, withdrawn_total) = (life.funded as i128, life.withdrawn as i128);
        let needed = (life.score_needed_half / 2).max(1) as i128;
        let period = Period {
            epoch_from: prev.map_or(life.epoch, |p| p.1),
            epoch_to: life.epoch,
            net_from: prev.map(|p| p.2),
            net_to,
            funded: prev.map_or(0, |p| funded_total - p.3),
            withdrawn: prev.map_or(0, |p| withdrawn_total - p.4),
            regen_fee: life.regen_fee as i128,
            // Info: (20261219 - Luphia) 達標可領的身份獎勵至少等於再生費（思考津貼另計，不估）
            unit_value: life.regen_fee as i128 / needed,
            tasks,
        };
        let r = fin::reflect(&period);
        let text = fin::render(&r);
        let report = self.blobs.put(text.as_bytes())?;
        let p = self.cfg.genome_dir.join(FINANCE_NOTE);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(
            &p,
            format!(
                "# 財務反思（第 {} 期）\n\n每次睡眠由 Kernel 對帳後覆寫；接案、選題與主動工作前先看這一頁。\n\n{}",
                life.epoch,
                text.trim_start_matches("## 財務反思\n\n")
            ),
        )?;
        self.log.append(
            now,
            None,
            EventBody::Finance {
                report,
                epoch: life.epoch,
                net: net_to,
                funded: funded_total,
                withdrawn: withdrawn_total,
                own_net: r.own_net.unwrap_or(0),
                spent: r.spent,
                tighten: r.tighten,
            },
        )?;
        Ok(Some(text))
    }
}

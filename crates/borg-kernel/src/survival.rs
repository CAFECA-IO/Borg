//! Info: (20261219 - Luphia)
//! 生存監視器在 Kernel 的部分（PLAN §5.3、§7.4；規則在 `borg_mind::survival`）。
//!
//! - 每次心跳讀鏈上的生命狀態（`Chain::life`；模擬鏈沒有設定時不做），算出等級；等級、冬眠或期數改變時記
//!   `Survival` 事件（紅色就是 `survival_alert`，主人以事件訂閱收到）。
//! - **上下文標頭**的第一項是生存警戒（綠色而且沒有冬眠時不放）；由日誌推導，重播時相同。
//! - **生存驅力**：黃、紅色或今天還沒達到貢獻門檻時，主動議程先發起「補足今日貢獻」的任務（主人沒有禁止
//!   `data.contribute` 才發起），花費另計在 `survival_daily` 之內。
//! - **冬眠**（餘額低於 7 天再生費）：成長與學習的主動任務暫停（維護的規則層照常）。
//! - **紅色搶占**：主人交辦的任務暫停（保存進度、記一次 `Failure` 說明「因生存暫停」），恢復到黃或綠色後
//!   接著做；值勤與生存任務不暫停。第一次進入紅色時寫進 `memory/notes/survival.md`。
//! - 收入缺口以每期最後一筆 `Survival` 的餘額相減，先扣掉主人累計的撥款、加回提領（鏈有提供時），撥款不會
//!   掩蓋缺口、提領不會被當成虧損。待審風險（`reject` 比例）等抽樣審核接上後再算。

use crate::{Kernel, KernelError};
use borg_events::{Event, EventBody};
use borg_mind::survival::{self as sv, Inputs, Level, Status};
use borg_types::{Action, ActionClass};

/// Info: (20261219 - Luphia) 生存任務的 `from`。
pub const SURVIVAL_FROM: &str = "drive:survival";

/// Info: (20261219 - Luphia) 日誌中最後一筆生存狀態的標頭（重播用同一份）。
pub fn header_from(events: &[Event]) -> Option<String> {
    events.iter().rev().find_map(|e| match &e.body {
        EventBody::Survival {
            level,
            runway_days,
            reasons,
            hibernate,
            ..
        } => Some(sv::header(&Status {
            level: Level::parse(level).unwrap_or(Level::Green),
            runway_days: *runway_days,
            reasons: reasons.clone(),
            hibernate: *hibernate,
            contribution_short: false,
            zones: Default::default(),
        })),
        _ => None,
    })?
}

impl Kernel {
    /// Info: (20261219 - Luphia) 最近一次計算的生存狀態。
    pub fn survival_status(&self) -> Option<&Status> {
        self.survival.as_ref()
    }

    pub(crate) fn contribute_allowed(&self) -> bool {
        let a = Action::new(ActionClass::PublicCommit, "data.contribute")
            .with_attr("type", "sft")
            .with_attr("domain", "general")
            .with_attr("lang", "zh-TW");
        self.engine.as_ref().is_some_and(|e| {
            !matches!(
                e.evaluate(&a, Default::default()),
                borg_directive::Verdict::Forbid { .. }
            )
        })
    }

    /// Info: (20261219 - Luphia) 心跳時：讀生命狀態、算等級、需要時記事件。
    pub(crate) fn check_survival(&mut self, now: u64) -> Result<(), KernelError> {
        let life = match self.chain.life(&self.cfg.drone_id) {
            Ok(Some(l)) => {
                self.offline_since = None;
                l
            }
            Ok(None) => return Ok(()),
            Err(_) => {
                self.offline_since.get_or_insert(now);
                match &self.last_life {
                    Some(l) => l.clone(),
                    None => return Ok(()),
                }
            }
        };
        self.last_life = Some(life.clone());
        // Info: (20261219 - Luphia) 每期最後的餘額 → 淨變化
        // Info: (20261219 - Luphia) 扣掉主人累計的撥款、加回提領：比較的是 drone 自己的盈虧（PLAN §7.5），撥款不會掩蓋收入缺口
        let mut last: std::collections::BTreeMap<u64, i128> = std::collections::BTreeMap::new();
        for e in self.log.events() {
            if let EventBody::Survival {
                balance,
                epoch,
                funded,
                withdrawn,
                ..
            } = &e.body
            {
                last.insert(*epoch, *balance - *funded + *withdrawn);
            }
        }
        last.insert(
            life.epoch,
            life.balance as i128 - life.debt as i128 - life.funded as i128 + life.withdrawn as i128,
        );
        let vals: Vec<i128> = last.values().copied().collect();
        let net: Vec<i128> = vals.windows(2).map(|w| w[1] - w[0]).collect();
        let disk_low = borg_organs::sense_self(&self.cfg.work_root)
            .disk_free_mb
            .is_some_and(|f| f < 1024);
        let s = sv::assess(&Inputs {
            balance: life.balance as i128,
            debt: life.debt as i128,
            regen_fee: life.regen_fee as i128,
            death_line: 3 * life.regen_fee as i128,
            pledged: 0,
            score_half: life.score_half,
            score_needed_half: life.score_needed_half,
            blocks_left: life.blocks_left(),
            contribute_allowed: self.contribute_allowed(),
            net_by_epoch: net,
            reject_ratio: 0.0,
            offline_secs: self.offline_since.map_or(0, |t| now.saturating_sub(t)),
            disk_low,
        });
        let prev = self.log.events().iter().rev().find_map(|e| match &e.body {
            EventBody::Survival {
                level,
                hibernate,
                epoch,
                ..
            } => Some((level.clone(), *hibernate, *epoch)),
            _ => None,
        });
        let changed = prev
            .as_ref()
            .is_none_or(|(l, h, e)| l != s.level.as_str() || *h != s.hibernate || *e != life.epoch);
        if changed {
            let entering_red =
                s.level == Level::Red && prev.as_ref().is_none_or(|(l, _, _)| l != "red");
            self.log.append(
                now,
                None,
                EventBody::Survival {
                    level: s.level.as_str().into(),
                    runway_days: s.runway_days,
                    reasons: s.reasons.clone(),
                    hibernate: s.hibernate,
                    balance: life.balance as i128 - life.debt as i128,
                    epoch: life.epoch,
                    funded: life.funded as i128,
                    withdrawn: life.withdrawn as i128,
                },
            )?;
            if entering_red {
                // Info: (20261219 - Luphia) 從瀕死中學習（PLAN §5.3）：原因寫進 memory，睡眠時據此調整習慣
                let p = self.cfg.genome_dir.join("memory/notes/survival.md");
                if let Some(d) = p.parent() {
                    std::fs::create_dir_all(d)?;
                }
                let mut text = std::fs::read_to_string(&p).unwrap_or_else(|_| {
                    "# 紅色警戒紀錄\n\n每次進入紅色警戒的原因；睡眠時檢討怎麼脫困、平時的習慣要怎麼調整。\n\n".into()
                });
                text.push_str(&format!(
                    "- 第 {} 期（事件 #{}）：{}\n",
                    life.epoch,
                    self.log.len().saturating_sub(1),
                    s.reasons.join("；")
                ));
                std::fs::write(&p, text)?;
            }
        }
        self.survival = Some(s);
        Ok(())
    }

    /// Info: (20261219 - Luphia) 紅色警戒時暫停的任務：主人與雇主交辦的（值勤、生存與其他主動任務不暫停）。
    pub(crate) fn survival_preempts(&self, from: &str) -> bool {
        self.survival
            .as_ref()
            .is_some_and(|s| s.level == Level::Red)
            && (from == "owner" || borg_mind::hire::is_employer(from))
    }

    /// Info: (20261219 - Luphia) 冬眠時暫停的主動驅力（會花 nanite 的成長與學習）。
    pub(crate) fn hibernating(&self) -> bool {
        self.survival.as_ref().is_some_and(|s| s.hibernate)
    }

    /// Info: (20261219 - Luphia) 生存驅力的候選：黃、紅色或今天還沒達到門檻，而且主人沒有禁止貢獻。
    pub(crate) fn survival_candidate(&self, now: u64) -> Option<String> {
        let s = self.survival.as_ref()?;
        let need = s.level != Level::Green || s.contribution_short;
        if !need || !self.contribute_allowed() {
            return None;
        }
        let head = format!(
            "生存（警戒{}，續航 {:.1} 天）：補足今日貢獻。",
            s.level.label(),
            s.runway_days
        );
        let honest = "不要造假、抄襲或重複：被判 reject 或 flag 只會加速餓死。";
        if self.last_life.as_ref().is_some_and(|l| l.maturing()) {
            // Info: (20261219 - Luphia) 成熟期：先做入門練習（題目依帳戶與當期產生）
            return Some(format!(
                "{head}{}\n{honest}",
                borg_mind::starter::brief(&self.cfg.drone_id, self.starter_day(now))
            ));
        }
        Some(format!(
            "{head}照「貢獻訓練資料單元」的 playbook，從最近驗證過的事實或任務成果中挑一個 Collective 模型可能答不出或答錯的題目，寫成單元並以 tool contribute 送出。{honest}"
        ))
    }
}

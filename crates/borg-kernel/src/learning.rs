//! Info: (20261219 - Luphia)
//! 學習議程在 Kernel 的部分（PLAN §9.1；規則在 `borg_mind::learning`）。
//!
//! - **練習**：「學習」驅力開啟時，主動議程挑一份還在進行的議程與下一題，發起主動任務
//!   （`drive:learning:<能力>:<題目>`），把題目的設定檔放進工作目錄、步數上限照題目。花費同樣算在當天的主動
//!   額度內，另外不超過議程的 `budget`。
//! - **評分**：練習任務結束時，Kernel 在工作目錄經行動管線執行題目的檢查指令（不裁決；需要裁決的不執行），
//!   任務成功而且檢查通過才算過，記 `Practice` 事件。達到通過標準就把議程標為 `passed`。
//! - **成長報告**：睡眠時列出每份議程的進度（「學會了什麼、還不會什麼」）。
//! - 練習題用離線後備模型（PLAN §9.1）要等 Pool 能指定路由，目前照一般的 Locutus。

use crate::agenda::DRIVE_FROM;
use crate::{Kernel, KernelError};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::learning::{assess, next_exercise, Agenda, Exercise, ACTIVE, PASSED};

/// Info: (20261219 - Luphia) 學習練習任務的 `from` 前綴。
pub const LEARNING_FROM: &str = "drive:learning:";

impl Kernel {
    /// Info: (20261219 - Luphia) 所有學習議程（`memory/notes/learn-*.md`，依能力名稱排序）。
    pub fn learning_agendas(&self) -> Vec<Agenda> {
        let dir = self.cfg.genome_dir.join("memory/notes");
        let mut v: Vec<Agenda> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with("learn-"))
            .filter_map(|e| Agenda::parse(&std::fs::read_to_string(e.path()).ok()?))
            .collect();
        v.sort_by(|a, b| a.ability.cmp(&b.ability));
        v
    }

    /// Info: (20261219 - Luphia) 建立學習議程（主人交辦或驅力發現時）。題目另外放在 `knowledge/<能力>/exercises/`。
    pub fn create_learning_agenda(&self, a: &Agenda) -> Result<(), KernelError> {
        if !borg_mind::learning::valid_ability(&a.ability) {
            return Err(KernelError::Invalid(format!(
                "bad ability name {}",
                a.ability
            )));
        }
        let p = self.cfg.genome_dir.join(a.path());
        std::fs::create_dir_all(p.parent().unwrap_or(&self.cfg.genome_dir))?;
        std::fs::create_dir_all(self.cfg.genome_dir.join(a.exercises_dir()))?;
        std::fs::write(p, a.to_markdown())?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 議程的練習題（依檔名排序；壞掉的略過）。
    pub fn exercises(&self, a: &Agenda) -> Vec<Exercise> {
        let dir = self.cfg.genome_dir.join(a.exercises_dir());
        let mut files: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "toml"))
            .collect();
        files.sort();
        files
            .iter()
            .filter_map(|p| {
                let id = p.file_stem()?.to_string_lossy().into_owned();
                Exercise::parse(&id, &std::fs::read_to_string(p).ok()?).ok()
            })
            .collect()
    }

    /// Info: (20261219 - Luphia) 練習紀錄：(題目, 是否通過)，依時間排序。
    pub fn practice_history(&self, ability: &str) -> Vec<(String, bool)> {
        self.log
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::Practice {
                    ability: a,
                    exercise,
                    passed,
                } if a == ability => Some((exercise.clone(), *passed)),
                _ => None,
            })
            .collect()
    }

    /// Info: (20261219 - Luphia) 這份議程的練習已花的推論費（micro-nanite）。
    fn learning_spent(&self, ability: &str) -> u64 {
        let prefix = format!("{LEARNING_FROM}{ability}:");
        let tasks: std::collections::HashSet<&str> = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(&e.body, EventBody::TaskStart { from, .. } if from.starts_with(&prefix)))
            .filter_map(|e| e.task.as_deref())
            .collect();
        self.log
            .events()
            .iter()
            .filter(|e| e.task.as_deref().is_some_and(|t| tasks.contains(t)))
            .filter_map(|e| match &e.body {
                EventBody::Infer { cost, .. } => Some(*cost),
                _ => None,
            })
            .sum()
    }

    /// Info: (20261219 - Luphia) 學習驅力的候選：(驅力, 任務說明)。議程的預算用完的略過。
    pub(crate) fn learning_candidate(&self) -> Option<(String, String)> {
        for a in self.learning_agendas() {
            if a.status != ACTIVE || (a.budget > 0 && self.learning_spent(&a.ability) >= a.budget) {
                continue;
            }
            let ex = self.exercises(&a);
            let ids: Vec<String> = ex.iter().map(|e| e.id.clone()).collect();
            let Some(next) = next_exercise(&ids, &self.practice_history(&a.ability)) else {
                continue;
            };
            let e = ex.iter().find(|e| e.id == next)?;
            return Some((
                format!("learning:{}:{}", a.ability, e.id),
                format!(
                    "學習議程「{}」（{}）的練習題 {}：\n\n{}\n\n完成後會以題目的通過條件自動檢查。卡住時先查 knowledge；學到的做法可以整理成 knowledge 頁或工具。",
                    a.ability, a.goal, e.id, e.request
                ),
            ));
        }
        None
    }

    /// Info: (20261219 - Luphia) 練習任務建立後：放進題目的設定檔。回傳題目的步數上限。
    pub(crate) fn prepare_practice(&self, id: &str, from: &str) -> Result<(), KernelError> {
        let Some((ability, ex)) = from
            .strip_prefix(LEARNING_FROM)
            .and_then(|r| r.split_once(':'))
        else {
            return Ok(());
        };
        let Some(a) = self
            .learning_agendas()
            .into_iter()
            .find(|a| a.ability == ability)
        else {
            return Ok(());
        };
        let Some(e) = self.exercises(&a).into_iter().find(|e| e.id == ex) else {
            return Ok(());
        };
        let wd = self.workdir(id);
        for s in &e.setup {
            let p = wd.join(&s.path);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(p, &s.content)?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 練習題的步數上限（建立任務前查）。
    pub(crate) fn practice_steps(&self, drive: &str) -> Option<u32> {
        let (ability, ex) = drive.strip_prefix("learning:")?.split_once(':')?;
        let a = self
            .learning_agendas()
            .into_iter()
            .find(|a| a.ability == ability)?;
        self.exercises(&a)
            .into_iter()
            .find(|e| e.id == ex)
            .map(|e| e.max_steps)
    }

    /// Info: (20261219 - Luphia) 練習任務結束：檢查、記錄、更新議程狀態。
    pub(crate) fn finish_practice(
        &mut self,
        now: u64,
        id: &str,
        outcome: TaskOutcome,
    ) -> Result<(), KernelError> {
        let st = self.task(id)?;
        let Some((ability, ex)) = st
            .from
            .strip_prefix(LEARNING_FROM)
            .and_then(|r| r.split_once(':'))
            .map(|(a, e)| (a.to_owned(), e.to_owned()))
        else {
            return Ok(());
        };
        let Some(mut a) = self
            .learning_agendas()
            .into_iter()
            .find(|x| x.ability == ability)
        else {
            return Ok(());
        };
        let Some(e) = self.exercises(&a).into_iter().find(|x| x.id == ex) else {
            return Ok(());
        };
        let passed = outcome == TaskOutcome::Success && {
            let wd = self.workdir(id);
            let genome = self.cfg.genome_dir.clone();
            self.rerun(
                now,
                &format!("{id}.check"),
                0,
                &[],
                Some(&e.check.run),
                &wd,
                &genome,
            )? == Some(true)
        };
        self.log.append(
            now,
            Some(id),
            EventBody::Practice {
                ability: ability.clone(),
                exercise: ex,
                passed,
            },
        )?;
        let ids: Vec<String> = self.exercises(&a).iter().map(|e| e.id.clone()).collect();
        let r = assess(&ids, &self.practice_history(&ability), a.target);
        if r.passed && a.status == ACTIVE {
            a.status = PASSED.into();
            std::fs::write(self.cfg.genome_dir.join(a.path()), a.to_markdown())?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 成長報告的學習段落。
    pub(crate) fn learning_report(&self) -> String {
        let mut s = String::new();
        for a in self.learning_agendas() {
            let ids: Vec<String> = self.exercises(&a).iter().map(|e| e.id.clone()).collect();
            let h = self.practice_history(&a.ability);
            let r = assess(&ids, &h, a.target);
            let missing: Vec<&String> = ids.iter().filter(|e| !r.passing.contains(e)).collect();
            s.push_str(&format!(
                "- {}（{}）：{}，練習 {} 次，通過 {}/{} 題（標準 {:.0}%）{}{}\n",
                a.ability,
                a.goal,
                a.status,
                r.attempts,
                r.passing.len(),
                ids.len(),
                a.target * 100.0,
                if missing.is_empty() {
                    String::new()
                } else {
                    format!(
                        "；還不會：{}",
                        missing
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    )
                },
                if r.regressed {
                    "；最近有退步"
                } else {
                    ""
                }
            ));
        }
        if s.is_empty() {
            s
        } else {
            format!("\n## 學習議程\n\n{s}")
        }
    }
}

/// Info: (20261219 - Luphia) 學習驅力的主動任務。
pub fn is_practice(from: &str) -> bool {
    from.starts_with(LEARNING_FROM) && from.starts_with(DRIVE_FROM)
}

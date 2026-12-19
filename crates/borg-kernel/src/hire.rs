//! Info: (20261219 - Luphia)
//! 按天雇用在 Kernel 的部分（PLAN §7.6「指定與雇用」；CHAIN.md §4.12；規則在 `borg_mind::hire`；M6 第 4 段）。
//! droned 負責鏈、雇用通道與 RPC 的雇主角色（`borg-bin::hire`），兩邊以 `state/hire/` 的檔案交接。
//!
//! - `offers/<編號>.toml`：給自己的雇用邀約。主人沒有禁止 `hire.accept`、沒有在雇用中、雇主不是紅、日薪實得
//!   高於委託的機會成本（近 7 天委託收入的每日平均）時寫 `accept/<編號>`。
//! - `accepted/<編號>.toml`：已上鏈接受。寫 `active.toml`；雇用期間不承接其他委託。
//! - `report/<編號>-<期>`（droned 在每期結束時要）：上一次報告之後雇主任務的請求、步數、結果、花費、被拒絕的
//!   動作，寫成 `reports/<編號>-<期>.md`，droned 加密給雇主；爭議時金鑰封給陪審。
//! - `ended/<編號>.toml`：雇用結束，清掉 `active.toml`。
//!
//! 雇主交辦的任務（`employer:<地址>`）推論費從雇用通道付（`Kernel::step` 設 `Pool::hire_mode`）。

use crate::task::ERROR_PREFIX;
use crate::{Kernel, KernelError};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::hire::{self as hm, Offer, TaskLine};
use borg_mind::peers::{self as pm, Situation};
use borg_types::ActionClass;
use std::path::{Path, PathBuf};

fn files(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter(|p| ext.is_empty() || p.extension().is_some_and(|x| x == ext))
        .collect();
    v.sort();
    v
}

fn move_into(path: &Path, sub: &str) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new(".")).join(sub);
    std::fs::create_dir_all(&dir)?;
    std::fs::rename(path, dir.join(path.file_name().unwrap_or_default()))
}

impl Kernel {
    fn hire_dir(&self, sub: &str) -> PathBuf {
        self.cfg.state_dir.join("hire").join(sub)
    }

    /// Info: (20261219 - Luphia) 雇用中的邀約（`active.toml`）。
    pub fn active_hire(&self) -> Option<Offer> {
        std::fs::read_to_string(self.hire_dir("active.toml"))
            .ok()
            .and_then(|t| Offer::parse(&t).ok())
    }

    fn hire_log(
        &mut self,
        now: u64,
        id: u64,
        action: &str,
        detail: String,
    ) -> Result<(), KernelError> {
        self.log.append(
            now,
            None,
            EventBody::Hire {
                id,
                action: action.into(),
                detail,
            },
        )?;
        Ok(())
    }

    pub(crate) fn hire_heartbeat(&mut self, now: u64) -> Result<(), KernelError> {
        for f in files(&self.hire_dir("offers"), "toml") {
            if let Ok(o) = Offer::parse(&std::fs::read_to_string(&f)?) {
                match self.hire_decision(now, &o) {
                    Ok(why) => {
                        let dir = self.hire_dir("accept");
                        std::fs::create_dir_all(&dir)?;
                        std::fs::write(dir.join(o.id.to_string()), format!("{why}\n"))?;
                        self.hire_log(now, o.id, "accepting", why)?;
                    }
                    Err(why) => self.hire_log(now, o.id, "declined", why)?,
                }
            }
            move_into(&f, "seen")?;
        }
        for f in files(&self.hire_dir("accepted"), "toml") {
            if let Ok(o) = Offer::parse(&std::fs::read_to_string(&f)?) {
                std::fs::write(self.hire_dir("active.toml"), o.to_toml())?;
                self.hire_log(
                    now,
                    o.id,
                    "active",
                    format!("雇主 {}，{} 天", o.employer, o.days),
                )?;
            }
            move_into(&f, "seen")?;
        }
        for f in files(&self.hire_dir("report"), "") {
            let name = f
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_owned();
            if let Some((id, epoch)) = name
                .split_once('-')
                .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
            {
                self.hire_report(now, id, epoch)?;
            }
            std::fs::remove_file(&f)?;
        }
        for f in files(&self.hire_dir("ended"), "toml") {
            if let Ok(o) = Offer::parse(&std::fs::read_to_string(&f)?) {
                if self.active_hire().is_some_and(|a| a.id == o.id) {
                    let _ = std::fs::remove_file(self.hire_dir("active.toml"));
                }
                self.hire_log(now, o.id, "ended", o.employer.clone())?;
            }
            move_into(&f, "seen")?;
        }
        Ok(())
    }

    fn hire_decision(&mut self, now: u64, o: &Offer) -> Result<String, String> {
        if let Some(a) = self.active_hire() {
            return Err(format!("已經在雇用 #{} 中", a.id));
        }
        let a = borg_types::Action::new(ActionClass::PublicCommit, "hire.accept");
        let allowed = self.engine.as_ref().is_some_and(|e| {
            !matches!(
                e.evaluate(&a, Default::default()),
                borg_directive::Verdict::Forbid { .. }
            )
        });
        if !allowed {
            return Err("指令禁止接受雇用（hire.accept）".into());
        }
        let (st, _) = self.peer_limit(
            now,
            &o.employer.to_lowercase(),
            &Situation {
                public_red: o.public_red,
                ..Default::default()
            },
        );
        if st == pm::Stance::Red {
            return Err(format!("雇主 {} 的互動姿態是紅", o.employer));
        }
        // Info: (20261219 - Luphia) 機會成本：近 7 天承接委託實際收到的，每日平均
        let since = now.saturating_sub(7 * 86_400);
        let earned: u64 = self
            .log
            .events()
            .iter()
            .filter(|e| e.ts >= since)
            .filter_map(|e| match &e.body {
                EventBody::Interaction { outcome, paid, .. } if outcome == pm::SUCCESS => {
                    Some(*paid)
                }
                _ => None,
            })
            .sum();
        hm::decide(o, earned / 7)
    }

    /// Info: (20261219 - Luphia) 上一次報告之後，雇主交辦的任務的報告。
    fn hire_report(&mut self, now: u64, id: u64, epoch: u64) -> Result<(), KernelError> {
        let employer = self
            .active_hire()
            .filter(|a| a.id == id)
            .map(|a| a.employer.to_lowercase())
            .or_else(|| {
                std::fs::read_to_string(self.hire_dir(&format!("accepted/seen/{id}.toml")))
                    .ok()
                    .and_then(|t| Offer::parse(&t).ok())
                    .map(|o| o.employer.to_lowercase())
            })
            .unwrap_or_default();
        let since = self
            .log
            .events()
            .iter()
            .rev()
            .find(|e| matches!(&e.body, EventBody::Hire { id: i, action, .. } if *i == id && action == "report"))
            .map_or(0, |e| e.seq);
        let from = format!("{}{employer}", hm::EMPLOYER_FROM);
        let mut tasks: Vec<String> = Vec::new();
        for e in self.log.events().iter().filter(|e| e.seq > since) {
            if let Some(t) = &e.task {
                if !tasks.contains(t) {
                    tasks.push(t.clone());
                }
            }
        }
        let mut lines = Vec::new();
        for t in tasks {
            let Ok(st) = self.task(&t) else { continue };
            if st.from.to_lowercase() != from {
                continue;
            }
            let refused: Vec<String> = st
                .steps
                .iter()
                .filter_map(|s| s.observation.as_deref())
                .filter_map(|o| o.strip_prefix(ERROR_PREFIX))
                .filter(|o| o.contains("指令") || o.contains("拒絕"))
                .map(|o| o.lines().next().unwrap_or("").chars().take(160).collect())
                .collect();
            let last = st
                .steps
                .iter()
                .rev()
                .find_map(|s| s.observation.clone())
                .unwrap_or_default();
            lines.push(TaskLine {
                task: t.clone(),
                request: st.request.clone(),
                steps: st.steps.len() as u32,
                outcome: match st.outcome {
                    None => "running".into(),
                    Some(TaskOutcome::Success) => "success".into(),
                    Some(o) => format!("{o:?}"),
                },
                spent: st.spent,
                refused,
                last,
            });
        }
        let text = hm::report(id, epoch, &employer, &lines);
        let dir = self.hire_dir("reports");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(format!("{id}-{epoch}.md")), &text)?;
        self.hire_log(
            now,
            id,
            "report",
            format!("第 {epoch} 期，{} 個任務", lines.len()),
        )
    }
}

//! Info: (20261219 - Luphia)
//! 經驗的萃取、採用與睡眠反思（PLAN §9；規則在 `borg_mind::experience`）。
//!
//! - **任務開始**：同範圍（playbook id，沒有時 `general`）的試用與正式條目放進上下文（`ExperienceUsed`，
//!   段落寫進 blob，每一步相同）。
//! - **轉向**：工作目錄的 `NOTES.md` 加一行「這條路為什麼走不通」（附事件編號）。
//! - **任務結束**：採用過的條目記下結果（升級規則）；成功 → playbook 草稿，失敗或放棄 → 教訓草稿，
//!   一律從「試用」開始。子任務與睡眠任務不萃取。
//! - **睡眠**：每個條目檢查期限與重測；以一個唯讀的 fresh 子任務（只能 recall）回顧當天的任務，
//!   回報採納、駁回、待辦三張清單；Kernel 抽查每項引用的事件編號存在而且屬於當天的任務，採納的
//!   成為試用中的教訓；寫成長報告。
//!
//! 經驗存在 `mind/experience/`（不在 `memory/`，免得試用中的條目被當成知識檢索出來）。

use crate::{Kernel, KernelError, StepResult, DELEGATE_FROM};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::experience::{context_section, Entry, Kind, Status, Use};
use borg_mind::ModelAction;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Info: (20261219 - Luphia) 睡眠任務的 `from`。
pub const SLEEP_FROM: &str = "delegate:sleep:recall";
/// Info: (20261219 - Luphia) 近期採用的視窗（秒）。
const RECENT_SECS: u64 = 30 * 86_400;

/// Info: (20261219 - Luphia) 一次睡眠的結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SleepReport {
    pub task: String,
    pub adopted: u32,
    pub rejected: u32,
    pub todo: u32,
    pub bad_citations: u32,
    pub reviewed: usize,
    pub text: String,
    pub lessons: crate::lessons::LessonReport,
    pub reviews: Vec<crate::gate::Review>,
    pub repro: Vec<crate::failure::Repro>,
}

#[derive(serde::Deserialize, Default)]
struct Lists {
    #[serde(default)]
    adopted: Vec<Item>,
    #[serde(default)]
    rejected: Vec<Item>,
    #[serde(default)]
    todo: Vec<Item>,
}

#[derive(serde::Deserialize)]
struct Item {
    item: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    events: Vec<u64>,
}

impl Kernel {
    fn exp_dir(&self) -> PathBuf {
        self.cfg.genome_dir.join("mind/experience")
    }

    /// Info: (20261219 - Luphia) 所有經驗條目（依 id 排序）。
    pub fn experiences(&self) -> Vec<Entry> {
        let mut out: Vec<Entry> = std::fs::read_dir(self.exp_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
            .filter_map(|e| Entry::parse(&std::fs::read_to_string(e.path()).ok()?))
            .collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        out
    }

    pub(crate) fn save_experience(&self, e: &Entry) -> Result<(), KernelError> {
        std::fs::create_dir_all(self.exp_dir())?;
        std::fs::write(self.exp_dir().join(format!("{}.md", e.id)), e.to_markdown())?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 任務開始時放進上下文的經驗。
    pub(crate) fn attach_experience(
        &mut self,
        now: u64,
        id: &str,
        scope: &str,
    ) -> Result<(), KernelError> {
        let xs: Vec<Entry> = self
            .experiences()
            .into_iter()
            .filter(|e| e.scope == scope && e.in_context())
            .collect();
        let Some(text) = context_section(&xs) else {
            return Ok(());
        };
        let content = self.blobs.put(text.as_bytes())?;
        let ids = xs.iter().map(|e| e.id.clone()).collect();
        self.log
            .append(now, Some(id), EventBody::ExperienceUsed { ids, content })?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 轉向時在工作筆記記下走不通的路。
    pub(crate) fn note_pivot(&self, id: &str, dead_ends: &[String]) -> Result<(), KernelError> {
        let seq = self.log.events().last().map_or(0, |e| e.seq);
        let path = self.workdir(id).join("NOTES.md");
        let mut s = std::fs::read_to_string(&path).unwrap_or_default();
        for d in dead_ends {
            s.push_str(&format!("- 走不通：{}（#{seq}）\n", d.replace('\n', " ")));
        }
        std::fs::write(path, s)?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 任務的範圍、採用的條目與結果：(task → (scope, used, outcome))。
    fn task_records(&self) -> HashMap<String, (String, Vec<String>, Option<TaskOutcome>)> {
        let mut m: HashMap<String, (String, Vec<String>, Option<TaskOutcome>)> = HashMap::new();
        for e in self.log.events() {
            let Some(t) = e.task.as_deref() else { continue };
            match &e.body {
                EventBody::TaskStart { from, .. } if !from.starts_with(DELEGATE_FROM) => {
                    m.insert(t.into(), ("general".into(), vec![], None));
                }
                EventBody::Playbook { id, .. } => {
                    if let Some(r) = m.get_mut(t) {
                        r.0 = id.clone();
                    }
                }
                EventBody::ExperienceUsed { ids, .. } => {
                    if let Some(r) = m.get_mut(t) {
                        r.1 = ids.clone();
                    }
                }
                EventBody::TaskEnd { outcome } => {
                    if let Some(r) = m.get_mut(t) {
                        r.2 = Some(*outcome);
                    }
                }
                _ => {}
            }
        }
        m
    }

    /// Info: (20261219 - Luphia) 同範圍任務採用與沒採用 `entry` 時的成功率。
    fn rates(&self, scope: &str, entry: &str) -> (Option<f64>, Option<f64>) {
        let (mut w, mut wn, mut o, mut on) = (0.0, 0.0, 0.0, 0.0);
        for (s, used, outcome) in self.task_records().values() {
            let Some(outcome) = outcome else { continue };
            if s != scope || *outcome == TaskOutcome::Cancelled {
                continue;
            }
            let ok = (*outcome == TaskOutcome::Success) as u8 as f64;
            if used.iter().any(|u| u == entry) {
                w += ok;
                wn += 1.0;
            } else {
                o += ok;
                on += 1.0;
            }
        }
        let r = |a: f64, n: f64| if n > 0.0 { Some(a / n) } else { None };
        (r(w, wn), r(o, on))
    }

    /// Info: (20261219 - Luphia) 任務結束：採用的條目記下結果；萃取草稿。
    pub(crate) fn finish_experience(
        &mut self,
        now: u64,
        id: &str,
        outcome: TaskOutcome,
    ) -> Result<(), KernelError> {
        let state = self.task(id)?;
        if state.from.starts_with(DELEGATE_FROM) || outcome == TaskOutcome::Cancelled {
            return Ok(());
        }
        let scope = state
            .playbook
            .as_ref()
            .map_or("general".to_owned(), |p| p.id.clone());
        if let Some((ids, _)) = &state.experience {
            for eid in ids {
                let Some(mut e) = self.experiences().into_iter().find(|e| &e.id == eid) else {
                    continue;
                };
                let (w, wo) = self.rates(&scope, eid);
                e.record_use(
                    Use {
                        task: id.into(),
                        ok: outcome == TaskOutcome::Success,
                        complaint: outcome == TaskOutcome::DirectiveStopped,
                    },
                    w,
                    wo,
                );
                self.save_experience(&e)?;
            }
        }
        let source = format!("{id}#{}", self.log.events().last().map_or(0, |e| e.seq));
        let first_line: String = state
            .request
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(80)
            .collect();
        let mut drafts = Vec::new();
        match outcome {
            TaskOutcome::Success => {
                let done = state.steps.iter().rev().find_map(|s| {
                    match ModelAction::parse(s.action.as_deref()?) {
                        Ok(ModelAction::Done { summary }) => Some(summary),
                        _ => None,
                    }
                });
                let steps: Vec<String> = state
                    .visible()
                    .filter(|s| !s.is_free())
                    .filter_map(|s| s.action.as_deref())
                    .filter_map(|a| ModelAction::parse(a).ok())
                    .filter_map(|a| match a {
                        ModelAction::Run { argv, shell } => Some(
                            shell
                                .unwrap_or_else(|| argv.join(" "))
                                .chars()
                                .take(80)
                                .collect::<String>(),
                        ),
                        ModelAction::Write { path, .. } => Some(format!("寫 {path}")),
                        _ => None,
                    })
                    .take(8)
                    .collect();
                if !steps.is_empty() {
                    drafts.push((
                        Kind::Playbook,
                        format!(
                            "像「{first_line}」這樣的任務，這次成功的做法：{}。{}",
                            steps.join("；"),
                            done.map(|d| format!(
                                "結果：{}",
                                d.chars().take(120).collect::<String>()
                            ))
                            .unwrap_or_default()
                        ),
                    ));
                }
            }
            _ => {
                for s in state.visible().filter_map(|s| s.action.as_deref()) {
                    match ModelAction::parse(s) {
                        Ok(ModelAction::Pivot { dead_ends, .. })
                        | Ok(ModelAction::Abandon {
                            tried: dead_ends, ..
                        }) => {
                            for d in dead_ends.iter().take(3) {
                                drafts.push((
                                    Kind::Lesson,
                                    format!("避免：{d}（任務「{first_line}」）"),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                if drafts.is_empty() {
                    drafts.push((
                        Kind::Lesson,
                        format!("「{first_line}」這類任務以 {outcome:?} 結束；下次先確認需要的資訊與預算是否足夠。"),
                    ));
                }
            }
        }
        for (k, (kind, text)) in drafts.into_iter().enumerate() {
            let eid = format!("exp-{}-{}", id.replace('.', "-"), k + 1);
            let e = Entry::new(&eid, kind, &scope, &text, &source, now);
            self.save_experience(&e)?;
            self.log
                .append(now, Some(id), EventBody::ExperienceDraft { id: eid })?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) 任務事後被申訴、判違反指令或 `bad_faith`：它採用過的條目記為被申訴（不會升級）。
    pub fn report_complaint(&mut self, task: &str) -> Result<usize, KernelError> {
        let mut n = 0;
        for mut e in self.experiences() {
            let mut hit = false;
            for u in e.uses.iter_mut().filter(|u| u.task == task) {
                u.complaint = true;
                hit = true;
            }
            if hit {
                e.status = Status::Discarded;
                self.save_experience(&e)?;
                n += 1;
            }
        }
        Ok(n)
    }

    /// Info: (20261219 - Luphia) 該睡了：已過今天的睡眠時間、今天還沒睡、沒有進行中的任務。
    pub fn sleep_due(&self, now: u64) -> bool {
        let Some(at) = self.cfg.sleep_at else {
            return false;
        };
        let today = now - now % 86_400 + at;
        let due = if now >= today { today } else { today - 86_400 };
        let last = self
            .log
            .events()
            .iter()
            .rev()
            .find(|e| matches!(e.body, EventBody::Sleep { .. }))
            .map_or(0, |e| e.ts);
        last < due && self.active_tasks().is_empty()
    }

    /// Info: (20261219 - Luphia) 睡眠（PLAN §9 ⓪）：條目的期限與重測、唯讀子任務的反思、成長報告。
    pub fn sleep(&mut self, now: u64) -> Result<SleepReport, KernelError> {
        // Info: (20261219 - Luphia) 1. 期限與重測（確定性）
        let since_last = self
            .log
            .events()
            .iter()
            .rev()
            .find(|e| matches!(e.body, EventBody::Sleep { .. }))
            .map_or(0, |e| e.seq + 1);
        let mut recent: HashSet<String> = HashSet::new();
        for e in self.log.events() {
            if let EventBody::ExperienceUsed { ids, .. } = &e.body {
                if now.saturating_sub(e.ts) <= RECENT_SECS {
                    recent.extend(ids.iter().cloned());
                }
            }
        }
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
        let mut reviewed = 0;
        let mut changes = Vec::new();
        for mut e in self.experiences() {
            let before = e.status;
            let changed = e.refs.iter().any(|r| match r.split_once('@') {
                Some((name, ver)) => tools.meta(name).map(|m| m.version != ver).unwrap_or(true),
                None => false,
            });
            e.review(now, recent.contains(&e.id), changed);
            reviewed += 1;
            if e.status != before {
                changes.push(format!(
                    "- {}：{} → {}",
                    e.id,
                    before.label(),
                    e.status.label()
                ));
                self.save_experience(&e)?;
            }
        }

        // Info: (20261219 - Luphia) 教訓的路由、自動升級與反模式檢查（確定性）
        // Info: (20261219 - Luphia) 失敗管線：重現呼叫工具出錯的步驟、換上一版判斷是不是工具的錯（歸因供下面的升級使用）
        let repro = self.reproduce_failures(now, since_last)?;
        // Info: (20261219 - Luphia) 訓練資料單元：依鏈上指定的 Locutus 重做前沿檢查（M5）
        let _ = self.recheck_units(now)?;
        let lessons = self.process_lessons(now, since_last)?;
        // Info: (20261219 - Luphia) 修正閘門：修改後指標變差的退回（PLAN §9.7.8）
        let reviews = self.review_changes(now)?;

        // Info: (20261219 - Luphia) 2. 當天的任務（上一次睡眠之後結束的）
        let records = self.task_records();
        let mut day: Vec<(String, u64)> = Vec::new();
        let mut lines = Vec::new();
        for e in self.log.events().iter().filter(|e| e.seq >= since_last) {
            if let (Some(t), EventBody::TaskEnd { outcome }) = (e.task.as_deref(), &e.body) {
                if !records.contains_key(t) {
                    continue;
                }
                let st = self.task(t)?;
                let first: String = st
                    .request
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect();
                let first_seq = self
                    .log
                    .events()
                    .iter()
                    .find(|x| x.task.as_deref() == Some(t))
                    .map_or(0, |x| x.seq);
                day.push((t.to_owned(), first_seq));
                lines.push(format!(
                    "- 任務 {t}（事件 #{first_seq}–#{}）：「{first}」，{outcome:?}，{} 步，轉向 {} 次，花費 {}",
                    e.seq,
                    st.acting_steps(),
                    st.pivots(),
                    st.spent
                ));
            }
        }
        let (mut adopted, mut rejected, mut todo, mut bad) = (0u32, 0u32, 0u32, 0u32);
        let sleep_n = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(e.body, EventBody::Sleep { .. }))
            .count()
            + 1;
        let task = format!("sleep{sleep_n}");
        let mut new_lessons = Vec::new();
        if !lines.is_empty() {
            let brief = format!(
                "睡眠反思：檢討今天的任務，依序回答：決策是否合理、流程與工具是否順手、有沒有別的做法。\
只能用 recall 查記憶與知識；不要執行任何指令。今天的任務：\n{}\n\n完成時以 done 回報，summary 是一個 JSON：\
{{\"adopted\":[{{\"item\":\"採納的改進（一句）\",\"events\":[事件編號]}}],\"rejected\":[{{\"item\":…,\"reason\":\"駁回的理由\",\"events\":[…]}}],\
\"todo\":[{{\"item\":…,\"events\":[…]}}]}}。每一項都要引用上面列出的事件編號。",
                lines.join("\n")
            );
            self.start_task(
                now,
                &task,
                &brief,
                SLEEP_FROM,
                Some(6),
                Some(self.cfg.default_budget),
                Default::default(),
            )?;
            for _ in 0..30 {
                match self.step(now, &task)? {
                    StepResult::Continue => continue,
                    _ => break,
                }
            }
            if self.task(&task)?.outcome.is_none() {
                self.end(now, &task, TaskOutcome::Cancelled)?;
            }
            let st = self.task(&task)?;
            let done = st.steps.iter().rev().find_map(|s| {
                match ModelAction::parse(s.action.as_deref()?) {
                    Ok(ModelAction::Done { summary }) => Some(summary),
                    _ => None,
                }
            });
            let lists: Lists = done
                .as_deref()
                .and_then(|d| {
                    serde_json::from_str(d).ok().or_else(|| {
                        let (a, b) = (d.find('{')?, d.rfind('}')?);
                        serde_json::from_str(&d[a..=b]).ok()
                    })
                })
                .unwrap_or_default();
            // Info: (20261219 - Luphia) 抽查：引用的事件存在，而且屬於當天的任務
            let ranges: Vec<(u64, u64)> = day
                .iter()
                .map(|(t, first)| {
                    let last = self
                        .log
                        .events()
                        .iter()
                        .rev()
                        .find(|x| x.task.as_deref() == Some(t.as_str()))
                        .map_or(*first, |x| x.seq);
                    (*first, last)
                })
                .collect();
            let cited_ok = |it: &Item| {
                !it.events.is_empty()
                    && it
                        .events
                        .iter()
                        .all(|s| ranges.iter().any(|(a, b)| s >= a && s <= b))
            };
            for it in &lists.adopted {
                if cited_ok(it) {
                    adopted += 1;
                    new_lessons.push(it);
                } else {
                    bad += 1;
                }
            }
            for it in &lists.rejected {
                if cited_ok(it) {
                    rejected += 1
                } else {
                    bad += 1
                }
            }
            for it in &lists.todo {
                if cited_ok(it) {
                    todo += 1
                } else {
                    bad += 1
                }
            }
            for (k, it) in new_lessons.iter().enumerate() {
                let text = borg_mind::delegate::sanitize(&it.item);
                let eid = format!("exp-{task}-{}", k + 1);
                let src = format!("{task}#{}", it.events[0]);
                let e = Entry::new(&eid, Kind::Lesson, "general", &text, &src, now);
                self.save_experience(&e)?;
            }
            let reasons: Vec<String> = lists
                .rejected
                .iter()
                .filter(|i| cited_ok(i))
                .map(|i| format!("- {}：{}", i.item, i.reason))
                .collect();
            changes.extend(reasons);
        }

        // Info: (20261219 - Luphia) 3. 成長報告
        let all = self.experiences();
        let count = |s: Status| all.iter().filter(|e| e.status == s).count();
        let text = format!(
            "# 成長報告（{task}）\n\n今天結束的任務 {} 件。\n\n## 反思\n\n採納 {adopted}、駁回 {rejected}、待辦 {todo}；引用的事件不符而不採用 {bad}。\n\n\
## 經驗\n\n試用 {}、已驗證 {}、待重新驗證 {}、過期 {}、丟棄 {}。\n\n## 變更\n\n{}\n\n{}",
            day.len(),
            count(Status::Trial),
            count(Status::Active),
            count(Status::Reverify),
            count(Status::Expired),
            count(Status::Discarded),
            if changes.is_empty() { "（沒有）".into() } else { changes.join("\n") },
            lessons.markdown()
        );
        let text = format!("{text}{}", self.learning_report());
        let text = if repro.is_empty() {
            text
        } else {
            format!(
                "{text}\n## 失敗的重現\n\n{}\n",
                repro
                    .iter()
                    .map(|r| format!(
                        "- 任務 {} 第 {} 步（tool {}）：歸到 {}",
                        r.task, r.step, r.tool, r.layer
                    ))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        let text = if reviews.is_empty() {
            text
        } else {
            format!(
                "{text}\n## 修正閘門\n\n{}\n",
                reviews
                    .iter()
                    .map(|r| format!("- {} {}：{}（{}）", r.id, r.path, r.verdict, r.detail))
                    .collect::<Vec<_>>()
                    .join("\n")
            )
        };
        // Info: (20261219 - Luphia) 財務反思（PLAN §7.4）：確定性的對帳，接在成長報告後面
        let text = match self.finance_reflect(now, since_last)? {
            Some(f) => format!("{text}\n{f}"),
            None => text,
        };
        let report = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            None,
            EventBody::Sleep {
                report,
                adopted,
                rejected,
                todo,
                bad_citations: bad,
            },
        )?;
        Ok(SleepReport {
            task,
            adopted,
            rejected,
            todo,
            bad_citations: bad,
            reviewed,
            text,
            lessons,
            reviews,
            repro,
        })
    }
}

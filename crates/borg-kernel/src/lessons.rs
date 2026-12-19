//! Info: (20261219 - Luphia)
//! 教訓的路由、自動升級與睡眠報告的反模式檢查（PLAN §9、§9.7；規則在 `borg_mind::lessons`）。
//!
//! 睡眠時執行（確定性，不呼叫模型）：
//! - **路由**：升為正式、還沒路由的經驗依強度分流；機制類（工具、playbook、條文）寫成
//!   `mind/proposals/` 的提案（狀態 `pending`，通過修正閘門才套用），需要判斷的寫進
//!   `knowledge/lessons/`（附失敗範例）。條目的 `refs` 加上 `routed:<去處>`，不會重複路由。
//! - **自動升級**：從事件日誌找出同類錯誤（歸因事件；失敗結束而沒有歸因的任務以最後一個錯誤行、
//!   層級 `unknown`）；30 天內出現在 3 個任務就升級：工具或條文 → 提案；模型 → 模型錯誤登錄簿
//!   `knowledge/model-errata/`（以 `triggers` 在相同錯誤出現時提示）；知識或記憶 → knowledge 頁；
//!   環境 → 只記錄。同一個鍵只升級一次（登錄簿的證據每次更新）。
//! - **反模式**：承認了教訓但沒記錄（失敗結束卻沒有草稿）、記錄了但沒落實（提案超過 7 天還是 pending）、
//!   只修一個實例而不修模式（升級之後同類錯誤又出現在別的任務）。

use crate::task::ERROR_PREFIX;
use crate::{Kernel, KernelError, DELEGATE_FROM};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::experience::{Kind, Status};
use borg_mind::lessons::{
    self, errata_page, escalations, field, knowledge_page, lesson_proposal_markdown,
    proposal_markdown, route_lesson, short_id, Occurrence, Route, PROPOSAL_STALE_SECS,
};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

/// Info: (20261219 - Luphia) 一次睡眠的教訓處理結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LessonReport {
    /// Info: (20261219 - Luphia) 這次路由的條目與去處。
    pub routed: Vec<(String, String)>,
    /// Info: (20261219 - Luphia) 這次升級的鍵與去處。
    pub escalated: Vec<(String, String)>,
    /// Info: (20261219 - Luphia) 至今路由與升級中，做成機制的與寫成文字的數量。
    pub mechanism: usize,
    pub text: usize,
    /// Info: (20261219 - Luphia) 反模式：承認了教訓但沒記錄、記錄了但沒落實、只修一個實例。
    pub unrecorded: Vec<String>,
    pub unimplemented: Vec<String>,
    pub instance_only: Vec<String>,
    /// Info: (20261219 - Luphia) 標為 `verified` 但不是全部由實測主張支持、因此降為 `unverified` 的 knowledge 頁（PLAN §6.4）。
    pub downgraded: Vec<String>,
    /// Info: (20261219 - Luphia) knowledge 的真值維護（PLAN §9.7.2）：過期、矛盾、歸因到 knowledge 的頁與它們的下游。
    pub truth: Vec<String>,
}

impl LessonReport {
    /// Info: (20261219 - Luphia) 成長報告的段落。
    pub fn markdown(&self) -> String {
        let total = self.mechanism + self.text;
        let ratio = (self.mechanism * 100)
            .checked_div(total)
            .map_or("—".to_owned(), |r| format!("{r}%"));
        let list = |v: &[String]| {
            if v.is_empty() {
                "沒有".to_owned()
            } else {
                v.join("、")
            }
        };
        let mut s = format!(
            "## 教訓的落實\n\n這次路由 {}、自動升級 {}；至今做成機制 {}、寫成文字 {}（機制 {ratio}）。\n",
            self.routed.len(),
            self.escalated.len(),
            self.mechanism,
            self.text
        );
        for (id, r) in self.routed.iter().chain(&self.escalated) {
            s.push_str(&format!("- {id} → {r}\n"));
        }
        s.push_str(&format!(
            "\n## 反模式檢查\n\n- 承認了教訓但沒記錄：{}\n- 記錄了但沒落實（提案超過 7 天）：{}\n- 只修一個實例而不修模式：{}\n",
            list(&self.unrecorded),
            list(&self.unimplemented),
            list(&self.instance_only)
        ));
        if !self.truth.is_empty() {
            s.push_str(&format!(
                "\n## knowledge 的真值維護\n\n{}\n",
                self.truth
                    .iter()
                    .map(|t| format!("- {t}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
        }
        if !self.downgraded.is_empty() {
            s.push_str(&format!(
                "\n## 主張分級\n\n標為 verified 但不是全部由實測支持，降為 unverified：{}\n",
                self.downgraded.join("、")
            ));
        }
        s
    }
}

/// Info: (20261219 - Luphia) 這一步的結果是錯誤：Kernel 的錯誤，或指令以非 0 結束、被訊號中止、逾時。
fn is_error(obs: &str) -> bool {
    let first = obs.lines().next().unwrap_or("");
    obs.starts_with(ERROR_PREFIX)
        || (first.starts_with("exit ") && !first.starts_with("exit 0"))
        || first.starts_with("signal ")
        || first.contains("timed out")
}

/// Info: (20261219 - Luphia) 一段結果裡的錯誤行：`[error]` 開頭、或含 error／錯誤／非 0 結束碼的第一行；都沒有時用第一行。
fn error_line(obs: &str) -> String {
    let body = obs.strip_prefix(ERROR_PREFIX).unwrap_or(obs);
    let hit = body.lines().find(|l| {
        let low = l.to_lowercase();
        low.contains("error")
            || low.contains("錯誤")
            || low.contains("no such")
            || low.contains("not found")
            || low.contains("permission denied")
    });
    hit.or_else(|| body.lines().next())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

impl Kernel {
    /// Info: (20261219 - Luphia) 任務用過的 knowledge 頁：任務開始時附上的知識、recall 與讀檔的結果裡出現的 `knowledge/….md`。
    pub fn knowledge_used(&self, task: &str) -> Vec<String> {
        let mut texts: Vec<String> = Vec::new();
        for e in self
            .log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(task))
        {
            match &e.body {
                EventBody::ModelRequest { sections, .. } => {
                    for s in sections.iter().filter(|s| s.name == "knowledge") {
                        if let Ok(b) = self.blobs.get(&s.blob) {
                            texts.push(String::from_utf8_lossy(&b).into_owned());
                        }
                    }
                }
                EventBody::Observation { content, .. } => {
                    if let Ok(b) = self.blobs.get(content) {
                        texts.push(String::from_utf8_lossy(&b).into_owned());
                    }
                }
                _ => {}
            }
        }
        let mut out: Vec<String> = Vec::new();
        for t in &texts {
            for (i, _) in t.match_indices("knowledge/") {
                let rest = &t[i..];
                let Some(end) = rest.find(".md") else {
                    continue;
                };
                let p = &rest[..end + 3];
                if !p.contains(char::is_whitespace)
                    && !p.contains(['（', '「', ')', '）'])
                    && !out.iter().any(|x| x == p)
                {
                    out.push(p.to_owned());
                }
            }
        }
        out.retain(|p| self.cfg.genome_dir.join(p).is_file());
        out.sort();
        out
    }

    fn proposals_dir(&self) -> PathBuf {
        self.cfg.genome_dir.join("mind/proposals")
    }

    /// Info: (20261219 - Luphia) 所有提案：(檔名, 內容)。
    pub fn proposals(&self) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> = std::fs::read_dir(self.proposals_dir())
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                Some((
                    e.file_name().to_string_lossy().into_owned(),
                    std::fs::read_to_string(e.path()).ok()?,
                ))
            })
            .collect();
        v.sort();
        v
    }

    fn write_genome(&self, rel: &str, text: &str) -> Result<(), KernelError> {
        let p = self.cfg.genome_dir.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, text)?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 從事件日誌推導的錯誤（主任務；子任務與睡眠不算）。
    pub fn occurrences(&self) -> Result<Vec<Occurrence>, KernelError> {
        // Info: (20261219 - Luphia) task → (時間, 事件編號, 層級, 最早的錯誤步驟)
        type Attr = (u64, u64, String, Option<u32>);
        let mut attributions: HashMap<String, Vec<Attr>> = HashMap::new();
        let mut ends: Vec<(String, u64, u64, TaskOutcome)> = Vec::new();
        let mut main: HashSet<String> = HashSet::new();
        for e in self.log.events() {
            let Some(t) = e.task.as_deref() else { continue };
            match &e.body {
                EventBody::TaskStart { from, .. } if !from.starts_with(DELEGATE_FROM) => {
                    main.insert(t.to_owned());
                }
                EventBody::Attribution {
                    layer,
                    earliest_step,
                } => attributions.entry(t.to_owned()).or_default().push((
                    e.ts,
                    e.seq,
                    layer.clone(),
                    *earliest_step,
                )),
                EventBody::TaskEnd { outcome } => ends.push((t.to_owned(), e.ts, e.seq, *outcome)),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for t in &main {
            let st = self.task(t)?;
            let step_of = |n: u32| st.steps.iter().find(|s| s.n == n);
            for (ts, seq, layer, k) in attributions.get(t).into_iter().flatten() {
                let s = k.and_then(step_of);
                out.push(Occurrence {
                    ts: *ts,
                    layer: layer.clone(),
                    task: t.clone(),
                    seq: *seq,
                    line: s
                        .and_then(|s| s.observation.as_deref())
                        .map(error_line)
                        .unwrap_or_default(),
                    tool: s
                        .and_then(|s| s.action.as_deref())
                        .and_then(lessons::tool_in),
                });
            }
            if attributions.contains_key(t) {
                continue;
            }
            let failed = ends.iter().find(|(x, ..)| x == t).filter(|(.., o)| {
                !matches!(
                    o,
                    TaskOutcome::Success | TaskOutcome::Cancelled | TaskOutcome::DirectiveStopped
                )
            });
            let Some((_, ts, _, _)) = failed else {
                continue;
            };
            // Info: (20261219 - Luphia) 沒有歸因：最後一個錯誤的步驟
            if let Some(s) = st
                .visible()
                .filter(|s| s.observation.as_deref().is_some_and(is_error))
                .last()
            {
                out.push(Occurrence {
                    ts: *ts,
                    layer: "unknown".into(),
                    task: t.clone(),
                    seq: s.seq,
                    line: error_line(s.observation.as_deref().unwrap_or("")),
                    tool: s.action.as_deref().and_then(lessons::tool_in),
                });
            }
        }
        out.retain(|o| !o.line.is_empty());
        out.sort_by_key(|o| o.seq);
        Ok(out)
    }

    /// Info: (20261219 - Luphia) 睡眠時的教訓處理：路由、自動升級、反模式檢查。`since` 是上一次睡眠之後的第一個事件編號。
    pub(crate) fn process_lessons(
        &mut self,
        now: u64,
        since: u64,
    ) -> Result<LessonReport, KernelError> {
        let mut rep = LessonReport::default();

        // Info: (20261219 - Luphia) 1. 路由：升為正式、還沒路由的經驗
        for mut e in self.experiences() {
            if e.status != Status::Active || e.refs.iter().any(|r| r.starts_with("routed:")) {
                continue;
            }
            let route = match e.kind {
                Kind::Playbook => Route::Playbook(e.scope.clone()),
                Kind::Lesson => route_lesson(&e.text, &e.scope, &e.refs),
            };
            if route.is_mechanism() {
                let id = format!("lesson-{}", e.id);
                self.write_genome(
                    &format!("mind/proposals/{id}.md"),
                    &lesson_proposal_markdown(&id, &e.id, &route, &e.text, &e.source, now),
                )?;
            } else {
                let task = e.source.split('#').next().unwrap_or("");
                let example = self
                    .task(task)
                    .ok()
                    .and_then(|st| {
                        st.visible()
                            .filter_map(|s| s.observation.as_deref())
                            .filter(|o| is_error(o))
                            .last()
                            .map(error_line)
                    })
                    .unwrap_or_else(|| format!("（見事件 {}）", e.source));
                let title: String = e.text.chars().take(40).collect();
                self.write_genome(
                    &format!("knowledge/lessons/{}.md", e.id),
                    &knowledge_page(&title, &e.text, &example, &e.source, None),
                )?;
            }
            e.refs.push(format!("routed:{}", route.label()));
            self.save_experience(&e)?;
            self.log.append(
                now,
                None,
                EventBody::LessonRouted {
                    id: e.id.clone(),
                    route: route.label(),
                },
            )?;
            rep.routed.push((e.id.clone(), route.label()));
        }

        // Info: (20261219 - Luphia) 2. 自動升級
        let occ = self.occurrences()?;
        let mut escalated_at: HashMap<String, u64> = HashMap::new();
        for e in self.log.events() {
            if let EventBody::Escalated { key, .. } = &e.body {
                escalated_at.entry(key.clone()).or_insert(e.seq);
            }
        }
        for esc in escalations(&occ, now) {
            let id = short_id(&esc.key);
            match &esc.route {
                Route::ModelErrata => {
                    // Info: (20261219 - Luphia) 登錄簿的證據每次更新
                    self.write_genome(
                        &format!("knowledge/model-errata/{id}.md"),
                        &errata_page(&id, &self.cfg.model, &esc, now),
                    )?;
                }
                Route::Knowledge if !escalated_at.contains_key(&esc.key) => {
                    let title = format!(
                        "常見錯誤：{}",
                        borg_mind::context::one_line(&esc.example, 40)
                    );
                    self.write_genome(
                        &format!("knowledge/lessons/esc-{id}.md"),
                        &knowledge_page(
                            &title,
                            "這個錯誤反覆出現：先查清原因再動手，不要重試同樣的動作。",
                            &esc.example,
                            &format!("#{}", esc.events.last().copied().unwrap_or(0)),
                            lessons::trigger(&esc.example).as_deref(),
                        ),
                    )?;
                }
                r if r.is_mechanism() && !escalated_at.contains_key(&esc.key) => {
                    self.write_genome(
                        &format!("mind/proposals/esc-{id}.md"),
                        &proposal_markdown(&esc, &format!("esc-{id}"), now),
                    )?;
                }
                _ => {}
            }
            if escalated_at.contains_key(&esc.key) {
                continue;
            }
            let seq = self
                .log
                .append(
                    now,
                    None,
                    EventBody::Escalated {
                        key: esc.key.clone(),
                        route: esc.route.label(),
                        events: esc.events.clone(),
                    },
                )?
                .seq;
            escalated_at.insert(esc.key.clone(), seq);
            rep.escalated.push((esc.key.clone(), esc.route.label()));
        }

        // Info: (20261219 - Luphia) 3. 機制與文字的比例（至今）
        for e in self.log.events() {
            let r = match &e.body {
                EventBody::LessonRouted { route, .. } | EventBody::Escalated { route, .. } => route,
                _ => continue,
            };
            if r.starts_with("tool:") || r.starts_with("playbook:") || r == "directive" {
                rep.mechanism += 1;
            } else if r != "record" {
                rep.text += 1;
            }
        }

        // Info: (20261219 - Luphia) 4. 反模式
        let drafted: HashSet<&str> = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(e.body, EventBody::ExperienceDraft { .. }))
            .filter_map(|e| e.task.as_deref())
            .collect();
        let main: HashSet<&str> = self
            .log
            .events()
            .iter()
            .filter(|e| {
                matches!(&e.body, EventBody::TaskStart { from, .. } if !from.starts_with(DELEGATE_FROM))
            })
            .filter_map(|e| e.task.as_deref())
            .collect();
        for e in self.log.events().iter().filter(|e| e.seq >= since) {
            if let (Some(t), EventBody::TaskEnd { outcome }) = (e.task.as_deref(), &e.body) {
                let failed = !matches!(outcome, TaskOutcome::Success | TaskOutcome::Cancelled);
                if failed && main.contains(t) && !drafted.contains(t) {
                    rep.unrecorded.push(t.to_owned());
                }
            }
        }
        for (name, md) in self.proposals() {
            let stale = field(&md, "status") == Some("pending")
                && field(&md, "created")
                    .and_then(|c| c.parse::<u64>().ok())
                    .is_some_and(|c| now.saturating_sub(c) > PROPOSAL_STALE_SECS);
            if stale {
                rep.unimplemented
                    .push(name.trim_end_matches(".md").to_owned());
            }
        }
        for (key, at) in &escalated_at {
            let first_tasks: HashSet<&str> = occ
                .iter()
                .filter(|o| &o.key() == key && o.seq < *at)
                .map(|o| o.task.as_str())
                .collect();
            let again = occ
                .iter()
                .any(|o| &o.key() == key && o.seq > *at && !first_tasks.contains(o.task.as_str()));
            if again {
                rep.instance_only.push(format!("esc-{}", short_id(key)));
            }
        }
        rep.instance_only.sort();

        // Info: (20261219 - Luphia) 5. knowledge 的 verified 只能來自實測主張
        let root = self.cfg.genome_dir.join("knowledge");
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "md") {
                    continue;
                }
                let Ok(md) = std::fs::read_to_string(&p) else {
                    continue;
                };
                if field(&md, "status") != Some("verified") {
                    continue;
                }
                let body = md
                    .strip_prefix("---\n")
                    .and_then(|r| r.split_once("\n---").map(|(_, b)| b))
                    .unwrap_or(&md);
                if !borg_mind::claims::verified_ok(body) {
                    let fixed = md.replacen("status: verified", "status: unverified", 1);
                    std::fs::write(&p, fixed)?;
                    rep.downgraded.push(
                        p.strip_prefix(&self.cfg.genome_dir)
                            .unwrap_or(&p)
                            .display()
                            .to_string(),
                    );
                }
            }
        }
        rep.downgraded.sort();

        // Info: (20261219 - Luphia) 6. knowledge 的真值維護（PLAN §9.7.2）
        let root = self.cfg.genome_dir.clone();
        let mut changes = Vec::new();
        for e in self.log.events().iter().filter(|e| e.seq >= since) {
            if let (Some(t), EventBody::Attribution { layer, .. }) = (e.task.as_deref(), &e.body) {
                if layer != "knowledge" {
                    continue;
                }
                for p in self.knowledge_used(t) {
                    let why = format!("任務 {t} 的錯誤歸到 knowledge（#{}）", e.seq);
                    changes.extend(
                        borg_memory::truth::mark(&root, &p, "disputed", &why)
                            .map_err(KernelError::Invalid)?,
                    );
                }
            }
        }
        changes.extend(borg_memory::truth::expire(&root, now).map_err(KernelError::Invalid)?);
        if let Some(ix) = self.memory_index() {
            changes.extend(
                borg_memory::truth::contradictions(&ix, &root).map_err(KernelError::Invalid)?,
            );
        }
        rep.truth = changes
            .into_iter()
            .map(|c| {
                format!(
                    "{}：{} → {}（{}）",
                    c.path,
                    if c.from.is_empty() { "未標" } else { &c.from },
                    c.to,
                    c.reason
                )
            })
            .collect();
        Ok(rep)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_lines_are_found() {
        assert_eq!(
            error_line("[error] exit 1\nok\nsed: error: bad flag"),
            "sed: error: bad flag"
        );
        assert_eq!(error_line("exit 2\nfoo"), "exit 2");
        assert!(is_error("exit 1\nx") && is_error("[error] y") && !is_error("exit 0\nerror"));
    }
}

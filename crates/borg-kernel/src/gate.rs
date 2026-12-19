//! Info: (20261219 - Luphia)
//! 修正閘門（PLAN §9.7.8）：修正本身也要驗證，指標變差就自動退回。
//!
//! - **套用前**（[`Kernel::apply_change`]）：
//!   - `mind/directive-check.md` 由平台簽章，drone 只能提建議，不能改；`tool/` 只能經 `tool save`
//!     （自我測試且不比舊版差）。
//!   - knowledge 頁：修改必須附依據（frontmatter 的 `sources`，或附證據的實測主張）；已驗證（`verified`）
//!     的頁只能以全部由實測支持的內容取代（更強的證據）。
//!   - playbook：必須能解析、至少一個步驟。
//!   - 每次修改記 `GenomeChange` 事件：路徑、修改前後的內容（blob）、範圍、理由。
//! - **套用後**（睡眠時 [`Kernel::review_changes`]）：比較修改前後同範圍的指標，修改後累積
//!   [`MIN_AFTER`] 次以上才判斷；變差超過 [`MARGIN`] 就退回修改前的內容（工具退回上一版，沒有上一版就停用），
//!   記 `GenomeReview`。範圍：`tool:<名稱>`（呼叫的失敗率）、`playbook:<id>`（任務成功率）、
//!   `knowledge:<路徑>`（用到那一頁的任務成功率）、`mind`（全部任務的成功率）。
//! - 評估集（M0 的固定題組）接上之後，playbook 與提示的修改在套用前另外跑一次；目前以套用後的實際指標把關。

use crate::{Kernel, KernelError, DELEGATE_FROM};
use borg_events::{EventBody, TaskOutcome};
use borg_mind::lessons::tool_in;

/// Info: (20261219 - Luphia) 修改後至少幾次（任務或工具呼叫）才判斷。
pub const MIN_AFTER: usize = 5;
/// Info: (20261219 - Luphia) 修改前最多看幾次。
const BEFORE_WINDOW: usize = 20;
/// Info: (20261219 - Luphia) 變差超過這個比例就退回。
pub const MARGIN: f64 = 0.10;
/// Info: (20261219 - Luphia) 沒有修改前的紀錄時（新工具、新頁），修改後的成功率低於這個值就退回。
const FLOOR: f64 = 0.5;

/// Info: (20261219 - Luphia) 一次修改的判斷結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub id: String,
    pub path: String,
    pub verdict: String,
    pub detail: String,
}

fn is_error(obs: &str) -> bool {
    let first = obs.lines().next().unwrap_or("");
    obs.starts_with(crate::task::ERROR_PREFIX)
        || (first.starts_with("exit ") && !first.starts_with("exit 0"))
}

fn rate(v: &[bool]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().filter(|x| **x).count() as f64 / v.len() as f64)
}

impl Kernel {
    /// Info: (20261219 - Luphia) 經過閘門修改基因組的一個檔案（PLAN §9.7.8）。回傳修改編號。
    pub fn apply_change(
        &mut self,
        now: u64,
        rel: &str,
        content: &str,
        scope: &str,
        reason: &str,
    ) -> Result<String, KernelError> {
        let bad = |m: &str| Err(KernelError::Invalid(format!("{rel}：{m}")));
        let path = std::path::Path::new(rel);
        if path.is_absolute() || rel.contains("..") {
            return bad("只能是基因組內的相對路徑");
        }
        if rel == "mind/directive-check.md" {
            return bad("由平台簽章，drone 只能提出修改建議");
        }
        if rel.starts_with("tool/") {
            return bad("工具只能經 tool save（自我測試且不比舊版差）");
        }
        let full = self.cfg.genome_dir.join(rel);
        let old = std::fs::read_to_string(&full).ok();
        if rel.starts_with("knowledge/") {
            let field = |md: &str, k: &str| borg_mind::lessons::field(md, k).map(str::to_owned);
            let body = |md: &str| {
                md.strip_prefix("---\n")
                    .and_then(|r| r.split_once("\n---").map(|(_, b)| b.to_owned()))
                    .unwrap_or_else(|| md.to_owned())
            };
            let measured =
                !borg_mind::claims::only_measured(&borg_mind::claims::parse(content)).is_empty();
            if field(content, "sources").is_none() && !measured {
                return bad("knowledge 的修改必須附依據（sources，或附證據的實測主張）");
            }
            let was_verified = old
                .as_deref()
                .is_some_and(|o| field(o, "status").as_deref() == Some("verified"));
            if was_verified && !borg_mind::claims::verified_ok(&body(content)) {
                return bad("已驗證的頁只能以全部由實測支持的內容取代");
            }
        }
        if rel.starts_with("mind/playbooks/") {
            match borg_mind::Playbook::parse(content) {
                Ok(p) if !p.steps.is_empty() => {}
                Ok(_) => return bad("playbook 至少要有一個步驟"),
                Err(e) => return bad(&format!("playbook 無法解析：{e}")),
            }
        }
        let before = match &old {
            Some(o) => Some(self.blobs.put(o.as_bytes())?),
            None => None,
        };
        let after = self.blobs.put(content.as_bytes())?;
        if let Some(d) = full.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&full, content)?;
        let id = format!("chg-{}", self.log.events().last().map_or(0, |e| e.seq + 1));
        self.log.append(
            now,
            None,
            EventBody::GenomeChange {
                id: id.clone(),
                path: rel.to_owned(),
                before,
                after,
                scope: scope.to_owned(),
                reason: reason.to_owned(),
            },
        )?;
        Ok(id)
    }

    /// Info: (20261219 - Luphia) 指標的樣本：(事件編號, 是否成功)，依時間排序。
    fn samples(&self, scope: &str) -> Result<Vec<(u64, bool)>, KernelError> {
        let mut out = Vec::new();
        if let Some(tool) = scope.strip_prefix("tool:") {
            for t in self.main_tasks() {
                let st = self.task(&t)?;
                for s in st.visible() {
                    let (Some(a), Some(o)) = (s.action.as_deref(), s.observation.as_deref()) else {
                        continue;
                    };
                    if borg_mind::context::tools_used(std::iter::once(a), 8)
                        .iter()
                        .any(|x| x == tool)
                        || tool_in(a).as_deref() == Some(tool)
                    {
                        out.push((s.seq, !is_error(o)));
                    }
                }
            }
        } else {
            let mut ends: Vec<(String, u64, TaskOutcome)> = Vec::new();
            for e in self.log.events() {
                if let (Some(t), EventBody::TaskEnd { outcome }) = (e.task.as_deref(), &e.body) {
                    ends.push((t.to_owned(), e.seq, *outcome));
                }
            }
            let main = self.main_tasks();
            for (t, seq, outcome) in ends {
                if !main.contains(&t) || outcome == TaskOutcome::Cancelled {
                    continue;
                }
                let hit = if let Some(p) = scope.strip_prefix("playbook:") {
                    self.task(&t)?.playbook.as_ref().is_some_and(|x| x.id == p)
                } else if let Some(p) = scope.strip_prefix("knowledge:") {
                    self.knowledge_used(&t).iter().any(|x| x == p)
                } else {
                    scope == "mind"
                };
                if hit {
                    out.push((seq, outcome == TaskOutcome::Success));
                }
            }
        }
        out.sort();
        Ok(out)
    }

    fn main_tasks(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .log
            .events()
            .iter()
            .filter(|e| {
                matches!(&e.body, EventBody::TaskStart { from, .. } if !from.starts_with(DELEGATE_FROM))
            })
            .filter_map(|e| e.task.clone())
            .collect();
        v.dedup();
        v
    }

    /// Info: (20261219 - Luphia) 睡眠時：判斷還沒結論的修改；變差的退回。
    pub fn review_changes(&mut self, now: u64) -> Result<Vec<Review>, KernelError> {
        let reviewed: std::collections::HashSet<String> = self
            .log
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::GenomeReview { id, .. } => Some(id.clone()),
                _ => None,
            })
            .collect();
        let pending: Vec<(u64, String, String, Option<borg_types::Hash32>, String)> = self
            .log
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::GenomeChange {
                    id,
                    path,
                    before,
                    scope,
                    ..
                } if !reviewed.contains(id) => {
                    Some((e.seq, id.clone(), path.clone(), *before, scope.clone()))
                }
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        for (seq, id, path, before, scope) in pending {
            let s = self.samples(&scope)?;
            let pre: Vec<bool> = s
                .iter()
                .filter(|(q, _)| *q < seq)
                .rev()
                .take(BEFORE_WINDOW)
                .map(|(_, ok)| *ok)
                .collect();
            let post: Vec<bool> = s
                .iter()
                .filter(|(q, _)| *q > seq)
                .map(|(_, ok)| *ok)
                .collect();
            if post.len() < MIN_AFTER {
                continue;
            }
            let after = rate(&post).unwrap_or(1.0);
            let base = rate(&pre);
            let worse = match base {
                Some(b) => after + MARGIN < b,
                None => after < FLOOR,
            };
            let detail = format!(
                "{scope}：修改前 {}、修改後 {:.0}%（{} 次）",
                base.map_or("沒有紀錄".to_owned(), |b| format!(
                    "{:.0}%（{} 次）",
                    b * 100.0,
                    pre.len()
                )),
                after * 100.0,
                post.len()
            );
            let verdict = if worse {
                self.revert(&path, before, &scope)?;
                "reverted"
            } else {
                "kept"
            };
            self.log.append(
                now,
                None,
                EventBody::GenomeReview {
                    id: id.clone(),
                    verdict: verdict.into(),
                    detail: detail.clone(),
                },
            )?;
            out.push(Review {
                id,
                path,
                verdict: verdict.into(),
                detail,
            });
        }
        Ok(out)
    }

    fn revert(
        &mut self,
        path: &str,
        before: Option<borg_types::Hash32>,
        scope: &str,
    ) -> Result<(), KernelError> {
        if let Some(name) = scope.strip_prefix("tool:") {
            let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
            if tools.rollback(name).is_err() {
                // Info: (20261219 - Luphia) 沒有上一版：停用
                let dir = self.cfg.genome_dir.join("tool");
                std::fs::create_dir_all(dir.join(".disabled"))?;
                let _ = std::fs::rename(dir.join(name), dir.join(".disabled").join(name));
            }
            return Ok(());
        }
        let full = self.cfg.genome_dir.join(path);
        match before {
            Some(h) => {
                let b = self
                    .blobs
                    .get(&h)
                    .map_err(|e| KernelError::Invalid(e.to_string()))?;
                std::fs::write(full, b)?;
            }
            None => {
                let _ = std::fs::remove_file(full);
            }
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) `tool save` 存入新版本後記一次修改（範圍 `tool:<名稱>`），之後依呼叫的失敗率判斷。
    pub(crate) fn note_tool_saved(&mut self, now: u64, name: &str) -> Result<(), KernelError> {
        let manifest = self.cfg.genome_dir.join("tool").join(name).join("TOOL.md");
        let after = self.blobs.put(&std::fs::read(manifest)?)?;
        let id = format!("chg-{}", self.log.events().last().map_or(0, |e| e.seq + 1));
        self.log.append(
            now,
            None,
            EventBody::GenomeChange {
                id,
                path: format!("tool/{name}"),
                before: None,
                after,
                scope: format!("tool:{name}"),
                reason: "tool save".into(),
            },
        )?;
        Ok(())
    }
}

//! Info: (20261219 - Luphia)
//! 驗收檢查在 Kernel 的部分（PLAN §6.1「驗收檢查」，v0.59；規則在 `borg_mind::acceptance`；
//! `docs/decisions/2026-11-23-acceptance-checks.md`）。
//!
//! - 清單由 Kernel 保管：`Stage` 事件 `acceptance`（最新一筆有效），重播與續跑用同一份。
//! - `revise_acceptance`：模型修改清單要寫正當理由；不能改到沒有可執行的檢查。
//! - 宣告完成時：Kernel 在沙箱執行每個 `command`，確認每張 `look` 截圖在最後一次產生檔案之後看過且通過；
//!   有一項不過就退回。結果寫回清單（上下文顯示每項最近的結果）。

use crate::stages::ACCEPTANCE;
use crate::task::{TaskState, ERROR_PREFIX};
use crate::{look_verdict, Kernel, KernelError};
use borg_mind::acceptance::{self as ac, Item, Record, Revision};
use borg_mind::ModelAction;
use std::path::Path;

/// Info: (20261219 - Luphia) 驗收檢查沒過時 done 的回覆開頭。
pub const ACCEPTANCE_FAILED: &str = "驗收檢查沒有通過";
/// Info: (20261219 - Luphia) 每項失敗輸出放進觀察的上限（字元）。
const OUTPUT_TAIL: usize = 600;

/// Info: (20261219 - Luphia) 宣告完成時的驗收結果。
pub(crate) enum Gate {
    /// Info: (20261219 - Luphia) 沒有 Kernel 保管的清單（關閉，或模型沒寫出可執行的檢查）：照原本的流程。
    Off,
    Passed,
    Failed(String),
}

fn tail(s: &str, max: usize) -> String {
    let t = s.trim();
    let n = t.chars().count();
    if n <= max {
        t.to_owned()
    } else {
        format!("…{}", t.chars().skip(n - max).collect::<String>())
    }
}

impl TaskState {
    /// Info: (20261219 - Luphia) Kernel 保管的驗收清單。
    pub fn acceptance(&self) -> Option<Record> {
        self.stages.get(ACCEPTANCE).and_then(|s| Record::decode(s))
    }

    /// Info: (20261219 - Luphia)
    /// 最後一個產生或修改檔案的步驟之後，看 `shot` 的 look 的綜合結論（「通過」「有問題」「無法判斷」）。
    /// 沒有看過時 None。
    pub fn looked_since_output(&self, shot: &str) -> Option<&'static str> {
        let steps: Vec<_> = self.visible().collect();
        let last_output = steps
            .iter()
            .rposition(|s| {
                let obs = s.observation.as_deref().unwrap_or("");
                match s.action.as_deref().and_then(|a| ModelAction::parse(a).ok()) {
                    Some(ModelAction::Write { path, .. }) => {
                        !s.is_error() && !path.ends_with(".png")
                    }
                    Some(ModelAction::Run { .. }) => {
                        // Info: (20261219 - Luphia) 產生截圖本身（tool shot）不算改動產出
                        let shooting = s
                            .action
                            .as_deref()
                            .is_some_and(|a| a.contains("shot") && a.contains(".png"));
                        !s.is_error() && !obs.contains("--- stdout ---") && !shooting
                    }
                    _ => false,
                }
            })
            .map_or(0, |i| i + 1);
        let want = shot.trim_start_matches("./");
        steps[last_output..].iter().rev().find_map(|s| {
            match s.action.as_deref().and_then(|a| ModelAction::parse(a).ok()) {
                Some(ModelAction::Look { paths, .. })
                    if paths.iter().any(|p| p.trim_start_matches("./") == want) =>
                {
                    Some(look_verdict(s.observation.as_deref().unwrap_or("")).unwrap_or("無法判斷"))
                }
                _ => None,
            }
        })
    }

    /// Info: (20261219 - Luphia) 交付摘要的附註：修改過的驗收清單（主人交辦的任務）、沒有檢查的畫面。
    pub fn acceptance_note(&self) -> String {
        let Some(r) = self.acceptance() else {
            return String::new();
        };
        let mut out = String::new();
        if self.from == "owner" && !r.revisions.is_empty() {
            out.push_str("\n（驗收清單修改過：");
            out.push_str(
                &r.revisions
                    .iter()
                    .map(|v| format!("第 {} 步：{}", v.step, v.reason))
                    .collect::<Vec<_>>()
                    .join("；"),
            );
            out.push('）');
        }
        let unseen: Vec<&str> = r
            .items
            .iter()
            .filter(|i| i.verify == ac::REVIEW && i.why.contains("畫面未檢查"))
            .map(|i| i.item.as_str())
            .collect();
        if !unseen.is_empty() {
            out.push_str(&format!("\n（畫面未檢查：{}）", unseen.join("、")));
        }
        out
    }
}

impl Kernel {
    /// Info: (20261219 - Luphia) `revise_acceptance`：模型修改驗收清單，要寫正當理由。
    pub(crate) fn revise_acceptance(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        n: u32,
        items: Vec<Item>,
        reason: &str,
    ) -> Result<String, KernelError> {
        let Some(old) = state.acceptance().filter(|_| self.cfg.acceptance_checks) else {
            return Ok(format!(
                "{ERROR_PREFIX}這個任務沒有 Kernel 保管的驗收清單，不需要 revise_acceptance"
            ));
        };
        if reason.trim().chars().count() < ac::MIN_REASON {
            return Ok(format!(
                "{ERROR_PREFIX}修改驗收清單要附正當理由（至少 {} 個字）：說明為什麼原本的條件或檢查不對",
                ac::MIN_REASON
            ));
        }
        let items: Vec<Item> = items
            .into_iter()
            .map(|i| Item {
                verify: i.verify.trim().to_lowercase(),
                ..i
            })
            .collect();
        let items = ac::degrade(items, self.cfg.screenshot);
        let problems = ac::problems(&items);
        if !problems.is_empty() {
            return Ok(format!(
                "{ERROR_PREFIX}新的驗收清單不合規則，沒有修改：{}",
                problems.join("；")
            ));
        }
        let mut r = Record::new(items);
        r.revisions = old.revisions.clone();
        r.revisions.push(Revision {
            step: n,
            reason: reason.trim().to_owned(),
        });
        self.record_acceptance(now, id, &r)?;
        Ok(format!(
            "驗收清單已修改（第 {} 次；理由：{}）。新的清單：\n{}",
            r.revisions.len(),
            reason.trim(),
            r.render()
        ))
    }

    fn record_acceptance(&mut self, now: u64, id: &str, r: &Record) -> Result<(), KernelError> {
        let report = self.blobs.put(r.encode().as_bytes())?;
        self.log.append(
            now,
            Some(id),
            borg_events::EventBody::Stage {
                name: ACCEPTANCE.into(),
                report,
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 宣告完成時：執行驗收清單的檢查。
    pub(crate) fn acceptance_gate(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        n: u32,
        workdir: &Path,
    ) -> Result<Gate, KernelError> {
        if !self.cfg.acceptance_checks {
            return Ok(Gate::Off);
        }
        let Some(mut r) = state.acceptance().filter(Record::gated) else {
            return Ok(Gate::Off);
        };
        let genome = self.cfg.genome_dir.clone();
        let mut failed = Vec::new();
        for (i, it) in r.items.clone().iter().enumerate() {
            let status = match it.verify.as_str() {
                ac::COMMAND => {
                    // Info: (20261219 - Luphia) 每次宣告完成用自己的標籤：產出改過之後要重跑，不能拿到上一次的結果
                    let label = format!("{id}.accept-{}-s{n}", i + 1);
                    match self.rerun_output(now, &label, &it.check, workdir, &genome)? {
                        Some((true, _)) => "pass",
                        Some((false, out)) => {
                            failed.push(format!(
                                "{}. {}：檢查指令 `{}` 沒有通過{}",
                                i + 1,
                                it.item,
                                it.check,
                                if out.trim().is_empty() {
                                    String::new()
                                } else {
                                    format!("\n{}", tail(&out, OUTPUT_TAIL))
                                }
                            ));
                            "fail"
                        }
                        None => {
                            failed.push(format!(
                                "{}. {}：檢查指令 `{}` 無法執行（語法無法解析，或需要裁決的指令不能當檢查）",
                                i + 1,
                                it.item,
                                it.check
                            ));
                            "fail"
                        }
                    }
                }
                ac::LOOK => match state.looked_since_output(&it.shot) {
                    Some("通過") => "pass",
                    Some(v) => {
                        failed.push(format!(
                            "{}. {}：截圖 {} 的 look 結論是「{v}」",
                            i + 1,
                            it.item,
                            it.shot
                        ));
                        "fail"
                    }
                    None => {
                        failed.push(format!(
                            "{}. {}：最後一次產生檔案之後還沒看過截圖 {}（先 `tool shot <頁面> {}`，再以 look 看：{}）",
                            i + 1,
                            it.item,
                            it.shot,
                            it.shot,
                            it.check
                        ));
                        "fail"
                    }
                },
                _ => "",
            };
            if let Some(s) = r.status.get_mut(i) {
                *s = status.into();
            }
        }
        self.record_acceptance(now, id, &r)?;
        if failed.is_empty() {
            return Ok(Gate::Passed);
        }
        Ok(Gate::Failed(format!(
            "{ERROR_PREFIX}{ACCEPTANCE_FAILED}（{}／{} 項不過）：\n{}\n修正後再送出 done；如果是驗收條件或檢查本身不對，用 revise_acceptance 附理由修改。",
            failed.len(),
            r.items.iter().filter(|i| i.verify != ac::REVIEW).count(),
            failed.join("\n")
        )))
    }

    /// Info: (20261219 - Luphia) 給獨立審查的驗收說明：要人判斷的項目，以及 Kernel 已執行的檢查（審查者也判斷檢查有沒有真的驗到）。
    pub(crate) fn acceptance_review_context(state: &TaskState) -> String {
        let Some(r) = state.acceptance().filter(Record::gated) else {
            return String::new();
        };
        let mut t = String::from("\n\n驗收清單（Kernel 已執行指令與截圖檢查；請判斷 review 項目，也判斷這些檢查有沒有真的驗到它的條件）：");
        for (i, it) in r.items.iter().enumerate() {
            let how = match it.verify.as_str() {
                ac::COMMAND => format!("檢查指令 `{}`", it.check),
                ac::LOOK => format!("截圖 {}：{}", it.shot, it.check),
                _ => format!("請審查（{}）", it.why),
            };
            t.push_str(&format!("\n{}. {}：{how}", i + 1, it.item));
        }
        t
    }
}

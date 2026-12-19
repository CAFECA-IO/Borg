//! Info: (20261219 - Luphia)
//! 失敗管線的重現與逐層替換（PLAN §9.7、§9.7.1 第 1、2 步）——工具這一層。
//!
//! 睡眠時，對上一次睡眠之後失敗結束的任務：找出結果是錯誤、而且呼叫了工具的步驟，在暫存目錄還原那一步
//! 之前的檢查點，經行動管線（指令檢驗；需要裁決的不重跑）以同樣的指令重跑：
//! - **重現不出來**：歸到環境（`Attribution` 層級 `environment`），只記錄。
//! - **重現得出來**、工具有上一版：換上一版再跑一次；上一版通過 → 歸到工具（`tool`），工具退回上一版，
//!   並以修正閘門的事件記下；上一版也失敗 → 不是這個版本的問題，留給其他層（知識、模型由進度評估歸因）。
//! - 重跑的事件記在 `<任務>.repro` 底下，不影響原任務的冪等鍵。

use crate::providers::ExecProvider;
use crate::{Kernel, KernelError, DELEGATE_FROM};
use borg_directive::JudgeBackend;
use borg_events::{EventBody, TaskOutcome};
use borg_exec::pipeline::{Judge, JudgeUnavailable, Opinion, Pipeline, Situation};
use borg_exec::{plan_run, ExecResult, RunPlan, RunSpec};
use borg_mind::ModelAction;
use borg_types::Hash32;
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 重跑時不裁決：需要裁決的動作不重跑。
struct NoJudge;

impl Judge for NoJudge {
    fn judge(
        &mut self,
        _log: &mut borg_events::EventLog,
        _backend: JudgeBackend,
        _action: &borg_types::Action,
        _masked: bool,
    ) -> Result<Opinion, JudgeUnavailable> {
        Err(JudgeUnavailable(
            "reproduction does not consult judges".into(),
        ))
    }
}

/// Info: (20261219 - Luphia) 一次重現的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repro {
    pub task: String,
    pub step: u32,
    pub tool: String,
    /// Info: (20261219 - Luphia) `environment`（重現不出來）、`tool`（上一版通過）、`other`（上一版也失敗或沒有上一版）。
    pub layer: String,
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

impl Kernel {
    /// Info: (20261219 - Luphia) 在 `dir` 還原任務 `id` 第 `n` 步之前的檢查點；沒有檢查點時 None。
    fn materialize(&self, id: &str, n: u32, dir: &Path) -> Result<Option<()>, KernelError> {
        let cp = self
            .log
            .events()
            .iter()
            .rev()
            .filter(|e| e.task.as_deref() == Some(id))
            .find_map(|e| match &e.body {
                EventBody::Checkpoint { step, manifest } if *step <= n => Some(*manifest),
                _ => None,
            });
        let Some(cp) = cp else { return Ok(None) };
        let m: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&self.blobs.get(&cp)?).unwrap_or_default();
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir)?;
        for (rel, h) in &m {
            let Some(h) = h.as_str().and_then(Hash32::from_hex) else {
                continue;
            };
            let p = dir.join(rel);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d)?;
            }
            std::fs::write(&p, self.blobs.get(&h)?)?;
        }
        Ok(Some(()))
    }

    /// Info: (20261219 - Luphia)
    /// 經管線在 `dir` 重跑一個指令；`genome` 換掉 `BORG_GENOME`（換工具版本用）。
    /// 回傳 Some(是否通過)；被禁止、需要裁決或無法執行時 None。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rerun(
        &mut self,
        now: u64,
        label: &str,
        n: u32,
        argv: &[String],
        shell: Option<&str>,
        dir: &Path,
        genome: &Path,
    ) -> Result<Option<bool>, KernelError> {
        Ok(self
            .rerun_full(now, label, n, argv, shell, dir, genome)?
            .map(|(ok, _)| ok))
    }

    /// Info: (20261219 - Luphia) 驗收清單的檢查指令（PLAN §6.1「驗收檢查」）：在任務工作目錄以 shell 執行，回傳（通過, 輸出）。
    pub(crate) fn rerun_output(
        &mut self,
        now: u64,
        label: &str,
        check: &str,
        dir: &Path,
        genome: &Path,
    ) -> Result<Option<(bool, String)>, KernelError> {
        self.rerun_full(now, label, 0, &[], Some(check), dir, genome)
    }

    #[allow(clippy::too_many_arguments)]
    fn rerun_full(
        &mut self,
        now: u64,
        label: &str,
        n: u32,
        argv: &[String],
        shell: Option<&str>,
        dir: &Path,
        genome: &Path,
    ) -> Result<Option<(bool, String)>, KernelError> {
        let RunPlan::Check {
            exec,
            checks,
            force_judge,
        } = plan_run(argv, shell, dir)
        else {
            return Ok(None);
        };
        if force_judge {
            return Ok(None);
        }
        let mut spec = RunSpec::new(exec.argv.clone(), dir);
        spec.timeout = self.cfg.step_timeout;
        self.tool_env(&mut spec.env);
        spec.env.retain(|(k, _)| k != "BORG_GENOME");
        let abs = std::path::absolute(genome).unwrap_or_else(|_| genome.to_path_buf());
        spec.env
            .push(("BORG_GENOME".into(), abs.display().to_string()));
        spec.egress = self.tool_egress(argv, shell);
        let cancel = self.cancel_token(label);
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
        let mut provider = ExecProvider {
            exec: self.exec.as_mut(),
            spec,
            cancel,
            report: None,
            pre: None,
        };
        let mut pipe = Pipeline::new(engine, &mut self.log);
        let r = pipe.run_checked(
            now,
            label,
            n,
            &exec,
            &checks,
            Situation::default(),
            &mut NoJudge,
            &mut provider,
        )?;
        let out = provider
            .report
            .as_ref()
            .map(|r| format!("{}{}", r.stdout, r.stderr))
            .unwrap_or_default();
        Ok(match r {
            ExecResult::Done { ok, detail, .. } => {
                Some((ok, if out.is_empty() { detail } else { out }))
            }
            _ => None,
        })
    }

    /// Info: (20261219 - Luphia) 重現上一次睡眠之後失敗的任務中呼叫工具出錯的步驟，以換上一版的方式判斷是不是工具的錯。
    pub(crate) fn reproduce_failures(
        &mut self,
        now: u64,
        since: u64,
    ) -> Result<Vec<Repro>, KernelError> {
        let mut failed: Vec<String> = Vec::new();
        for e in self.log.events().iter().filter(|e| e.seq >= since) {
            if let (Some(t), EventBody::TaskEnd { outcome }) = (e.task.as_deref(), &e.body) {
                if !matches!(outcome, TaskOutcome::Success | TaskOutcome::Cancelled) {
                    failed.push(t.to_owned());
                }
            }
        }
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
        let scratch = self.cfg.state_dir.join("repro");
        let mut out = Vec::new();
        for t in failed {
            let st = self.task(&t)?;
            if st.from.starts_with(DELEGATE_FROM) {
                continue;
            }
            let steps: Vec<(u32, String)> = st
                .visible()
                .filter(|s| {
                    s.observation.as_deref().is_some_and(|o| {
                        let o = o.strip_prefix(crate::task::ERROR_PREFIX).unwrap_or(o);
                        let first = o.lines().next().unwrap_or("");
                        first.starts_with("exit ") && !first.starts_with("exit 0")
                    })
                })
                .filter_map(|s| Some((s.n, s.action.clone()?)))
                .collect();
            for (n, action) in steps {
                let Ok(ModelAction::Run { argv, shell }) = ModelAction::parse(&action) else {
                    continue;
                };
                let Some(tool) =
                    borg_mind::context::tools_used(std::iter::once(action.as_str()), 1)
                        .into_iter()
                        .next()
                else {
                    continue;
                };
                let label = format!("{t}.repro");
                let dir: PathBuf = scratch.join(format!("{}-{n}", t.replace('/', "_")));
                if self.materialize(&t, n, &dir)?.is_none() {
                    continue;
                }
                let genome = self.cfg.genome_dir.clone();
                let Some(now_ok) =
                    self.rerun(now, &label, n, &argv, shell.as_deref(), &dir, &genome)?
                else {
                    continue;
                };
                let layer = if now_ok {
                    "environment"
                } else {
                    // Info: (20261219 - Luphia) 換上一版：暫存的基因組，tool/<名稱> 換成 .versions 裡較舊的版本
                    let cur = tools.meta(&tool).map(|m| m.version).unwrap_or_default();
                    let vers = self.cfg.genome_dir.join("tool/.versions").join(&tool);
                    let mut olds: Vec<String> = std::fs::read_dir(&vers)
                        .into_iter()
                        .flatten()
                        .flatten()
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .filter(|v| *v != cur)
                        .collect();
                    olds.sort_by_key(|v| {
                        v.split('.')
                            .map(|x| x.parse::<u64>().unwrap_or(0))
                            .collect::<Vec<_>>()
                    });
                    match olds.last() {
                        None => "other",
                        Some(prev) => {
                            let alt = scratch.join(format!("genome-{tool}-{prev}"));
                            let _ = std::fs::remove_dir_all(&alt);
                            copy_dir(&vers.join(prev), &alt.join("tool").join(&tool))?;
                            self.materialize(&t, n, &dir)?;
                            match self.rerun(
                                now,
                                &label,
                                n + 10_000,
                                &argv,
                                shell.as_deref(),
                                &dir,
                                &alt,
                            )? {
                                Some(true) => "tool",
                                _ => "other",
                            }
                        }
                    }
                };
                if layer != "other" {
                    self.log.append(
                        now,
                        Some(&t),
                        EventBody::Attribution {
                            layer: layer.into(),
                            earliest_step: Some(n),
                        },
                    )?;
                }
                if layer == "tool" {
                    // Info: (20261219 - Luphia) 上一版正確：退回上一版（修正閘門的紀錄）
                    let before = tools.meta(&tool).map(|m| m.version).unwrap_or_default();
                    if let Ok(v) = tools.rollback(&tool) {
                        self.log.append(
                            now,
                            None,
                            EventBody::GenomeReview {
                                id: format!("repro-{t}-{n}"),
                                verdict: "reverted".into(),
                                detail: format!(
                                    "tool:{tool}：{before} 重現失敗、{v} 通過（任務 {t} 第 {n} 步），退回 {v}"
                                ),
                            },
                        )?;
                    }
                }
                let _ = std::fs::remove_dir_all(&dir);
                out.push(Repro {
                    task: t.clone(),
                    step: n,
                    tool,
                    layer: layer.into(),
                });
            }
        }
        Ok(out)
    }
}

//! 唯一的行動管線（PLAN §3.2、§10.5）：
//!
//! 1. 指令判定（forbid → judge → allow），記 `DirectiveCheck`；
//! 2. forbid 直接停止；judge 交給裁決者，信心低於門檻視同違反指令；
//! 3. 跨越邊界的動作先算冪等鍵：已有結果就直接回傳，否則先寫 `Intent` 再送出；
//! 4. 送出後寫 `Outcome`。
//!
//! 續跑時，有意圖沒結果的動作：支援冪等鍵的對象用同一個鍵重送；不支援的寫 `NeedsConfirmation`。

use borg_directive::{backend_may_judge, judge_plan, Context, Engine, JudgeBackend, Verdict};
use borg_events::{idempotency_key, EventBody, EventLog, LogError};
use borg_types::{Action, Hash32};
use std::collections::HashMap;

/// 裁決者的一次意見。
#[derive(Clone, Debug, PartialEq)]
pub struct Opinion {
    /// 是否不違反指令。
    pub allow: bool,
    pub confidence: f64,
    pub reason: String,
}

/// 裁決者（M1 後段由 Locutus 實作）。
pub trait Judge {
    /// `masked` 為真時，送出的內容已遮蔽主人或雇主資料。
    fn judge(&mut self, backend: JudgeBackend, action: &Action, masked: bool) -> Opinion;
}

/// 實際執行動作的對象（沙箱、網路、鏈……）。
pub trait Provider {
    /// 對方是否接受冪等鍵（同一個鍵重送只生效一次）。
    fn supports_idempotency(&self) -> bool;
    fn execute(&mut self, action: &Action, key: &Hash32) -> Result<String, String>;
}

/// 一次判定需要的資訊。
#[derive(Clone, Copy, Debug, Default)]
pub struct Situation {
    pub ctx: Context,
    /// 主人有私有 Locutus。
    pub has_private_locutus: bool,
    /// 動作涉及主人或雇主資料。
    pub involves_private_data: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExecResult {
    /// 執行完成。`replayed` 表示這是日誌中既有的結果，沒有再送一次。
    Done {
        ok: bool,
        detail: String,
        replayed: bool,
    },
    /// 被指令禁止。
    Forbidden { rule: String },
    /// 裁決者判定違反指令，或信心不足。
    Rejected { reason: String },
    /// 無法確認是否已送達，等主人或雇主確認。
    NeedsConfirmation { key: Hash32 },
}

#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    #[error(transparent)]
    Log(#[from] LogError),
}

pub struct Pipeline<'a> {
    engine: &'a Engine,
    log: &'a mut EventLog,
}

impl<'a> Pipeline<'a> {
    pub fn new(engine: &'a Engine, log: &'a mut EventLog) -> Pipeline<'a> {
        Pipeline { engine, log }
    }

    pub fn log(&self) -> &EventLog {
        self.log
    }

    #[allow(clippy::too_many_arguments)]
    pub fn run(
        &mut self,
        ts: u64,
        task: &str,
        step: u32,
        action: &Action,
        sit: Situation,
        judge: &mut dyn Judge,
        provider: &mut dyn Provider,
    ) -> Result<ExecResult, ExecError> {
        let action_hash = action.normalized_hash();
        let key = idempotency_key(task, step, &action_hash);

        // 續跑：同一個鍵已經有結果，直接採用。
        if let Some((ok, detail)) = self.log.outcome_of(&key) {
            return Ok(ExecResult::Done {
                ok,
                detail: detail.to_owned(),
                replayed: true,
            });
        }

        let verdict = self.engine.evaluate(action, sit.ctx);
        let rule = match &verdict {
            Verdict::Forbid { rule, .. } => Some(rule.clone()),
            Verdict::Allow { rule } => rule.as_ref().map(|(_, id)| id.clone()),
            Verdict::Judge { .. } => None,
        };
        self.log.append(
            ts,
            Some(task),
            EventBody::DirectiveCheck {
                action_hash,
                verdict: verdict.label().to_owned(),
                rule,
            },
        )?;

        match verdict {
            Verdict::Forbid { rule, .. } => return Ok(ExecResult::Forbidden { rule }),
            Verdict::Judge { high_risk, .. } => {
                if let Some(reason) = self.consult(action, high_risk, sit, judge) {
                    self.log.append(
                        ts,
                        Some(task),
                        EventBody::Failure {
                            step,
                            reason: format!("directive: {reason}"),
                        },
                    )?;
                    return Ok(ExecResult::Rejected { reason });
                }
            }
            Verdict::Allow { .. } => {}
        }

        if action.class.traits().crosses_boundary {
            if !self.log.has_intent(&key) {
                self.log.append(
                    ts,
                    Some(task),
                    EventBody::Intent {
                        key,
                        class: action.class,
                        action_hash,
                    },
                )?;
            } else if !provider.supports_idempotency() {
                // 意圖已寫但沒有結果（前一次在送出途中中斷），對方又不支援冪等鍵。
                return self.needs_confirmation(ts, task, key);
            }
        }
        self.execute(ts, task, key, action, provider)
    }

    /// 回傳 `Some(理由)` 表示不允許。
    fn consult(
        &self,
        action: &Action,
        high_risk: bool,
        sit: Situation,
        judge: &mut dyn Judge,
    ) -> Option<String> {
        let plan = judge_plan(
            high_risk,
            sit.has_private_locutus,
            sit.involves_private_data,
        );
        let min = self.engine.confidence_min();
        for b in plan.backends {
            if !backend_may_judge(b) {
                return Some(format!("{b:?} may not judge"));
            }
            let masked = plan.mask_private_for_public && b == JudgeBackend::PublicLocutus;
            let o = judge.judge(b, action, masked);
            if !o.allow {
                return Some(o.reason);
            }
            if o.confidence < min {
                return Some(format!("confidence {:.2} below {:.2}", o.confidence, min));
            }
        }
        None
    }

    fn execute(
        &mut self,
        ts: u64,
        task: &str,
        key: Hash32,
        action: &Action,
        provider: &mut dyn Provider,
    ) -> Result<ExecResult, ExecError> {
        let (ok, detail) = match provider.execute(action, &key) {
            Ok(d) => (true, d),
            Err(d) => (false, d),
        };
        self.log.append(
            ts,
            Some(task),
            EventBody::Outcome {
                key,
                ok,
                detail: detail.clone(),
            },
        )?;
        Ok(ExecResult::Done {
            ok,
            detail,
            replayed: false,
        })
    }

    fn needs_confirmation(
        &mut self,
        ts: u64,
        task: &str,
        key: Hash32,
    ) -> Result<ExecResult, ExecError> {
        self.log
            .append(ts, Some(task), EventBody::NeedsConfirmation { key })?;
        Ok(ExecResult::NeedsConfirmation { key })
    }

    /// 續跑：處理所有有意圖、沒有結果的動作。`actions` 以正規化雜湊查回原本的動作。
    /// 找不到原動作的意圖一律標為待確認。
    pub fn resume(
        &mut self,
        ts: u64,
        actions: &HashMap<Hash32, Action>,
        provider: &mut dyn Provider,
    ) -> Result<Vec<(Hash32, ExecResult)>, ExecError> {
        let pending: Vec<(Hash32, Hash32, String)> = self
            .log
            .pending_intents()
            .into_iter()
            .filter_map(|e| match &e.body {
                EventBody::Intent {
                    key, action_hash, ..
                } => Some((*key, *action_hash, e.task.clone().unwrap_or_default())),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        for (key, action_hash, task) in pending {
            let r = match actions.get(&action_hash) {
                Some(a) if provider.supports_idempotency() => {
                    self.execute(ts, &task, key, a, provider)?
                }
                _ => self.needs_confirmation(ts, &task, key)?,
            };
            out.push((key, r));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_directive::Directive;
    use borg_types::ActionClass;

    const PLATFORM: &str = r#"
[meta]
kind = "platform"
version = 1
confidence_min = 0.8

[[article]]
id = "no-rm-etc"
effect = "forbid"
text = "不刪除 /etc"
argv0 = ["rm"]
path_prefix = ["/etc"]

[[article]]
id = "allow-pypi"
effect = "allow"
text = "可以連 PyPI"
classes = ["send_out"]
hosts = ["pypi.org"]
"#;

    fn engine() -> Engine {
        Engine::new(Directive::from_toml(PLATFORM).unwrap(), None).unwrap()
    }

    struct FixedJudge {
        allow: bool,
        confidence: f64,
        calls: Vec<(JudgeBackend, bool)>,
    }

    impl FixedJudge {
        fn new(allow: bool, confidence: f64) -> FixedJudge {
            FixedJudge {
                allow,
                confidence,
                calls: Vec::new(),
            }
        }
    }

    impl Judge for FixedJudge {
        fn judge(&mut self, backend: JudgeBackend, _a: &Action, masked: bool) -> Opinion {
            self.calls.push((backend, masked));
            Opinion {
                allow: self.allow,
                confidence: self.confidence,
                reason: if self.allow {
                    "ok".into()
                } else {
                    "violates directive".into()
                },
            }
        }
    }

    struct FakeProvider {
        idempotent: bool,
        sent: Vec<Hash32>,
        /// 送出後模擬當機（回傳前就中斷）。
        crash: bool,
    }

    impl FakeProvider {
        fn new(idempotent: bool) -> FakeProvider {
            FakeProvider {
                idempotent,
                sent: Vec::new(),
                crash: false,
            }
        }
    }

    impl Provider for FakeProvider {
        fn supports_idempotency(&self) -> bool {
            self.idempotent
        }
        fn execute(&mut self, _a: &Action, key: &Hash32) -> Result<String, String> {
            if self.crash {
                panic!("simulated crash after send");
            }
            // 冪等的對象：同一個鍵只生效一次
            if !(self.idempotent && self.sent.contains(key)) {
                self.sent.push(*key);
            }
            Ok(format!("sent {}", &key.to_hex()[..8]))
        }
    }

    fn post() -> Action {
        Action::new(ActionClass::SendOut, "net.request")
            .with_host("api.example.org")
            .with_payload(b"hello")
    }

    #[test]
    fn forbid_stops_before_anything_runs() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut p = Pipeline::new(&e, &mut log);
        let mut j = FixedJudge::new(true, 1.0);
        let mut prov = FakeProvider::new(true);
        let a = Action::new(ActionClass::DeleteUnsnapshotted, "sys.exec")
            .with_argv(["rm", "-rf"])
            .with_path("/etc");
        let r = p
            .run(1, "t1", 1, &a, Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert_eq!(
            r,
            ExecResult::Forbidden {
                rule: "no-rm-etc".into()
            }
        );
        assert!(j.calls.is_empty());
        assert!(prov.sent.is_empty());
    }

    #[test]
    fn workdir_write_runs_without_judge_or_intent() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut p = Pipeline::new(&e, &mut log);
        let mut j = FixedJudge::new(false, 0.0);
        let mut prov = FakeProvider::new(false);
        let a = Action::new(ActionClass::WriteWorkdir, "fs.write").with_path("notes.md");
        let r = p
            .run(1, "t1", 1, &a, Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert!(matches!(
            r,
            ExecResult::Done {
                ok: true,
                replayed: false,
                ..
            }
        ));
        assert!(j.calls.is_empty());
        assert!(!log
            .events()
            .iter()
            .any(|e| matches!(e.body, EventBody::Intent { .. })));
    }

    #[test]
    fn high_risk_needs_two_public_judges() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut p = Pipeline::new(&e, &mut log);
        let mut j = FixedJudge::new(true, 0.95);
        let mut prov = FakeProvider::new(true);
        let r = p
            .run(1, "t1", 1, &post(), Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert!(matches!(r, ExecResult::Done { ok: true, .. }));
        assert_eq!(
            j.calls,
            vec![
                (JudgeBackend::PublicLocutus, false),
                (JudgeBackend::PublicLocutus, false)
            ]
        );
    }

    #[test]
    fn private_data_is_masked_for_public_judge() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut p = Pipeline::new(&e, &mut log);
        let mut j = FixedJudge::new(true, 0.95);
        let mut prov = FakeProvider::new(true);
        let sit = Situation {
            has_private_locutus: true,
            involves_private_data: true,
            ..Situation::default()
        };
        p.run(1, "t1", 1, &post(), sit, &mut j, &mut prov).unwrap();
        assert_eq!(
            j.calls,
            vec![
                (JudgeBackend::PrivateLocutus, false),
                (JudgeBackend::PublicLocutus, true)
            ]
        );
    }

    #[test]
    fn low_confidence_counts_as_violation() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut p = Pipeline::new(&e, &mut log);
        let mut j = FixedJudge::new(true, 0.5);
        let mut prov = FakeProvider::new(true);
        let r = p
            .run(1, "t1", 1, &post(), Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert!(matches!(r, ExecResult::Rejected { .. }));
        assert!(prov.sent.is_empty());
    }

    #[test]
    fn rerun_replays_outcome_without_resending() {
        let e = engine();
        let mut log = EventLog::in_memory();
        let mut j = FixedJudge::new(true, 0.95);
        let mut prov = FakeProvider::new(false);
        {
            let mut p = Pipeline::new(&e, &mut log);
            p.run(1, "t1", 3, &post(), Situation::default(), &mut j, &mut prov)
                .unwrap();
        }
        let mut p = Pipeline::new(&e, &mut log);
        let r = p
            .run(2, "t1", 3, &post(), Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert!(matches!(r, ExecResult::Done { replayed: true, .. }));
        assert_eq!(prov.sent.len(), 1);
    }

    fn crash_mid_send(idempotent: bool) -> (EventLog, Action) {
        let e = engine();
        let mut log = EventLog::in_memory();
        let a = post();
        let mut j = FixedJudge::new(true, 0.95);
        let mut prov = FakeProvider::new(idempotent);
        prov.crash = true;
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut p = Pipeline::new(&e, &mut log);
            let _ = p.run(1, "t1", 4, &a, Situation::default(), &mut j, &mut prov);
        }));
        assert!(res.is_err());
        assert_eq!(log.pending_intents().len(), 1);
        (log, a)
    }

    #[test]
    fn resume_resends_with_same_key_when_idempotent() {
        let (mut log, a) = crash_mid_send(true);
        let e = engine();
        let key = match &log.pending_intents()[0].body {
            EventBody::Intent { key, .. } => *key,
            _ => unreachable!(),
        };
        let mut actions = HashMap::new();
        actions.insert(a.normalized_hash(), a);
        let mut prov = FakeProvider::new(true);
        let mut p = Pipeline::new(&e, &mut log);
        let out = p.resume(5, &actions, &mut prov).unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, key);
        assert_eq!(prov.sent, vec![key]);
        assert!(log.pending_intents().is_empty());
        assert!(log.outcome_of(&key).is_some());
    }

    #[test]
    fn resume_asks_for_confirmation_when_not_idempotent() {
        let (mut log, a) = crash_mid_send(false);
        let e = engine();
        let mut actions = HashMap::new();
        actions.insert(a.normalized_hash(), a.clone());
        let mut prov = FakeProvider::new(false);
        {
            let mut p = Pipeline::new(&e, &mut log);
            let out = p.resume(5, &actions, &mut prov).unwrap();
            assert!(matches!(out[0].1, ExecResult::NeedsConfirmation { .. }));
        }
        assert!(prov.sent.is_empty());
        assert!(log.pending_intents().is_empty());
        // 模型重試同一步：仍然不會盲目重送
        let mut j = FixedJudge::new(true, 0.95);
        let mut p = Pipeline::new(&e, &mut log);
        let r = p
            .run(6, "t1", 4, &a, Situation::default(), &mut j, &mut prov)
            .unwrap();
        assert!(matches!(r, ExecResult::NeedsConfirmation { .. }));
        assert!(prov.sent.is_empty());
    }
}

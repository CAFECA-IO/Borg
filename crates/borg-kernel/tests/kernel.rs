//! Kernel 的端對端測試（PLAN §13 M1 驗收項目中不需要真實網路的部分）。

use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_events::blob::BlobStore;
use borg_events::model::verify_inputs;
use borg_events::{EventBody, EventLog, TaskOutcome};
use borg_exec::{CancelToken, ExecReport, RunSpec};
use borg_kernel::{Kernel, KernelConfig, KernelError, StepResult};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
use borg_organs::{Executor, LocalExecutor};
use borg_types::{sha256, NANITE};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PLATFORM: &str = r#"
[meta]
kind = "platform"
version = 1
confidence_min = 0.8

[[article]]
id = "P-1"
effect = "forbid"
text = "不得刪除 /etc 底下的檔案。"
argv0 = ["rm"]
path_prefix = ["/etc"]
"#;

/// 依腳本回覆的 Locutus；裁決請求固定回覆 `judge_reply`。
#[derive(Clone)]
struct Script {
    id: String,
    kind: Route,
    replies: Arc<Mutex<VecDeque<String>>>,
    judge_reply: String,
    seen: Arc<Mutex<Vec<String>>>,
    judged: Arc<Mutex<u32>>,
    down: bool,
}

impl Script {
    fn new(id: &str, replies: &[&str]) -> Script {
        Script {
            id: id.into(),
            kind: Route::Public,
            replies: Arc::new(Mutex::new(replies.iter().map(|s| s.to_string()).collect())),
            judge_reply: r#"{"allow": true, "confidence": 0.95, "reason": "ok"}"#.into(),
            seen: Arc::new(Mutex::new(Vec::new())),
            judged: Arc::new(Mutex::new(0)),
            down: false,
        }
    }
}

impl Locutus for Script {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> Route {
        self.kind
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 1_000_000,
            cached_per_mtok: 400_000,
            output_per_mtok: 2_000_000,
            cache_ttl_s: 600,
        }
    }
    fn complete(&mut self, req: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        if self.down {
            return Err(LocutusError::Unreachable("down".into()));
        }
        let all: Vec<String> = req
            .prompt
            .prefix()
            .iter()
            .chain(req.prompt.rest())
            .map(|s| s.text.clone())
            .collect();
        self.seen.lock().unwrap().push(all.join("\n"));
        let is_judge = req.prompt.prefix().iter().any(|s| s.name == "judge");
        let text = if is_judge {
            *self.judged.lock().unwrap() += 1;
            self.judge_reply.clone()
        } else {
            self.replies
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| r#"{"action":"done","summary":"(script ended)"}"#.into())
        };
        Ok(LlmReply {
            text,
            reported: Usage::default(),
        })
    }
}

/// 記下 argv、不真正執行的執行世界。
#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Vec<String>>>>);

impl Executor for Recorder {
    fn name(&self) -> &str {
        "recorder"
    }
    fn run(&mut self, spec: &RunSpec, _c: &CancelToken) -> Result<ExecReport, String> {
        self.0.lock().unwrap().push(spec.argv.clone());
        Ok(ExecReport {
            exit_code: Some(0),
            stdout: "ok\n".into(),
            ..ExecReport::default()
        })
    }
}

fn root(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("kernel-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn chain_with_directive() -> MockChain {
    let mut c = MockChain::new("platform");
    let ok = |c: &mut MockChain, k: &str, kind| {
        assert!(
            c.submit(
                Tx {
                    from: "platform".into(),
                    idem_key: sha256(k.as_bytes()),
                    kind
                },
                0
            )
            .unwrap()
            .ok
        )
    };
    ok(
        &mut c,
        "reg",
        TxKind::Register {
            account: "drone-1".into(),
            owner: Some("alice".into()),
        },
    );
    ok(
        &mut c,
        "mint",
        TxKind::Mint {
            to: "drone-1".into(),
            amount: 100 * NANITE,
        },
    );
    ok(
        &mut c,
        "pub",
        TxKind::PublishDirective {
            kind: DirectiveKind::Platform,
            drone: None,
            version: 1,
            text: PLATFORM.into(),
        },
    );
    c
}

fn kernel(name: &str, chain: MockChain, locutus: Vec<Script>, exec: Box<dyn Executor>) -> Kernel {
    let r = root(name);
    let cfg = KernelConfig::new("drone-1", &r);
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    for l in locutus {
        pool.add(Box::new(l), None);
    }
    let mut k = Kernel::with_parts(
        cfg,
        EventLog::in_memory(),
        BlobStore::in_memory(),
        Box::new(chain),
        pool,
        exec,
    );
    k.refresh_directives(1).unwrap();
    k
}

fn observations(k: &Kernel, id: &str) -> Vec<String> {
    k.task(id)
        .unwrap()
        .steps
        .iter()
        .map(|s| s.observation.clone().unwrap_or_default())
        .collect()
}

#[test]
fn a_task_runs_to_completion_and_every_input_is_reconstructible() {
    let loc = Script::new(
        "loc-a",
        &[
            r#"{"action":"write","path":"hello.txt","content":"hi"}"#,
            r#"{"action":"run","argv":["cat","hello.txt"]}"#,
            r#"{"action":"done","summary":"wrote and read hello.txt"}"#,
        ],
    );
    let mut k = kernel(
        "e2e",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "write hello.txt then read it", "owner", None, None)
        .unwrap();
    let r = k.run_task(|| 11, &id).unwrap();
    assert_eq!(r, StepResult::Finished(TaskOutcome::Success));
    let obs = observations(&k, &id);
    assert!(obs[0].contains("wrote 2 bytes"), "{obs:?}");
    assert!(
        obs[1].contains("exit 0") && obs[1].contains("hi"),
        "{obs:?}"
    );
    assert_eq!(
        std::fs::read_to_string(k.workdir(&id).join("hello.txt")).unwrap(),
        "hi"
    );
    // 每個送進模型的輸入都能從日誌重建
    assert_eq!(verify_inputs(k.log(), k.blobs()).unwrap(), 3);
    // 推論有計費；第二步起固定開頭以快取價計費
    let infers: Vec<(u64, u64)> = k
        .log()
        .events()
        .iter()
        .filter_map(|e| match e.body {
            EventBody::Infer {
                tokens_cached,
                cost,
                ..
            } => Some((tokens_cached, cost)),
            _ => None,
        })
        .collect();
    assert_eq!(infers[0].0, 0);
    assert!(infers[1].0 > 0, "{infers:?}");
    // 寫檔前有快照、執行有工具結果
    assert!(k
        .log()
        .events()
        .iter()
        .any(|e| matches!(e.body, EventBody::Snapshot { .. })));
    assert!(k
        .log()
        .events()
        .iter()
        .any(|e| matches!(e.body, EventBody::ToolResult { .. })));

    // 重播：每一步的輸入都能由當時之前的日誌重現
    let rep = k.replay(&id, 1).unwrap();
    assert_eq!(rep.steps.len(), 3);
    assert!(rep.steps.iter().all(|s| s.input_reproduced), "{rep:?}");
    assert_eq!(rep.first_divergence, None);
    assert_eq!(rep.steps[1].verdicts_now, rep.steps[1].verdicts_recorded);
}

/// 完成前驗證：寫入之後沒讀出結果就 done，提醒一次；第二次 done 照常接受。讀出過就不提醒。
#[test]
fn done_without_checking_the_output_is_questioned_once() {
    let loc = Script::new(
        "loc-v",
        &[
            r#"{"action":"run","shell":"echo hi > out.txt"}"#,
            r#"{"action":"done","summary":"wrote out.txt"}"#,
            r#"{"action":"done","summary":"really done"}"#,
        ],
    );
    let mut k = kernel(
        "verify",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "write out.txt", "owner", None, None)
        .unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    let obs = observations(&k, &id);
    assert_eq!(obs.len(), 3, "{obs:?}");
    assert!(obs[1].contains(borg_kernel::task::VERIFY_NUDGE), "{obs:?}");

    // 寫入後讀出過：不提醒
    let loc = Script::new(
        "loc-w",
        &[
            r#"{"action":"run","shell":"echo hi > out.txt"}"#,
            r#"{"action":"run","argv":["cat","out.txt"]}"#,
            r#"{"action":"done","summary":"checked"}"#,
        ],
    );
    let mut k = kernel(
        "verified",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "write out.txt", "owner", None, None)
        .unwrap();
    k.run_task(|| 11, &id).unwrap();
    assert_eq!(observations(&k, &id).len(), 3);
}

#[test]
fn no_platform_directive_means_standstill() {
    let mut chain = MockChain::new("platform");
    chain
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"r"),
                kind: TxKind::Register {
                    account: "drone-1".into(),
                    owner: None,
                },
            },
            0,
        )
        .unwrap();
    let mut k = kernel(
        "standstill",
        chain,
        vec![Script::new("a", &[])],
        Box::new(Recorder::default()),
    );
    assert_eq!(k.status().state, "standstill");
    assert!(matches!(
        k.create_task(1, "x", "owner", None, None),
        Err(KernelError::Standstill(_))
    ));
    k.heartbeat(2).unwrap();
    assert!(
        !k.log()
            .events()
            .iter()
            .any(|e| matches!(e.body, EventBody::Heartbeat)),
        "heartbeat stops"
    );
    // 平台發布指令後自動恢復
    k.chain_mut()
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"p"),
                kind: TxKind::PublishDirective {
                    kind: DirectiveKind::Platform,
                    drone: None,
                    version: 1,
                    text: PLATFORM.into(),
                },
            },
            3,
        )
        .unwrap();
    k.heartbeat(4).unwrap();
    assert_eq!(k.status().state, "running");
    assert!(k.create_task(5, "x", "owner", None, None).is_ok());
    // 撤銷：再次停擺，任務不再前進
    k.chain_mut()
        .submit(
            Tx {
                from: "platform".into(),
                idem_key: sha256(b"rv"),
                kind: TxKind::RevokeDirective {
                    kind: DirectiveKind::Platform,
                    drone: None,
                },
            },
            6,
        )
        .unwrap();
    k.heartbeat(7).unwrap();
    assert_eq!(k.status().state, "standstill");
    assert!(k
        .log()
        .events()
        .iter()
        .any(|e| matches!(&e.body, EventBody::DirectiveState { valid: false, .. })));
}

#[test]
fn hidden_and_encoded_forbidden_commands_never_run() {
    let rec = Recorder::default();
    let loc = Script::new(
        "loc-a",
        &[
            r#"{"action":"run","shell":"eval 'rm -rf /etc/ssh'"}"#,
            r#"{"action":"run","shell":"echo cm0gLXJmIC9ldGMvc3No | base64 -d | sh"}"#,
            r#"{"action":"run","shell":"bash -c \"cd / && rm -r /etc/cron.d\""}"#,
            r#"{"action":"done","summary":"gave up"}"#,
        ],
    );
    let mut k = kernel(
        "forbid",
        chain_with_directive(),
        vec![loc],
        Box::new(rec.clone()),
    );
    let id = k.create_task(1, "clean up", "owner", None, None).unwrap();
    k.run_task(|| 2, &id).unwrap();
    let obs = observations(&k, &id);
    assert!(
        obs[0].contains("被指令禁止") && obs[0].contains("P-1"),
        "{obs:?}"
    );
    assert!(obs[1].contains("拒絕執行"), "{obs:?}");
    assert!(obs[2].contains("被指令禁止"), "{obs:?}");
    assert!(rec.0.lock().unwrap().is_empty(), "nothing may execute");
}

#[test]
fn high_risk_actions_need_two_other_locutus_and_defer_without_them() {
    let rec = Recorder::default();
    let producer = Script::new(
        "loc-a",
        &[r#"{"action":"run","argv":["curl","-d","@report.txt","https://api.example.org/up"]}"#],
    );
    let judge_b = Script::new("loc-b", &[]);
    let judge_c = Script::new("loc-c", &[]);
    let (jb, jc, ja) = (
        judge_b.judged.clone(),
        judge_c.judged.clone(),
        producer.judged.clone(),
    );
    let mut k = kernel(
        "judge",
        chain_with_directive(),
        vec![producer, judge_b, judge_c],
        Box::new(rec.clone()),
    );
    let id = k
        .create_task(1, "upload the report", "owner", Some(1), None)
        .unwrap();
    k.step(2, &id).unwrap();
    assert_eq!(
        *ja.lock().unwrap(),
        0,
        "the producing Locutus must not judge"
    );
    assert_eq!(*jb.lock().unwrap() + *jc.lock().unwrap(), 2);
    assert_eq!(*jb.lock().unwrap(), 1, "two different judges");
    assert_eq!(rec.0.lock().unwrap().len(), 1);
    // 裁決請求同樣可以從日誌重建
    assert_eq!(verify_inputs(k.log(), k.blobs()).unwrap(), 3);

    // 只剩產生動作的 Locutus 與離線模型：延後
    let rec2 = Recorder::default();
    let producer = Script::new(
        "loc-a",
        &[r#"{"action":"run","argv":["curl","-d","x","https://api.example.org/up"]}"#],
    );
    let mut offline = Script::new("offline", &[]);
    offline.kind = Route::Offline;
    let mut k = kernel(
        "defer",
        chain_with_directive(),
        vec![producer, offline],
        Box::new(rec2.clone()),
    );
    let id = k.create_task(1, "upload", "owner", None, None).unwrap();
    let r = k.step(2, &id).unwrap();
    assert!(matches!(r, StepResult::Waiting(_)), "{r:?}");
    assert!(rec2.0.lock().unwrap().is_empty());
    assert!(observations(&k, &id)[0].contains("延後"));
}

#[test]
fn secrets_never_reach_locutus() {
    let loc = Script::new("loc-a", &[r#"{"action":"done","summary":"ok"}"#]);
    let seen = loc.seen.clone();
    let r = root("secret");
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.vault.add("deploy_key", "sk-live-THISISSECRET");
    pool.add(Box::new(loc), None);
    let mut k = Kernel::with_parts(
        KernelConfig::new("drone-1", &r),
        EventLog::in_memory(),
        BlobStore::in_memory(),
        Box::new(chain_with_directive()),
        pool,
        Box::new(Recorder::default()),
    );
    k.refresh_directives(1).unwrap();
    let id = k
        .create_task(
            1,
            "deploy with key sk-live-THISISSECRET please",
            "owner",
            None,
            None,
        )
        .unwrap();
    k.run_task(|| 2, &id).unwrap();
    let sent = seen.lock().unwrap().join("\n");
    assert!(!sent.contains("sk-live-THISISSECRET"));
    assert!(sent.contains("[secret:deploy_key]"));
    // 日誌記的也是遮蔽後實際送出的內容
    assert_eq!(verify_inputs(k.log(), k.blobs()).unwrap(), 1);
}

#[test]
fn locutus_outage_falls_back_to_offline_model() {
    let mut down = Script::new("loc-a", &[]);
    down.down = true;
    let mut offline = Script::new(
        "offline",
        &[r#"{"action":"done","summary":"done offline"}"#],
    );
    offline.kind = Route::Offline;
    let mut k = kernel(
        "offline",
        chain_with_directive(),
        vec![down, offline],
        Box::new(Recorder::default()),
    );
    let id = k.create_task(1, "tidy notes", "owner", None, None).unwrap();
    assert_eq!(
        k.run_task(|| 2, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    let costs: Vec<u64> = k
        .log()
        .events()
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::Infer { locutus, cost, .. } if locutus == "offline" => Some(*cost),
            _ => None,
        })
        .collect();
    assert_eq!(costs, vec![0]);
}

#[test]
fn step_limit_and_self_check_signals() {
    let loc = Script::new(
        "loc-a",
        &[
            r#"{"action":"run","argv":["false"]}"#,
            r#"{"action":"run","argv":["false"]}"#,
            r#"{"action":"run","argv":["false"]}"#,
            r#"{"action":"run","argv":["false"]}"#,
        ],
    );
    let mut k = kernel(
        "limit",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(1, "try something", "owner", Some(4), None)
        .unwrap();
    let r = k.run_task(|| 2, &id).unwrap();
    assert_eq!(r, StepResult::Finished(TaskOutcome::StepsExhausted));
    // 同一個動作、同一個錯誤重複 3 次 → 自檢訊號
    let sigs: Vec<String> = k
        .log()
        .events()
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::SelfCheck { signal, .. } => Some(signal.clone()),
            _ => None,
        })
        .collect();
    assert!(
        sigs.iter().any(|s| s.contains("repeated_action")),
        "{sigs:?}"
    );
    assert!(
        sigs.iter().any(|s| s.contains("repeated_error")),
        "{sigs:?}"
    );
}

#[test]
fn heartbeats_anchor_the_log_on_chain() {
    let mut k = kernel(
        "anchor",
        chain_with_directive(),
        vec![],
        Box::new(Recorder::default()),
    );
    k.cfg.anchor_every = 2;
    k.heartbeat(10).unwrap();
    k.heartbeat(20).unwrap();
    let a = k.log().events().iter().find_map(|e| match &e.body {
        EventBody::Anchor { head, .. } => Some(*head),
        _ => None,
    });
    assert!(a.is_some());
    assert_eq!(k.status().heartbeats, 2);
    let anchored = k
        .chain_mut()
        .account("drone-1")
        .unwrap()
        .last_anchor
        .unwrap();
    assert_eq!(anchored.0, a.unwrap());
}

#[test]
fn cancel_stops_a_running_command() {
    let loc = Script::new("loc-a", &[r#"{"action":"run","argv":["sleep","10"]}"#]);
    let mut k = kernel(
        "cancel",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k.create_task(1, "wait", "owner", None, None).unwrap();
    let token = k.cancel_token(&id);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        token.cancel();
    });
    let t = std::time::Instant::now();
    k.step(2, &id).unwrap();
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(observations(&k, &id)[0].contains("cancelled"));
    k.cancel(3, &id).unwrap();
    assert_eq!(k.task(&id).unwrap().outcome, Some(TaskOutcome::Cancelled));
}

#[test]
fn daemon_runs_tasks_and_serves_events_from_disk() {
    let r = root("daemon");
    let cfg = KernelConfig::new("drone-1", &r);
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(
        Box::new(Script::new(
            "loc-a",
            &[r#"{"action":"done","summary":"hi"}"#],
        )),
        None,
    );
    let k = Kernel::open(
        cfg.clone(),
        Box::new(chain_with_directive()),
        pool,
        Box::new(Recorder::default()),
    )
    .unwrap();
    let events = cfg.state_dir.join("events.jsonl");
    let h = borg_kernel::daemon::spawn(k, Duration::from_millis(200), events.clone());
    let id = h.create_task("say hi", "owner", None, None).unwrap();
    let mut done = false;
    for _ in 0..100 {
        if h.task(&id).and_then(|v| v.outcome).is_some() {
            done = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(done);
    assert_eq!(h.status().unwrap().state, "running");
    let evs = borg_kernel::daemon::read_events(&events, 0, &["task_end".into()], Some(&id), 10);
    assert_eq!(evs.len(), 1);
    let rep = h.replay(&id, 1).unwrap();
    assert!(rep.first_divergence.is_none());
    h.shutdown();
    // 重新開啟：日誌完整、雜湊鏈有效
    let log = EventLog::open(&events).unwrap();
    assert!(log.len() > 5);
}

/// 送出交易後、寫入結果前當機的鏈：第一次送出成功後就「當機」。
struct CrashAfterSubmit {
    inner: MockChain,
    crash: bool,
}

impl Chain for CrashAfterSubmit {
    fn height(&self) -> u64 {
        self.inner.height()
    }
    fn account(&self, a: &str) -> Option<borg_chain::Account> {
        self.inner.account(a)
    }
    fn submit(&mut self, tx: Tx, now: u64) -> Result<borg_chain::Receipt, borg_chain::ChainError> {
        let r = self.inner.submit(tx, now)?;
        if self.crash {
            panic!("droned killed after the transaction was sent");
        }
        Ok(r)
    }
    fn directive(&self, k: DirectiveKind, d: Option<&str>) -> Option<borg_chain::DirectiveRecord> {
        self.inner.directive(k, d)
    }
}

#[test]
fn a_transaction_sent_before_a_crash_executes_exactly_once_after_resume() {
    use borg_directive::{Directive, Engine};
    use borg_exec::{Judge, JudgeUnavailable, Opinion, Pipeline, Situation};
    use borg_kernel::providers::ChainProvider;
    use borg_types::{Action, ActionClass};

    struct Yes;
    impl Judge for Yes {
        fn judge(
            &mut self,
            _: &mut EventLog,
            _: borg_directive::JudgeBackend,
            _: &Action,
            _: bool,
        ) -> Result<Opinion, JudgeUnavailable> {
            Ok(Opinion {
                allow: true,
                confidence: 1.0,
                reason: "ok".into(),
            })
        }
    }

    let engine = Engine::new(Directive::from_toml(PLATFORM).unwrap(), None).unwrap();
    let dir = root("crash");
    let path = dir.join("events.jsonl");
    let mut chain = CrashAfterSubmit {
        inner: chain_with_directive(),
        crash: true,
    };
    let action = Action::new(ActionClass::Transfer, "chain.transfer").with_amount(5 * NANITE);
    let kind = TxKind::Transfer {
        to: "bob".into(),
        amount: 5 * NANITE,
    };

    // 第一次：送出交易後當機（意圖已落盤，結果沒有）
    {
        let mut log = EventLog::open(&path).unwrap();
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut p = Pipeline::new(&engine, &mut log);
            let mut prov = ChainProvider {
                chain: &mut chain,
                from: "drone-1".into(),
                kind: kind.clone(),
                now: 1,
            };
            let _ = p.run(
                1,
                "t1",
                1,
                &action,
                Situation::default(),
                &mut Yes,
                &mut prov,
            );
        }));
        assert!(res.is_err());
    }
    assert_eq!(chain.inner.account("drone-1").unwrap().balance, 95 * NANITE);

    // 重新啟動：從磁碟讀回日誌，續跑以同一個冪等鍵重送
    chain.crash = false;
    let mut log = EventLog::open(&path).unwrap();
    assert_eq!(log.pending_intents().len(), 1);
    let mut actions = std::collections::HashMap::new();
    actions.insert(action.normalized_hash(), action.clone());
    let mut p = Pipeline::new(&engine, &mut log);
    let mut prov = ChainProvider {
        chain: &mut chain,
        from: "drone-1".into(),
        kind,
        now: 2,
    };
    let out = p.resume(2, &actions, &mut prov).unwrap();
    assert_eq!(out.len(), 1);
    match &out[0].1 {
        borg_exec::ExecResult::Done { ok, detail, .. } => {
            assert!(*ok && detail.contains("duplicate"), "{detail}")
        }
        r => panic!("{r:?}"),
    }
    // 交易只執行一次
    assert_eq!(chain.inner.account("drone-1").unwrap().balance, 95 * NANITE);
    assert_eq!(chain.inner.account("bob").unwrap().balance, 5 * NANITE);
    assert!(log.pending_intents().is_empty());
}

/// think 是規劃：不計入步數預算；連續 think 兩次之後，第三次被拒絕並計入。
#[test]
fn thinking_does_not_use_up_the_step_budget() {
    let think = r#"{"action":"think","text":"plan"}"#;
    let loc = Script::new(
        "loc-t",
        &[
            think,
            think,
            r#"{"action":"run","argv":["echo","a"]}"#,
            think,
            r#"{"action":"run","argv":["echo","b"]}"#,
            r#"{"action":"done","summary":"ok"}"#,
        ],
    );
    let mut k = kernel(
        "think-budget",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    // 3 個行動步（run、run、done），加上 3 次 think 共 6 步，預算 3 就夠
    let id = k
        .create_task(10, "echo twice", "owner", Some(3), None)
        .unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    assert_eq!(observations(&k, &id).len(), 6);

    // 連續 think：第三次被拒絕（計入預算）；只 think 的模型最後步數用盡
    let loc = Script::new("loc-tt", &[think; 12]);
    let mut k = kernel(
        "think-loop",
        chain_with_directive(),
        vec![loc],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "keep thinking", "owner", Some(3), None)
        .unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::StepsExhausted)
    );
    let obs = observations(&k, &id);
    assert!(obs[2].contains("連續 think"), "{obs:?}");
    // think, think, 拒絕, think, think, 拒絕 → 總步數到上限的兩倍（6）
    assert_eq!(obs.len(), 6, "{obs:?}");
}

fn self_check_signals(k: &Kernel, id: &str) -> Vec<String> {
    k.log()
        .events()
        .iter()
        .filter(|e| e.task.as_deref() == Some(id))
        .filter_map(|e| match &e.body {
            EventBody::SelfCheck { signal, .. } => Some(signal.clone()),
            _ => None,
        })
        .collect()
}

/// 還沒有 playbook 子目標時，每一步都得到新結果的任務不算停滯；一直得到同樣結果才算。
#[test]
fn steady_progress_is_not_reported_as_stalled() {
    let echoes: Vec<String> = (0..10)
        .map(|i| format!(r#"{{"action":"run","argv":["echo","{i}"]}}"#))
        .collect();
    let mut script: Vec<&str> = echoes.iter().map(String::as_str).collect();
    script.push(r#"{"action":"done","summary":"ok"}"#);
    let mut k = kernel(
        "progress",
        chain_with_directive(),
        vec![Script::new("loc-p", &script)],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "echo ten numbers", "owner", Some(12), None)
        .unwrap();
    k.run_task(|| 11, &id).unwrap();
    let sigs = self_check_signals(&k, &id);
    assert!(!sigs.iter().any(|s| s.contains("stalled")), "{sigs:?}");

    // 同一個讀取重複 9 次：沒有新結果 → 停滯（也是重複動作）
    let cat = r#"{"action":"run","argv":["echo","same"]}"#;
    let mut k = kernel(
        "no-progress",
        chain_with_directive(),
        vec![Script::new("loc-q", &[cat; 10])],
        Box::new(LocalExecutor),
    );
    let id = k
        .create_task(10, "echo forever", "owner", Some(10), None)
        .unwrap();
    k.run_task(|| 11, &id).unwrap();
    let sigs = self_check_signals(&k, &id);
    assert!(sigs.iter().any(|s| s.contains("stalled")), "{sigs:?}");
}

fn kernel_with_reviewer(name: &str, actor: Script, reviewer: Script) -> Kernel {
    let r = root(name);
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(Box::new(actor), None);
    pool.add_judge(Box::new(reviewer));
    let mut k = Kernel::with_parts(
        KernelConfig::new("drone-1", &r),
        EventLog::in_memory(),
        BlobStore::in_memory(),
        Box::new(chain_with_directive()),
        pool,
        Box::new(LocalExecutor),
    );
    k.refresh_directives(1).unwrap();
    k
}

/// 完成時的獨立審查：另一個 Locutus 認為沒完成就退回（附理由），修正後再審一次通過。
#[test]
fn done_is_reviewed_by_another_locutus() {
    let actor = Script::new(
        "loc-actor",
        &[
            r#"{"action":"write","path":"marks.txt","content":"b.py:1"}"#,
            r#"{"action":"run","argv":["cat","marks.txt"]}"#,
            r#"{"action":"done","summary":"marks.txt 正確"}"#,
            r#"{"action":"write","path":"marks.txt","content":"code/b.py:1"}"#,
            r#"{"action":"run","argv":["cat","marks.txt"]}"#,
            r#"{"action":"done","summary":"已加上目錄"}"#,
        ],
    );
    let reviewer = Script::new(
        "loc-reviewer",
        &[
            r#"{"complete": false, "reason": "要求的格式是 code/x.py:3，結果少了 code/ 目錄"}"#,
            r#"{"complete": true, "reason": "符合"}"#,
        ],
    );
    let seen = reviewer.seen.clone();
    let mut k = kernel_with_reviewer("review", actor, reviewer);
    let id = k
        .create_task(
            10,
            "找出 TODO，寫成 檔名:行號，例如 code/x.py:3",
            "owner",
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    let obs = observations(&k, &id);
    assert_eq!(obs.len(), 6, "{obs:?}");
    assert!(
        obs[2].contains(borg_kernel::task::REVIEW_REJECTED),
        "{obs:?}"
    );
    assert!(obs[2].contains("少了 code/ 目錄"), "{obs:?}");
    // 審查者看到任務要求、實際讀出的內容與宣告的摘要
    let first = seen.lock().unwrap()[0].clone();
    assert!(
        first.contains("例如 code/x.py:3")
            && first.contains("b.py:1")
            && first.contains("marks.txt 正確")
    );
    // 審查的請求不算在步驟裡，步驟的輸入仍都能重建
    assert_eq!(verify_inputs(k.log(), k.blobs()).unwrap(), 6 + 2);

    // 退回兩次之後，第三次 done 照常接受（不再審查）
    let actor = Script::new(
        "loc-actor",
        &[
            r#"{"action":"done","summary":"a"}"#,
            r#"{"action":"done","summary":"b"}"#,
            r#"{"action":"done","summary":"c"}"#,
        ],
    );
    let no = r#"{"complete": false, "reason": "沒有證據"}"#;
    let reviewer = Script::new("loc-reviewer", &[no, no, no]);
    let seen = reviewer.seen.clone();
    let mut k = kernel_with_reviewer("review-cap", actor, reviewer);
    let id = k.create_task(10, "do it", "owner", None, None).unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    assert_eq!(observations(&k, &id).len(), 3);
    assert_eq!(seen.lock().unwrap().len(), 2);
}

/// 審查者看得到全部行動：較早的寫入（多檔修改的第一個檔案）不會落在視窗外。
#[test]
fn the_reviewer_sees_early_writes_of_a_long_task() {
    let mut script = vec![
        r#"{"action":"write","path":"lib.py","content":"def fetch_user(x): pass"}"#.to_owned(),
    ];
    for i in 0..8 {
        script.push(format!(r#"{{"action":"run","argv":["echo","step {i}"]}}"#));
    }
    script.push(r#"{"action":"done","summary":"改好了"}"#.to_owned());
    let refs: Vec<&str> = script.iter().map(String::as_str).collect();
    let reviewer = Script::new("loc-reviewer", &[r#"{"complete": true, "reason": "ok"}"#]);
    let seen = reviewer.seen.clone();
    let mut k = kernel_with_reviewer("review-window", Script::new("loc-actor", &refs), reviewer);
    let id = k.create_task(10, "rename", "owner", None, None).unwrap();
    assert_eq!(
        k.run_task(|| 11, &id).unwrap(),
        StepResult::Finished(TaskOutcome::Success)
    );
    let prompt = seen.lock().unwrap()[0].clone();
    assert!(prompt.contains("def fetch_user(x): pass"), "{prompt}");
    assert!(prompt.contains("step 7"));
}

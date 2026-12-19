//! Info: (20261219 - Luphia)
//! Talking with the owner through CAFECA (CAFECA `docs/borg-drone-inbox.md`; Borg decision
//! `docs/decisions/2026-12-10-cafeca-inbox.md`).
//!
//! CAFECA keeps the owner's messages. CAFECA never connects to the drone: droned signs with its own
//! `drone.key` and calls `POST <url>` (JSON-RPC with `auth`, like `borg_*` requests, the domain
//! string `cafeca-drone-v1`), so the drone needs no public address.
//!
//! - `cafeca_inbox` (long poll, `wait` ≤ 25 s): each owner message becomes an owner task (`from =
//!   "owner"`, so `owner_private` rules apply); a message that arrives while the previous one's task
//!   is still running steers that task instead.
//! - When the task ends, `cafeca_reply` sends its summary (`reply_to` the message).
//! - A red survival alert is sent once (`kind = "alert"`) when the level turns red; CAFECA allows two
//!   alerts an hour.
//! - Progress (the inbox cursor, the open tasks, the alert state) is kept in
//!   `<state>/cafeca.json`, so a restart neither repeats nor loses a message.

use borg_kernel::daemon::{now_s, read_events, Handle};
use borg_rpc::auth::Key;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Info: (20261219 - Luphia) Domain string of CAFECA's drone requests.
pub const DOMAIN: &str = "cafeca-drone-v1";
/// Info: (20261219 - Luphia) Longest reply CAFECA takes (characters).
pub const MAX_REPLY: usize = 4000;
/// Info: (20261219 - Luphia) Long-poll wait (seconds; CAFECA's limit).
pub const WAIT_S: u64 = 25;

/// Info: (20261219 - Luphia) Errors CAFECA answers with (`docs/borg-drone-inbox.md`).
pub const ERR_NOT_MEMBER: i64 = -32002;
pub const ERR_QUOTA: i64 = -32005;

#[derive(Debug, thiserror::Error)]
pub enum CafecaError {
    #[error("CAFECA {code}: {message}")]
    Rpc { code: i64, message: String },
    #[error("CAFECA: {0}")]
    Transport(String),
}

/// Info: (20261219 - Luphia) One message from the owner.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Message {
    pub id: String,
    pub seq: u64,
    pub text: String,
    #[serde(default)]
    pub at: Value,
}

/// Info: (20261219 - Luphia) The signed client.
pub struct Client {
    url: String,
    key: Key,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(url: &str, key: Key) -> Client {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(WAIT_S + 20)))
            .http_status_as_error(false)
            .build()
            .into();
        Client {
            url: url.to_owned(),
            key,
            agent,
        }
    }

    pub fn call(&self, method: &str, params: Value) -> Result<Value, CafecaError> {
        let auth = self
            .key
            .sign_in(DOMAIN, method, &params, now_s())
            .map_err(|e| CafecaError::Transport(e.to_string()))?;
        let body =
            json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params, "auth": auth});
        let text = self
            .agent
            .post(&self.url)
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|e| CafecaError::Transport(format!("{}: {e}", self.url)))?
            .body_mut()
            .read_to_string()
            .map_err(|e| CafecaError::Transport(e.to_string()))?;
        let v: Value = serde_json::from_str(&text).map_err(|e| {
            CafecaError::Transport(format!(
                "{e}: {}",
                text.chars().take(200).collect::<String>()
            ))
        })?;
        if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
            return Err(CafecaError::Rpc {
                code: e["code"].as_i64().unwrap_or(-32000),
                message: e["message"].as_str().unwrap_or_default().to_owned(),
            });
        }
        Ok(v["result"].clone())
    }

    /// Info: (20261219 - Luphia) Messages after `since`; waits up to `wait` seconds for one.
    pub fn inbox(&self, since: u64, wait: u64) -> Result<(Vec<Message>, u64), CafecaError> {
        let r = self.call(
            "cafeca_inbox",
            json!({ "since": since, "wait": wait.min(WAIT_S) }),
        )?;
        let messages: Vec<Message> = serde_json::from_value(r["messages"].clone())
            .map_err(|e| CafecaError::Transport(format!("messages: {e}")))?;
        let next = r["next"]
            .as_u64()
            .unwrap_or_else(|| messages.iter().map(|m| m.seq).max().unwrap_or(since));
        Ok((messages, next.max(since)))
    }

    pub fn reply(
        &self,
        text: &str,
        alert: bool,
        reply_to: Option<&str>,
    ) -> Result<(), CafecaError> {
        let mut p =
            json!({ "text": clip(text, MAX_REPLY), "kind": if alert { "alert" } else { "reply" } });
        if let Some(id) = reply_to {
            p["reply_to"] = json!(id);
        }
        self.call("cafeca_reply", p).map(|_| ())
    }
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(n - 1).collect();
    out.push('…');
    out
}

/// Info: (20261219 - Luphia) An owner message being worked on.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Open {
    pub message: String,
    pub task: String,
}

/// Info: (20261219 - Luphia) What survives a restart.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct State {
    /// Info: (20261219 - Luphia) `next` of the last inbox call.
    pub next: u64,
    /// Info: (20261219 - Luphia) Messages whose task has not ended (oldest first).
    pub open: Vec<Open>,
    /// Info: (20261219 - Luphia) The last survival level seen (an alert goes out when it turns red).
    pub level: String,
    /// Info: (20261219 - Luphia) Events read up to here.
    pub events_seq: u64,
}

impl State {
    pub fn load(path: &Path) -> State {
        std::fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let tmp = path.with_extension("tmp");
        std::fs::write(
            &tmp,
            serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        std::fs::rename(tmp, path).map_err(|e| e.to_string())
    }
}

/// Info: (20261219 - Luphia) What the kernel offers this loop (a trait, so tests run without a model).
pub trait Owner {
    fn create(&self, request: &str) -> Result<String, String>;
    fn steer(&self, task: &str, text: &str) -> Result<(), String>;
    /// Info: (20261219 - Luphia) `Some(reply text)` once the task has ended.
    fn ended(&self, task: &str) -> Option<String>;
}

impl Owner for Handle {
    fn create(&self, request: &str) -> Result<String, String> {
        self.create_task(request, "owner", None, None)
    }

    fn steer(&self, task: &str, text: &str) -> Result<(), String> {
        Handle::steer(self, task, text)
    }

    fn ended(&self, task: &str) -> Option<String> {
        let t = self.task(task)?;
        let outcome = t.outcome?;
        Some(reply_text(
            &format!("{outcome:?}"),
            t.last_action.as_deref(),
            t.last_observation.as_deref(),
        ))
    }
}

/// Info: (20261219 - Luphia)
/// The text sent back when a task ends: the `done` summary when there is one, otherwise the
/// outcome and the last observation.
pub fn reply_text(
    outcome: &str,
    last_action: Option<&str>,
    last_observation: Option<&str>,
) -> String {
    let summary = last_action
        .and_then(|a| match borg_mind::ModelAction::parse(a) {
            Ok(borg_mind::ModelAction::Done { summary }) => Some(summary),
            _ => None,
        })
        .filter(|s| !s.trim().is_empty());
    match (outcome, summary) {
        ("Success", Some(s)) => s,
        (o, s) => {
            let why = match o {
                "Success" => "完成",
                "Abandoned" => "判斷無法完成",
                "StepsExhausted" => "步數用完",
                "BudgetExhausted" => "預算用完",
                "DirectiveStopped" => "因指令停止",
                "SandboxUnavailable" => "沙箱無法使用",
                "ExecutionError" => "執行錯誤",
                "Cancelled" => "已取消",
                _ => o,
            };
            let detail = s
                .or_else(|| last_observation.map(|x| clip(x, 1500)))
                .unwrap_or_default();
            if detail.is_empty() {
                format!("（{why}）")
            } else {
                format!("（{why}）{detail}")
            }
        }
    }
}

/// Info: (20261219 - Luphia) Takes the messages after a cursor: `(messages, next)`.
pub type InboxFn<'a> = dyn FnMut(u64) -> Result<(Vec<Message>, u64), CafecaError> + 'a;
/// Info: (20261219 - Luphia) Sends a reply: `(text, alert, reply_to)`.
pub type ReplyFn<'a> = dyn FnMut(&str, bool, Option<&str>) -> Result<(), CafecaError> + 'a;

/// Info: (20261219 - Luphia)
/// One round: take new messages (each a task, or a steer of the open one), report ended tasks,
/// send a red survival alert once. Returns lines for the log.
pub fn step(
    st: &mut State,
    owner: &dyn Owner,
    inbox: &mut InboxFn<'_>,
    reply: &mut ReplyFn<'_>,
    survival: Option<&str>,
) -> Result<Vec<String>, CafecaError> {
    let mut log = Vec::new();
    // Info: (20261219 - Luphia) Ended tasks first: the owner hears back before the next message is taken.
    let mut still = Vec::new();
    for o in std::mem::take(&mut st.open) {
        match owner.ended(&o.task) {
            Some(text) => {
                if let Err(e) = reply(&text, false, Some(&o.message)) {
                    st.open.push(o);
                    st.open.extend(still);
                    return Err(e);
                }
                log.push(format!("replied to {} (task {})", o.message, o.task));
            }
            None => still.push(o),
        }
    }
    st.open = still;

    if let Some(level) = survival {
        if level == "red" && st.level != "red" {
            let text = "生存紅色警戒：生命續航不足或斷線過久，一般任務已暫停。請撥款或檢查連線（瀏覽器的 drone 頁有續航與撥款建議）。";
            match reply(text, true, None) {
                Ok(()) => log.push("survival alert sent".into()),
                // Info: (20261219 - Luphia) over CAFECA's alert quota: keep quiet, try again on the next change
                Err(CafecaError::Rpc {
                    code: ERR_QUOTA, ..
                }) => log.push("survival alert over quota".into()),
                Err(e) => return Err(e),
            }
        }
        st.level = level.to_owned();
    }

    let (messages, next) = inbox(st.next)?;
    for m in messages {
        if m.seq <= st.next || m.text.trim().is_empty() {
            continue;
        }
        let running = st
            .open
            .last()
            .filter(|o| owner.ended(&o.task).is_none())
            .cloned();
        match running {
            Some(o) if owner.steer(&o.task, &m.text).is_ok() => {
                log.push(format!("message {} steers task {}", m.id, o.task));
                // Info: (20261219 - Luphia) the reply for the task answers the latest message
                if let Some(last) = st.open.last_mut() {
                    last.message = m.id.clone();
                }
            }
            _ => match owner.create(&m.text) {
                Ok(task) => {
                    log.push(format!("message {} → task {task}", m.id));
                    st.open.push(Open {
                        message: m.id.clone(),
                        task,
                    });
                }
                Err(e) => {
                    log.push(format!("message {}: {e}", m.id));
                    reply(&format!("（無法開始這項工作：{e}）"), false, Some(&m.id))?;
                }
            },
        }
        st.next = st.next.max(m.seq);
    }
    st.next = st.next.max(next);
    Ok(log)
}

/// Info: (20261219 - Luphia) The survival level last written to the event log (`survival` events), reading from `since`.
pub fn survival_level(events: &Path, since: &mut u64) -> Option<String> {
    let evs = read_events(events, *since, &["survival".to_owned()], None, 10_000);
    let last = evs.last()?;
    *since = last.seq + 1;
    serde_json::to_value(&last.body)
        .ok()
        .and_then(|v| v["level"].as_str().map(str::to_owned))
}

/// Info: (20261219 - Luphia) The loop droned runs (a thread) when `[cafeca] url` is set.
pub fn run(url: String, key: Key, handle: std::sync::Arc<Handle>, state: PathBuf, events: PathBuf) {
    let client = Client::new(&url, key);
    let mut st = State::load(&state);
    let mut backoff = 5u64;
    loop {
        let level = survival_level(&events, &mut st.events_seq);
        let r = step(
            &mut st,
            handle.as_ref(),
            &mut |since| client.inbox(since, WAIT_S),
            &mut |text, alert, to| client.reply(text, alert, to),
            level.as_deref(),
        );
        if let Err(e) = st.save(&state) {
            eprintln!("droned: cafeca: {}: {e}", state.display());
        }
        match r {
            Ok(lines) => {
                for l in lines {
                    eprintln!("droned: cafeca: {l}");
                }
                backoff = 5;
                // Info: (20261219 - Luphia) the long poll paces the loop; while tasks run, look again soon
                if !st.open.is_empty() {
                    std::thread::sleep(Duration::from_secs(2));
                }
            }
            Err(CafecaError::Rpc {
                code: ERR_NOT_MEMBER,
                message,
            }) => {
                eprintln!("droned: cafeca: not a CAFECA member's drone (or stopped): {message}; again in 10 min");
                std::thread::sleep(Duration::from_secs(600));
            }
            Err(e) => {
                eprintln!("droned: cafeca: {e}; again in {backoff} s");
                std::thread::sleep(Duration::from_secs(backoff));
                backoff = (backoff * 2).min(300);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashMap;

    /// Info: (20261219 - Luphia) Test vectors from CAFECA's `droneMessage` (app/src/server/borg/drone-auth.ts).
    #[test]
    fn the_signed_message_matches_cafeca() {
        let m = borg_rpc::auth::message_in(
            DOMAIN,
            "cafeca_inbox",
            &json!({"wait": 25, "since": 12}),
            1_796_900_000,
            "0123456789abcdef01234567",
        );
        assert_eq!(
            hex::encode(m),
            "63a44bdab28c6fc62d39db35c103cfa34f423fa3eef3e7900c396ea32dd03010"
        );
        let m = borg_rpc::auth::message_in(
            DOMAIN,
            "cafeca_reply",
            &json!({"text": "你好，主人", "kind": "reply", "reply_to": "m_1"}),
            1_796_900_000,
            "0123456789abcdef01234567",
        );
        assert_eq!(
            hex::encode(m),
            "56d66184e235e31bab655af9a0a33c1c8b903fd189a4b75990506ad253f74323"
        );
    }

    #[derive(Default)]
    struct Fake {
        tasks: RefCell<Vec<String>>,
        steers: RefCell<Vec<(String, String)>>,
        done: RefCell<HashMap<String, String>>,
    }
    impl Owner for Fake {
        fn create(&self, request: &str) -> Result<String, String> {
            let mut t = self.tasks.borrow_mut();
            t.push(request.to_owned());
            Ok(format!("t{}", t.len()))
        }
        fn steer(&self, task: &str, text: &str) -> Result<(), String> {
            self.steers.borrow_mut().push((task.into(), text.into()));
            Ok(())
        }
        fn ended(&self, task: &str) -> Option<String> {
            self.done.borrow().get(task).cloned()
        }
    }

    fn msg(id: &str, seq: u64, text: &str) -> Message {
        Message {
            id: id.into(),
            seq,
            text: text.into(),
            at: Value::Null,
        }
    }

    #[test]
    fn messages_become_tasks_steers_and_replies() {
        let f = Fake::default();
        let mut st = State::default();
        let replies = RefCell::new(Vec::<(String, bool, Option<String>)>::new());
        let mut reply = |t: &str, a: bool, to: Option<&str>| {
            replies
                .borrow_mut()
                .push((t.into(), a, to.map(str::to_owned)));
            Ok(())
        };
        // Info: (20261219 - Luphia) first message: a task
        let mut inbox = |_| Ok((vec![msg("m1", 1, "整理報表")], 1));
        step(&mut st, &f, &mut inbox, &mut reply, Some("green")).unwrap();
        assert_eq!(
            st.open,
            vec![Open {
                message: "m1".into(),
                task: "t1".into()
            }]
        );
        // Info: (20261219 - Luphia) a second message while it runs: steers it; the reply will answer the latest message
        let mut inbox = |since| {
            assert_eq!(since, 1);
            Ok((vec![msg("m1", 1, "dup"), msg("m2", 2, "改成週報")], 2))
        };
        step(&mut st, &f, &mut inbox, &mut reply, None).unwrap();
        assert_eq!(
            f.steers.borrow().as_slice(),
            &[("t1".to_owned(), "改成週報".to_owned())]
        );
        assert_eq!(
            f.tasks.borrow().len(),
            1,
            "the repeated message is not taken again"
        );
        // Info: (20261219 - Luphia) the task ends: the owner hears back, then a new message is a new task
        f.done
            .borrow_mut()
            .insert("t1".into(), "週報在 work/report.md".into());
        let mut inbox = |_| Ok((vec![msg("m3", 3, "謝謝，再查天氣")], 3));
        step(&mut st, &f, &mut inbox, &mut reply, Some("red")).unwrap();
        let r = replies.borrow();
        assert_eq!(
            r[0],
            ("週報在 work/report.md".into(), false, Some("m2".into()))
        );
        assert!(r[1].1, "a red survival alert");
        assert_eq!(
            st.open,
            vec![Open {
                message: "m3".into(),
                task: "t2".into()
            }]
        );
        assert_eq!(st.next, 3);
        drop(r);
        // Info: (20261219 - Luphia) still red: no second alert
        let mut inbox = |_| Ok((vec![], 3));
        step(&mut st, &f, &mut inbox, &mut reply, Some("red")).unwrap();
        assert_eq!(replies.borrow().iter().filter(|x| x.1).count(), 1);
    }

    #[test]
    fn a_failed_reply_keeps_the_task_for_the_next_round() {
        let f = Fake::default();
        f.done.borrow_mut().insert("t9".into(), "ok".into());
        let mut st = State {
            open: vec![Open {
                message: "m".into(),
                task: "t9".into(),
            }],
            ..State::default()
        };
        let mut inbox = |_| Ok((vec![], 0));
        let mut fail =
            |_: &str, _: bool, _: Option<&str>| Err(CafecaError::Transport("down".into()));
        assert!(step(&mut st, &f, &mut inbox, &mut fail, None).is_err());
        assert_eq!(st.open.len(), 1);
    }

    #[test]
    fn reply_text_prefers_the_done_summary() {
        let a = "```json\n{\"action\":\"done\",\"summary\":\"已完成：報表在 work/r.md\"}\n```";
        assert_eq!(
            reply_text("Success", Some(a), None),
            "已完成：報表在 work/r.md"
        );
        assert_eq!(
            reply_text("StepsExhausted", None, Some("最後的輸出")),
            "（步數用完）最後的輸出"
        );
        assert_eq!(reply_text("Cancelled", None, None), "（已取消）");
        assert_eq!(
            clip(&"字".repeat(5000), MAX_REPLY).chars().count(),
            MAX_REPLY
        );
    }
}

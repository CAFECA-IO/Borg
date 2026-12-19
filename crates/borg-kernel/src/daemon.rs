//! Info: (20261219 - Luphia)
//! 常駐程式的工作執行緒：唯一擁有 [`Kernel`] 的執行緒，依序處理命令、跑任務的步驟、定時心跳。
//! RPC 執行緒只讀共享的快照與磁碟上的事件檔，所以模型或指令執行再久也不會卡住查詢。

use crate::{Cancels, Kernel, KernelError, ReplayReport, Status, StepResult, TaskView};
use borg_events::Event;
use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

type Reply<T> = Sender<Result<T, String>>;

pub enum Command {
    CreateTask {
        request: String,
        from: String,
        max_steps: Option<u32>,
        budget: Option<u64>,
        priority: borg_events::Priority,
        reply: Reply<String>,
    },
    Steer {
        task: String,
        text: String,
        reply: Reply<()>,
    },
    Cancel {
        task: String,
        reply: Reply<()>,
    },
    Pause {
        paused: bool,
        reply: Reply<()>,
    },
    Replay {
        task: String,
        from_step: u32,
        reply: Reply<ReplayReport>,
    },
    Heartbeat {
        reply: Reply<()>,
    },
    Shutdown,
}

/// Info: (20261219 - Luphia) RPC 執行緒可以直接讀的狀態。
pub struct Shared {
    pub status: RwLock<Option<Status>>,
    pub tasks: RwLock<BTreeMap<String, TaskView>>,
    pub events_path: PathBuf,
    pub cancels: Cancels,
}

pub struct Handle {
    tx: Sender<Command>,
    pub shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
}

const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

fn ask<T>(tx: &Sender<Command>, make: impl FnOnce(Reply<T>) -> Command) -> Result<T, String> {
    let (rtx, rrx) = mpsc::channel();
    tx.send(make(rtx))
        .map_err(|_| "kernel stopped".to_owned())?;
    rrx.recv_timeout(REPLY_TIMEOUT)
        .map_err(|_| "kernel busy; try again".to_owned())?
}

impl Handle {
    pub fn create_task(
        &self,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<u64>,
    ) -> Result<String, String> {
        self.create_task_with_priority(request, from, max_steps, budget, Default::default())
    }

    pub fn create_task_with_priority(
        &self,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<u64>,
        priority: borg_events::Priority,
    ) -> Result<String, String> {
        ask(&self.tx, |reply| Command::CreateTask {
            request: request.to_owned(),
            from: from.to_owned(),
            max_steps,
            budget,
            priority,
            reply,
        })
    }

    pub fn steer(&self, task: &str, text: &str) -> Result<(), String> {
        ask(&self.tx, |reply| Command::Steer {
            task: task.to_owned(),
            text: text.to_owned(),
            reply,
        })
    }

    /// Info: (20261219 - Luphia) 立即送出取消訊號（正在執行的指令會被終止），再請工作執行緒記錄結束。
    pub fn cancel(&self, task: &str) -> Result<(), String> {
        if let Some(t) = self
            .shared
            .cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(task)
        {
            t.cancel();
        }
        ask(&self.tx, |reply| Command::Cancel {
            task: task.to_owned(),
            reply,
        })
    }

    pub fn pause(&self, paused: bool) -> Result<(), String> {
        ask(&self.tx, |reply| Command::Pause { paused, reply })
    }

    pub fn replay(&self, task: &str, from_step: u32) -> Result<ReplayReport, String> {
        ask(&self.tx, |reply| Command::Replay {
            task: task.to_owned(),
            from_step,
            reply,
        })
    }

    pub fn heartbeat(&self) -> Result<(), String> {
        ask(&self.tx, |reply| Command::Heartbeat { reply })
    }

    pub fn status(&self) -> Option<Status> {
        self.shared.status.read().ok().and_then(|s| s.clone())
    }

    pub fn task(&self, id: &str) -> Option<TaskView> {
        self.shared
            .tasks
            .read()
            .ok()
            .and_then(|t| t.get(id).cloned())
    }

    pub fn shutdown(mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

fn publish(k: &Kernel, shared: &Shared, touched: &[String]) {
    if let Ok(mut s) = shared.status.write() {
        *s = Some(k.status());
    }
    if let Ok(mut t) = shared.tasks.write() {
        for id in touched {
            if let Ok(v) = k.view(id) {
                t.insert(id.clone(), v);
            }
        }
    }
}

/// Info: (20261219 - Luphia) 啟動工作執行緒。`events_path` 是事件檔（RPC 的 `borg_events` 直接讀它）。
pub fn spawn(mut kernel: Kernel, heartbeat: Duration, events_path: PathBuf) -> Handle {
    let (tx, rx) = mpsc::channel();
    let shared = Arc::new(Shared {
        status: RwLock::new(None),
        tasks: RwLock::new(BTreeMap::new()),
        events_path,
        cancels: kernel.cancels(),
    });
    let sh = shared.clone();
    let join = thread::Builder::new()
        .name("borg-kernel".into())
        .spawn(move || worker(&mut kernel, rx, heartbeat, &sh))
        .expect("spawn kernel thread");
    Handle {
        tx,
        shared,
        join: Some(join),
    }
}

fn worker(k: &mut Kernel, rx: Receiver<Command>, heartbeat: Duration, shared: &Shared) {
    let _ = k.heartbeat(now_s());
    let _ = k.resume_pending(now_s());
    let active = k.active_tasks();
    publish(k, shared, &active);
    let mut next_hb = Instant::now() + heartbeat;
    let mut waiting: HashMap<String, Instant> = HashMap::new();
    let mut last_sleep_try: Option<Instant> = None;
    loop {
        loop {
            match rx.try_recv() {
                Ok(c) => {
                    if !handle(k, c, shared) {
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if Instant::now() >= next_hb {
            let _ = k.heartbeat(now_s());
            next_hb = Instant::now() + heartbeat;
            // Info: (20261219 - Luphia) 主動議程（PLAN §5）：閒置時依驅力挑一件主動工作
            let started = match k.agenda(now_s()) {
                Ok(crate::agenda::Agenda::Started { task, .. }) => vec![task],
                _ => vec![],
            };
            publish(k, shared, &started);
        }
        let now = Instant::now();
        let runnable = if k.standstill().is_none() && !k.is_paused() {
            k.active_tasks()
                .into_iter()
                .find(|t| waiting.get(t).is_none_or(|until| now >= *until))
        } else {
            None
        };
        if let Some(t) = runnable {
            match k.step(now_s(), &t) {
                Ok(StepResult::Continue) | Ok(StepResult::Finished(_)) => {
                    waiting.remove(&t);
                }
                Ok(StepResult::Waiting(_)) | Err(KernelError::Standstill(_)) => {
                    waiting.insert(t.clone(), Instant::now() + Duration::from_secs(30));
                }
                Err(_) => {
                    waiting.insert(t.clone(), Instant::now() + Duration::from_secs(60));
                }
            }
            publish(k, shared, &[t]);
            continue;
        }
        // Info: (20261219 - Luphia) 閒置時每天睡眠一次（PLAN §9）
        if k.standstill().is_none()
            && !k.is_paused()
            && k.sleep_due(now_s())
            && last_sleep_try.is_none_or(|t: Instant| t.elapsed() > Duration::from_secs(600))
        {
            last_sleep_try = Some(Instant::now());
            let _ = k.sleep(now_s());
            publish(k, shared, &[]);
            continue;
        }
        let wait = next_hb
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(1));
        match rx.recv_timeout(wait) {
            Ok(c) => {
                if !handle(k, c, shared) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn handle(k: &mut Kernel, c: Command, shared: &Shared) -> bool {
    let now = now_s();
    match c {
        Command::CreateTask {
            request,
            from,
            max_steps,
            budget,
            priority,
            reply,
        } => {
            let r = k
                .create_task_with_priority(now, &request, &from, max_steps, budget, priority)
                .map_err(|e| e.to_string());
            if let Ok(id) = &r {
                publish(k, shared, std::slice::from_ref(id));
            }
            let _ = reply.send(r);
        }
        Command::Steer { task, text, reply } => {
            let _ = reply.send(k.steer(now, &task, &text).map_err(|e| e.to_string()));
            publish(k, shared, &[task]);
        }
        Command::Cancel { task, reply } => {
            let _ = reply.send(k.cancel(now, &task).map_err(|e| e.to_string()));
            publish(k, shared, &[task]);
        }
        Command::Pause { paused, reply } => {
            k.set_paused(paused);
            publish(k, shared, &[]);
            let _ = reply.send(Ok(()));
        }
        Command::Replay {
            task,
            from_step,
            reply,
        } => {
            let _ = reply.send(k.replay(&task, from_step).map_err(|e| e.to_string()));
        }
        Command::Heartbeat { reply } => {
            let _ = reply.send(k.heartbeat(now).map_err(|e| e.to_string()));
            publish(k, shared, &[]);
        }
        Command::Shutdown => return false,
    }
    true
}

/// Info: (20261219 - Luphia) 從磁碟上的事件檔讀取事件（容忍寫到一半的最後一行）。
pub fn read_events(
    path: &Path,
    since: u64,
    types: &[String],
    task: Option<&str>,
    limit: usize,
) -> Vec<Event> {
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in BufReader::new(f).lines().map_while(Result::ok) {
        let Ok(e) = serde_json::from_str::<Event>(&line) else {
            continue;
        };
        if e.seq < since {
            continue;
        }
        if task.is_some_and(|t| e.task.as_deref() != Some(t)) {
            continue;
        }
        if !types.is_empty() {
            let ty = serde_json::to_value(&e.body)
                .ok()
                .and_then(|v| v["type"].as_str().map(str::to_owned))
                .unwrap_or_default();
            if !types.contains(&ty) {
                continue;
            }
        }
        out.push(e);
        if out.len() >= limit {
            break;
        }
    }
    out
}

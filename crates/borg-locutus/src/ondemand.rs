//! Info: (20261219 - Luphia)
//! 按需載入的後端：有請求時才啟動模型伺服器，閒置一段時間後停掉、釋出顯示記憶體。
//!
//! 共用 GPU 的機器上，常駐的模型（例如 Strata 的 Qwen3.8 佔 47 GB）會擋住別人。
//! `locutusd` 的 `[on_demand]` 設定啟動與停止指令：請求進來時後端沒有在跑就先啟動、等到就緒，
//! 閒置超過 `idle_s` 秒（而且沒有進行中的請求）就停掉。後端也可能被節點以外的程式直接使用
//! （例如評估腳本把它當裁決者），`activity_file` 的修改時間也算作使用，避免中途被停掉。

use borg_llm::pool::{LlmReply, LlmRequest, Locutus, LocutusError};
use borg_llm::{Price, Route};
use serde::Deserialize;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Debug, Deserialize)]
pub struct OnDemandConfig {
    /// Info: (20261219 - Luphia) 啟動後端（`sh -c`；應該立刻返回，例如 `setsid -f` 的啟動腳本）。
    pub start: String,
    /// Info: (20261219 - Luphia) 停止後端。
    pub stop: String,
    /// Info: (20261219 - Luphia) 閒置多少秒後停止（預設 600）。
    #[serde(default = "default_idle")]
    pub idle_s: u64,
    /// Info: (20261219 - Luphia) 啟動後最多等多少秒就緒（預設 300）。
    #[serde(default = "default_ready")]
    pub ready_timeout_s: u64,
    /// Info: (20261219 - Luphia) 就緒檢查：`GET {backend_url}/models` 成功，且回應包含這段文字（有設定時）。
    #[serde(default)]
    pub ready_match: Option<String>,
    /// Info: (20261219 - Luphia) 這個檔案最近被修改過也算使用中（例如後端每個請求都寫的日誌）。
    #[serde(default)]
    pub activity_file: Option<PathBuf>,
}

fn default_idle() -> u64 {
    600
}
fn default_ready() -> u64 {
    300
}

/// Info: (20261219 - Luphia) 後端是否就緒（測試時換成假的）。
pub type Probe = Box<dyn Fn() -> bool + Send + Sync>;
/// Info: (20261219 - Luphia) 執行一個指令（測試時換成假的）。
pub type Run = Box<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

struct State {
    up: bool,
    busy: u32,
    last: Instant,
}

/// Info: (20261219 - Luphia) 與看門狗共用的控制部分。
pub struct Control {
    cfg: OnDemandConfig,
    probe: Probe,
    run: Run,
    st: Mutex<State>,
    poll: Duration,
}

impl Control {
    pub fn new(cfg: OnDemandConfig, probe: Probe, run: Run) -> Arc<Control> {
        // Info: (20261219 - Luphia) 節點啟動時後端可能已經在跑（例如手動啟動）：算作剛用過，閒置後照樣停掉
        let up = probe();
        Arc::new(Control {
            cfg,
            probe,
            run,
            st: Mutex::new(State {
                up,
                busy: 0,
                last: Instant::now(),
            }),
            poll: Duration::from_secs(2),
        })
    }

    pub fn is_up(&self) -> bool {
        self.st.lock().map(|s| s.up).unwrap_or(false)
    }

    /// Info: (20261219 - Luphia) 開始使用：確保後端就緒（需要時啟動並等待）。結束時呼叫 [`Control::done`]。
    pub fn begin(&self) -> Result<(), LocutusError> {
        let mut st = self.st.lock().map_err(|_| unreachable_err("lock"))?;
        if st.up && (self.probe)() {
            st.busy += 1;
            return Ok(());
        }
        if !(self.probe)() {
            eprintln!("locutusd: backend not running, starting it");
            (self.run)(&self.cfg.start).map_err(|e| unreachable_err(&format!("start: {e}")))?;
            let deadline = Instant::now() + Duration::from_secs(self.cfg.ready_timeout_s);
            while !(self.probe)() {
                if Instant::now() >= deadline {
                    return Err(unreachable_err("backend did not become ready in time"));
                }
                std::thread::sleep(self.poll);
            }
            eprintln!("locutusd: backend ready");
        }
        st.up = true;
        st.busy += 1;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 結束使用：記下使用時間。
    pub fn done(&self) {
        if let Ok(mut st) = self.st.lock() {
            st.busy = st.busy.saturating_sub(1);
            st.last = Instant::now();
        }
    }

    /// Info: (20261219 - Luphia) 最近一次使用：節點自己的請求，或 `activity_file` 的修改時間。
    fn idle_for(&self, st: &State) -> Duration {
        let mine = st.last.elapsed();
        let other = self
            .cfg
            .activity_file
            .as_ref()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .unwrap_or(Duration::MAX);
        mine.min(other)
    }

    /// Info: (20261219 - Luphia) 看門狗的一次檢查：閒置夠久就停止後端。回傳是否停止了。
    pub fn tick(&self) -> bool {
        let Ok(mut st) = self.st.lock() else {
            return false;
        };
        if !st.up || st.busy > 0 || self.idle_for(&st) < Duration::from_secs(self.cfg.idle_s) {
            return false;
        }
        eprintln!(
            "locutusd: backend idle for {} s, stopping it to free GPU memory",
            self.cfg.idle_s
        );
        if let Err(e) = (self.run)(&self.cfg.stop) {
            eprintln!("locutusd: stop failed: {e}");
            return false;
        }
        st.up = false;
        true
    }

    /// Info: (20261219 - Luphia) 在背景每 `every` 檢查一次。
    pub fn watch(self: &Arc<Control>, every: Duration) {
        let c = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(every);
            c.tick();
        });
    }
}

fn unreachable_err(why: &str) -> LocutusError {
    LocutusError::Unreachable(format!("on-demand backend: {why}"))
}

/// Info: (20261219 - Luphia) 包住真正的後端：每個請求前確保就緒，結束後記下使用時間。
pub struct OnDemand {
    inner: Box<dyn Locutus>,
    ctl: Arc<Control>,
}

impl OnDemand {
    pub fn new(inner: Box<dyn Locutus>, ctl: Arc<Control>) -> OnDemand {
        OnDemand { inner, ctl }
    }
}

impl Locutus for OnDemand {
    fn id(&self) -> &str {
        self.inner.id()
    }
    fn kind(&self) -> Route {
        self.inner.kind()
    }
    fn price(&self) -> Price {
        self.inner.price()
    }
    fn vision(&self) -> bool {
        self.inner.vision()
    }
    fn model(&self) -> &str {
        self.inner.model()
    }
    fn operator(&self) -> &str {
        self.inner.operator()
    }
    fn set_voucher(&mut self, v: &borg_llm::Voucher) {
        self.inner.set_voucher(v);
    }
    fn complete(&mut self, r: &LlmRequest, t: Duration) -> Result<LlmReply, LocutusError> {
        self.ctl.begin()?;
        let out = self.inner.complete(r, t);
        self.ctl.done();
        out
    }
}

/// Info: (20261219 - Luphia) `sh -c` 執行指令。
pub fn shell() -> Run {
    Box::new(|cmd: &str| {
        let st = std::process::Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .status()
            .map_err(|e| e.to_string())?;
        if st.success() {
            Ok(())
        } else {
            Err(format!("`{cmd}` exited with {st}"))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_llm::{Section, Usage};
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Echo;
    impl Locutus for Echo {
        fn id(&self) -> &str {
            "echo"
        }
        fn kind(&self) -> Route {
            Route::Public
        }
        fn price(&self) -> Price {
            Price {
                input_per_mtok: 0,
                cached_per_mtok: 0,
                output_per_mtok: 0,
                cache_ttl_s: 300,
            }
        }
        fn complete(&mut self, _r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
            Ok(LlmReply {
                reasoning: String::new(),
                text: "ok".into(),
                reported: Usage::default(),
            })
        }
    }

    fn req() -> LlmRequest {
        LlmRequest {
            model: "m".into(),
            prompt: borg_llm::Prompt::new(vec![], vec![Section::public("task", "hi")]).unwrap(),
            max_tokens: 8,
            schema: None,
            idem_key: borg_types::Hash32([0; 32]),
            images: vec![],
        }
    }

    fn setup(
        idle_s: u64,
        activity: Option<PathBuf>,
    ) -> (Arc<Control>, Arc<AtomicBool>, Arc<Mutex<Vec<String>>>) {
        let running = Arc::new(AtomicBool::new(false));
        let cmds = Arc::new(Mutex::new(Vec::new()));
        let (r1, r2, c2) = (running.clone(), running.clone(), cmds.clone());
        let ctl = Control::new(
            OnDemandConfig {
                start: "start".into(),
                stop: "stop".into(),
                idle_s,
                ready_timeout_s: 5,
                ready_match: None,
                activity_file: activity,
            },
            Box::new(move || r1.load(Ordering::SeqCst)),
            Box::new(move |c: &str| {
                c2.lock().unwrap().push(c.to_owned());
                r2.store(c == "start", Ordering::SeqCst);
                Ok(())
            }),
        );
        (ctl, running, cmds)
    }

    #[test]
    fn starts_on_demand_and_stops_when_idle() {
        let (ctl, running, cmds) = setup(0, None);
        assert!(!ctl.is_up());
        // Info: (20261219 - Luphia) 沒在跑時不會去停
        assert!(!ctl.tick());
        let mut l = OnDemand::new(Box::new(Echo), ctl.clone());
        assert_eq!(
            l.complete(&req(), Duration::from_secs(1)).unwrap().text,
            "ok"
        );
        assert!(running.load(Ordering::SeqCst) && ctl.is_up());
        // Info: (20261219 - Luphia) 第二個請求不再啟動
        l.complete(&req(), Duration::from_secs(1)).unwrap();
        assert_eq!(*cmds.lock().unwrap(), vec!["start"]);
        // Info: (20261219 - Luphia) 閒置（idle_s = 0）：停止；下一個請求重新啟動
        assert!(ctl.tick());
        assert!(!running.load(Ordering::SeqCst) && !ctl.is_up());
        l.complete(&req(), Duration::from_secs(1)).unwrap();
        assert_eq!(*cmds.lock().unwrap(), vec!["start", "stop", "start"]);
    }

    #[test]
    fn recent_use_or_outside_activity_keeps_it_running() {
        let (ctl, _, cmds) = setup(3600, None);
        let mut l = OnDemand::new(Box::new(Echo), ctl.clone());
        l.complete(&req(), Duration::from_secs(1)).unwrap();
        assert!(!ctl.tick(), "used just now");
        // Info: (20261219 - Luphia) 節點外的使用：活動檔案剛被修改
        let dir = std::env::temp_dir().join(format!("borg-ondemand-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("serve.log");
        std::fs::write(&f, "request").unwrap();
        let (ctl2, running2, _) = setup(1, Some(f));
        running2.store(true, Ordering::SeqCst);
        {
            let mut st = ctl2.st.lock().unwrap();
            st.up = true;
            st.last = Instant::now() - Duration::from_secs(60);
        }
        assert!(!ctl2.tick(), "activity file was touched just now");
        assert_eq!(*cmds.lock().unwrap(), vec!["start"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_backend_that_never_gets_ready_is_an_error() {
        let ctl = Control::new(
            OnDemandConfig {
                start: "start".into(),
                stop: "stop".into(),
                idle_s: 600,
                ready_timeout_s: 0,
                ready_match: None,
                activity_file: None,
            },
            Box::new(|| false),
            Box::new(|_c: &str| Ok(())),
        );
        let mut l = OnDemand::new(Box::new(Echo), ctl);
        assert!(matches!(
            l.complete(&req(), Duration::from_secs(1)),
            Err(LocutusError::Unreachable(e)) if e.contains("ready")
        ));
    }
}

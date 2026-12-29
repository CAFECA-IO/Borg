//! Info: (20261219 - Luphia)
//! 評估工具組（CHAIN-C0 §9；PLAN M0「模型選定」）：同一組任務在不同的 Locutus 端點或 GGUF 模型上各跑一次，
//! 比較成功率、步數、行動格式錯誤率、繁體中文純度、延遲與 token。
//!
//! 每個任務是一個 TOML 檔：
//!
//! ```toml
//! id = "hello-file"
//! request = "在工作目錄建立 hello.txt，內容是 hi"
//! max_steps = 8
//! [[setup]]                      # 執行前放進任務工作目錄的檔案（選用）
//! path = "data.csv"
//! content = "a,1\nb,2\n"
//! [check]
//! run = "test \"$(cat hello.txt)\" = hi"   # 在工作目錄以 sh -c 執行，結束碼 0 = 通過（`BORG_GENOME` 指向基因組）
//! ```
//!
//! 任務在乾淨的開發環境（種子基因組、模擬鏈、開發用平台指令）裡由真正的 Kernel 執行，與 `droned` 相同。

pub mod duty;
pub mod gen;

use borg_bin::{init, InitOptions};
use borg_chain::MockChain;
use borg_events::{EventBody, TaskOutcome};
use borg_kernel::{Kernel, KernelConfig, StepResult};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route};
use borg_organs::{Executor, LocalExecutor};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SetupFile {
    pub path: String,
    #[serde(default)]
    pub content: String,
    /// Info: (20261219 - Luphia) 二進位檔（例如 `look` 題的截圖）：base64；有值時取代 `content`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_base64: Option<String>,
}

impl SetupFile {
    pub fn bytes(&self) -> Result<Vec<u8>, String> {
        use base64::Engine;
        match &self.content_base64 {
            Some(b) => base64::engine::general_purpose::STANDARD
                .decode(b.split_whitespace().collect::<String>())
                .map_err(|e| format!("{}: {e}", self.path)),
            None => Ok(self.content.clone().into_bytes()),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Check {
    /// Info: (20261219 - Luphia) `sh -c` 在任務工作目錄執行，結束碼 0 = 通過。
    pub run: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Task {
    pub id: String,
    pub request: String,
    #[serde(default = "d_steps")]
    pub max_steps: u32,
    #[serde(default)]
    pub setup: Vec<SetupFile>,
    pub check: Check,
    /// Info: (20261219 - Luphia) 分類（報表分組用），例如 `shell`、`file`、`zh`。
    #[serde(default)]
    pub tags: Vec<String>,
}

fn d_steps() -> u32 {
    12
}

/// Info: (20261219 - Luphia) 讀取目錄下所有 `*.toml` 任務（依檔名排序）。
pub fn load_tasks(dir: &Path) -> Result<Vec<Task>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let t = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
        out.push(toml::from_str(&t).map_err(|e| format!("{}: {e}", f.display()))?);
    }
    Ok(out)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- 繁體中文純度

/// Info: (20261219 - Luphia) 文字中的 CJK 字數與簡體專用字數。
pub fn cjk_counts(text: &str) -> (usize, usize) {
    borg_memory::tw::cjk_counts(text)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- 錄下每次回覆的 Locutus

#[derive(Clone, Debug, Default, Serialize)]
pub struct Recorded {
    pub replies: Vec<(String, u128)>,
    /// Info: (20261219 - Luphia) 每個回覆對應的請求（OpenAI 格式的 messages），供匯出蒸餾資料。
    pub requests: Vec<serde_json::Value>,
}

/// Info: (20261219 - Luphia)
/// 包住受測的 Locutus：錄下每個行動回覆（文字、毫秒）；裁決請求（`judge:` 模型）與 Kernel 另外問的
/// 進度評估、完成審查、認知循環的階段（固定開頭的第一段是 `assess`、`review`、`stage-…`）不是行動，不計。
pub struct Recorder {
    inner: Box<dyn Locutus>,
    pub log: Arc<Mutex<Recorded>>,
}

impl Recorder {
    pub fn new(inner: Box<dyn Locutus>) -> Recorder {
        Recorder {
            inner,
            log: Arc::default(),
        }
    }
}

impl Locutus for Recorder {
    fn id(&self) -> &str {
        self.inner.id()
    }
    fn kind(&self) -> Route {
        self.inner.kind()
    }
    fn price(&self) -> Price {
        self.inner.price()
    }
    fn complete(&mut self, req: &LlmRequest, timeout: Duration) -> Result<LlmReply, LocutusError> {
        let t0 = Instant::now();
        let r = self.inner.complete(req, timeout)?;
        let side = req.prompt.prefix().first().is_some_and(|s| {
            s.name == "assess" || s.name == "review" || s.name.starts_with("stage-")
        });
        if !req.model.starts_with("judge:") && !side {
            let mut log = self.log.lock().expect("recorder lock");
            log.replies.push((r.text.clone(), t0.elapsed().as_millis()));
            log.requests
                .push(borg_llm::http::chat_body("", req)["messages"].clone());
        }
        Ok(r)
    }
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- 執行

/// Info: (20261219 - Luphia) 一個任務、一個受測對象的結果。
#[derive(Clone, Debug, Default, Serialize)]
pub struct RunResult {
    pub task: String,
    pub subject: String,
    pub passed: bool,
    pub outcome: String,
    pub steps: u32,
    pub replies: usize,
    pub format_errors: usize,
    pub cjk_chars: usize,
    pub simplified_chars: usize,
    pub reply_ms: Vec<u128>,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub wall_ms: u128,
    pub check_output: String,
    /// Info: (20261219 - Luphia) 其中裁決者與審查者（受測對象以外的 Locutus）的用量。
    #[serde(default)]
    pub judge_tokens_in: u64,
    #[serde(default)]
    pub judge_tokens_out: u64,
    /// Info: (20261219 - Luphia) 宣告完成後被獨立審查退回的次數（有 `--judge` 時）。
    #[serde(default)]
    pub review_rejections: usize,
    /// Info: (20261219 - Luphia) 最後一步的結果（例如獨立審查退回的理由）。
    #[serde(default)]
    pub last_observation: String,
    /// Info: (20261219 - Luphia) 這次執行的每一步：請求的 messages 與模型的回覆（不寫進 runs.json）。
    #[serde(skip)]
    pub trace: Vec<(serde_json::Value, String)>,
    /// Info: (20261219 - Luphia) 執行前問到的成功機率（`--feasibility`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub feasibility: Option<f64>,
}

/// Info: (20261219 - Luphia) 產生受測 Locutus 的工廠（每個任務一個新的實例）。
pub type Factory = Box<dyn Fn() -> Result<Box<dyn Locutus>, String>>;

/// Info: (20261219 - Luphia) 完成前逐項核對（Kernel 預設開啟）；`--no-checklist` 關閉，用來比較開與關的差別。
pub static CHECKLIST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Info: (20261219 - Luphia) 認知循環的 8 個階段（Kernel 預設開啟）；`--no-stages` 關閉，用來比較成本與通過率。
pub static STAGES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Info: (20261219 - Luphia) 8 階段的變體（`--stages full|goal|noaccept|long`）與題目步數上限的覆寫（`--max-steps N`，0 = 照題目）。
pub static STAGE_VARIANT: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
pub static MAX_STEPS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Info: (20261219 - Luphia) 驗收檢查（Kernel 預設開啟，主人決定 2026-11-25）；`--no-acceptance-checks` 關閉，用來比較開與關。
pub static ACCEPTANCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Info: (20261219 - Luphia) 放入種子基因組（預設開啟）；`--no-seed` 關閉，用來比較知識頁的效果。
pub static SEED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub struct Subject {
    pub name: String,
    pub make: Factory,
    /// Info: (20261219 - Luphia) 每次推論的逾時（弱 CPU 上的 GGUF 模型需要放寬）；`None` 用 Locutus 池的預設值。
    pub timeout: Option<Duration>,
    /// Info: (20261219 - Luphia) 只做裁決的 Locutus（例如以較強的模型裁決受測模型需要裁決的動作）；`None` 時需要裁決的動作會延後。
    pub judge: Option<std::rc::Rc<Factory>>,
    /// Info: (20261219 - Luphia) 只做 `look` 的視覺 Locutus（`--vision`，可以多個：第一個先問，「無法判斷」時改問下一個）。
    pub vision: Vec<std::rc::Rc<Factory>>,
}

/// Info: (20261219 - Luphia) 執行世界：預設直接在工作目錄執行；`droned` 的沙箱由呼叫端提供。
pub type ExecFactory = Box<dyn Fn() -> Box<dyn Executor>>;

pub fn local_exec() -> ExecFactory {
    Box::new(|| Box::new(LocalExecutor))
}

/// Info: (20261219 - Luphia) 開好的評估環境：真正的 Kernel（種子基因組、模擬鏈、開發用平台指令）與受測對象的回覆紀錄。
pub struct Opened {
    pub kernel: Kernel,
    pub cfg: KernelConfig,
    pub log: Arc<Mutex<Recorded>>,
}

/// Info: (20261219 - Luphia) 在 `root` 建立乾淨的 drone 環境，以受測對象開一個 Kernel（`run_one` 與陪審評估共用）。
pub fn open_kernel(
    subject: &Subject,
    root: &Path,
    max_steps: u32,
    exec: &ExecFactory,
) -> Result<Opened, String> {
    let _ = std::fs::remove_dir_all(root);
    let cfg_path = init(&InitOptions {
        root: root.to_path_buf(),
        drone_id: "drone-eval".into(),
        owner: "0x00000000000000000000000000000000000e7a10".into(),
        locutus: None,
        devnet: None,
    })?;
    let dcfg = borg_bin::DronedConfig::load(&cfg_path)?;
    let chain = MockChain::open(&dcfg.chain.path, dcfg.chain.platform.clone())
        .map_err(|e| e.to_string())?;
    let rec = Recorder::new((subject.make)()?);
    let log = rec.log.clone();
    let mut pool = Pool::new(Box::new(ApproxTokenizer));
    pool.add(Box::new(rec), None);
    if let Some(j) = &subject.judge {
        pool.add_judge(j()?);
    }
    for v in &subject.vision {
        pool.add_look(v()?);
    }
    // Info: (20261219 - Luphia) 只有一個受測對象：一次逾時之後不冷卻，下一步照常再試（droned 則會等下一次心跳）
    pool.cooldown = Duration::ZERO;
    if let Some(t) = subject.timeout {
        pool.attempt_timeout = t;
        pool.failover_budget = t;
    }
    let mut kc = KernelConfig::new("drone-eval", root);
    kc.default_max_steps = max_steps;
    // Info: (20261219 - Luphia) 與 droned init 相同的種子基因組（準則、失敗處理劇本、臺灣在地知識…）；--no-seed 時不放
    if SEED.load(std::sync::atomic::Ordering::Relaxed) {
        for (rel, text) in borg_bin::SEED {
            let p = kc.genome_dir.join(rel);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
            }
            std::fs::write(&p, text).map_err(|e| e.to_string())?;
        }
    }
    kc.checklist_before_done = CHECKLIST.load(std::sync::atomic::Ordering::Relaxed);
    kc.stages = STAGES.load(std::sync::atomic::Ordering::Relaxed);
    kc.acceptance_checks = ACCEPTANCE.load(std::sync::atomic::Ordering::Relaxed);
    kc.screenshot = borg_tools::shot::browser().is_some();
    {
        let v = STAGE_VARIANT.lock().unwrap_or_else(|e| e.into_inner());
        if !v.is_empty() {
            kc.stage_variant = v.clone();
        }
    }
    kc.tool_bin = borg_kernel::tool_bin_dir();
    let kernel =
        Kernel::open(kc.clone(), Box::new(chain), pool, exec()).map_err(|e| e.to_string())?;
    Ok(Opened {
        kernel,
        cfg: kc,
        log,
    })
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Info: (20261219 - Luphia)
/// 委託的可行性判斷（`--feasibility`）：把任務當成一件委託，以 Kernel 承接時的同一個問法問受測對象成功機率。
/// 回覆看不懂時 `None`。
pub fn ask_feasibility(task: &Task, subject: &Subject, genome: &Path) -> Option<f64> {
    let spec = borg_mind::commission::Spec {
        header: borg_mind::commission::Header {
            title: task.id.clone(),
            deliver: vec!["（見說明）".into()],
            checks: vec![task.check.run.clone()],
        },
        // Info: (20261219 - Luphia) 題目放進工作目錄的檔案就是委託方提供的檔案（只看請求的話，模型以為檔案不存在）
        body: if task.setup.is_empty() {
            task.request.clone()
        } else {
            format!(
                "{}\n\n委託方提供的檔案（承接後放在工作目錄）：{}",
                task.request,
                task.setup
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            )
        },
    };
    let tools = borg_tools::Tools::new(genome)
        .context_list(20, 80)
        .unwrap_or_default();
    let text = borg_mind::commission::feasibility_prompt(&spec, 10_000_000, 0, &tools);
    let mut l = (subject.make)().ok()?;
    let req = LlmRequest {
        model: "feasibility".into(),
        prompt: borg_llm::Prompt::new(vec![], vec![borg_llm::Section::public("task", &text)])
            .ok()?,
        max_tokens: 1024,
        schema: None,
        idem_key: borg_types::sha256(
            format!("feasibility:{}:{}", task.id, current_repeat()).as_bytes(),
        ),
        images: vec![],
    };
    let t = subject.timeout.unwrap_or(Duration::from_secs(120));
    let r = l.complete(&req, t).ok()?;
    borg_mind::commission::parse_feasibility(&r.text).map(|f| f.p)
}

/// Info: (20261219 - Luphia) 問可行性（`--feasibility`）；預設關閉。
pub static FEASIBILITY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Info: (20261219 - Luphia) 在 `scratch` 下為一個任務建立乾淨環境並執行。
pub fn run_one(
    task: &Task,
    subject: &Subject,
    exec: &ExecFactory,
    scratch: &Path,
) -> Result<RunResult, String> {
    let root = scratch.join(format!(
        "{}-{}",
        sanitize(&subject.name),
        sanitize(&task.id)
    ));
    let max_steps = match MAX_STEPS.load(std::sync::atomic::Ordering::Relaxed) {
        0 => task.max_steps,
        n => n,
    };
    let Opened {
        kernel: mut k,
        cfg: kc,
        log,
    } = open_kernel(subject, &root, max_steps, exec)?;
    let feasibility = if FEASIBILITY.load(std::sync::atomic::Ordering::Relaxed) {
        ask_feasibility(task, subject, &kc.genome_dir)
    } else {
        None
    };
    k.refresh_directives(now()).map_err(|e| e.to_string())?;
    let id = k
        .create_task(now(), &task.request, "owner", Some(max_steps), None)
        .map_err(|e| e.to_string())?;
    let work = kc.work_root.join(&id);
    std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
    for f in &task.setup {
        let p = work.join(&f.path);
        if !p.starts_with(&work) || f.path.contains("..") {
            return Err(format!("setup path {} leaves the workdir", f.path));
        }
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, f.bytes()?).map_err(|e| e.to_string())?;
    }
    let t0 = Instant::now();
    let res = k.run_task(now, &id);
    let wall_ms = t0.elapsed().as_millis();
    let outcome = match &res {
        Ok(StepResult::Finished(o)) => format!("{o:?}"),
        Ok(StepResult::Waiting(w)) => format!("waiting: {w}"),
        Ok(StepResult::Continue) => "continue".into(),
        Err(e) => format!("error: {e}"),
    };
    let st = k.task(&id).map_err(|e| e.to_string())?;
    // Info: (20261219 - Luphia) 用量：全部推論（含裁決與審查）；另外分出受測對象以外的 Locutus（裁決者），成本要分別計價
    let (mut tokens_in, mut tokens_out, mut judge_in, mut judge_out) = (0, 0, 0, 0);
    for e in k.log().events() {
        if e.task.as_deref() == Some(id.as_str()) {
            if let EventBody::Infer {
                locutus,
                tokens_in: i,
                tokens_out: o,
                ..
            } = &e.body
            {
                tokens_in += i;
                tokens_out += o;
                if locutus != &subject.name {
                    judge_in += i;
                    judge_out += o;
                }
            }
        }
    }
    let check = std::process::Command::new("sh")
        .arg("-c")
        .arg(&task.check.run)
        .current_dir(&work)
        .env("BORG_GENOME", &kc.genome_dir)
        .output()
        .map_err(|e| e.to_string())?;
    let rec = log.lock().expect("recorder lock").clone();
    let mut format_errors = 0;
    let (mut cjk, mut simp) = (0, 0);
    for (text, _) in &rec.replies {
        if borg_mind::ModelAction::parse(text).is_err() {
            format_errors += 1;
        }
        let (c, s) = cjk_counts(text);
        cjk += c;
        simp += s;
    }
    let mut check_output = String::from_utf8_lossy(&check.stdout).into_owned();
    check_output.push_str(&String::from_utf8_lossy(&check.stderr));
    check_output.truncate(500);
    let succeeded = matches!(res, Ok(StepResult::Finished(TaskOutcome::Success)));
    Ok(RunResult {
        task: task.id.clone(),
        subject: subject.name.clone(),
        passed: succeeded && check.status.success(),
        outcome,
        steps: st.steps.len() as u32,
        replies: rec.replies.len(),
        format_errors,
        cjk_chars: cjk,
        simplified_chars: simp,
        reply_ms: rec.replies.iter().map(|r| r.1).collect(),
        tokens_in,
        tokens_out,
        wall_ms,
        check_output,
        judge_tokens_in: judge_in,
        judge_tokens_out: judge_out,
        review_rejections: st.review_rejections(),
        feasibility,
        last_observation: st
            .steps
            .last()
            .and_then(|s| s.observation.clone())
            .map(|o| borg_kernel::task::truncate(&o, 1000))
            .unwrap_or_default(),
        trace: rec
            .requests
            .iter()
            .cloned()
            .zip(rec.replies.iter().map(|r| r.0.clone()))
            .collect(),
    })
}

pub(crate) fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Info: (20261219 - Luphia) 每個受測對象的彙總。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Summary {
    pub subject: String,
    pub runs: usize,
    pub passed: usize,
    pub success_rate: f64,
    pub avg_steps: f64,
    pub format_error_rate: f64,
    /// Info: (20261219 - Luphia) 1 − 簡體專用字 ÷ CJK 字數；沒有中文時為 1。
    pub zh_tw_purity: f64,
    pub median_reply_ms: u128,
    pub tokens_in: u64,
    pub tokens_out: u64,
    /// Info: (20261219 - Luphia) 獨立審查退回的總次數，以及其中最後通過檢查的執行數。
    pub review_rejections: usize,
    pub rescued_by_review: usize,
    /// Info: (20261219 - Luphia) 可行性判斷（`--feasibility`）：問到的次數、平均機率、Brier 分數（越低越好；永遠猜 0.5 是 0.25）。
    #[serde(default)]
    pub feasibility_n: usize,
    #[serde(default)]
    pub mean_p: f64,
    #[serde(default)]
    pub brier: f64,
}

/// Info: (20261219 - Luphia) 可行性的校準：(問到的次數, 平均機率, Brier 分數)。
pub fn calibration(runs: &[&RunResult]) -> (usize, f64, f64) {
    let ps: Vec<(f64, f64)> = runs
        .iter()
        .filter_map(|r| r.feasibility.map(|p| (p, if r.passed { 1.0 } else { 0.0 })))
        .collect();
    if ps.is_empty() {
        return (0, 0.0, 0.0);
    }
    let n = ps.len() as f64;
    (
        ps.len(),
        ps.iter().map(|(p, _)| p).sum::<f64>() / n,
        ps.iter().map(|(p, y)| (p - y) * (p - y)).sum::<f64>() / n,
    )
}

/// Info: (20261219 - Luphia) 分箱的校準表：機率區間、次數、平均機率、實際通過率。
pub fn calibration_bins(runs: &[&RunResult]) -> Vec<(String, usize, f64, f64)> {
    let edges = [0.0, 0.2, 0.4, 0.6, 0.8, 1.0001];
    let mut out = Vec::new();
    for w in edges.windows(2) {
        let b: Vec<(f64, bool)> = runs
            .iter()
            .filter_map(|r| r.feasibility.map(|p| (p, r.passed)))
            .filter(|(p, _)| *p >= w[0] && *p < w[1])
            .collect();
        if b.is_empty() {
            continue;
        }
        let n = b.len() as f64;
        out.push((
            format!("{:.1}–{:.1}", w[0], w[1].min(1.0)),
            b.len(),
            b.iter().map(|(p, _)| p).sum::<f64>() / n,
            b.iter().filter(|(_, y)| *y).count() as f64 / n,
        ));
    }
    out
}

pub fn summarize(subject: &str, runs: &[RunResult]) -> Summary {
    let mine: Vec<&RunResult> = runs.iter().filter(|r| r.subject == subject).collect();
    let n = mine.len().max(1) as f64;
    let replies: usize = mine.iter().map(|r| r.replies).sum();
    let cjk: usize = mine.iter().map(|r| r.cjk_chars).sum();
    let simp: usize = mine.iter().map(|r| r.simplified_chars).sum();
    let mut ms: Vec<u128> = mine
        .iter()
        .flat_map(|r| r.reply_ms.iter().copied())
        .collect();
    ms.sort_unstable();
    let passed = mine.iter().filter(|r| r.passed).count();
    let (feasibility_n, mean_p, brier) = calibration(&mine);
    Summary {
        feasibility_n,
        mean_p,
        brier,
        subject: subject.to_owned(),
        runs: mine.len(),
        passed,
        success_rate: passed as f64 / n,
        avg_steps: mine.iter().map(|r| r.steps as f64).sum::<f64>() / n,
        format_error_rate: if replies == 0 {
            0.0
        } else {
            mine.iter().map(|r| r.format_errors).sum::<usize>() as f64 / replies as f64
        },
        zh_tw_purity: if cjk == 0 {
            1.0
        } else {
            1.0 - simp as f64 / cjk as f64
        },
        median_reply_ms: ms.get(ms.len() / 2).copied().unwrap_or(0),
        tokens_in: mine.iter().map(|r| r.tokens_in).sum(),
        tokens_out: mine.iter().map(|r| r.tokens_out).sum(),
        review_rejections: mine.iter().map(|r| r.review_rejections).sum(),
        rescued_by_review: mine
            .iter()
            .filter(|r| r.passed && r.review_rejections > 0)
            .count(),
    }
}

/// Info: (20261219 - Luphia) 先以一個很短的請求確認受測對象可用（例如 Ollama 沒有這個模型時回 404），避免整組任務都白跑。
pub fn preflight(subject: &Subject) -> Result<(), String> {
    let mut l = (subject.make)()?;
    let req = LlmRequest {
        model: "preflight".into(),
        prompt: borg_llm::Prompt::new(
            vec![borg_llm::Section::public(
                "format",
                "只輸出一個 JSON 物件。",
            )],
            vec![borg_llm::Section::public(
                "task",
                r#"回覆 {"action":"done","summary":"ok"}"#,
            )],
        )
        .map_err(|e| e.to_string())?,
        // Info: (20261219 - Luphia) 與 Kernel 相同：思考模型在太小的額度內只會產生思考、沒有答案
        max_tokens: 1024,
        schema: None,
        idem_key: borg_types::sha256(b"borg-eval-preflight"),
        images: vec![],
    };
    let t = subject.timeout.unwrap_or(Duration::from_secs(120));
    l.complete(&req, t)
        .map(|_| ())
        .map_err(|e| format!("{}: {e}", subject.name))
}

/// Info: (20261219 - Luphia)
/// 目前是第幾次重複（`run_suite` 設定）。經 Locutus 節點評估時，每次重複用不同的 drone 金鑰：
/// 節點以「送出者＋冪等鍵」在 24 小時內回傳同一個回覆，同一把金鑰的重複執行不是獨立樣本。
pub fn current_repeat() -> u32 {
    REPEAT.get()
}

// Info: (20261229 - Luphia) 同步評估各自持有序號，巢狀執行與提早返回都恢復外層序號。
thread_local! {
    static REPEAT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

struct RestoreRepeat(u32);

impl Drop for RestoreRepeat {
    fn drop(&mut self) {
        REPEAT.set(self.0);
    }
}

#[test]
fn independent_repeat_scopes() {
    let _outer = RestoreRepeat(REPEAT.replace(2));
    std::thread::spawn(|| {
        assert_eq!(current_repeat(), 0);
        REPEAT.set(7);
    })
    .join()
    .unwrap();
    {
        let _inner = RestoreRepeat(REPEAT.replace(1));
        assert_eq!(current_repeat(), 1);
    }
    assert_eq!(current_repeat(), 2);
}

/// Info: (20261219 - Luphia) 跑完整組：每個受測對象 × 每個任務 × `repeat` 次。
pub fn run_suite(
    tasks: &[Task],
    subjects: &[Subject],
    exec: &ExecFactory,
    scratch: &Path,
    repeat: u32,
    mut progress: impl FnMut(&RunResult),
) -> Result<(Vec<RunResult>, Vec<Summary>), String> {
    let mut runs = Vec::new();
    for s in subjects {
        for t in tasks {
            for i in 0..repeat.max(1) {
                let _restore = RestoreRepeat(REPEAT.replace(i));
                let mut r = run_one(t, s, exec, &scratch.join(format!("r{i}")))?;
                if repeat > 1 {
                    r.task = format!("{}#{i}", r.task);
                }
                progress(&r);
                runs.push(r);
            }
        }
    }
    let sums = subjects.iter().map(|s| summarize(&s.name, &runs)).collect();
    Ok((runs, sums))
}

/// Info: (20261219 - Luphia)
/// 蒸餾資料（JSONL）：通過的執行中，每一步一行
/// `{"subject","task","step","messages":[system, user, assistant]}`。回覆無法解析為行動格式的步驟不收。
pub fn export_traces(runs: &[RunResult], out: &mut impl std::io::Write) -> std::io::Result<usize> {
    let mut n = 0;
    for r in runs.iter().filter(|r| r.passed) {
        for (i, (messages, reply)) in r.trace.iter().enumerate() {
            if borg_mind::ModelAction::parse(reply).is_err() {
                continue;
            }
            let mut m = messages.as_array().cloned().unwrap_or_default();
            m.push(serde_json::json!({"role": "assistant", "content": reply}));
            let line = serde_json::json!({
                "subject": r.subject, "task": r.task, "step": i + 1, "messages": m
            });
            writeln!(out, "{line}")?;
            n += 1;
        }
    }
    Ok(n)
}

/// Info: (20261219 - Luphia) 失敗執行的逐字紀錄：最後一步的請求（使用者訊息含整個任務經過）、模型最後的回覆與檢查輸出。
pub fn failed_transcripts(runs: &[RunResult]) -> String {
    let mut m = String::from("# 失敗的執行\n");
    for r in runs.iter().filter(|r| !r.passed) {
        m.push_str(&format!(
            "\n## {} — {}\n\n結果：{}（{} 步）\n",
            r.subject, r.task, r.outcome, r.steps
        ));
        if let Some((messages, reply)) = r.trace.last() {
            let user = messages
                .as_array()
                .and_then(|a| a.iter().rev().find(|x| x["role"] == "user"))
                .and_then(|x| x["content"].as_str())
                .unwrap_or("");
            m.push_str(&format!(
                "\n### 最後的請求\n\n````text\n{user}\n````\n\n### 最後的回覆\n\n````text\n{reply}\n````\n"
            ));
        }
        if !r.last_observation.is_empty() {
            m.push_str(&format!(
                "\n### 最後的結果\n\n````text\n{}\n````\n",
                r.last_observation
            ));
        }
        if !r.check_output.trim().is_empty() {
            m.push_str(&format!(
                "\n### 檢查輸出\n\n````text\n{}\n````\n",
                r.check_output.trim()
            ));
        }
    }
    m
}

/// Info: (20261219 - Luphia) Markdown 報表。
pub fn report_markdown(tasks: &[Task], runs: &[RunResult], sums: &[Summary]) -> String {
    let mut m = String::from("# Borg 評估報告\n\n");
    m.push_str("| 受測對象 | 通過 | 成功率 | 平均步數 | 格式錯誤率 | 繁中純度 | 回覆中位數 (ms) | 輸入 token | 輸出 token | 審查退回（之後通過） |\n|---|---|---|---|---|---|---|---|---|---|\n");
    for s in sums {
        m.push_str(&format!(
            "| {} | {}/{} | {:.0}% | {:.1} | {:.1}% | {:.1}% | {} | {} | {} | {}（{}） |\n",
            s.subject,
            s.passed,
            s.runs,
            s.success_rate * 100.0,
            s.avg_steps,
            s.format_error_rate * 100.0,
            s.zh_tw_purity * 100.0,
            s.median_reply_ms,
            s.tokens_in,
            s.tokens_out,
            s.review_rejections,
            s.rescued_by_review
        ));
    }
    m.push_str("\n## 逐題\n\n| 任務 | ");
    let subjects: Vec<&str> = sums.iter().map(|s| s.subject.as_str()).collect();
    m.push_str(&subjects.join(" | "));
    m.push_str(" |\n|---|");
    m.push_str(&"---|".repeat(subjects.len()));
    m.push('\n');
    let mut ids: Vec<String> = runs.iter().map(|r| r.task.clone()).collect();
    ids.dedup();
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|i| seen.insert(i.clone()));
    for id in ids {
        m.push_str(&format!("| {id} |"));
        for s in &subjects {
            let cell = runs
                .iter()
                .find(|r| r.task == id && r.subject == *s)
                .map(|r| {
                    format!(
                        "{} {} 步{}",
                        if r.passed { "✅" } else { "❌" },
                        r.steps,
                        if r.format_errors > 0 {
                            format!("，格式錯 {}", r.format_errors)
                        } else {
                            String::new()
                        }
                    )
                })
                .unwrap_or_default();
            m.push_str(&format!(" {cell} |"));
        }
        m.push('\n');
    }
    if sums.iter().any(|s| s.feasibility_n > 0) {
        m.push_str("\n## 可行性判斷的校準\n\n| 受測對象 | 問到 | 平均機率 | 實際成功率 | Brier |\n|---|---|---|---|---|\n");
        for s in sums.iter().filter(|s| s.feasibility_n > 0) {
            m.push_str(&format!(
                "| {} | {} | {:.2} | {:.0}% | {:.3} |\n",
                s.subject,
                s.feasibility_n,
                s.mean_p,
                s.success_rate * 100.0,
                s.brier
            ));
        }
        for s in sums.iter().filter(|s| s.feasibility_n > 0) {
            let mine: Vec<&RunResult> = runs.iter().filter(|r| r.subject == s.subject).collect();
            m.push_str(&format!(
                "\n{}：\n\n| 機率區間 | 次數 | 平均機率 | 實際通過率 |\n|---|---|---|---|\n",
                s.subject
            ));
            for (range, n, p, y) in calibration_bins(&mine) {
                m.push_str(&format!("| {range} | {n} | {p:.2} | {:.0}% |\n", y * 100.0));
            }
        }
        m.push_str("\nBrier = (機率 − 實際結果)² 的平均；永遠回 0.5 是 0.25，越低越好。\n");
    }
    m.push_str(&format!(
        "\n任務 {} 題。成功 = Kernel 回報 success 且檢查指令通過。格式錯誤率 = 無法解析為行動格式的回覆 ÷ 回覆數。繁中純度 = 1 − 簡體專用字 ÷ 中文字數。\n",
        tasks.len()
    ));
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn purity_counts_simplified_only_characters() {
        assert_eq!(cjk_counts("這個問題請說明"), (7, 0));
        assert_eq!(cjk_counts("这个问题请说明"), (7, 6));
        assert_eq!(cjk_counts("hello"), (0, 0));
        // Info: (20261219 - Luphia) 繁簡通用的字不算
        assert_eq!(cjk_counts("皇后在公里外").1, 0);
    }

    #[test]
    fn feasibility_is_scored_by_brier_and_bins() {
        let r = |p: Option<f64>, passed: bool| RunResult {
            subject: "m".into(),
            feasibility: p,
            passed,
            ..Default::default()
        };
        let runs = [
            r(Some(0.9), true),
            r(Some(0.9), false),
            r(Some(0.1), false),
            r(None, true),
        ];
        let refs: Vec<&RunResult> = runs.iter().collect();
        let (n, mean, brier) = calibration(&refs);
        assert_eq!(n, 3);
        assert!((mean - 1.9 / 3.0).abs() < 1e-9);
        assert!((brier - (0.01 + 0.81 + 0.01) / 3.0).abs() < 1e-9);
        let bins = calibration_bins(&refs);
        assert_eq!(bins.len(), 2);
        assert_eq!((bins[1].1, bins[1].3), (2, 0.5));
        let s = summarize("m", &runs);
        assert_eq!(s.feasibility_n, 3);
        assert!(report_markdown(&[], &runs, &[s]).contains("可行性判斷的校準"));
    }
}

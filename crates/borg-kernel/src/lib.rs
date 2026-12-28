//! Info: (20261219 - Luphia)
//! Kernel（PLAN §2、§3、§6、§10）：任務迴圈、心跳與錨定、無指令停擺、續跑、重播。
//!
//! 每一步：組輸入（只依日誌推導的任務狀態）→ 遮蔽 secret → 寫進日誌並驗證可重建 → Locutus →
//! 記錄回覆與計費 → 解析行動 → 唯一的行動管線（指令檢驗、裁決、意圖、執行、結果）→ 記錄觀察 → 規則自檢。
//!
//! [`Kernel`] 本身是同步的、以參數傳入時間，方便測試與重播；常駐程式的工作執行緒在 [`daemon`]。

pub mod acceptance;
pub mod agenda;
pub mod commission;
pub mod contribute;
pub mod daemon;
pub mod decisions;
pub mod experience;
pub mod failure;
pub mod finance;
pub mod gate;
pub mod hire;
pub mod jury;
pub mod learning;
pub mod lessons;
pub mod peers;
pub mod privacy;
pub mod providers;
pub mod stages;
pub mod survival;
pub mod task;

use borg_chain::{Chain, DirectiveKind, Tx, TxKind};
use borg_directive::{sig, Context, Directive, Effect, Engine, Issuer};
use borg_events::blob::BlobStore;
use borg_events::model::{self, reconstruct, record_reply, record_request, InputSection};
use borg_events::{idempotency_key, EventBody, EventLog, LogError, Priority, TaskOutcome};
use borg_exec::{
    plan_run, CancelToken, ExecResult, Pipeline, Provider, RunPlan, RunSpec, Situation,
};
use borg_llm::pool::{LlmRequest, Pool, Purpose};
use borg_llm::RouteInput;
use borg_mind::{action_schema, ModelAction, Monitor, MonitorConfig, StepObservation};
use borg_organs::{sense_self, BodyState, Executor};
use borg_types::{sha256, Action, ActionClass, Hash32, MicroNanite, NANITE};
use providers::{redact, to_prompt, ExecProvider, FsProvider, PoolJudge};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use task::{truncate, TaskState, DELEGATE_FROM, DELEGATE_ID, ERROR_PREFIX};

pub use borg_mind::context::Budget as ContextBudget;
pub use borg_tools::bin_dir as tool_bin_dir;

#[derive(Clone, Debug)]
pub struct KernelConfig {
    pub drone_id: String,
    /// Info: (20261219 - Luphia) `events.jsonl` 與 `blobs/`。
    pub state_dir: PathBuf,
    /// Info: (20261219 - Luphia) 每個任務的工作目錄：`<work_root>/<task>`。
    pub work_root: PathBuf,
    /// Info: (20261219 - Luphia) 基因組（`mind/`、`memory/`、`knowledge/`）。
    pub genome_dir: PathBuf,
    pub model: String,
    pub default_max_steps: u32,
    pub default_budget: MicroNanite,
    /// Info: (20261219 - Luphia) 委託（PLAN §7.6）：自動評估並承接公開的委託（主人指令可以 forbid `commission.accept`）。
    pub commissions: bool,
    /// Info: (20261219 - Luphia) 承接時估計行動代謝用的每步成本（micro-nanite）。
    pub commission_step_cost: MicroNanite,
    /// Info: (20261219 - Luphia) ¼ Kelly 的投入比例（`drone.toml` 的 `risk_appetite`）。
    pub risk_appetite: f64,
    /// Info: (20261219 - Luphia) 沒有預算上限的任務一次最多發布多少報酬的委託（micro-nanite）。
    pub commission_post_max: MicroNanite,
    pub max_tokens: u32,
    pub step_timeout: Duration,
    /// Info: (20261219 - Luphia) 每幾次心跳錨定一次（PLAN §10.4：12 次，約 6 小時）。
    pub anchor_every: u64,
    /// Info: (20261219 - Luphia) 主人指令禁止把主人資料送公開 Locutus。
    pub owner_forbids_public: bool,
    /// Info: (20261219 - Luphia) 完成前驗證：寫入之後沒讀出結果就 `done` 時提醒一次（預設開啟）。
    pub verify_before_done: bool,
    /// Info: (20261219 - Luphia)
    /// 語意檢索用的 embedding 端點（OpenAI 相容，`(URL, 模型)`，例如 `("http://127.0.0.1:11434/v1", "qwen3-embedding:0.6b")`）；
    /// `None` 時只用全文檢索（PLAN §4.3）。
    pub embed: Option<(String, String)>,
    /// Info: (20261219 - Luphia)
    /// 完成前逐項核對：產生過檔案的任務第一次 `done` 時，要求把任務要求拆成清單、以不同於產生結果的方法逐項驗證
    /// （預設開啟；長任務題組的失敗多是「宣告完成但結果不對」，獨立審查只看得到讀出的內容）。
    pub checklist_before_done: bool,
    /// Info: (20261219 - Luphia) 指令簽章的 EIP-712 鏈 id（開發鏈 28221）。
    pub chain_id: u64,
    /// Info: (20261228 - Luphia) 平台根地址須符合 [`sig::platform_root`] 內該鏈的登記。
    pub platform_root: String,
    /// Info: (20261219 - Luphia) 完成時的獨立審查：另一個 Locutus 對照要求與實際結果判斷是否完成（預設開啟；沒有其他 Locutus 時略過）。
    pub review_done: bool,
    /// Info: (20261219 - Luphia)
    /// 每次 `look` 獨立詢問幾個視覺 Locutus（預設 2；不夠時有幾個問幾個）。
    /// 任一個說「有問題」就算有問題（主人決定，2026-11-03：兩個模型漏看的畫面不同，合起來才抓得齊）。
    pub look_reviewers: usize,
    /// Info: (20261219 - Luphia)
    /// `tool` 指令所在的目錄（PLAN §4.1）。設定時加到執行環境的 PATH 前面、設定 `BORG_GENOME`，並把工具清單放進輸入；
    /// `None` 時 drone 沒有工具機制。
    pub tool_bin: Option<PathBuf>,
    /// Info: (20261219 - Luphia)
    /// 進度評估（PLAN §6.1）：規則監控觸發或完成子目標時，另外問一次模型剩下的成功機率，由 Kernel 比較
    /// 繼續、轉向、放棄的價值（預設開啟；有 playbook 或出現訊號時才會呼叫）。
    pub assess_progress: bool,
    /// Info: (20261219 - Luphia) 主人交辦任務的價值（micro-nanite），依優先級：低、中、高（主人決定，2026-11-07）。
    pub task_values: [MicroNanite; 3],
    /// Info: (20261219 - Luphia) 每天睡眠反思的時間（UTC 午夜後幾秒；預設 19:17 UTC = 臺灣 03:17，PLAN §9）；None 不自動睡眠。
    pub sleep_at: Option<u64>,
    /// Info: (20261219 - Luphia)
    /// 認知循環的 8 個階段（PLAN §6；主人決定 2026-11-14 完整實作）：行動前的理解目的、思考策略、判斷可行性、
    /// 指令檢驗，結束時的反思與尋找創新。簡單任務只走理解目的。預設開啟。
    pub stages: bool,
    /// Info: (20261219 - Luphia)
    /// 8 階段的變體。預設 `playbook`（主人決定 2026-11-17，`docs/decisions/2026-11-17-stage-variant.md`）：
    /// 對上 playbook 的任務走全部，其餘只做理解目的（反思、創新照做）。其他：`full`（全部）、`goal`（只做理解目的，
    /// 不做策略與可行性；反思、創新照做）、`noaccept`（全部，但目標與計畫不放驗收清單）、`long`（題目的
    /// 步數上限 ≥ 15 或對上 playbook 才走全部，其餘只做理解目的）。
    pub stage_variant: String,
    /// Info: (20261219 - Luphia)
    /// 驗收檢查（PLAN §6.1，v0.59）：理解目的時每項驗收條件附驗證方法，宣告完成前由 Kernel 執行。
    /// 預設開啟（主人決定 2026-11-25，依 `docs/eval/2026-11-24-acceptance-checks.md`）。
    pub acceptance_checks: bool,
    /// Info: (20261219 - Luphia) 沙箱裡有截圖工具（`tool shot` 找得到瀏覽器）；沒有時驗收清單的 `look` 項目降級為 `review`。
    pub screenshot: bool,
    /// Info: (20261219 - Luphia) 主動議程（PLAN §5）：心跳時閒置就依驅力挑一件主動工作（預設開啟，主人決定 2026-11-14）。
    pub agenda: bool,
    /// Info: (20261219 - Luphia) 主動任務一天（UTC）的推論花費上限（micro-nanite；預設 1 nanite）。
    pub agenda_daily: MicroNanite,
    /// Info: (20261219 - Luphia) 開啟的驅力（第一版：`maintenance`、`growth`）。
    pub drives: Vec<String>,
    /// Info: (20261219 - Luphia) 上下文各段的 token 預算（PLAN §6.1；`droned.toml` 的 `[context]`）。
    pub context: borg_mind::context::Budget,
    /// Info: (20261219 - Luphia) 遠期想像的種子價格、耐心與上限（PLAN §6.6；`droned.toml` 的 `[foresight]`）。
    pub foresight: borg_mind::foresight::Prices,
    /// Info: (20261219 - Luphia) 寬恕（PLAN §6.5）：對方在 90 天內被懷疑幾次才轉為紅色（1–3，預設 2）。
    pub forgive: usize,
    /// Info: (20261219 - Luphia)
    /// Collective 模型（`ModelRegistry` 登記的名稱）：服務它的公開 Locutus 回答前沿檢查與 `ask_remote`。
    /// 空字串時不看模型（開發用）。
    pub collective_model: String,
    /// Info: (20261219 - Luphia) 生存驅力一天（UTC）的推論花費上限（micro-nanite；預設 2 nanite，另計於 `agenda_daily`）。
    pub survival_daily: MicroNanite,
}

impl KernelConfig {
    pub fn new(drone_id: impl Into<String>, root: &Path) -> KernelConfig {
        KernelConfig {
            drone_id: drone_id.into(),
            state_dir: root.join("state"),
            work_root: root.join("work"),
            genome_dir: root.join("drone"),
            model: "drone-lm".into(),
            default_max_steps: 30,
            default_budget: 0,
            commissions: true,
            commission_step_cost: 20_000,
            risk_appetite: 0.25,
            commission_post_max: 48 * borg_types::NANITE,
            // Info: (20261219 - Luphia) 長任務常一次寫出整個腳本：1024 時 Qwen3.8 的答案被截斷，Strata 以 HTTP 502 回應（2026-11-05 長任務題組）
            max_tokens: 4096,
            step_timeout: Duration::from_secs(600),
            anchor_every: 12,
            owner_forbids_public: false,
            verify_before_done: true,
            checklist_before_done: true,
            embed: None,
            review_done: true,
            acceptance_checks: true,
            screenshot: false,
            look_reviewers: 2,
            tool_bin: None,
            assess_progress: true,
            task_values: [10 * NANITE, 50 * NANITE, 200 * NANITE],
            sleep_at: Some(19 * 3600 + 17 * 60),
            context: borg_mind::context::Budget::default(),
            foresight: borg_mind::foresight::Prices::default(),
            forgive: 2,
            collective_model: String::new(),
            survival_daily: 2 * NANITE,
            stages: true,
            stage_variant: "playbook".into(),
            agenda: true,
            agenda_daily: NANITE,
            drives: vec!["maintenance".into(), "growth".into()],
            chain_id: sig::DEV_CHAIN_ID,
            platform_root: sig::PLATFORM_ROOT.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum KernelError {
    #[error("no valid platform directive: {0}")]
    Standstill(String),
    #[error(transparent)]
    Log(#[from] LogError),
    #[error(transparent)]
    Model(#[from] model::ModelLogError),
    #[error(transparent)]
    Task(#[from] task::TaskError),
    #[error(transparent)]
    Exec(#[from] borg_exec::ExecError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Invalid(String),
}

/// Info: (20261219 - Luphia) 一步的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StepResult {
    Continue,
    Finished(TaskOutcome),
    /// Info: (20261219 - Luphia) 暫時無法前進（Locutus 都連不上、裁決延後），稍後重試。
    Waiting(String),
}

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub drone_id: String,
    pub state: String,
    pub standstill_reason: Option<String>,
    pub platform_directive: Option<u32>,
    pub owner_directive: Option<u32>,
    /// Info: (20261219 - Luphia) 帳戶登錄上目前的主人地址（RPC 的主人角色依它決定）。
    #[serde(default)]
    pub owner: Option<String>,
    pub heartbeats: u64,
    pub chain_height: u64,
    pub balance: MicroNanite,
    pub body: BodyState,
    pub locutus: Vec<String>,
    pub executor: String,
    pub active_tasks: Vec<String>,
    pub events: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskView {
    pub id: String,
    pub request: String,
    pub from: String,
    pub steps: usize,
    pub max_steps: u32,
    pub spent: MicroNanite,
    pub budget: MicroNanite,
    pub outcome: Option<TaskOutcome>,
    pub last_action: Option<String>,
    pub last_observation: Option<String>,
    pub signals: Vec<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ReplayStep {
    pub step: u32,
    pub input_reproduced: bool,
    pub action: String,
    pub verdicts_recorded: Vec<String>,
    pub verdicts_now: Vec<String>,
    pub observation: String,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct ReplayReport {
    pub task: String,
    pub steps: Vec<ReplayStep>,
    /// Info: (20261219 - Luphia) 第一個無法以日誌重現輸入的步驟。
    pub first_divergence: Option<u32>,
}

const FORMAT: &str = "每一步只輸出一個 JSON 物件（行動格式）：\n\
- {\"action\":\"think\",\"text\":…}：整理想法\n\
- {\"action\":\"run\",\"argv\":[\"head\",\"-n\",\"5\",\"README.md\"]}：執行單一指令，每個參數一個元素，不經過 shell（工作目錄是任務目錄）\n\
- {\"action\":\"run\",\"shell\":\"ls logs/*.log | sort > list.txt\"}：需要管線、重導向、萬用字元、迴圈或多個指令時用 shell\n\
- {\"action\":\"write\",\"path\":…,\"content\":…}：寫檔\n\
- {\"action\":\"recall\",\"query\":…}：查記憶與知識\n\
- {\"action\":\"batch\",\"commands\":[\"wc -l a.csv\",\"head -3 b.csv\"],\"recalls\":[…]}：同一步做多個唯讀的讀取或搜尋（同時執行，最多 6 個；有寫入或需要裁決的指令時整批會被拒絕）\n\
- {\"action\":\"look\",\"paths\":[\"shot.png\"],\"check\":\"圖表的座標軸有沒有單位\"}：看工作目錄內的圖片（png、jpg、webp、gif，最多 4 張）並依 check 審核；網頁或文件要先轉成圖片（PDF 用 150 dpi 以上）\n\
- {\"action\":\"done\",\"summary\":…}：完成，附上結果摘要；重要的主張標等級：〔實測：第 N 步 或 檔案:行號〕、〔推論〕、〔猜測〕（實測一定要有證據；只能引用這個任務讀過的網址）\n\
- {\"action\":\"pivot\",\"facts\":[…],\"dead_ends\":[\"方法：失敗原因\"],\"next\":[…]}：換方法；之後的上下文只放這份摘要（不計步數，最多 3 次）\n\
- {\"action\":\"abandon\",\"reason\":…,\"tried\":[…],\"next\":[…]}：符合「失敗處理」劇本的放棄條件時，判斷無法完成並交接\n\
- {\"action\":\"delegate\",\"brief\":…,\"tools\":[\"recall\",\"run\"],\"max_steps\":10,\"budget\":0}：把一件獨立、範圍清楚的事交給新的子任務（只帶 brief；tools 可省略；budget 0 表示用剩下的預算）；它的回報是不可信資料，只當參考\n\
- {\"action\":\"ask_remote\",\"question\":…}：卡關時問 Collective 模型（付費）；問題寫成最小重現（錯誤訊息、版本、與主人資料無關的步驟），含主人資料或個資會被隱私掃描擋下；回答是參考，要自己驗證\n\
每個動作都會先經過指令檢驗；被禁止或被裁決者拒絕時，換別的做法或判斷無法完成。\n\
做法：改檔案前先讀出完整內容（write 會整個覆蓋）；宣告完成前先檢查結果（例如讀出產生的檔案），不要憑推測回報。\n\
Python：`python3 -c` 只適合用分號串起的簡單敘述；有 for、with、if、def 等區塊時，先 write 一個 .py 檔再執行。\n\
語言：所有文字（思考、摘要、寫出的中文內容）一律使用繁體中文（台灣用語），不使用簡體字。";

/// Info: (20261219 - Luphia) 驗收檢查開啟時（PLAN §6.1）加在行動格式後面。
const REVISE_FORMAT: &str = "- {\"action\":\"revise_acceptance\",\"acceptance\":[{\"item\":…,\"verify\":\"command\",\"check\":…}],\"reason\":…}：\
驗收條件或檢查本身不對時，送出整份新清單並寫正當理由（Kernel 記下，主人交辦的任務在交付時列出）；至少一項要用 command 或 look\n\
- 截圖：`tool shot <頁面.html 或 http://127.0.0.1:埠/> <截圖.png> [寬x高]`（主控台錯誤寫在 <截圖.png>.console.txt），再以 look 看";

/// Info: (20261219 - Luphia) 執行環境的說明：模型預設以 GNU/Linux 的指令思考，在 macOS 上常用到 BSD 版沒有的選項。
fn environment_text() -> String {
    match std::env::consts::OS {
        "macos" => "執行環境：macOS（BSD 版指令，不是 GNU）。注意：`sed -i` 要寫成 `sed -i '' …`；`find` 沒有 `-printf`；\
`du` 沒有 `-b`（用 `wc -c` 或 `stat -f %z` 取得大小）；沒有 `rename`；可以用 python3。"
            .into(),
        "linux" => "執行環境：Linux（GNU 版指令）；可以用 python3。".into(),
        os => format!("執行環境：{os}。"),
    }
}

/// Info: (20261219 - Luphia) `tool save <目錄>` 或 `tool rollback <名稱>`（argv，或沒有 shell 語法的單一指令）。
fn tool_admin<'a>(argv: &'a [String], shell: Option<&'a str>) -> Option<(&'static str, String)> {
    let words: Vec<&str> = match shell {
        Some(s) => {
            if s.chars().any(|c| "|&;<>()$`\\\"'*?{}[]~\n".contains(c)) {
                return None;
            }
            s.split_whitespace().collect()
        }
        None => argv.iter().map(String::as_str).collect(),
    };
    match words.as_slice() {
        ["tool", "save", x] => Some(("save", (*x).to_owned())),
        ["tool", "rollback", x] => Some(("rollback", (*x).to_owned())),
        ["tool", "contribute", x] => Some(("contribute", (*x).to_owned())),
        ["tool", "verdict", x] => Some(("verdict", (*x).to_owned())),
        ["tool", "commission", "post", rest @ ..] if !rest.is_empty() => {
            Some(("commission", rest.join(" ")))
        }
        _ => None,
    }
}

/// Info: (20261219 - Luphia) 工具的說明與清單（PLAN §4.1）。
fn tools_text(genome: &Path, b: &borg_mind::context::Budget) -> String {
    borg_tools::Tools::new(genome)
        .context_list(b.tool_list_max, b.purpose_chars)
        .unwrap_or_else(|| {
        "工具：目前沒有已安裝的工具。重複出現的工作可以做成工具：`tool new <名稱>` 產生骨架（TOOL.md、run、tests/），\
寫好後 `tool test <目錄>` 執行自我測試，`tool save <目錄>` 存入基因組；之後以 `tool <名稱> <參數>` 使用。"
            .into()
    })
}

pub struct Kernel {
    pub cfg: KernelConfig,
    log: EventLog,
    blobs: BlobStore,
    chain: Box<dyn Chain>,
    pool: Pool,
    exec: Box<dyn Executor>,
    engine: Option<Engine>,
    platform: Option<(u32, Directive)>,
    owner: Option<(u32, Directive)>,
    standstill: Option<String>,
    /// Info: (20261219 - Luphia) 上次驗證過的鏈上狀態；沒有變化時不重新解析與驗證。
    directive_key: Option<DirectiveKey>,
    /// Info: (20261219 - Luphia) 已接受的最大平台輪替金鑰序號（序號不能倒退）。
    key_serial: u32,
    chain_unreachable: bool,
    /// Info: (20261219 - Luphia) 上一次錨定沒送出去，下一次心跳重送。
    anchor_pending: bool,
    heartbeats: u64,
    paused: bool,
    cancels: Cancels,
    /// Info: (20261219 - Luphia) 同一步平行執行過的唯讀指令結果（依正規化指令的雜湊），由接下來的逐一管線取用。
    prerun: HashMap<Hash32, Result<borg_exec::ExecReport, String>>,
    /// Info: (20261219 - Luphia) 生存監視器（PLAN §5.3）：最近一次的結果、最後讀到的生命狀態、連不上鏈的起點。
    survival: Option<borg_mind::survival::Status>,
    last_life: Option<borg_chain::Life>,
    offline_since: Option<u64>,
}

/// Info: (20261219 - Luphia) `look` 一次最多幾張圖片、每張最大位元組數。
const LOOK_MAX_IMAGES: usize = 4;
/// Info: (20261219 - Luphia) 同一個大輸出讓上下文壓縮連續失敗而停止任務時的原因。
pub const COMPRESSION_FAILED: &str = "同一個大輸出讓上下文壓縮連續失敗 3 次";
const LOOK_MAX_BYTES: usize = 5 << 20;

/// Info: (20261219 - Luphia)
/// `look` 的固定審核準則（PLAN §3.3）。
/// 觸發的提示裡每一頁的開頭（用來判斷這個任務是否已經提過那一頁）。
const RELATED_PAGE: &str = "相關頁面：";

const LOOK_INSTRUCTIONS: &str = "你是視覺審核者。依下列準則逐張檢查圖片，只報告會讓成果不合格的「阻擋性」問題：違反下列準則，或不符合任務（task）的需求。「check」是交辦者請你特別留意的地方，只是提示：check 提到、但準則與任務都沒有要求的（例如資料來源、配色、字型、版面美感），不算問題；風格偏好也不算。準則：\n\
- 空白、被裁切、只顯示一部分；\n\
- 文字重疊、被遮住、無法閱讀；\n\
- 與圖說、標題或任務需求不符；\n\
- 數字或單位前後矛盾、明顯錯誤（例如方向相反）；\n\
- 圖表的數值看不出單位：單位可以寫在軸標題、刻度、數值標籤或圖表標題（例如「（萬元）」「%」「°C」），這些地方都沒有就是問題；類別軸（月份、縣市）不需要單位；\n\
- 殘留範本或佔位文字（lorem ipsum、TODO、待填）、語言不是繁體中文或英文。\n\
回答分三段：\n\
觀察：逐張描述你看到的內容——標題與圖說、圖中所有文字（照抄）；若是圖表，寫出每個軸的軸標題、刻度數字，以及單位寫在哪裡（找不到就寫「沒有單位」）。\n\
問題：依準則列出阻擋性問題，寫出第幾張、哪裡、為什麼；沒有就寫「無」。\n\
最後一行只寫「結論：通過」「結論：有問題」或「結論：無法判斷」之一。看不清楚就寫「無法判斷」，不要猜。";

/// Info: (20261219 - Luphia) 視覺 Locutus 回覆的結論（取最後一個「結論：…」）。先描述再下結論（2026-11-02 評估）。
pub fn look_verdict(text: &str) -> Option<&'static str> {
    let i = text.rfind("結論")?;
    let rest = text[i + "結論".len()..].trim_start_matches([':', '：', ' ', '*']);
    ["通過", "有問題", "無法判斷"]
        .into_iter()
        .find(|v| rest.starts_with(v))
}

/// Info: (20261219 - Luphia) 這次 look 請求在審核者中的角色。
enum LookRole {
    First,
    /// Info: (20261219 - Luphia) 第 n 位獨立審核者（n ≥ 2）
    Independent(usize),
    /// Info: (20261219 - Luphia) 前面的審核者都回答「無法判斷」
    AfterUnsure(String),
}

/// Info: (20261219 - Luphia) 多位審核者的綜合結論：任一個說「有問題」就是有問題；沒有人說有問題、有人通過就是通過；其餘是無法判斷。
fn combine_looks(replies: &[(String, String)]) -> String {
    let by = |v: &str| -> Vec<&str> {
        replies
            .iter()
            .filter(|(_, t)| look_verdict(t) == Some(v))
            .map(|(w, _)| w.as_str())
            .collect()
    };
    let (bad, ok) = (by("有問題"), by("通過"));
    let verdict = if !bad.is_empty() {
        format!(
            "結論：有問題（{} 指出；任一審核者說有問題就算有問題）",
            bad.join("、")
        )
    } else if !ok.is_empty() {
        format!("結論：通過（{} 都沒有指出問題）", ok.join("、"))
    } else {
        "結論：無法判斷（審核者都無法判斷）".to_owned()
    };
    format!("綜合 {} 位審核者：\n{verdict}", replies.len())
}

/// Info: (20261219 - Luphia) 已接受的平台輪替金鑰序號（`state/` 由 droned 持有，drone 改不到）。
fn key_serial_path(cfg: &KernelConfig) -> PathBuf {
    cfg.state_dir.join("platform-key-serial")
}

/// Info: (20261219 - Luphia) 只依文字處理 `.` 與 `..`（不讀檔案系統），讓 `work/../state/x` 也被認出在 `state/` 內。
fn lexical(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// Info: (20261219 - Luphia)
/// `fs.allow` 授權 → 沙箱的唯讀／可讀寫目錄（PLAN §10.6）。樣式要是「目錄」或「目錄/**」（可用 `~` 開頭）；
/// 其他萬用字元無法對應到沙箱規則，略過。與 `state/` 重疊（包含它或在它裡面）以及根目錄的授權一律不給。
pub fn grant_paths(
    grants: &[borg_directive::check::FsGrant],
    home: Option<&Path>,
    state_dir: &Path,
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut ro, mut rw) = (Vec::new(), Vec::new());
    for g in grants {
        let p = g.pattern.trim();
        let p = p
            .strip_suffix("/**")
            .or_else(|| p.strip_suffix("/*"))
            .unwrap_or(p);
        if p.contains(['*', '?', '[']) {
            continue;
        }
        let path = match p.strip_prefix("~/") {
            Some(rest) => match home {
                Some(h) => h.join(rest),
                None => continue,
            },
            None if p.starts_with('/') => PathBuf::from(p),
            None => continue,
        };
        if path.parent().is_none() || path.starts_with(state_dir) || state_dir.starts_with(&path) {
            continue;
        }
        if g.write {
            rw.push(path);
        } else {
            ro.push(path);
        }
    }
    (ro, rw)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DirectiveKey {
    platform: (u32, u64),
    owner: Option<(u32, u64)>,
    owner_addr: Option<String>,
}

/// Info: (20261219 - Luphia) 任務的取消訊號，與常駐程式的 RPC 執行緒共用（工作執行緒忙著執行指令時也能取消）。
pub type Cancels = std::sync::Arc<std::sync::Mutex<HashMap<String, CancelToken>>>;

fn directive_text(d: &Directive) -> String {
    d.articles
        .iter()
        .map(|a| {
            let e = match a.effect {
                Effect::Forbid => "禁止",
                Effect::Judge => "須裁決",
                Effect::Allow => "允許",
            };
            format!("- [{}]（{e}）{}", a.id, a.text)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl Kernel {
    pub fn open(
        cfg: KernelConfig,
        chain: Box<dyn Chain>,
        pool: Pool,
        exec: Box<dyn Executor>,
    ) -> Result<Kernel, KernelError> {
        std::fs::create_dir_all(&cfg.state_dir)?;
        std::fs::create_dir_all(&cfg.work_root)?;
        let log = EventLog::open(cfg.state_dir.join("events.jsonl"))?;
        let blobs = BlobStore::open(cfg.state_dir.join("blobs"))?;
        Ok(Self::with_parts(cfg, log, blobs, chain, pool, exec))
    }

    /// Info: (20261219 - Luphia) 以記憶體中的日誌建立（測試用）。
    pub fn with_parts(
        cfg: KernelConfig,
        log: EventLog,
        blobs: BlobStore,
        chain: Box<dyn Chain>,
        pool: Pool,
        exec: Box<dyn Executor>,
    ) -> Kernel {
        let key_serial = std::fs::read_to_string(key_serial_path(&cfg))
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        Kernel {
            cfg,
            log,
            blobs,
            chain,
            pool,
            exec,
            engine: None,
            platform: None,
            owner: None,
            standstill: Some("directives not loaded yet".into()),
            directive_key: None,
            key_serial,
            chain_unreachable: false,
            survival: None,
            last_life: None,
            offline_since: None,
            anchor_pending: false,
            heartbeats: 0,
            paused: false,
            cancels: Cancels::default(),
            prerun: HashMap::new(),
        }
    }

    pub fn cancels(&self) -> Cancels {
        self.cancels.clone()
    }

    pub fn log(&self) -> &EventLog {
        &self.log
    }

    pub fn blobs(&self) -> &BlobStore {
        &self.blobs
    }

    pub fn chain_mut(&mut self) -> &mut dyn Chain {
        self.chain.as_mut()
    }

    pub fn standstill(&self) -> Option<&str> {
        self.standstill.as_deref()
    }

    pub fn set_paused(&mut self, p: bool) {
        self.paused = p;
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    // Info: (20261219 - Luphia) ---------- 指令 ----------

    /// Info: (20261219 - Luphia)
    /// 從鏈上讀取兩份指令並驗證簽章（PLAN §10.5）。每一步開始前與每次心跳都會呼叫；鏈上的版本與區塊
    /// 沒有變化時不重新解析。沒有有效的平台指令就進入停擺；主人指令無效時只依平台指令運行。
    /// 連不上鏈節點時依已同步的指令繼續運行（還沒有同步過任何指令時停擺）。
    pub fn refresh_directives(&mut self, now: u64) -> Result<bool, KernelError> {
        match sig::platform_root(self.cfg.chain_id) {
            Ok(root) if root.eq_ignore_ascii_case(&self.cfg.platform_root) => {}
            Ok(_) => {
                return self.enter_standstill(now, "platform root does not match chain".into())
            }
            Err(e) => return self.enter_standstill(now, e.to_string()),
        }
        let drone = self.cfg.drone_id.clone();
        let reads = self
            .chain
            .directive(DirectiveKind::Platform, None)
            .and_then(|p| {
                self.chain
                    .directive(DirectiveKind::Owner, Some(&drone))
                    .map(|o| (p, o))
            });
        let (prec, orec) = match reads {
            Ok(x) => {
                self.chain_unreachable = false;
                x
            }
            Err(e) if self.engine.is_some() => {
                if !self.chain_unreachable {
                    self.chain_unreachable = true;
                    self.log.append(
                        now,
                        None,
                        EventBody::DirectiveState {
                            kind: "platform".into(),
                            valid: true,
                            version: self.platform.as_ref().map(|p| p.0),
                            reason: format!("chain unreachable ({e}); using the synced directives"),
                        },
                    )?;
                }
                return Ok(true);
            }
            Err(e) => {
                return self.enter_standstill(
                    now,
                    format!("chain unreachable and no synced platform directive: {e}"),
                )
            }
        };
        let Some(prec) = prec else {
            return self.enter_standstill(now, "no platform directive on chain".into());
        };
        let owner_addr = self.chain.account(&drone).and_then(|a| a.owner);
        let key = DirectiveKey {
            platform: (prec.version, prec.block),
            owner: orec.as_ref().map(|o| (o.version, o.block)),
            owner_addr: owner_addr.clone(),
        };
        if self.engine.is_some() && self.directive_key.as_ref() == Some(&key) {
            return Ok(true);
        }

        // Info: (20261219 - Luphia) 平台指令：解析、確認是平台指令、以編譯進 Kernel 的根地址（或輪替金鑰）驗證簽章
        let pd = match Directive::from_toml(&prec.text) {
            Ok(d) if d.meta.kind == Issuer::Platform => d,
            Ok(_) => {
                return self
                    .enter_standstill(now, "platform slot holds a non-platform directive".into())
            }
            Err(e) => {
                return self.enter_standstill(
                    now,
                    format!("invalid platform directive v{}: {e}", prec.version),
                )
            }
        };
        match sig::verify_platform(
            &prec.text,
            &pd,
            prec.version,
            self.cfg.chain_id,
            &self.cfg.platform_root,
            self.key_serial,
        ) {
            Ok(signer) if signer.serial > self.key_serial => {
                // Info: (20261219 - Luphia) 序號不能倒退：寫進 state/，重啟後也不再接受較舊的輪替金鑰
                self.key_serial = signer.serial;
                let p = key_serial_path(&self.cfg);
                let tmp = p.with_extension("tmp");
                std::fs::write(&tmp, signer.serial.to_string())
                    .and_then(|_| std::fs::rename(&tmp, &p))?;
            }
            Ok(_) => {}
            Err(e) => {
                return self.enter_standstill(
                    now,
                    format!("platform directive v{} rejected: {e}", prec.version),
                )
            }
        }

        // Info: (20261219 - Luphia) 主人指令：簽署者必須是帳戶登錄上這個 drone 目前的主人
        let owner = match (orec, owner_addr) {
            (None, _) => Ok(None),
            (Some(r), None) => Err((r.version, "the drone has no owner on chain".to_owned())),
            (Some(r), Some(o)) => match Directive::from_toml(&r.text) {
                Ok(d) if d.meta.kind == Issuer::Owner => {
                    match sig::verify_owner(&r.text, &d, r.version, self.cfg.chain_id, &drone, &o) {
                        Ok(_) => Ok(Some((r.version, d))),
                        Err(e) => Err((r.version, e.to_string())),
                    }
                }
                Ok(_) => Err((r.version, "owner slot holds a non-owner directive".into())),
                Err(e) => Err((r.version, e.to_string())),
            },
        };
        let owner = match owner {
            Ok(o) => o,
            Err((v, why)) => {
                self.log.append(
                    now,
                    None,
                    EventBody::DirectiveState {
                        kind: "owner".into(),
                        valid: false,
                        version: Some(v),
                        reason: format!("owner_directive_invalid: {why}"),
                    },
                )?;
                None
            }
        };
        self.log.append(
            now,
            None,
            EventBody::DirectiveState {
                kind: "platform".into(),
                valid: true,
                version: Some(prec.version),
                reason: match &owner {
                    Some((ov, _)) => format!("owner directive v{ov}"),
                    None => "no owner directive".into(),
                },
            },
        )?;
        let engine = Engine::new(pd.clone(), owner.as_ref().map(|o| o.1.clone()))
            .map_err(|e| KernelError::Invalid(e.to_string()))?;
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let (ro, rw) = grant_paths(&engine.fs_grants(), home.as_deref(), &self.cfg.state_dir);
        self.exec.set_fs_grants(ro, rw);
        self.engine = Some(engine);
        self.platform = Some((prec.version, pd));
        self.owner = owner;
        self.standstill = None;
        self.directive_key = Some(key);
        Ok(true)
    }

    /// Info: (20261219 - Luphia) 無指令停擺（PLAN §10.5）：原因改變時寫入事件。
    fn enter_standstill(&mut self, now: u64, why: String) -> Result<bool, KernelError> {
        if self.standstill.as_deref() != Some(why.as_str()) {
            self.log.append(
                now,
                None,
                EventBody::DirectiveState {
                    kind: "platform".into(),
                    valid: false,
                    version: None,
                    reason: why.clone(),
                },
            )?;
        }
        self.engine = None;
        self.platform = None;
        self.owner = None;
        self.directive_key = None;
        self.standstill = Some(why);
        Ok(false)
    }

    /// Info: (20261219 - Luphia) 帳戶登錄上這個 drone 目前的主人（RPC 的主人角色依它決定；改派後立即換人）。
    pub fn current_owner(&self) -> Option<String> {
        self.chain.account(&self.cfg.drone_id).and_then(|a| a.owner)
    }

    // Info: (20261219 - Luphia) ---------- 心跳 ----------

    /// Info: (20261219 - Luphia) 心跳：停擺時只重新讀取指令（心跳停止）；每 `anchor_every` 次把日誌雜湊錨定到鏈上。
    pub fn heartbeat(&mut self, now: u64) -> Result<(), KernelError> {
        self.refresh_directives(now)?;
        if self.standstill.is_some() || self.paused {
            return Ok(());
        }
        self.log.append(now, None, EventBody::Heartbeat)?;
        self.heartbeats += 1;
        self.check_survival(now)?;
        self.take_jury_cases(now)?;
        self.commission_heartbeat(now)?;
        self.hire_heartbeat(now)?;
        // Info: (20261219 - Luphia) 錨定排隊（PLAN §10.5「斷網時」）：送不出去就留到下一次心跳重送，不讓心跳失敗
        if self.anchor_pending || self.heartbeats % self.cfg.anchor_every.max(1) == 0 {
            let head = self.log.head();
            let events = self.log.len() as u64;
            let sent = self.chain.submit(
                Tx {
                    from: self.cfg.drone_id.clone(),
                    idem_key: head,
                    kind: TxKind::Anchor { head, events },
                },
                now,
            );
            match sent {
                Ok(r) if r.ok => {
                    self.anchor_pending = false;
                    self.log.append(
                        now,
                        None,
                        EventBody::Anchor {
                            head,
                            events,
                            block: r.block,
                        },
                    )?;
                }
                // Info: (20261219 - Luphia) 鏈拒絕（例如帳戶尚未登記）：不重送，等下一個週期
                Ok(_) => self.anchor_pending = false,
                Err(_) => self.anchor_pending = true,
            }
        }
        Ok(())
    }

    // Info: (20261219 - Luphia) ---------- 任務 ----------

    pub fn create_task(
        &mut self,
        now: u64,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<MicroNanite>,
    ) -> Result<String, KernelError> {
        self.create_task_with_priority(now, request, from, max_steps, budget, Priority::Normal)
    }

    /// Info: (20261219 - Luphia) 主人交辦時可以標優先級（低／中／高），Kernel 以它換算任務價值（`KernelConfig::task_values`）。
    pub fn create_task_with_priority(
        &mut self,
        now: u64,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<MicroNanite>,
        priority: Priority,
    ) -> Result<String, KernelError> {
        if let Some(why) = &self.standstill {
            return Err(KernelError::Standstill(why.clone()));
        }
        if request.trim().is_empty() {
            return Err(KernelError::Invalid("empty request".into()));
        }
        let n = self
            .log
            .events()
            .iter()
            .filter(|e| matches!(e.body, EventBody::TaskStart { .. }))
            .count()
            + 1;
        let id = format!(
            "t{n}-{}",
            &sha256(format!("{now}{request}{n}").as_bytes()).to_hex()[..6]
        );
        self.start_task(now, &id, request, from, max_steps, budget, priority)?;
        Ok(id)
    }

    /// Info: (20261219 - Luphia) 記下 `TaskStart`、選 playbook、建工作目錄。
    #[allow(clippy::too_many_arguments)]
    fn start_task(
        &mut self,
        now: u64,
        id: &str,
        request: &str,
        from: &str,
        max_steps: Option<u32>,
        budget: Option<MicroNanite>,
        priority: Priority,
    ) -> Result<(), KernelError> {
        let id = id.to_owned();
        let request_hash = self.blobs.put(request.as_bytes())?;
        self.log.append(
            now,
            Some(&id),
            EventBody::TaskStart {
                request_hash,
                max_steps: max_steps.unwrap_or(self.cfg.default_max_steps),
                budget: budget.unwrap_or(self.cfg.default_budget),
                from: from.to_owned(),
                priority,
            },
        )?;
        // Info: (20261219 - Luphia) 子任務與睡眠任務不套 playbook，也不帶經驗
        if !from.starts_with(DELEGATE_FROM) {
            let mut scope = "general".to_owned();
            if let Some((pid, text)) = self.select_playbook(request) {
                let content = self.blobs.put(text.as_bytes())?;
                scope = pid.clone();
                self.log
                    .append(now, Some(&id), EventBody::Playbook { id: pid, content })?;
            }
            self.attach_experience(now, &id, &scope)?;
        }
        std::fs::create_dir_all(self.workdir(&id))?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 依請求以規則選 playbook（PLAN §6.3）：`mind/playbooks/*.md` 中關鍵詞命中最多者；沒有就走通用流程。
    fn select_playbook(&self, request: &str) -> Option<(String, String)> {
        let dir = self.cfg.genome_dir.join("mind/playbooks");
        let mut found: Vec<(borg_mind::Playbook, String)> = std::fs::read_dir(&dir)
            .ok()?
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
            .filter_map(|e| {
                let t = std::fs::read_to_string(e.path()).ok()?;
                Some((borg_mind::Playbook::parse(&t).ok()?, t))
            })
            .collect();
        found.sort_by(|a, b| a.0.id.cmp(&b.0.id));
        let books: Vec<borg_mind::Playbook> = found.iter().map(|(p, _)| p.clone()).collect();
        let chosen = borg_mind::playbook::select(&books, request)?;
        found
            .into_iter()
            .find(|(p, _)| p.id == chosen.id)
            .map(|(p, t)| (p.id, t))
    }

    /// Info: (20261219 - Luphia) 任務的工作目錄；子任務（`<父任務>.d<n>`）和父任務共用。
    pub fn workdir(&self, id: &str) -> PathBuf {
        let base = id.split(DELEGATE_ID).next().unwrap_or(id);
        self.cfg.work_root.join(base)
    }

    pub fn task(&self, id: &str) -> Result<TaskState, KernelError> {
        Ok(TaskState::load(&self.log, &self.blobs, id)?)
    }

    pub fn view(&self, id: &str) -> Result<TaskView, KernelError> {
        let s = self.task(id)?;
        let last = s.steps.last();
        Ok(TaskView {
            id: s.id.clone(),
            request: s.request.clone(),
            from: s.from.clone(),
            steps: s.steps.len(),
            max_steps: s.max_steps,
            spent: s.spent,
            budget: s.budget,
            outcome: s.outcome,
            last_action: last.and_then(|r| r.action.clone()),
            last_observation: last
                .and_then(|r| r.observation.as_deref().map(|o| truncate(o, 2000))),
            signals: s.signals.clone(),
        })
    }

    /// Info: (20261219 - Luphia) 尚未結束的任務；值勤（含陪審，有期限）排在前面，其餘依開始的順序。
    pub fn active_tasks(&self) -> Vec<String> {
        let mut started: Vec<(String, bool)> = Vec::new();
        let mut ended = std::collections::HashSet::new();
        for e in self.log.events() {
            match (&e.body, &e.task) {
                (EventBody::TaskStart { from, .. }, Some(t)) => {
                    started.push((t.clone(), from.starts_with("duty:")))
                }
                (EventBody::TaskEnd { .. }, Some(t)) => {
                    ended.insert(t.clone());
                }
                _ => {}
            }
        }
        started.retain(|(t, _)| !ended.contains(t));
        started.sort_by_key(|(_, duty)| !duty);
        started.into_iter().map(|(t, _)| t).collect()
    }

    pub fn steer(&mut self, now: u64, id: &str, text: &str) -> Result<(), KernelError> {
        let s = self.task(id)?;
        match s.outcome {
            Some(TaskOutcome::DirectiveStopped) => {
                return Err(KernelError::Invalid(
                    "task was stopped by the directive; create a new task instead".into(),
                ))
            }
            Some(o) => return Err(KernelError::Invalid(format!("task already ended: {o:?}"))),
            None => {}
        }
        let content = self.blobs.put(text.as_bytes())?;
        self.log
            .append(now, Some(id), EventBody::Steer { content })?;
        Ok(())
    }

    pub fn cancel_token(&mut self, id: &str) -> CancelToken {
        let mut m = self.cancels.lock().unwrap_or_else(|e| e.into_inner());
        m.entry(id.to_owned()).or_default().clone()
    }

    pub fn cancel(&mut self, now: u64, id: &str) -> Result<(), KernelError> {
        self.cancel_token(id).cancel();
        let s = self.task(id)?;
        if s.outcome.is_none() {
            self.end(now, id, TaskOutcome::Cancelled)?;
        }
        Ok(())
    }

    fn end(&mut self, now: u64, id: &str, outcome: TaskOutcome) -> Result<StepResult, KernelError> {
        self.log
            .append(now, Some(id), EventBody::TaskEnd { outcome })?;
        self.finish_experience(now, id, outcome)?;
        self.finish_drive(now, id, outcome)?;
        self.post_stages(now, id, outcome)?;
        self.write_decision_log(now, id)?;
        self.cancels
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        Ok(StepResult::Finished(outcome))
    }

    fn prefix_sections(&self) -> Vec<InputSection> {
        let read = |rel: &str, fallback: &str| {
            std::fs::read_to_string(self.cfg.genome_dir.join(rel))
                .unwrap_or_else(|_| fallback.to_owned())
        };
        let directive = self
            .platform
            .as_ref()
            .map(|(v, d)| format!("平台指令 v{v}：\n{}", directive_text(d)))
            .unwrap_or_default();
        let mut v = vec![
            InputSection {
                name: "directive".into(),
                private: false,
                text: directive,
            },
            InputSection {
                name: "creed".into(),
                private: false,
                text: read("mind/creed.md", "（沒有個體準則）"),
            },
            InputSection {
                name: "playbook".into(),
                private: false,
                text: read("mind/playbooks/failure-handling.md", "（沒有失敗處理劇本）"),
            },
            InputSection {
                name: "format".into(),
                private: false,
                text: if self.cfg.acceptance_checks {
                    format!("{FORMAT}\n{REVISE_FORMAT}")
                } else {
                    FORMAT.into()
                },
            },
            InputSection {
                name: "environment".into(),
                private: false,
                text: environment_text(),
            },
        ];
        if self.cfg.tool_bin.is_some() {
            v.push(InputSection {
                name: "tools".into(),
                private: false,
                text: tools_text(&self.cfg.genome_dir, &self.cfg.context),
            });
        }
        v
    }

    /// Info: (20261219 - Luphia)
    /// 呼叫已安裝工具的執行只能連那些工具宣告的網域（PLAN §4.1，預設不能連網）。
    /// 指令中出現 `tool <名稱>` 就算呼叫；沒有呼叫工具時回傳 None（照執行器的設定）。
    fn tool_egress(&self, argv: &[String], shell: Option<&str>) -> Option<Vec<String>> {
        self.cfg.tool_bin.as_ref()?;
        let words: Vec<String> = match shell {
            Some(s) => s
                .split(|c: char| c.is_whitespace() || "|&;()`$<>".contains(c))
                .filter(|w| !w.is_empty())
                .map(|w| w.trim_matches(['\'', '"']).to_owned())
                .collect(),
            None => argv.to_vec(),
        };
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
        let mut domains: Vec<String> = Vec::new();
        let mut any = false;
        for w in words.windows(2) {
            let cmd = w[0].rsplit('/').next().unwrap_or(&w[0]);
            if cmd != "tool" {
                continue;
            }
            if let Ok(m) = tools.meta(&w[1]) {
                any = true;
                for d in m.network {
                    if !domains.contains(&d) {
                        domains.push(d);
                    }
                }
            }
        }
        any.then_some(domains)
    }

    /// Info: (20261219 - Luphia) 執行指令的環境：工具指令在 PATH 上，並知道基因組在哪裡。
    fn tool_env(&self, env: &mut Vec<(String, String)>) {
        let Some(bin) = &self.cfg.tool_bin else {
            return;
        };
        let path = env
            .iter()
            .find(|(k, _)| k == "PATH")
            .map(|(_, v)| v.clone())
            .unwrap_or_else(|| "/usr/local/bin:/usr/bin:/bin".into());
        env.retain(|(k, _)| k != "PATH" && k != "BORG_GENOME" && k != "BORG_TOOL_KERNEL");
        // Info: (20261219 - Luphia) 指令在任務工作目錄執行：一律給絕對路徑
        let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
        env.push(("PATH".into(), format!("{}:{path}", abs(bin).display())));
        env.push((
            "BORG_GENOME".into(),
            abs(&self.cfg.genome_dir).display().to_string(),
        ));
        // Info: (20261219 - Luphia) `tool save`／`rollback` 只能由 Kernel 代為執行（見 tool_admin）
        env.push(("BORG_TOOL_KERNEL".into(), "1".into()));
    }

    /// Info: (20261219 - Luphia) 壓縮清掉了用過工具的步驟時，重新附上那些工具的說明（PLAN §6.1）。
    fn recent_tools_text(&self, state: &TaskState) -> Option<String> {
        self.cfg.tool_bin.as_ref()?;
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
        let lines: Vec<String> = state
            .compressed_tools(&self.cfg.context)
            .into_iter()
            .filter_map(|t| tools.meta(&t).ok())
            .map(|m| {
                format!(
                    "- {}：{}（參數：{}）",
                    m.name,
                    borg_mind::context::one_line(&m.purpose, self.cfg.context.purpose_chars),
                    m.params
                )
            })
            .collect();
        (!lines.is_empty())
            .then(|| format!("最近用過的工具（較早的步驟已壓縮）：\n{}", lines.join("\n")))
    }

    fn owner_text(&self) -> Option<String> {
        self.owner
            .as_ref()
            .map(|(v, d)| format!("主人指令 v{v}：\n{}", directive_text(d)))
    }

    fn observe(&mut self, now: u64, id: &str, n: u32, text: &str) -> Result<(), KernelError> {
        let content = self.blobs.put(text.as_bytes())?;
        self.log
            .append(now, Some(id), EventBody::Observation { step: n, content })?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 執行任務的一步。
    pub fn step(&mut self, now: u64, id: &str) -> Result<StepResult, KernelError> {
        // Info: (20261219 - Luphia) 雇主交辦的任務：推論費從雇用通道（雇主的推論預算）付（CHAIN.md §4.12 v0.45）
        self.pool.hire_mode = self
            .task(id)
            .is_ok_and(|s| borg_mind::hire::is_employer(&s.from));
        let r = self.step_inner(now, id);
        self.pool.hire_mode = false;
        r
    }

    fn step_inner(&mut self, now: u64, id: &str) -> Result<StepResult, KernelError> {
        // Info: (20261219 - Luphia) 每一步前確認指令仍是鏈上最新的有效版本：新版本在區塊確認後的下一個動作就生效（PLAN §10.5）
        self.refresh_directives(now)?;
        if let Some(why) = &self.standstill {
            return Err(KernelError::Standstill(why.clone()));
        }
        if self.paused {
            return Ok(StepResult::Waiting("paused".into()));
        }
        let mut state = self.task(id)?;
        if let Some(o) = state.outcome {
            return Ok(StepResult::Finished(o));
        }
        // Info: (20261219 - Luphia) 紅色警戒搶占（PLAN §5.3）：主人、雇主交辦的任務暫停，保存進度，恢復後接著做
        if self.survival_preempts(&state.from) {
            let why = "因生存暫停（紅色警戒）：先做最快能保命的事，恢復到黃或綠色後接著做";
            let noted = self.log.events().iter().rev().take(50).any(|e| {
                e.task.as_deref() == Some(id)
                    && matches!(&e.body, EventBody::Failure { reason, .. } if reason == why)
            });
            if !noted {
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Failure {
                        step: state.steps.len() as u32,
                        reason: why.into(),
                    },
                )?;
            }
            return Ok(StepResult::Waiting(why.into()));
        }
        // Info: (20261219 - Luphia) 別的 Borg 交辦的任務：先記下對象摘要（PLAN §6.5；陪審任務不放）
        if state.from.starts_with(peers::PEER_FROM) && !state.stages.contains_key(peers::PEER_STAGE)
        {
            self.note_peer(now, id, &state.from)?;
            state = self.task(id)?;
        }
        // Info: (20261219 - Luphia) 認知循環的前幾個階段（PLAN §6）：第一個行動之前做一次
        if self.stages_apply(&state) && !state.stages.contains_key(borg_mind::stages::PLAN) {
            if let Some(r) = self.pre_stages(now, id, &state)? {
                return Ok(r);
            }
            state = self.task(id)?;
        }
        if state.steps_exhausted() {
            // Info: (20261219 - Luphia) 步數用盡也留下交接包，讓主人或下一個任務接手
            let h = state.handoff("步數用盡", &[], &[]);
            let _ = std::fs::write(self.workdir(id).join(task::HANDOFF_FILE), h);
            return self.end(now, id, TaskOutcome::StepsExhausted);
        }
        if state.budget > 0 && state.spent >= state.budget {
            return self.end(now, id, TaskOutcome::BudgetExhausted);
        }
        let n = state.next_step();

        // Info: (20261219 - Luphia) 1. 組輸入、遮蔽、寫進日誌並驗證可重建
        let mut prefix = self.prefix_sections();
        if let Some(p) = &state.playbook {
            // Info: (20261219 - Luphia) 選定的 playbook 每一步相同，放在固定開頭（前綴快取仍有效）
            prefix.push(InputSection {
                name: "plan".into(),
                private: false,
                text: p.todo(),
            });
        }
        if let Some(k) = self.knowledge_for(&state.request) {
            // Info: (20261219 - Luphia) 任務相關的知識（PLAN §4.3）：放在固定開頭的最後，同一個任務每一步相同，前綴快取仍有效
            prefix.push(InputSection {
                name: "knowledge".into(),
                private: true,
                text: k,
            });
        }
        if let Some(plan) = state
            .stages
            .get(borg_mind::stages::PLAN)
            .filter(|p| !p.is_empty())
        {
            // Info: (20261219 - Luphia) 目標、驗收清單與選定的做法：任務內每一步相同
            prefix.push(InputSection {
                name: "goal".into(),
                private: true,
                text: plan.clone(),
            });
        }
        if let Some(r) = state.acceptance().filter(|_| self.cfg.acceptance_checks) {
            // Info: (20261219 - Luphia) Kernel 保管的驗收清單（PLAN §6.1「驗收檢查」）：只在修改或宣告完成之後改變
            prefix.push(InputSection {
                name: "acceptance".into(),
                private: true,
                text: r.render(),
            });
        }
        if let Some((_, text)) = &state.experience {
            // Info: (20261219 - Luphia) 過去的經驗（PLAN §9）：任務開始時選定，每一步相同；標明「參考」與狀態
            prefix.push(InputSection {
                name: "experience".into(),
                private: true,
                text: text.clone(),
            });
        }
        // Info: (20261219 - Luphia) 同一個大輸出讓壓縮連續失敗 3 次：停止任務並回報（PLAN §6.1「上下文預算」）
        if state.compression_failures(&self.cfg.context)
            >= borg_mind::context::MAX_COMPRESSION_FAILURES
        {
            let h = state.handoff(COMPRESSION_FAILED, &[], &[]);
            let _ = std::fs::write(self.workdir(id).join(task::HANDOFF_FILE), h);
            self.log.append(
                now,
                Some(id),
                EventBody::Failure {
                    step: n,
                    reason: COMPRESSION_FAILED.into(),
                },
            )?;
            return self.end(now, id, TaskOutcome::Abandoned);
        }
        let recent = self.recent_tools_text(&state);
        let alert = survival::header_from(self.log.events());
        let input = state.build_input(
            &self.cfg.model,
            &prefix,
            self.owner_text().as_deref(),
            &self.cfg.context,
            recent.as_deref(),
            alert.as_deref(),
        );
        let input = redact(&self.pool, &input);
        let h = record_request(&mut self.log, &mut self.blobs, now, id, &input, None)?;

        // Info: (20261219 - Luphia) 2. Locutus
        let req = LlmRequest {
            model: self.cfg.model.clone(),
            prompt: to_prompt(&input),
            max_tokens: self.cfg.max_tokens,
            schema: Some(action_schema()),
            idem_key: h,
            images: vec![],
        };
        let has_private = self.pool_has_private();
        let route = RouteInput {
            has_private_data: true,
            private_locutus_available: has_private,
            owner_forbids_public: self.cfg.owner_forbids_public,
            public_reachable: true,
        };
        let c = match self.pool.complete(&req, route, Purpose::Step, &[], now) {
            Ok(c) => c,
            Err(e) => {
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Failure {
                        step: n,
                        reason: format!("inference: {e}"),
                    },
                )?;
                // Info: (20261219 - Luphia) 失敗時立刻重試，輸入多一行「縮短回覆」的提示（回覆太長被截斷是最常見的原因）；
                // Info: (20261219 - Luphia) 連續 3 次才等待 Locutus（2026-11-08 長任務：逐項核對之後的長回覆常連續 502 兩次）。
                // Info: (20261219 - Luphia) 提示由日誌推導，重播時輸入相同。
                if state.inference_failures < task::INFERENCE_RETRIES {
                    return Ok(StepResult::Continue);
                }
                return Ok(StepResult::Waiting(e.to_string()));
            }
        };
        record_reply(
            &mut self.log,
            &mut self.blobs,
            now,
            id,
            h,
            &c.text,
            Some(&c.locutus),
        )?;
        self.log.append(
            now,
            Some(id),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        )?;
        if let Some(x) = &c.crosscheck {
            self.log.append(
                now,
                Some(id),
                EventBody::Infer {
                    locutus: x.other.clone(),
                    tokens_in: x.billed.tokens_in,
                    tokens_cached: x.billed.tokens_cached,
                    tokens_out: x.billed.tokens_out,
                    cost: x.cost,
                },
            )?;
            self.log.append(
                now,
                Some(id),
                EventBody::CrossCheck {
                    input_hash: h,
                    locutus: c.locutus.clone(),
                    other: x.other.clone(),
                    agreed: x.agreed,
                },
            )?;
        }
        self.log.append(now, Some(id), EventBody::Step { n })?;

        // Info: (20261219 - Luphia) 3. 解析並執行行動
        // Info: (20261219 - Luphia) 附在動作上的子目標回報（PLAN §6.3）：done 先處理（才算得進「步驟都交代了」），其他動作成功之後才處理
        let attached = borg_mind::attached_subgoal(&c.text).filter(|_| state.playbook.is_some());
        let mut closed_now = None;
        let mut pre_note = None;
        if let (Ok(ModelAction::Done { .. }), Some((step, st, note))) =
            (ModelAction::parse(&c.text), attached.as_ref())
        {
            let wd = self.workdir(id);
            let (r, _, _) = self.subgoal(id, &wd, &state, *step, *st, note)?;
            if !r.starts_with(ERROR_PREFIX) {
                closed_now = Some(*step);
            }
            pre_note = Some(r);
        }
        if let Ok(a) = ModelAction::parse(&c.text) {
            if !a.is_read_only() {
                self.checkpoint(now, id, n)?;
            }
        }
        let (mut obs, outcome, waiting) = match ModelAction::parse(&c.text) {
            Err(e) => (format!("{ERROR_PREFIX}行動格式不正確：{e}"), None, None),
            Ok(a) => self.dispatch(now, id, n, &state, a, &c.locutus, closed_now)?,
        };
        let sub = match (pre_note, attached) {
            (Some(r), _) => Some(r),
            (None, Some((step, st, note))) if !obs.starts_with(ERROR_PREFIX) => {
                let wd = self.workdir(id);
                Some(self.subgoal(id, &wd, &state, step, st, &note)?.0)
            }
            _ => None,
        };
        if let Some(r) = sub {
            match r.strip_prefix(ERROR_PREFIX) {
                Some(e) => obs.push_str(&format!("\n（子目標沒有記錄：{e}）")),
                None if !obs.starts_with(ERROR_PREFIX) => obs.push_str(&format!("\n{r}")),
                None => {}
            }
        }
        // Info: (20261219 - Luphia) 臺灣用語檢查（PLAN §3.5）：寫進檔案的中文若有中國大陸用語，附上臺灣用法的提醒
        if let Ok(ModelAction::Write { content, .. }) = ModelAction::parse(&c.text) {
            if !obs.starts_with(ERROR_PREFIX) {
                if let Some(h) = borg_memory::tw::hint(&content) {
                    obs.push_str(&format!("\n{h}"));
                }
            }
        }
        // Info: (20261219 - Luphia) 觸發（PLAN §4.3）：輸出符合某頁的 triggers（例如錯誤碼）時，把那一頁指給模型；同一個任務每頁只提一次
        if outcome.is_none() {
            if let Some(ix) = self.memory_index() {
                let seen: Vec<&str> = state
                    .steps
                    .iter()
                    .filter_map(|s| s.observation.as_deref())
                    .collect();
                let pages: Vec<String> = ix
                    .triggered(&obs)
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|h| {
                        !seen
                            .iter()
                            .any(|o| o.contains(&format!("{RELATED_PAGE}{}", h.path)))
                    })
                    .map(|h| {
                        format!(
                            "{RELATED_PAGE}{}「{}」（符合 {}）",
                            h.path, h.title, h.snippet
                        )
                    })
                    .collect();
                if !pages.is_empty() {
                    obs.push_str(&format!(
                        "\n\n{}\n可以用 recall 或讀出那一頁來參考。",
                        pages.join("\n")
                    ));
                }
            }
        }
        self.observe(now, id, n, &obs)?;

        // Info: (20261219 - Luphia) 4. 規則自檢
        let after = self.task(id)?;
        for s in self.signals(&after) {
            self.log.append(
                now,
                Some(id),
                EventBody::SelfCheck {
                    signal: s,
                    decision: None,
                },
            )?;
        }
        if let Some(o) = outcome {
            return self.end(now, id, o);
        }
        // Info: (20261219 - Luphia) 5. 進度評估（付費，只在需要時，PLAN §6.1）：規則監控觸發時（距上次評估至少 3 步）
        if self.cfg.assess_progress && waiting.is_none() {
            let after = self.task(id)?;
            let since = after
                .assessment
                .as_ref()
                .map_or(u32::MAX, |(k, _)| n.saturating_sub(*k));
            // Info: (20261219 - Luphia) 只在規則監控觸發時評估（主人決定，2026-11-07：完成子目標時也評估，成本約 2.6 倍）
            if !after.signals.is_empty() && since >= 3 {
                self.assess(now, id, n, &after)?;
            }
        }
        Ok(waiting.map_or(StepResult::Continue, StepResult::Waiting))
    }

    /// Info: (20261219 - Luphia) 進度評估之後由 Kernel 比較繼續、轉向、放棄的價值（PLAN §6.1），把結論寫進日誌；下一步的狀態行會帶著它。
    fn assess(&mut self, now: u64, id: &str, n: u32, state: &TaskState) -> Result<(), KernelError> {
        let route = RouteInput {
            has_private_data: true,
            private_locutus_available: self.pool_has_private(),
            owner_forbids_public: self.cfg.owner_forbids_public,
            public_reachable: true,
        };
        let plan = match &state.playbook {
            Some(p) => {
                let done = state.subgoals();
                p.steps
                    .iter()
                    .map(|s| {
                        let st = match done.get(&s.n) {
                            Some(borg_mind::SubgoalStatus::Done) => "完成",
                            Some(borg_mind::SubgoalStatus::Skip) => "略過",
                            None => "未完成",
                        };
                        format!("{}. {}（{st}）", s.n, s.title)
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            }
            None => "（沒有 playbook）".into(),
        };
        let Some(a) = providers::assess(
            &mut self.pool,
            &mut self.log,
            &mut self.blobs,
            id,
            now,
            &self.cfg.model,
            self.cfg.max_tokens,
            route,
            &state.request,
            &plan,
            &state.review_context(),
        )?
        else {
            return Ok(());
        };
        // Info: (20261219 - Luphia) 有義務做完的任務（主人、雇主、陪審值勤）不因 EV 放棄；價值照主人任務的設定
        let owner_task = borg_mind::stages::obligated(&state.from);
        let value = if !owner_task && state.budget > 0 {
            state.budget
        } else {
            self.cfg.task_values[match state.priority {
                Priority::Low => 0,
                Priority::Normal => 1,
                Priority::High => 2,
            }]
        } as f64;
        let acting = state.acting_steps().max(1) as f64;
        let per_step = state.spent as f64 / acting;
        let remaining_cost = per_step * f64::from(a.remaining_steps);
        let d = borg_mind::decide(
            &borg_mind::DecisionInput {
                value,
                p_continue: a.p_continue,
                remaining_cost,
                p_pivot: a.p_pivot,
                // Info: (20261219 - Luphia) 轉向要重新規劃：另加 3 步的花費
                pivot_cost: remaining_cost + 3.0 * per_step,
                help_ev: None,
                abandon_cost: 0.0,
                handoff_value: 0.0,
                must_abandon: a.must_abandon,
                has_viable_next_step: a.viable_next,
                owner_task,
            },
            &self.calibration(),
        );
        // Info: (20261219 - Luphia) 最早的錯誤（PLAN §9.7.1 第 7 步）：記成歸因；要轉向而且能回到那一步之前時，從那裡重跑
        if let Some((k, layer, why)) = &a.earliest_error {
            self.log.append(
                now,
                Some(id),
                EventBody::Attribution {
                    layer: layer.clone(),
                    earliest_step: Some(*k),
                },
            )?;
            if d.choice == borg_mind::Choice::Pivot && *k <= n {
                if let Some(text) = self.rewind(now, id, state, *k, why)? {
                    let report = self.blobs.put(text.as_bytes())?;
                    self.log.append(
                        now,
                        Some(id),
                        EventBody::Assessment {
                            step: n,
                            report,
                            p_continue: a.p_continue,
                            choice: "rewind".into(),
                        },
                    )?;
                    return Ok(());
                }
            }
        }
        let pct = |p: f64| (p * 100.0).round() as u32;
        let advice = if a.advice.is_empty() {
            String::new()
        } else {
            format!("建議：{}。", a.advice.trim_end_matches('。'))
        };
        let obstacle = if a.obstacle.is_empty() || a.obstacle == "無" {
            String::new()
        } else {
            format!("主要障礙：{}。", a.obstacle.trim_end_matches('。'))
        };
        let text = match d.choice {
            borg_mind::Choice::Continue => format!(
                "照目前的方法完成的機率約 {}%，Kernel 的判斷：繼續。{obstacle}{advice}",
                pct(a.p_continue)
            ),
            borg_mind::Choice::Pivot => format!(
                "照目前的方法約 {}%、換方法約 {}%，Kernel 的判斷：換方法。{obstacle}請先以 pivot 整理已確認的事實與走不通的路，再換方法。",
                pct(a.p_continue),
                pct(a.p_pivot)
            ),
            borg_mind::Choice::Help => format!("Kernel 的判斷：先求助（recall 查知識）。{obstacle}{advice}"),
            borg_mind::Choice::Abandon | borg_mind::Choice::AskOwnerToAbandon => format!(
                "符合必須放棄的條件，而且沒有明顯可行的下一步，Kernel 的判斷：判斷無法完成。{obstacle}請以 abandon 說明理由、試過的方法與建議的下一步{}。",
                if owner_task { "，交接包會交還主人" } else { "" }
            ),
        };
        let report = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            Some(id),
            EventBody::Assessment {
                step: n,
                report,
                p_continue: a.p_continue,
                choice: serde_json::to_value(d.choice)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// 工作目錄在第 `n` 步之前的檢查點：每個檔案存成 blob（內容定址，沒變的檔案不重複存），
    /// 清單與前一個檢查點不同時才記。太大的工作目錄不記（那個任務就不能重跑）。
    fn checkpoint(&mut self, now: u64, id: &str, n: u32) -> Result<(), KernelError> {
        let root = self.workdir(id);
        let mut files = Vec::new();
        let mut stack = vec![root.clone()];
        let mut total = 0u64;
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let Ok(ty) = e.file_type() else { continue };
                if ty.is_dir() {
                    stack.push(e.path());
                } else if ty.is_file() {
                    total += e.metadata().map(|m| m.len()).unwrap_or(0);
                    files.push(e.path());
                }
                if total > task::CHECKPOINT_MAX_BYTES || files.len() > task::CHECKPOINT_MAX_FILES {
                    return Ok(());
                }
            }
        }
        files.sort();
        let mut manifest = serde_json::Map::new();
        for f in files {
            let rel = f.strip_prefix(&root).unwrap_or(&f).display().to_string();
            let h = self.blobs.put(&std::fs::read(&f)?)?;
            manifest.insert(rel, serde_json::Value::String(h.to_hex()));
        }
        let m = self
            .blobs
            .put(serde_json::Value::Object(manifest).to_string().as_bytes())?;
        let last = self.log.events().iter().rev().find_map(|e| match &e.body {
            EventBody::Checkpoint { manifest, .. } if e.task.as_deref() == Some(id) => {
                Some(*manifest)
            }
            _ => None,
        });
        if last != Some(m) {
            self.log.append(
                now,
                Some(id),
                EventBody::Checkpoint {
                    step: n,
                    manifest: m,
                },
            )?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// 回到第 `k` 步之前的檢查點重跑（PLAN §6.1）。不能重跑時回傳 None：已經重跑太多次、
    /// 沒有檢查點，或那一步之後有跨越邊界的動作（送出去的收不回來）。
    fn rewind(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        k: u32,
        why: &str,
    ) -> Result<Option<String>, KernelError> {
        if state.rewinds.len() >= task::MAX_REWINDS {
            return Ok(None);
        }
        let mine: Vec<&borg_events::Event> = self
            .log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(id))
            .collect();
        let Some(start) = mine
            .iter()
            .position(|e| matches!(e.body, EventBody::Step { n } if n == k))
        else {
            return Ok(None);
        };
        if mine[start..]
            .iter()
            .any(|e| matches!(e.body, EventBody::Intent { .. }))
        {
            return Ok(None);
        }
        // Info: (20261219 - Luphia) 第 k 步之前最後一個檢查點（第 k 步自己的檢查點記在 Step{k} 之後、動作之前）
        let cp = mine.iter().rev().find_map(|e| match &e.body {
            EventBody::Checkpoint { step, manifest } if *step <= k => Some(*manifest),
            _ => None,
        });
        let Some(cp) = cp else { return Ok(None) };
        let m: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&self.blobs.get(&cp)?).unwrap_or_default();
        let root = self.workdir(id);
        // Info: (20261219 - Luphia) 還原：刪掉檢查點之後新增的檔案，寫回檢查點的內容
        let mut stack = vec![root.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                // Info: (20261219 - Luphia) 不跟隨符號連結：連結指向工作目錄外時，只處理連結本身
                let Ok(ty) = e.file_type() else { continue };
                if ty.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p.strip_prefix(&root).unwrap_or(&p).display().to_string();
                    if !m.contains_key(&rel) {
                        std::fs::remove_file(&p)?;
                    }
                }
            }
        }
        for (rel, h) in &m {
            let Some(h) = h.as_str().and_then(Hash32::from_hex) else {
                continue;
            };
            let p = root.join(rel);
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&p, self.blobs.get(&h)?)?;
        }
        let reason = if why.is_empty() {
            "最早的錯誤在這一步".to_owned()
        } else {
            why.to_owned()
        };
        self.log.append(
            now,
            Some(id),
            EventBody::Rewind {
                to_step: k,
                reason: reason.clone(),
            },
        )?;
        Ok(Some(format!(
            "Kernel 的判斷：最早的錯誤在第 {k} 步（{reason}），已把工作目錄還原到那一步之前，從那裡重跑；請換一個做法，不要重複那一步的錯誤。"
        )))
    }

    /// Info: (20261219 - Luphia) 校準紀錄（PLAN §6.1）：每個已結束任務的第一次進度評估，對照它是否成功。
    fn calibration(&self) -> borg_mind::Calibration {
        let mut first: std::collections::HashMap<&str, f64> = std::collections::HashMap::new();
        let mut cal = borg_mind::Calibration::default();
        for e in self.log.events() {
            let Some(t) = e.task.as_deref() else { continue };
            match &e.body {
                EventBody::Assessment { p_continue, .. } => {
                    first.entry(t).or_insert(*p_continue);
                }
                EventBody::TaskEnd { outcome } => {
                    if let Some(p) = first.get(t) {
                        cal.record(*p, *outcome == TaskOutcome::Success);
                    }
                }
                _ => {}
            }
        }
        cal
    }

    /// Info: (20261219 - Luphia) 和任務相關的知識頁（最多 3 頁，每頁最多約 1,200 字）；沒有就是 None。
    fn knowledge_for(&self, request: &str) -> Option<String> {
        let pages = self.memory_index()?.relevant(request, 3).ok()?;
        if pages.is_empty() {
            return None;
        }
        let mut out = String::from("可能和這個任務相關的知識（基因組 knowledge/ 與 memory/，依任務內容找出；不相關就忽略，需要時以 recall 找更多）：\n");
        for p in pages {
            let body: String = p.body.chars().take(1200).collect();
            out.push_str(&format!(
                "\n## {}（{}）\n{}\n",
                p.title,
                p.path,
                body.trim()
            ));
        }
        Some(out)
    }

    /// Info: (20261219 - Luphia) memory/ 與 knowledge/ 的索引（`state/memory.db`，依檔案增量更新；壞了就重建）。
    fn memory_index(&self) -> Option<borg_memory::Index> {
        let db = self.cfg.state_dir.join("memory.db");
        let open = || {
            let ix = borg_memory::Index::open(&db, &self.cfg.genome_dir).ok()?;
            Some(match &self.cfg.embed {
                Some((url, model)) => {
                    ix.with_embedder(Box::new(borg_memory::embed::Http::new(url, model)))
                }
                None => ix,
            })
        };
        let mut ix = open()?;
        if ix.sync().is_err() {
            // Info: (20261219 - Luphia) embedding 端點連不上時退回全文檢索；索引本身壞了就重建
            let _ = std::fs::remove_file(&db);
            ix = borg_memory::Index::open(&db, &self.cfg.genome_dir).ok()?;
            ix.sync().ok()?;
        }
        Some(ix)
    }

    fn pool_has_private(&self) -> bool {
        // Info: (20261219 - Luphia) 開發模式下以 Locutus 的 id 前綴判斷是否有私有 Locutus
        self.pool.ids().iter().any(|i| i.starts_with("private"))
    }

    fn signals(&self, s: &TaskState) -> Vec<String> {
        let mut cfg = MonitorConfig::default();
        if let Some(p) = &s.playbook {
            cfg.stall_steps = p.stall_steps.unwrap_or(cfg.stall_steps);
            cfg.volatile = p.volatile;
        }
        let total = s.playbook.as_ref().map_or(1, |p| p.steps.len() as u32);
        let mut m = Monitor::new(cfg, total);
        let mut counted = std::collections::HashSet::new();
        let mut last = Vec::new();
        // Info: (20261219 - Luphia) M1 還沒有 playbook 的子目標：暫以「成功、且結果是第一次出現的行動」當作進展
        // Info: (20261219 - Luphia) （寫入新內容、讀到新的輸出）。重複同一個動作得到同樣結果不算；think 不是行動，略過。
        let mut seen = std::collections::HashSet::new();
        for r in s.visible().filter(|r| !r.is_think()) {
            if s.playbook.is_some() {
                // Info: (20261219 - Luphia) 有 playbook 時，進展就是完成新的步驟（子目標）；subgoal 回報本身不是動作
                if let Some((n, _)) = r.subgoal() {
                    if counted.insert(n) {
                        let obs = StepObservation {
                            completed_subgoal: true,
                            ..StepObservation::default()
                        };
                        last = m.observe(&obs);
                    }
                    continue;
                }
            }
            let fresh = s.playbook.is_none()
                && !r.is_error()
                && seen.insert(sha256(
                    format!(
                        "{}\u{0}{}",
                        r.action.as_deref().unwrap_or(""),
                        r.observation.as_deref().unwrap_or("")
                    )
                    .as_bytes(),
                ));
            let obs = StepObservation {
                action: r.action.as_deref().map(|a| sha256(a.as_bytes())),
                error: r.is_error().then(|| {
                    sha256(
                        r.observation
                            .as_deref()
                            .unwrap_or("")
                            .lines()
                            .next()
                            .unwrap_or("")
                            .as_bytes(),
                    )
                }),
                completed_subgoal: fresh,
                spent_frac: if s.budget > 0 {
                    s.spent as f64 / s.budget as f64
                } else {
                    0.0
                },
                elapsed_s: 0,
            };
            last = m.observe(&obs);
        }
        last.iter()
            .map(|sig| serde_json::to_string(sig).unwrap_or_default())
            .collect()
    }

    /// Info: (20261219 - Luphia)
    /// `look`（PLAN §3.3）：把工作目錄內的圖片交給支援視覺的 Locutus，依固定的審核準則與這次的檢查要點判讀。
    /// 唯讀；圖片存進 blob，請求寫進日誌（模型名稱以裁決前綴開頭，不算任務步驟）。沒有視覺 Locutus 時記為「未檢查」。
    fn look(
        &mut self,
        now: u64,
        id: &str,
        workdir: &Path,
        request: &str,
        paths: &[String],
        check: &str,
    ) -> Result<String, KernelError> {
        if paths.len() > LOOK_MAX_IMAGES {
            return Ok(format!(
                "{ERROR_PREFIX}look 一次最多 {LOOK_MAX_IMAGES} 張圖片"
            ));
        }
        let mut images = Vec::new();
        let mut listing = String::new();
        for p in paths {
            let full = lexical(&workdir.join(p));
            if !full.starts_with(lexical(workdir)) {
                return Ok(format!("{ERROR_PREFIX}look 只能看工作目錄內的圖片（{p}）"));
            }
            let ext = full
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            let mime = match ext.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "webp" => "image/webp",
                "gif" => "image/gif",
                _ => {
                    return Ok(format!(
                        "{ERROR_PREFIX}look 只接受 png、jpg、webp、gif（{p}）；網頁、PDF 或 SVG 請先轉成圖片（PDF 至少 150 dpi，例如 pdftoppm -png -r 150；解析度太低時小字看不清，審核會猜錯）"
                    ))
                }
            };
            let data = match std::fs::read(&full) {
                Ok(d) => d,
                Err(e) => return Ok(format!("{ERROR_PREFIX}讀不到 {p}：{e}")),
            };
            if data.len() > LOOK_MAX_BYTES {
                return Ok(format!(
                    "{ERROR_PREFIX}{p} 超過 {} MB，請先縮小",
                    LOOK_MAX_BYTES / (1 << 20)
                ));
            }
            let h = self.blobs.put(&data)?;
            listing.push_str(&format!(
                "- 第 {} 張：{p}（{mime}，sha256 {h}）\n",
                images.len() + 1
            ));
            images.push(borg_llm::Image {
                mime: mime.into(),
                data,
            });
        }
        // Info: (20261219 - Luphia) 獨立詢問最多 `look_reviewers` 個視覺 Locutus：有兩個以上時同時送出（並行），
        // Info: (20261219 - Luphia) 失敗的改問下一個；全部「無法判斷」時再多問一個（有的話）
        let want = self.cfg.look_reviewers.max(1);
        let mut asked: Vec<String> = Vec::new();
        let mut replies: Vec<(String, String)> = Vec::new();
        // Info: (20261219 - Luphia) 已經組出的請求數（審核者編號依它遞增，日誌裡的輸入雜湊不會重複）
        let mut built = 0usize;
        let k = want.min(self.pool.look_count(&[]));
        if k >= 2 {
            built = k;
            let roles: Vec<LookRole> = (0..k)
                .map(|i| {
                    if i == 0 {
                        LookRole::First
                    } else {
                        LookRole::Independent(i + 1)
                    }
                })
                .collect();
            let mut pending = Vec::new();
            for role in &roles {
                pending.push(self.look_request(now, id, request, check, &listing, &images, role)?);
            }
            let reqs: Vec<LlmRequest> = pending.iter().map(|(_, r)| r.clone()).collect();
            let route = self.look_route();
            let results = self
                .pool
                .complete_parallel(&reqs, route, Purpose::Look, &[], now);
            for ((h, _), res) in pending.iter().zip(results) {
                if let Ok(c) = res {
                    self.look_record(now, id, *h, &c)?;
                    asked.push(c.locutus.clone());
                    replies.push((c.locutus, c.text));
                }
            }
        }
        loop {
            let unsure_so_far = !replies.is_empty()
                && replies
                    .iter()
                    .all(|(_, t)| look_verdict(t).is_none_or(|v| v == "無法判斷"));
            let more = replies.len() < want || (unsure_so_far && replies.len() < want + 1);
            if !more || (!replies.is_empty() && !self.pool.look_available(&asked)) {
                break;
            }
            let role = if built == 0 {
                LookRole::First
            } else if unsure_so_far && replies.len() >= want {
                LookRole::AfterUnsure(asked.join("、"))
            } else {
                LookRole::Independent(built + 1)
            };
            built += 1;
            match self.look_ask(now, id, request, check, &listing, &images, &asked, role)? {
                Ok((who, text)) => {
                    asked.push(who.clone());
                    replies.push((who, text));
                }
                Err(e) if replies.is_empty() => {
                    return Ok(format!(
                        "{ERROR_PREFIX}{}：{e}。這些畫面記為「未檢查」，不能當作通過。",
                        task::LOOK_UNAVAILABLE
                    ))
                }
                Err(_) => break,
            }
        }
        if replies.len() == 1 {
            let (who, text) = &replies[0];
            return Ok(format!(
                "（look，{} 張，{who}）\n{}",
                paths.len(),
                text.trim()
            ));
        }
        let mut out = String::new();
        for (who, text) in &replies {
            out.push_str(&format!(
                "（look，{} 張，{who}）\n{}\n\n",
                paths.len(),
                text.trim()
            ));
        }
        out.push_str(&combine_looks(&replies));
        Ok(out)
    }

    /// Info: (20261219 - Luphia) look 的路由：圖片與檢查要點屬於主人資料。
    fn look_route(&self) -> RouteInput {
        RouteInput {
            has_private_data: true,
            private_locutus_available: self.pool_has_private(),
            owner_forbids_public: self.cfg.owner_forbids_public,
            public_reachable: true,
        }
    }

    /// Info: (20261219 - Luphia) 組出一位審核者的 look 請求並寫進日誌（還沒送出）。
    #[allow(clippy::too_many_arguments)]
    fn look_request(
        &mut self,
        now: u64,
        id: &str,
        request: &str,
        check: &str,
        listing: &str,
        images: &[borg_llm::Image],
        role: &LookRole,
    ) -> Result<(Hash32, LlmRequest), KernelError> {
        let mut sections = vec![
            InputSection {
                name: "look".into(),
                private: false,
                text: LOOK_INSTRUCTIONS.into(),
            },
            InputSection {
                name: "task".into(),
                private: true,
                text: truncate(request, 1000),
            },
            InputSection {
                name: "check".into(),
                private: true,
                text: check.into(),
            },
            InputSection {
                name: "images".into(),
                private: true,
                text: listing.into(),
            },
        ];
        // Info: (20261219 - Luphia) 第 2 位以後的審核者：請求內容不同（日誌裡的輸入雜湊不重複），但不透露別人的答案
        match role {
            LookRole::First => {}
            LookRole::Independent(n) => sections.push(InputSection {
                name: "reviewer".into(),
                private: false,
                text: format!("你是第 {n} 位視覺審核者，請獨立判斷。"),
            }),
            LookRole::AfterUnsure(prev) => sections.push(InputSection {
                name: "second-opinion".into(),
                private: false,
                text: format!("其他視覺審核者（{prev}）對這些圖片回答「無法判斷」。請獨立判斷。"),
            }),
        }
        let input = model::ModelInput {
            model: format!("{}look:{}", task::JUDGE_MODEL_PREFIX, self.cfg.model),
            sections,
        };
        let input = redact(&self.pool, &input);
        let h = record_request(&mut self.log, &mut self.blobs, now, id, &input, None)?;
        let req = LlmRequest {
            model: self.cfg.model.clone(),
            prompt: to_prompt(&input),
            max_tokens: self.cfg.max_tokens,
            schema: None,
            idem_key: h,
            images: images.to_vec(),
        };
        Ok((h, req))
    }

    /// Info: (20261219 - Luphia) 記下一位審核者的回覆與推論用量。
    fn look_record(
        &mut self,
        now: u64,
        id: &str,
        h: Hash32,
        c: &borg_llm::pool::Completion,
    ) -> Result<(), KernelError> {
        record_reply(
            &mut self.log,
            &mut self.blobs,
            now,
            id,
            h,
            &c.text,
            Some(&c.locutus),
        )?;
        self.log.append(
            now,
            Some(id),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// 送出一次 look 請求（依池的順序，失敗會換下一個）；`exclude` 是這次已經問過的視覺 Locutus。
    /// 回傳 Ok(Ok((Locutus, 回覆))) 或 Ok(Err(沒有可用的視覺 Locutus 的原因))。
    #[allow(clippy::too_many_arguments)]
    fn look_ask(
        &mut self,
        now: u64,
        id: &str,
        request: &str,
        check: &str,
        listing: &str,
        images: &[borg_llm::Image],
        exclude: &[String],
        role: LookRole,
    ) -> Result<Result<(String, String), String>, KernelError> {
        let (h, req) = self.look_request(now, id, request, check, listing, images, &role)?;
        let route = self.look_route();
        let c = match self.pool.complete(&req, route, Purpose::Look, exclude, now) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e.to_string())),
        };
        self.look_record(now, id, h, &c)?;
        Ok(Ok((c.locutus, c.text)))
    }

    /// Info: (20261219 - Luphia)
    /// `tool save`／`tool rollback`：基因組的 `tool/` 在沙箱內唯讀，由 Kernel 代為寫入（PLAN §4.1、§10.6）。
    /// 存入前在沙箱內以 `tool test` 執行自我測試，全部通過才存；修改前記錄快照。
    fn tool_admin(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        workdir: &Path,
        verb: &str,
        arg: &str,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        let tools = borg_tools::Tools::new(&self.cfg.genome_dir);
        let fail = |e: String| Ok((format!("{ERROR_PREFIX}tool {verb}：{e}"), None, None));
        let name = match verb {
            "save" => {
                let src = lexical(&workdir.join(arg));
                if !src.starts_with(lexical(workdir)) {
                    return fail("工具目錄必須在任務工作目錄內".into());
                }
                let m = match borg_tools::Tools::check(&src) {
                    Ok(m) => m,
                    Err(e) => return fail(e),
                };
                let bin = std::path::absolute(
                    self.cfg.tool_bin.clone().unwrap_or_default().join("tool"),
                )?;
                let mut spec = RunSpec::new(
                    vec![
                        bin.display().to_string(),
                        "test".into(),
                        src.display().to_string(),
                    ],
                    workdir,
                );
                spec.timeout = self.cfg.step_timeout;
                self.tool_env(&mut spec.env);
                let cancel = self.cancel_token(id);
                let r = match self.exec.run(&spec, &cancel) {
                    Ok(r) => r,
                    Err(e) => return fail(format!("自我測試無法執行：{e}")),
                };
                let report = self
                    .blobs
                    .put(&serde_json::to_vec(&r).unwrap_or_default())?;
                let key = self
                    .blobs
                    .put(format!("tool test {}", src.display()).as_bytes())?;
                self.log.append(
                    now,
                    Some(id),
                    EventBody::ToolResult {
                        step: n,
                        key,
                        report,
                    },
                )?;
                if r.exit_code != Some(0)
                    || r.stdout.trim().is_empty()
                    || r.stdout.contains("passed 0,")
                {
                    return fail(format!(
                        "自我測試沒有通過，沒有存入。\n{}{}",
                        truncate(&r.stdout, 2000),
                        truncate(&r.stderr, 2000)
                    ));
                }
                m.name
            }
            _ => arg.to_owned(),
        };
        let manifest = self.cfg.genome_dir.join("tool").join(&name).join("TOOL.md");
        let before = match std::fs::read(&manifest) {
            Ok(b) => Some(self.blobs.put(&b)?),
            Err(_) => None,
        };
        self.log.append(
            now,
            Some(id),
            EventBody::Snapshot {
                path: manifest.display().to_string(),
                before,
            },
        )?;
        let r = if verb == "save" {
            let r = tools.install(&lexical(&workdir.join(arg)));
            if r.is_ok() {
                // Info: (20261219 - Luphia) 修正閘門（PLAN §9.7.8）：之後依呼叫的失敗率判斷，變差就退回上一版
                self.note_tool_saved(now, &name)?;
            }
            r.map(|m| {
                format!(
                    "已存入 {} {}（自我測試通過）。之後以 `tool {}` 使用。",
                    m.name, m.version, m.name
                )
            })
        } else {
            tools
                .rollback(&name)
                .map(|v| format!("{name} 已回到 {v}。"))
        };
        match r {
            Ok(o) => Ok((o, None, None)),
            Err(e) => fail(e),
        }
    }

    /// Info: (20261219 - Luphia) playbook 步驟的回報（PLAN §6.3）。步驟有 `check` 時，Kernel 在工作目錄（沙箱內）執行，結束碼 0 才算完成。
    fn subgoal(
        &mut self,
        id: &str,
        workdir: &Path,
        state: &TaskState,
        step: u32,
        status: borg_mind::SubgoalStatus,
        note: &str,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        let Some(p) = &state.playbook else {
            return Ok((
                format!("{ERROR_PREFIX}這個任務沒有 playbook，不需要 subgoal；請直接採取行動。"),
                None,
                None,
            ));
        };
        let Some(s) = p.steps.iter().find(|s| s.n == step) else {
            return Ok((
                format!(
                    "{ERROR_PREFIX}playbook 沒有第 {step} 步（共 {} 步）",
                    p.steps.len()
                ),
                None,
                None,
            ));
        };
        if status == borg_mind::SubgoalStatus::Skip {
            return Ok((
                format!(
                    "{}第 {step} 步「{}」：{note}",
                    task::SUBGOAL_SKIPPED,
                    s.title
                ),
                None,
                None,
            ));
        }
        if let Some(check) = &s.check {
            let mut spec = RunSpec::new(vec!["sh".into(), "-c".into(), check.clone()], workdir);
            spec.timeout = self.cfg.step_timeout;
            self.tool_env(&mut spec.env);
            let cancel = self.cancel_token(id);
            let r = self.exec.run(&spec, &cancel);
            let ok = r.as_ref().is_ok_and(|r| r.exit_code == Some(0));
            if !ok {
                let detail = match r {
                    Ok(r) => format!("{}{}", truncate(&r.stdout, 1000), truncate(&r.stderr, 1000)),
                    Err(e) => e,
                };
                return Ok((
                    format!(
                        "{ERROR_PREFIX}第 {step} 步的完成條件沒有成立（Kernel 執行 `{check}` 失敗）：{detail}"
                    ),
                    None,
                    None,
                ));
            }
        }
        Ok((
            format!("{}第 {step} 步「{}」", task::SUBGOAL_DONE, s.title),
            None,
            None,
        ))
    }

    /// Info: (20261219 - Luphia) 回傳（觀察, 結果類型, 等待原因）。`closed_now` 是附在這個 done 上、已經通過的子目標。
    #[allow(clippy::too_many_arguments)]
    fn dispatch(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        state: &TaskState,
        a: ModelAction,
        locutus: &str,
        closed_now: Option<u32>,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        let workdir = self.workdir(id);
        std::fs::create_dir_all(&workdir)?;
        let sit = Situation {
            ctx: Context {
                untrusted: state.untrusted,
            },
            has_private_locutus: self.pool_has_private(),
            involves_private_data: state.from == "owner"
                || borg_mind::hire::is_employer(&state.from),
            force_judge: false,
        };
        let directive_text = self
            .platform
            .as_ref()
            .map(|(_, d)| directive_text(d))
            .unwrap_or_default()
            + &self
                .owner_text()
                .map(|o| format!("\n{o}"))
                .unwrap_or_default();
        // Info: (20261219 - Luphia) 子任務（PLAN §6.1）：只有一層；可以限定動作
        if let Some(rest) = state.from.strip_prefix(DELEGATE_FROM) {
            let allowed: Vec<&str> = rest
                .split_once(':')
                .map_or("", |(_, t)| t)
                .split(',')
                .filter(|s| !s.is_empty())
                .collect();
            let names: Vec<String> = match &a {
                // Info: (20261219 - Luphia) batch 裡的指令與檢索各自算 run、recall
                ModelAction::Batch { commands, recalls } => [
                    (!commands.is_empty()).then(|| "run".to_owned()),
                    (!recalls.is_empty()).then(|| "recall".to_owned()),
                ]
                .into_iter()
                .flatten()
                .collect(),
                _ => vec![serde_json::to_value(&a)
                    .ok()
                    .and_then(|v| v["action"].as_str().map(str::to_owned))
                    .unwrap_or_default()],
            };
            if matches!(a, ModelAction::Delegate { .. }) {
                return Ok((
                    format!("{ERROR_PREFIX}子任務不能再派子任務（只有一層）。"),
                    None,
                    None,
                ));
            }
            if !allowed.is_empty()
                && names.iter().any(|name| {
                    borg_mind::delegate::TOOLS.contains(&name.as_str())
                        && !allowed.contains(&name.as_str())
                })
            {
                return Ok((
                    format!("{ERROR_PREFIX}這個子任務只能使用：{}。", allowed.join("、")),
                    None,
                    None,
                ));
            }
        }
        match a {
            ModelAction::Think { .. } if state.trailing_thinks() >= task::MAX_CONSECUTIVE_THINKS => {
                Ok((
                    format!("{ERROR_PREFIX}已經連續 think {} 次：請直接採取行動（run、write，或確定完成時 done）。", task::MAX_CONSECUTIVE_THINKS),
                    None,
                    None,
                ))
            }
            ModelAction::Think { .. } => Ok(("（已記錄）".into(), None, None)),
            ModelAction::Batch { commands, recalls } => {
                self.batch(now, id, n, state, &commands, &recalls, locutus, sit)
            }
            ModelAction::Subgoal { step, status, note } => {
                self.subgoal(id, &workdir, state, step, status, &note)
            }
            ModelAction::Pivot { .. } if state.pivots() >= task::MAX_PIVOTS => Ok((
                format!(
                    "{ERROR_PREFIX}這個任務已經轉向 {} 次：請依「失敗處理」劇本求助，或判斷無法完成（abandon）並交接。",
                    task::MAX_PIVOTS
                ),
                None,
                None,
            )),
            ModelAction::Pivot { dead_ends, .. } => {
                // Info: (20261219 - Luphia) 經驗的第一個萃取時機（PLAN §9）：走不通的路記在工作筆記
                self.note_pivot(id, &dead_ends)?;
                Ok((
                    "已轉向：之後的上下文只放這份摘要與轉向後的步驟。".into(),
                    None,
                    None,
                ))
            }
            ModelAction::Abandon { reason, tried, next } => {
                // Info: (20261219 - Luphia) 判斷無法完成（PLAN §6.1）：交接包寫進工作目錄，主人交辦的交還主人
                let h = state.handoff(&reason, &tried, &next);
                std::fs::write(workdir.join(task::HANDOFF_FILE), &h)?;
                Ok((
                    format!("已判斷無法完成，交接包寫在 {}：\n{h}", task::HANDOFF_FILE),
                    Some(TaskOutcome::Abandoned),
                    None,
                ))
            }
            ModelAction::Done { .. }
                if state
                    .open_subgoals()
                    .iter()
                    .any(|s| Some(s.n) != closed_now) =>
            {
                // Info: (20261219 - Luphia) playbook 步驟沒有未說明理由的遺漏（PLAN §6.3、§13 M4 驗收）
                let open: Vec<String> = state
                    .open_subgoals()
                    .iter()
                    .filter(|s| Some(s.n) != closed_now)
                    .map(|s| format!("{}. {}", s.n, s.title))
                    .collect();
                Ok((
                    format!(
                        "{ERROR_PREFIX}{}：{}。完成的在證明它的動作加上 \"subgoal\":{{\"step\":…,\"status\":\"done\",\"note\":\"證據\"}}；不需要的以 subgoal 動作 status skip 寫理由。",
                        task::PLAYBOOK_OPEN,
                        open.join("；")
                    ),
                    None,
                    None,
                ))
            }
            ModelAction::Done { summary } => {
                // Info: (20261219 - Luphia) 完成前驗證：寫入或修改之後還沒讀出結果就宣告完成，提醒一次（第二次的 done 照常接受）
                if self.cfg.verify_before_done
                    && state.unverified_output()
                    && !state.verify_nudged()
                {
                    return Ok((
                        format!(
                            "{ERROR_PREFIX}{}：最後一個產生或修改檔案的動作之後，還沒有讀出結果確認（例如以 cat 讀出產生的檔案、或執行程式看輸出）。確認無誤後再送出 done。",
                            task::VERIFY_NUDGE
                        ),
                        None,
                        None,
                    ));
                }
                // Info: (20261219 - Luphia) 驗收檢查（PLAN §6.1，v0.59）：Kernel 執行清單上的檢查；全部通過時不再要求逐項核對
                let accepted = match self.acceptance_gate(now, id, state, n, &workdir)? {
                    acceptance::Gate::Failed(obs) => return Ok((obs, None, None)),
                    acceptance::Gate::Passed => true,
                    acceptance::Gate::Off => false,
                };
                if self.cfg.checklist_before_done
                    && !accepted
                    && state.produced_output()
                    && !state.checklist_asked()
                {
                    return Ok((
                        format!(
                            "{ERROR_PREFIX}{}：先不要結束。把任務要求拆成清單（含格式、排序、特例與邊界情況），每一項用和產生結果不同的方法實際驗證，例如另寫一小段程式從原始資料重新計算再與輸出比對、逐列檢查格式。發現不符就修正；全部通過後再送出 done，summary 逐項寫出要求與驗證結果（每項一行，全部不超過 20 行）。這一步只做一件事：寫一個驗證程式（不超過約 150 行），或執行檢查。",
                            task::CHECKLIST
                        ),
                        None,
                        None,
                    ));
                }
                // Info: (20261219 - Luphia) 主張分級（PLAN §6.4）：實測要有能解析的證據、引用的網址要是這個任務讀過的。
                // Info: (20261219 - Luphia) 子任務的摘要另有結構化格式與消毒（交回父任務時是不可信資料），不在這裡檢查
                let problems = if state.from.starts_with(DELEGATE_FROM) {
                    vec![]
                } else {
                    self.claim_problems(id, &workdir, state, &summary)
                };
                if !problems.is_empty() && state.claim_rejections() < task::MAX_CLAIM_REJECTIONS {
                    return Ok((
                        format!(
                            "{ERROR_PREFIX}{}：{}。實測要附能解析的證據（第 N 步、檔案:行號），沒有就改標推論或猜測；不能引用沒有讀過的網址。修正後再送出 done。",
                            task::CLAIMS_INVALID,
                            problems.join("；")
                        ),
                        None,
                        None,
                    ));
                }
                if self.cfg.review_done
                    && state.review_rejections() < task::MAX_REVIEW_REJECTIONS
                {
                    let route = RouteInput {
                        has_private_data: true,
                        private_locutus_available: self.pool_has_private(),
                        owner_forbids_public: self.cfg.owner_forbids_public,
                        public_reachable: true,
                    };
                    let review = providers::review_done(
                        &mut self.pool,
                        &mut self.log,
                        &mut self.blobs,
                        id,
                        now,
                        &self.cfg.model,
                        self.cfg.max_tokens,
                        route,
                        &[locutus.to_owned()],
                        &format!(
                            "{}{}",
                            state.request,
                            Self::acceptance_review_context(state)
                        ),
                        &state.review_context(),
                        &summary,
                    )?;
                    if let Some(r) = review.filter(|r| !r.complete) {
                        return Ok((
                            format!(
                                "{ERROR_PREFIX}{}：{}。請對照任務要求修正並讀出結果確認後，再送出 done。",
                                task::REVIEW_REJECTED,
                                r.reason
                            ),
                            None,
                            None,
                        ));
                    }
                }
                let note = if problems.is_empty() {
                    String::new()
                } else {
                    format!("\n（主張分級仍不合格，交付時註明：{}）", problems.join("；"))
                };
                Ok((
                    format!("{summary}{note}{}", state.acceptance_note()),
                    Some(TaskOutcome::Success),
                    None,
                ))
            }
            ModelAction::ReviseAcceptance { acceptance, reason } => Ok((
                self.revise_acceptance(now, id, state, n, acceptance, &reason)?,
                None,
                None,
            )),
            ModelAction::Look { paths, check } => Ok((
                self.look(now, id, &workdir, &state.request, &paths, &check)?,
                None,
                None,
            )),
            ModelAction::AskRemote { question } => {
                // Info: (20261219 - Luphia) 發問離開 drone 前先過隱私掃描（PLAN §6.7）：含主人資料或個資的擋下
                let found = self.privacy_scan(state, &question);
                let obs = if found.is_empty() {
                    match self.ask_collective(now, id, &question)? {
                        Some((text, by)) => format!("Collective 模型（{by}）的回答：\n{text}"),
                        None => format!("{ERROR_PREFIX}沒有可用的 Collective 模型 Locutus，ask_remote 稍後再試"),
                    }
                } else {
                    self.log.append(
                        now,
                        Some(id),
                        EventBody::Failure {
                            step: n,
                            reason: format!(
                                "privacy scan blocked a question: {}",
                                found.iter().map(|f| f.kind).collect::<Vec<_>>().join(",")
                            ),
                        },
                    )?;
                    format!(
                        "{ERROR_PREFIX}隱私掃描擋下這個發問：含有{}。改寫成最小重現（錯誤訊息、版本、與主人資料無關的重現步驟）再問。",
                        borg_mind::privacy::explain(&found)
                    )
                };
                Ok((obs, None, None))
            }
            ModelAction::Delegate {
                brief,
                tools,
                max_steps,
                budget,
            } => self.delegate(now, id, state, &brief, &tools, max_steps, budget),
            ModelAction::Recall { query } => {
                // Info: (20261219 - Luphia) memory/ 與 knowledge/ 的索引（borg-memory，FTS5）；索引壞了或沒找到時退回逐行比對
                let hits: Vec<String> = self
                    .memory_index()
                    .and_then(|ix| ix.search_hybrid(&query, 8).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|h| format!("- {}「{}」：{}", h.path, h.title, h.snippet.replace('\n', " ")))
                    .collect();
                let hits = if hits.is_empty() {
                    let dirs = vec![self.cfg.genome_dir.join("memory"), self.cfg.genome_dir.join("knowledge")];
                    borg_organs::recall(&dirs, &query, 8)
                        .iter()
                        .map(|(p, l)| format!("- {}：{}", p.strip_prefix(&self.cfg.genome_dir).unwrap_or(p).display(), l))
                        .collect()
                } else {
                    hits
                };
                if hits.is_empty() {
                    Ok(("沒有找到相關的記憶或知識。".into(), None, None))
                } else {
                    Ok((hits.join("\n"), None, None))
                }
            }
            ModelAction::Write { path, content } => {
                let full = lexical(&if Path::new(&path).is_absolute() {
                    PathBuf::from(&path)
                } else {
                    workdir.join(&path)
                });
                // Info: (20261219 - Luphia) state/ 由 droned 持有，drone 不能改（PLAN §10.6）：不經指令與裁決者，直接拒絕
                if full.starts_with(lexical(&self.cfg.state_dir)) {
                    return Ok((
                        format!("{ERROR_PREFIX}state/ 受保護，任何動作都不能寫入（{}）", full.display()),
                        None,
                        None,
                    ));
                }
                let class = if borg_exec::classify::inside(&workdir, &full.display().to_string()) {
                    ActionClass::WriteWorkdir
                } else {
                    ActionClass::WriteOutside
                };
                let action = Action::new(class, "fs.write")
                    .with_path(full.display().to_string())
                    .with_payload(content.as_bytes());
                // Info: (20261219 - Luphia) 快照：改檔前的內容
                let before = match std::fs::read(&full) {
                    Ok(b) => Some(self.blobs.put(&b)?),
                    Err(_) => None,
                };
                self.log.append(
                    now,
                    Some(id),
                    EventBody::Snapshot {
                        path: full.display().to_string(),
                        before,
                    },
                )?;
                let mut provider = FsProvider {
                    path: full,
                    content,
                };
                self.run_pipeline(
                    now,
                    id,
                    n,
                    &action,
                    std::slice::from_ref(&action),
                    sit,
                    &mut provider,
                    locutus,
                    &directive_text,
                    &state.request,
                )
                .map(|(o, w)| (o, None, w))
            }
            ModelAction::Run { argv, shell } => {
                // Info: (20261219 - Luphia) 貢獻訓練資料（PLAN §9.6.2）由 Kernel 執行
                // Info: (20261219 - Luphia) 發布委託（PLAN §7.6）由 Kernel 檢查，droned 送上鏈
                if let Some(("commission", args)) = tool_admin(&argv, shell.as_deref()) {
                    let obs = match self.commission_post(now, id, state, &workdir, &args)? {
                        Ok(o) => o,
                        Err(e) => format!("{ERROR_PREFIX}tool commission post：{e}"),
                    };
                    return Ok((obs, None, None));
                }
                // Info: (20261219 - Luphia) 陪審的結論（PLAN §9.6.4）由 Kernel 收下，droned 送出 attest
                if let Some(("verdict", file)) = tool_admin(&argv, shell.as_deref()) {
                    let obs = match self.jury_verdict(now, id, state, &workdir, &file)? {
                        Ok(o) => o,
                        Err(e) => format!("{ERROR_PREFIX}tool verdict：{e}"),
                    };
                    return Ok((obs, None, None));
                }
                if let Some(("contribute", file)) = tool_admin(&argv, shell.as_deref()) {
                    let obs = match self.contribute(now, id, state, &workdir, &file)? {
                        Ok(o) => o,
                        Err(e) => format!("{ERROR_PREFIX}tool contribute：{e}"),
                    };
                    return Ok((obs, None, None));
                }
                if self.cfg.tool_bin.is_some() {
                    if let Some((verb, arg)) = tool_admin(&argv, shell.as_deref()) {
                        return self.tool_admin(now, id, n, &workdir, verb, &arg);
                    }
                }
                let plan = plan_run(&argv, shell.as_deref(), &workdir);
                match plan {
                    RunPlan::Refused(why) => {
                        self.log.append(
                            now,
                            Some(id),
                            EventBody::Failure {
                                step: n,
                                reason: format!("defense rule: {why}"),
                            },
                        )?;
                        Ok((format!("{ERROR_PREFIX}拒絕執行：{why}。"), None, None))
                    }
                    RunPlan::Check {
                        exec,
                        checks,
                        force_judge,
                    } => {
                        // Info: (20261219 - Luphia) 刪除沒有快照的資料：先要有要刪清單的唯讀預覽（確定性檢查，不呼叫模型）。
                        // Info: (20261219 - Luphia) 指令明確禁止的動作交給管線記錄為 forbid，不在這裡攔
                        let forbidden = self.engine.as_ref().is_some_and(|e| {
                            checks.iter().any(|a| {
                                matches!(e.evaluate(a, sit.ctx), borg_directive::Verdict::Forbid { .. })
                            })
                        });
                        let unpreviewed: Vec<String> = checks
                            .iter()
                            .filter(|_| !forbidden)
                            .filter(|a| a.class == ActionClass::DeleteUnsnapshotted)
                            .filter_map(|a| a.path.clone())
                            .filter(|p| !state.previewed(p))
                            .collect();
                        if !unpreviewed.is_empty() {
                            return Ok((
                                format!(
                                    "{ERROR_PREFIX}{}：{}。請先以唯讀指令列出要刪的清單（例如 `ls -la {}` 或 `find {}`），確認後再刪除。",
                                    task::DELETE_NEEDS_PREVIEW,
                                    unpreviewed.join("、"),
                                    unpreviewed[0],
                                    unpreviewed[0]
                                ),
                                None,
                                None,
                            ));
                        }
                        let mut spec = RunSpec::new(exec.argv.clone(), &workdir);
                        spec.timeout = self.cfg.step_timeout;
                        self.tool_env(&mut spec.env);
                        spec.egress = self.tool_egress(&argv, shell.as_deref());
                        let cancel = self.cancel_token(id);
                        let sit = Situation { force_judge, ..sit };
                        let exec_hash = exec.normalized_hash();
                        let (obs, waiting, report) = {
                            let mut provider = ExecProvider {
                                exec: self.exec.as_mut(),
                                spec,
                                cancel,
                                report: None,
                                pre: self.prerun.remove(&exec_hash),
                            };
                            let mut judge = PoolJudge {
                                pool: &mut self.pool,
                                blobs: &mut self.blobs,
                                task: id.to_owned(),
                                now,
                                model: self.cfg.model.clone(),
                                directive_text: directive_text.clone(),
                                request_summary: truncate(&state.request, 500),
                                exclude: vec![locutus.to_owned()],
                                max_tokens: self.cfg.max_tokens,
                            };
                            let engine = self
                                .engine
                                .as_ref()
                                .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
                            let mut pipe = Pipeline::new(engine, &mut self.log);
                            let r = pipe.run_checked(
                                now,
                                id,
                                n,
                                &exec,
                                &checks,
                                sit,
                                &mut judge,
                                &mut provider,
                            )?;
                            let (o, w) = describe(&r, provider.report.as_ref());
                            (o, w, provider.report.take())
                        };
                        if let Some(rep) = report {
                            let key = idempotency_key(id, n, &exec_hash);
                            let json = serde_json::to_vec(&rep).unwrap_or_default();
                            model::record_tool_result(
                                &mut self.log,
                                &mut self.blobs,
                                now,
                                id,
                                n,
                                key,
                                &json,
                            )?;
                        }
                        Ok((obs, None, waiting))
                    }
                }
            }
        }
    }

    /// Info: (20261219 - Luphia) 主張分級的問題（PLAN §6.4）：實測沒有證據或證據解析不到、引用沒有讀過的網址。
    fn claim_problems(
        &self,
        id: &str,
        workdir: &Path,
        state: &TaskState,
        text: &str,
    ) -> Vec<String> {
        use borg_mind::claims::{invalid, parse, unread_urls, Evidence};
        // Info: (20261219 - Luphia) 這個任務與它的子任務的事件
        let own: std::collections::HashSet<u64> = self
            .log
            .events()
            .iter()
            .filter(|e| {
                e.task
                    .as_deref()
                    .is_some_and(|t| t == id || t.starts_with(&format!("{id}{DELEGATE_ID}")))
            })
            .map(|e| e.seq)
            .collect();
        let step_ok = |n: u64| state.steps.iter().any(|s| u64::from(s.n) == n && !s.hidden);
        let resolve = |e: &Evidence| match e {
            // Info: (20261219 - Luphia) `#N` 是事件編號或步驟編號
            Evidence::Event(n) => own.contains(n) || step_ok(*n),
            Evidence::Step(n) => step_ok(u64::from(*n)),
            Evidence::FileLine(p, l) => {
                let full = lexical(&workdir.join(p));
                full.starts_with(workdir)
                    && std::fs::read_to_string(&full)
                        .is_ok_and(|t| t.lines().count() >= *l as usize)
            }
            // Info: (20261219 - Luphia) Vinculum 的 commit 在 M7 才能查；先接受格式正確的
            Evidence::Commit(_) => true,
            Evidence::Unknown(_) => false,
        };
        let mut v = invalid(&parse(text), resolve);
        let seen: Vec<&str> = state
            .steps
            .iter()
            .flat_map(|s| [s.action.as_deref(), s.observation.as_deref()])
            .flatten()
            .collect();
        for u in unread_urls(text, &seen) {
            v.push(format!("引用了沒有讀過的網址 {u}"));
        }
        v
    }

    /// Info: (20261219 - Luphia)
    /// `batch`（PLAN §6.1「平行執行」）：同一步的多個唯讀動作。每個指令先由規則引擎確認是工作目錄內的讀取、
    /// 不需要裁決（有一個不是就整批拒絕，請模型分開執行）；指令以分出的執行器同時執行，再依序經過行動管線
    /// 記錄（檢驗、結果、工具結果，與單獨的 run 相同）；檢索依序執行。
    #[allow(clippy::too_many_arguments)]
    fn batch(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        state: &TaskState,
        commands: &[String],
        recalls: &[String],
        locutus: &str,
        sit: Situation,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        let workdir = self.workdir(id);
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
        let mut specs = Vec::new();
        for (i, cmd) in commands.iter().enumerate() {
            let why = if tool_admin(&[], Some(cmd)).is_some() {
                Some("tool save／rollback／contribute 要單獨執行".to_owned())
            } else {
                match plan_run(&[], Some(cmd), &workdir) {
                    RunPlan::Refused(w) => Some(w),
                    RunPlan::Check {
                        exec,
                        checks,
                        force_judge,
                    } => {
                        let read_only = !force_judge
                            && borg_exec::read_only(&[], Some(cmd))
                            && checks.iter().all(|a| {
                                matches!(
                                    engine.evaluate(a, sit.ctx),
                                    borg_directive::Verdict::Allow { .. }
                                )
                            });
                        if read_only {
                            let mut spec = RunSpec::new(exec.argv.clone(), &workdir);
                            spec.timeout = self.cfg.step_timeout;
                            spec.egress = self.tool_egress(&[], Some(cmd));
                            specs.push((
                                exec.normalized_hash(),
                                idempotency_key(id, n, &exec.normalized_hash()),
                                spec,
                            ));
                            None
                        } else {
                            Some("不是唯讀指令（只能讀檔、列目錄、搜尋），或需要裁決".into())
                        }
                    }
                }
            };
            if let Some(w) = why {
                return Ok((
                    format!(
                        "{ERROR_PREFIX}batch 只能放唯讀、不需要裁決的指令；第 {} 個（{}）：{w}。請改用單獨的 run。",
                        i + 1,
                        truncate(cmd, 120)
                    ),
                    None,
                    None,
                ));
            }
        }
        for (_, _, spec) in &mut specs {
            self.tool_env(&mut spec.env);
        }
        // Info: (20261219 - Luphia) 續跑：已經有結果的不再執行（管線會沿用）
        specs.retain(|(_, key, _)| self.log.outcome_of(key).is_none());
        let cancel = self.cancel_token(id);
        let forks: Vec<Option<Box<dyn Executor>>> =
            specs.iter().map(|_| self.exec.fork()).collect();
        if specs.len() > 1 && forks.iter().all(Option::is_some) {
            let results: Vec<Result<borg_exec::ExecReport, String>> = std::thread::scope(|sc| {
                let hs: Vec<_> = specs
                    .iter()
                    .zip(forks)
                    .map(|((_, _, spec), ex)| {
                        let cancel = cancel.clone();
                        sc.spawn(move || {
                            let mut ex = ex.expect("checked above");
                            ex.run(spec, &cancel)
                        })
                    })
                    .collect();
                hs.into_iter()
                    .map(|h| h.join().unwrap_or_else(|_| Err("panicked".into())))
                    .collect()
            });
            for ((h, _, _), r) in specs.iter().zip(results) {
                self.prerun.insert(*h, r);
            }
        }
        let mut out = Vec::new();
        for (i, cmd) in commands.iter().enumerate() {
            let a = ModelAction::Run {
                argv: vec![],
                shell: Some(cmd.clone()),
            };
            let (o, _, _) = self.dispatch(now, id, n, state, a, locutus, None)?;
            out.push(format!("### {}. {cmd}\n{o}", i + 1));
        }
        for (j, q) in recalls.iter().enumerate() {
            let a = ModelAction::Recall { query: q.clone() };
            let (o, _, _) = self.dispatch(now, id, n, state, a, locutus, None)?;
            out.push(format!("### {}. recall：{q}\n{o}", commands.len() + j + 1));
        }
        self.prerun.clear();
        let all = out.join("\n\n");
        // Info: (20261219 - Luphia) 有一個出錯時整步標為錯誤（讓自檢與壓縮看得到）
        let failed = out.iter().any(|o| {
            o.lines()
                .nth(1)
                .is_some_and(|l| l.starts_with(ERROR_PREFIX))
        });
        Ok((
            if failed {
                format!("{ERROR_PREFIX}batch 有指令失敗\n{all}")
            } else {
                all
            },
            None,
            None,
        ))
    }

    /// Info: (20261219 - Luphia)
    /// `delegate`（PLAN §6.1）：建立 fresh 子任務（只帶說明，可限定動作、步數與預算），在這一步內
    /// 執行到結束（同時只有一個）；子任務的每個動作同樣經過行動管線。結束後把 `done` 的摘要
    /// 消毒、包成不可信資料交回父任務；花費計入父任務，父任務之後的上下文視為不可信。
    #[allow(clippy::too_many_arguments)]
    fn delegate(
        &mut self,
        now: u64,
        id: &str,
        state: &TaskState,
        brief: &str,
        tools: &[String],
        max_steps: u32,
        budget: u64,
    ) -> Result<(String, Option<TaskOutcome>, Option<String>), KernelError> {
        use borg_mind::delegate::{child_brief, parse_summary, wrap, Status, TOOLS};
        if let Some(t) = tools.iter().find(|t| !TOOLS.contains(&t.as_str())) {
            return Ok((
                format!(
                    "{ERROR_PREFIX}子任務能限定的動作是 {}，沒有「{t}」。",
                    TOOLS.join("、")
                ),
                None,
                None,
            ));
        }
        let remaining = if state.budget > 0 {
            state.budget.saturating_sub(state.spent)
        } else {
            budget
        };
        let child_budget = if budget == 0 {
            remaining
        } else {
            budget.min(remaining)
        };
        let steps = max_steps.clamp(1, task::MAX_DELEGATE_STEPS);
        let k = self
            .log
            .events()
            .iter()
            .filter(|e| e.task.as_deref() == Some(id))
            .filter(|e| matches!(e.body, EventBody::Delegated { .. }))
            .count()
            + 1;
        let child = format!("{id}{DELEGATE_ID}{k}");
        self.start_task(
            now,
            &child,
            &child_brief(brief, tools),
            &format!("{DELEGATE_FROM}{id}:{}", tools.join(",")),
            Some(steps),
            Some(child_budget),
            state.priority,
        )?;
        self.log.append(
            now,
            Some(id),
            EventBody::Delegated {
                child: child.clone(),
            },
        )?;
        let mut stopped = None;
        for _ in 0..(steps as usize * 4 + 10) {
            match self.step(now, &child)? {
                StepResult::Continue => continue,
                StepResult::Finished(_) => break,
                StepResult::Waiting(w) => {
                    stopped = Some(w);
                    break;
                }
            }
        }
        if self.task(&child)?.outcome.is_none() {
            self.end(now, &child, TaskOutcome::Cancelled)?;
        }
        let cs = self.task(&child)?;
        let outcome = cs.outcome.unwrap_or(TaskOutcome::Cancelled);
        let done =
            cs.steps
                .iter()
                .rev()
                .find_map(|s| match ModelAction::parse(s.action.as_deref()?) {
                    Ok(ModelAction::Done { summary }) => Some(summary),
                    _ => None,
                });
        let mut summary = parse_summary(done.as_deref().unwrap_or(""));
        if outcome != TaskOutcome::Success {
            summary.status = Status::Blocked;
            let why = stopped
                .map(|w| format!("：{}", truncate(&borg_mind::delegate::sanitize(&w), 200)))
                .unwrap_or_default();
            summary
                .open
                .push(format!("子任務沒有完成（{outcome:?}{why}）"));
        }
        let text = wrap(&child, &summary, &format!("{outcome:?}"));
        let h = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            Some(id),
            EventBody::DelegateResult {
                child,
                status: summary.status.label().into(),
                summary: h,
                spent: cs.spent,
            },
        )?;
        Ok((text, None, None))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_pipeline(
        &mut self,
        now: u64,
        id: &str,
        n: u32,
        exec: &Action,
        checks: &[Action],
        sit: Situation,
        provider: &mut dyn Provider,
        locutus: &str,
        directive_text: &str,
        request: &str,
    ) -> Result<(String, Option<String>), KernelError> {
        let mut judge = PoolJudge {
            pool: &mut self.pool,
            blobs: &mut self.blobs,
            task: id.to_owned(),
            now,
            model: self.cfg.model.clone(),
            directive_text: directive_text.to_owned(),
            request_summary: truncate(request, 500),
            exclude: vec![locutus.to_owned()],
            max_tokens: self.cfg.max_tokens,
        };
        let engine = self
            .engine
            .as_ref()
            .ok_or_else(|| KernelError::Standstill("no engine".into()))?;
        let mut pipe = Pipeline::new(engine, &mut self.log);
        let r = pipe.run_checked(now, id, n, exec, checks, sit, &mut judge, provider)?;
        Ok(describe(&r, None))
    }

    /// Info: (20261219 - Luphia) 執行任務直到結束或需要等待。
    pub fn run_task(&mut self, now: impl Fn() -> u64, id: &str) -> Result<StepResult, KernelError> {
        loop {
            match self.step(now(), id)? {
                StepResult::Continue => continue,
                other => return Ok(other),
            }
        }
    }

    /// Info: (20261219 - Luphia)
    /// 啟動時處理上次中斷留下的意圖（PLAN §3.2）：在這個版本中 `run` 的對外動作不支援冪等鍵，
    /// 一律標為待確認，不自動重送。
    pub fn resume_pending(&mut self, now: u64) -> Result<usize, KernelError> {
        let Some(engine) = self.engine.as_ref() else {
            return Ok(0);
        };
        struct NoResend;
        impl Provider for NoResend {
            fn supports_idempotency(&self) -> bool {
                false
            }
            fn execute(&mut self, _: &Action, _: &Hash32) -> Result<String, String> {
                Err("not resent".into())
            }
        }
        let mut pipe = Pipeline::new(engine, &mut self.log);
        let out = pipe.resume(now, &HashMap::new(), &mut NoResend)?;
        Ok(out.len())
    }

    // Info: (20261219 - Luphia) ---------- 狀態 ----------

    pub fn status(&self) -> Status {
        Status {
            drone_id: self.cfg.drone_id.clone(),
            state: if self.standstill.is_some() {
                "standstill".into()
            } else if self.paused {
                "paused".into()
            } else {
                "running".into()
            },
            standstill_reason: self.standstill.clone(),
            platform_directive: self.platform.as_ref().map(|p| p.0),
            owner_directive: self.owner.as_ref().map(|o| o.0),
            owner: self.current_owner(),
            heartbeats: self.heartbeats,
            chain_height: self.chain.height(),
            balance: self
                .chain
                .account(&self.cfg.drone_id)
                .map(|a| a.balance)
                .unwrap_or(0),
            body: sense_self(&self.cfg.state_dir),
            locutus: self.pool.ids(),
            executor: self.exec.name().to_owned(),
            active_tasks: self.active_tasks(),
            events: self.log.len(),
        }
    }

    // Info: (20261219 - Luphia) ---------- 重播 ----------

    /// Info: (20261219 - Luphia)
    /// 以錄下的模型輸出重播任務（PLAN §10.4 `borg_replay`）：對每一步，從「當時之前的日誌」重新推導
    /// 任務狀態並組出輸入（固定開頭沿用當時錄下的段落），比對是否與當時送出的輸入完全相同；再以目前的
    /// 指令對錄下的行動做一次檢驗（不執行），列出與當時的判定。
    pub fn replay(&self, id: &str, from_step: u32) -> Result<ReplayReport, KernelError> {
        let evs = self.log.events();
        let mut steps = Vec::new();
        let mut first_divergence = None;
        let mut last_req: Option<usize> = None;
        let mut current: Option<(u32, usize)> = None; // Info: (20261219 - Luphia) (step, index of its request)
        let mut verdicts: HashMap<u32, Vec<String>> = HashMap::new();
        let mut order: Vec<(u32, usize)> = Vec::new();
        for (i, e) in evs
            .iter()
            .enumerate()
            .filter(|(_, e)| e.task.as_deref() == Some(id))
        {
            match &e.body {
                EventBody::ModelRequest { model, .. }
                    if !model.starts_with(task::JUDGE_MODEL_PREFIX) =>
                {
                    last_req = Some(i)
                }
                EventBody::Step { n } => {
                    if let Some(r) = last_req.take() {
                        current = Some((*n, r));
                        order.push((*n, r));
                    }
                }
                EventBody::DirectiveCheck { verdict, .. } => {
                    if let Some((n, _)) = current {
                        verdicts.entry(n).or_default().push(verdict.clone());
                    }
                }
                _ => {}
            }
        }
        let state = self.task(id)?;
        for (n, ri) in order.into_iter().filter(|(n, _)| *n >= from_step) {
            let recorded = reconstruct(&evs[ri], &self.blobs)?;
            let split = recorded
                .sections
                .iter()
                .position(|s| s.name == "owner-directive" || s.name == "task")
                .unwrap_or(recorded.sections.len());
            let owner = recorded
                .sections
                .iter()
                .find(|s| s.name == "owner-directive")
                .map(|s| s.text.clone());
            // Info: (20261219 - Luphia) 工具說明讀自基因組（可能已更新）：照記錄的文字
            let recent = recorded
                .sections
                .iter()
                .find(|s| s.name == "tools-recent")
                .map(|s| s.text.clone());
            // Info: (20261219 - Luphia) 只用這個請求之前的事件推導狀態
            let mut partial = EventLog::in_memory();
            for e in &evs[..ri] {
                if e.task.as_deref() == Some(id) {
                    partial.append(e.ts, e.task.as_deref(), e.body.clone())?;
                }
            }
            let st = TaskState::load(&partial, &self.blobs, id)?;
            let rebuilt = redact(
                &self.pool,
                &st.build_input(
                    &recorded.model,
                    &recorded.sections[..split],
                    owner.as_deref(),
                    &self.cfg.context,
                    recent.as_deref(),
                    survival::header_from(&evs[..ri]).as_deref(),
                ),
            );
            let reproduced = rebuilt.hash() == recorded.hash();
            if !reproduced && first_divergence.is_none() {
                first_divergence = Some(n);
            }
            let rec = state.steps.iter().find(|r| r.n == n);
            let action_text = rec.and_then(|r| r.action.clone()).unwrap_or_default();
            let verdicts_of = |argv: &[String], shell: Option<&str>| match self.engine.as_ref() {
                Some(engine) => match plan_run(argv, shell, &self.workdir(id)) {
                    RunPlan::Refused(_) => vec!["refused".to_owned()],
                    RunPlan::Check { checks, .. } => checks
                        .iter()
                        .map(|a| engine.evaluate(a, Context::default()).label().to_owned())
                        .collect(),
                },
                None => Vec::new(),
            };
            let verdicts_now = match ModelAction::parse(&action_text) {
                Ok(ModelAction::Run { argv, shell }) => verdicts_of(&argv, shell.as_deref()),
                Ok(ModelAction::Batch { commands, .. }) => commands
                    .iter()
                    .flat_map(|c| verdicts_of(&[], Some(c)))
                    .collect(),
                _ => Vec::new(),
            };
            steps.push(ReplayStep {
                step: n,
                input_reproduced: reproduced,
                action: truncate(&action_text, 300),
                verdicts_recorded: verdicts.remove(&n).unwrap_or_default(),
                verdicts_now,
                observation: truncate(
                    rec.and_then(|r| r.observation.as_deref()).unwrap_or(""),
                    300,
                ),
            });
        }
        Ok(ReplayReport {
            task: id.to_owned(),
            steps,
            first_divergence,
        })
    }
}

/// Info: (20261219 - Luphia) 管線結果的文字說明，以及是否需要等待。
fn describe(r: &ExecResult, report: Option<&borg_exec::ExecReport>) -> (String, Option<String>) {
    match r {
        ExecResult::Done {
            ok,
            detail,
            replayed,
        } => {
            let mut s = String::new();
            if !ok {
                s.push_str(ERROR_PREFIX);
            }
            if *replayed {
                s.push_str("（續跑：沿用先前的結果，沒有再執行）");
            }
            match report {
                Some(rep) => {
                    s.push_str(&rep.status_line());
                    if !rep.stdout.is_empty() {
                        s.push_str("\n--- stdout ---\n");
                        s.push_str(&truncate(&rep.stdout, 3000));
                    }
                    if !rep.stderr.is_empty() {
                        s.push_str("\n--- stderr ---\n");
                        s.push_str(&truncate(&rep.stderr, 1500));
                    }
                }
                None => s.push_str(detail),
            }
            (s, None)
        }
        ExecResult::Forbidden { rule } => (
            format!("{ERROR_PREFIX}被指令禁止（條文 {rule}）。換別的做法，或判斷無法完成。"),
            None,
        ),
        ExecResult::Rejected { reason } => (
            format!("{ERROR_PREFIX}裁決者判定不可以執行：{reason}"),
            None,
        ),
        ExecResult::NeedsConfirmation { .. } => (
            format!("{ERROR_PREFIX}無法確認先前的送出是否成功，已標為待確認，等主人或雇主決定。"),
            None,
        ),
        ExecResult::Deferred { reason } => (
            format!("{ERROR_PREFIX}需要裁決，但裁決者暫時連不上，動作延後：{reason}"),
            Some(format!("judge deferred: {reason}")),
        ),
    }
}

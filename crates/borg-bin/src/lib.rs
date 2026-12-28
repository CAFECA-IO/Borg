//! Info: (20261219 - Luphia) `droned` 的設定、目錄配置與 `droned init`（開發環境）。

pub mod aihub;
pub mod cafeca;
pub mod channels;
pub mod commission;
pub mod erc1271;
pub mod genome;
pub mod hire;
pub mod jury;
pub mod pair;
pub mod toolpkg;
pub mod units;

use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_types::{sha256, NANITE};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 開發用的模擬鏈上，平台的地址。
pub const DEV_PLATFORM: &str = "platform";

fn d_model() -> String {
    "drone-lm".into()
}
fn d_heartbeat() -> u64 {
    1800
}
fn d_steps() -> u32 {
    30
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChainConfig {
    /// Info: (20261219 - Luphia) `mock`：模擬鏈（測試用）；`devnet`：BorgChain節點（`borg-chain devnet`，C1 起）。
    pub mode: String,
    pub path: PathBuf,
    pub platform: String,
    /// Info: (20261219 - Luphia) `devnet` 的 JSON-RPC 位址。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Info: (20261219 - Luphia) 開發鏈的 Locutus 免費模式下，自動加入 `LocutusRegistry` 登記的 Locutus。
    #[serde(default = "d_true")]
    pub discover_locutus: bool,
    /// Info: (20261219 - Luphia) 付費模式（`locutus.free` 為 0）下，對每個 Locutus 開的推論通道押金（micro-nanite；預設 1 nanite）。
    #[serde(default = "d_channel_deposit")]
    pub channel_deposit: u64,
    /// Info: (20261219 - Luphia) 陪審值勤的同步間隔（秒；PLAN §9.6.4）：找出自己被抽中的案件、送出迴避與 attest、推進結案。0 不做。
    #[serde(default = "d_jury_poll")]
    pub jury_poll_s: u64,
    /// Info: (20261219 - Luphia) 委託市場的同步間隔（秒；PLAN §7.6）：發現委託、承接、交付、驗收、仲裁與期限。0 不做。
    #[serde(default = "d_jury_poll")]
    pub commission_poll_s: u64,
}

fn d_jury_poll() -> u64 {
    60
}

fn d_channel_deposit() -> u64 {
    1_000_000
}

fn d_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RolesConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platform: Vec<String>,
    /// Info: (20261219 - Luphia) 沒寫時以鏈上帳戶登錄的主人為準。
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocutusConfig {
    pub id: String,
    /// Info: (20261219 - Luphia) `public`、`private` 或 `offline`。
    pub kind: String,
    /// Info: (20261219 - Luphia) OpenAI 相容端點，例如 `http://127.0.0.1:8080/v1`（`gguf` 有值時不用）。
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub model: String,
    /// Info: (20261219 - Luphia) `kind = "offline"` 時可改用內嵌的 llama.cpp 直接載入 GGUF（需以 `--features offline-llama` 建置）。
    #[serde(default)]
    pub gguf: Option<PathBuf>,
    /// Info: (20261219 - Luphia) 內嵌模型的上下文長度（預設 4096）。
    #[serde(default)]
    pub n_ctx: Option<u32>,
    /// Info: (20261219 - Luphia) 內嵌模型放到 GPU 的層數；0 表示只用 CPU。沒寫時用 llama.cpp 的預設（有 GPU 就全放）。
    #[serde(default)]
    pub gpu_layers: Option<u32>,
    #[serde(default)]
    pub api_key_env: Option<String>,
    /// Info: (20261219 - Luphia) 送給端點的 `reasoning_effort`；Ollama 的思考模型（例如 Gemma 4）設 `"none"` 關閉思考。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Info: (20261219 - Luphia) 模型能看圖片（`look` 只送這種 Locutus）。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vision: bool,
    /// Info: (20261219 - Luphia)
    /// libp2p 端點（`url` 是 `/ip4/…/p2p/…`，L1）時：鏈上登記的營運者地址，回覆必須由它簽署；前沿檢查也以它
    /// 對照信標指定的 Locutus。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    /// Info: (20261219 - Luphia) 只當裁決者（另一個 Locutus），不產生行動。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub judge_only: bool,
    /// Info: (20261219 - Luphia)
    /// `"aihub"`：這個端點是 AIHub，API 金鑰由 droned 以 drone 的帳戶金鑰自助開通、保存在
    /// `state/aihub.key`（`docs/spec/aihub.md`）。不和 `api_key_env` 一起用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provision: Option<String>,
    /// Info: (20261219 - Luphia) 自助開通的金鑰的累計花費上限（美元）；沒寫就不設上限。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_usd: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExecConfig {
    /// Info: (20261219 - Luphia) 模型的 `run` 也在沙箱內執行（需要 Linux 的 user namespace 與 Landlock）。
    #[serde(default)]
    pub sandbox: bool,
    /// Info: (20261219 - Luphia) 沙箱內可以連的網域（經出口代理）；空的表示完全不能連網。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_domains: Vec<String>,
    /// Info: (20261219 - Luphia) 主人授權的私有網段（例如 `192.168.1.0/24`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_cidrs: Vec<String>,
    /// Info: (20261219 - Luphia) 憑證：子程序的環境變數只拿到假值，代理送往 `domain` 時才換成真值（HTTP 與 HTTPS）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential: Vec<CredentialConfig>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CredentialConfig {
    /// Info: (20261219 - Luphia) 真值所在的環境變數（droned 的環境）；子程序看到同名變數，值是假值。
    pub env: String,
    pub domain: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DronedConfig {
    pub drone_id: String,
    pub root: PathBuf,
    #[serde(default = "d_model")]
    pub model: String,
    #[serde(default = "d_heartbeat")]
    pub heartbeat_s: u64,
    #[serde(default = "d_steps")]
    pub max_steps: u32,
    #[serde(default)]
    pub owner_forbids_public: bool,
    /// Info: (20261219 - Luphia)
    /// 重算 token 數用的模型 tokenizer 目錄（`assets/tokenizer/qwen35`；`BORG_TOKENIZER` 優先）。
    /// 沒有就用近似值，比 Qwen 實際的提示詞少算約一半。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer: Option<PathBuf>,
    pub chain: ChainConfig,
    #[serde(default)]
    pub roles: RolesConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locutus: Vec<LocutusConfig>,
    /// Info: (20261219 - Luphia) 值視為 secret 的環境變數名稱：任何 Locutus 都不送（LOCUTUS §7）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<String>,
    #[serde(default)]
    pub exec: ExecConfig,
    #[serde(default)]
    pub p2p: P2pConfig,
    /// Info: (20261219 - Luphia) `[http]`：對外的 HTTP 入口（主人簽章的 JSON-RPC，`borg_rpc::Server::serve_http`）。
    #[serde(default, skip_serializing_if = "HttpConfig::is_off")]
    pub http: HttpConfig,
    /// Info: (20261219 - Luphia) 語意檢索的 embedding（PLAN §4.3）：本機的 OpenAI 相容端點，例如 Ollama。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embed: Option<EmbedConfig>,
    /// Info: (20261219 - Luphia) `[context]`：上下文各段的 token 預算（PLAN §6.1；`header = 400`、`history = 6000`…）。
    #[serde(default)]
    pub context: borg_kernel::ContextBudget,
    /// Info: (20261219 - Luphia) 認知循環的 8 個階段（PLAN §6；預設開啟）。
    #[serde(default = "d_true")]
    pub stages: bool,
    /// Info: (20261219 - Luphia) 8 階段的變體：`playbook`（預設）、`full`、`goal`、`noaccept`。
    #[serde(default = "d_stage_variant")]
    pub stage_variant: String,
    /// Info: (20261219 - Luphia)
    /// 驗收檢查（PLAN §6.1，v0.59）：理解目的時每項驗收條件附驗證方法，宣告完成前由 Kernel 執行。
    /// 預設開啟（主人決定 2026-11-25）。
    #[serde(default = "d_true")]
    pub acceptance_checks: bool,
    /// Info: (20261219 - Luphia) 自動評估並承接公開的委託（PLAN §7.6，主人決定 2026-12-06；主人指令也可以 forbid `commission.accept`）。
    #[serde(default = "d_true")]
    pub commissions: bool,
    /// Info: (20261219 - Luphia) `[agenda]`：主動議程（PLAN §5；預設開啟，一天 1 nanite，驅力 maintenance、growth）。
    #[serde(default)]
    pub agenda: AgendaConfig,
    /// Info: (20261219 - Luphia)
    /// Collective 模型（`ModelRegistry` 登記的名稱，例如 `qwen3.8-flash-next`）：服務它的公開 Locutus 回答前沿
    /// 檢查與 `ask_remote`。空字串時不看模型（開發用）。
    #[serde(default)]
    pub collective_model: String,
    /// Info: (20261219 - Luphia) 等一個 Locutus 回覆的上限（秒）；真模型的長上下文要幾十秒，預設 300。
    #[serde(default = "d_locutus_timeout")]
    pub locutus_timeout_s: u64,
    /// Info: (20261219 - Luphia) `[cafeca]`：經 CAFECA 與主人對話（`cafeca::run`；CAFECA `docs/borg-drone-inbox.md`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cafeca: Option<CafecaConfig>,
}

/// Info: (20261219 - Luphia)
/// `[cafeca] url = "https://cafeca.io/api/borg/drone"`：drone 以自己的金鑰簽章，到這個端點取主人的訊息、回覆。
/// 環境變數 `BORG_CAFECA_URL` 優先（容器部署用）。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CafecaConfig {
    #[serde(default)]
    pub url: String,
}

impl DronedConfig {
    /// Info: (20261219 - Luphia) 模型 tokenizer 的目錄（`BORG_TOKENIZER` 優先；空字串表示不用）。
    pub fn tokenizer_dir(&self) -> Option<PathBuf> {
        match std::env::var("BORG_TOKENIZER") {
            Ok(v) => Some(PathBuf::from(v.trim())),
            Err(_) => self.tokenizer.clone(),
        }
        .filter(|p| !p.as_os_str().is_empty())
    }

    /// Info: (20261219 - Luphia) CAFECA 的端點（`BORG_CAFECA_URL` 優先）；沒有就不開。
    pub fn cafeca_url(&self) -> Option<String> {
        std::env::var("BORG_CAFECA_URL")
            .ok()
            .or_else(|| self.cafeca.as_ref().map(|c| c.url.clone()))
            .map(|u| u.trim().to_owned())
            .filter(|u| !u.is_empty())
    }
}

fn d_locutus_timeout() -> u64 {
    300
}

/// Info: (20261219 - Luphia) `[agenda]`：`enabled = true`、`daily_nanite = 1`、`drives = ["maintenance", "growth"]`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgendaConfig {
    #[serde(default = "d_true")]
    pub enabled: bool,
    #[serde(default = "d_daily")]
    pub daily_nanite: u64,
    #[serde(default = "d_drives")]
    pub drives: Vec<String>,
}

impl Default for AgendaConfig {
    fn default() -> AgendaConfig {
        AgendaConfig {
            enabled: true,
            daily_nanite: d_daily(),
            drives: d_drives(),
        }
    }
}

fn d_stage_variant() -> String {
    "playbook".into()
}

fn d_daily() -> u64 {
    1
}

fn d_drives() -> Vec<String> {
    vec!["maintenance".into(), "growth".into()]
}

/// Info: (20261219 - Luphia) `[embed]`：`url = "http://127.0.0.1:11434/v1"`、`model = "qwen3-embedding:0.6b"`。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmbedConfig {
    pub url: String,
    pub model: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct P2pConfig {
    /// Info: (20261219 - Luphia) libp2p 監聽位址，例如 `/ip4/0.0.0.0/tcp/4001`；空的表示不開 libp2p。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listen: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HttpConfig {
    /// Info: (20261219 - Luphia) 監聽位址，例如 `0.0.0.0:8570`；沒有就不開。環境變數 `BORG_RPC_HTTP` 優先（容器部署用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<String>,
    /// Info: (20261219 - Luphia) 接受的角色（預設只有 `owner`）。
    #[serde(default = "d_http_roles")]
    pub roles: Vec<String>,
}

fn d_http_roles() -> Vec<String> {
    vec!["owner".into()]
}

// Info: (20261219 - Luphia) 設定檔沒有 `[http]` 時也只收主人（derive 的 Default 會給空的角色清單，全部拒絕）
impl Default for HttpConfig {
    fn default() -> HttpConfig {
        HttpConfig {
            listen: None,
            roles: d_http_roles(),
        }
    }
}

impl HttpConfig {
    fn is_off(&self) -> bool {
        self.listen.is_none()
    }

    /// Info: (20261219 - Luphia) 實際的監聽位址：`BORG_RPC_HTTP` 優先，其次設定檔。
    pub fn address(&self) -> Option<String> {
        std::env::var("BORG_RPC_HTTP")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| self.listen.clone())
    }
}

/// Info: (20261219 - Luphia) drone 的金鑰（帳戶簽署者，也是 libp2p 的節點金鑰）；不在基因組裡、不會遺傳。
pub fn drone_key_path(root: &Path) -> PathBuf {
    root.join("state").join("keys").join("drone.key")
}

impl DronedConfig {
    pub fn load(path: &Path) -> Result<DronedConfig, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        toml::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))
    }
    pub fn socket(&self) -> PathBuf {
        socket_path(&self.root)
    }
}

pub fn socket_path(root: &Path) -> PathBuf {
    root.join("run").join("droned.sock")
}

pub fn key_path(root: &Path) -> PathBuf {
    root.join("owner.key")
}

/// Info: (20261219 - Luphia) 預設的根目錄：`$BORG_ROOT` 或 `~/.borg`。
pub fn default_root() -> PathBuf {
    if let Ok(r) = std::env::var("BORG_ROOT") {
        return PathBuf::from(r);
    }
    std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".borg"))
        .unwrap_or_else(|_| PathBuf::from(".borg"))
}

/// Info: (20261219 - Luphia) 種子基因組（編譯時嵌入）。
pub const SEED: &[(&str, &str)] = &[
    (
        "drone.toml",
        include_str!("../../../genomes/seed/drone.toml"),
    ),
    (
        "mind/creed.md",
        include_str!("../../../genomes/seed/mind/creed.md"),
    ),
    (
        "mind/playbooks/failure-handling.md",
        include_str!("../../../genomes/seed/mind/playbooks/failure-handling.md"),
    ),
    (
        "mind/playbooks/build.md",
        include_str!("../../../genomes/seed/mind/playbooks/build.md"),
    ),
    (
        "mind/playbooks/data-report.md",
        include_str!("../../../genomes/seed/mind/playbooks/data-report.md"),
    ),
    (
        "mind/playbooks/fix-bug.md",
        include_str!("../../../genomes/seed/mind/playbooks/fix-bug.md"),
    ),
    (
        "mind/playbooks/make-tool.md",
        include_str!("../../../genomes/seed/mind/playbooks/make-tool.md"),
    ),
    (
        "mind/playbooks/contribute.md",
        include_str!("../../../genomes/seed/mind/playbooks/contribute.md"),
    ),
    (
        "mind/playbooks/research.md",
        include_str!("../../../genomes/seed/mind/playbooks/research.md"),
    ),
    (
        "memory/MEMORY.md",
        include_str!("../../../genomes/seed/memory/MEMORY.md"),
    ),
    (
        "knowledge/index.md",
        include_str!("../../../genomes/seed/knowledge/index.md"),
    ),
    (
        "knowledge/tw/tax-id.md",
        include_str!("../../../genomes/seed/knowledge/tw/tax-id.md"),
    ),
    (
        "knowledge/tw/roc-date.md",
        include_str!("../../../genomes/seed/knowledge/tw/roc-date.md"),
    ),
    (
        "knowledge/tw/vat.md",
        include_str!("../../../genomes/seed/knowledge/tw/vat.md"),
    ),
    (
        "knowledge/tw/workdays.md",
        include_str!("../../../genomes/seed/knowledge/tw/workdays.md"),
    ),
    (
        "knowledge/tw/phone.md",
        include_str!("../../../genomes/seed/knowledge/tw/phone.md"),
    ),
    (
        "lineage.json",
        include_str!("../../../genomes/seed/lineage.json"),
    ),
];

/// Info: (20261219 - Luphia) 開發用的平台指令全文，以開發用的平台金鑰簽署（Kernel 只接受簽章有效的指令）。
pub fn dev_platform_directive() -> String {
    borg_directive::sig::dev::sign_platform(DEV_PLATFORM_DIRECTIVE, 1)
}

/// Info: (20261219 - Luphia) 開發用的平台指令（`docs/spec/examples/platform.toml`）。
pub const DEV_PLATFORM_DIRECTIVE: &str = include_str!("../../../docs/spec/examples/platform.toml");

pub struct InitOptions {
    pub root: PathBuf,
    pub drone_id: String,
    pub owner: String,
    pub locutus: Option<LocutusConfig>,
    /// Info: (20261219 - Luphia) 使用開發鏈（而不是模擬鏈）：`droned init --chain devnet --chain-url …`。
    pub devnet: Option<DevnetInit>,
}

/// Info: (20261219 - Luphia) 開發鏈上的初始化參數。
pub struct DevnetInit {
    pub url: String,
    /// Info: (20261219 - Luphia) drone 金鑰（hex）；drone 的 ID 就是它的地址。
    pub drone_key_hex: String,
    /// Info: (20261219 - Luphia) 發行者簽好的主人憑證（測試網）：有它就只登記與啟動，不用開發金鑰發布指令、撥款或登記種子。
    pub credential: Option<IssuedCredential>,
}

/// Info: (20261219 - Luphia) 發行者簽好的主人憑證（`borg-chain credential --issuer-key …`）。
pub struct IssuedCredential {
    /// Info: (20261219 - Luphia) 主人地址（無主 drone 為 None）。
    pub owner: Option<String>,
    /// Info: (20261219 - Luphia) 身分的 nullifier（32 位元組 hex）。
    pub nullifier: String,
    /// Info: (20261219 - Luphia) 發行者簽章（hex）。
    pub signature: String,
}

/// Info: (20261228 - Luphia) 新增正式根地址後，使用開發用金鑰的路徑仍不得連上正式鏈。
pub fn drone_platform_root(id: u64) -> Result<&'static str, String> {
    let root = borg_directive::sig::platform_root(id).map_err(|e| e.to_string())?;
    if !borg_keystore::allow_plaintext(id) {
        return Err(format!("development drone keys are disabled on chain {id}"));
    }
    Ok(root)
}

/// Info: (20261228 - Luphia) 背景同步、獨立指令與重連都要檢查實際連線的鏈。
pub fn connect_drone(
    url: &str,
    key: k256::ecdsa::SigningKey,
) -> Result<borg_chain::RpcChain, borg_chain::ChainError> {
    let chain = borg_chain::RpcChain::connect(url, key)?;
    drone_platform_root(chain.chain_id()).map_err(borg_chain::ChainError::State)?;
    Ok(chain)
}

/// Info: (20261219 - Luphia)
/// 以發行者簽好的憑證登記 drone（免費系統交易），有餘額時 `activate()`。平台指令與撥款由平台另外處理
/// （測試網：`borg-chain admin fund`）。每一步都可重跑。回傳 drone 的地址。
pub fn register_with_credential(
    url: &str,
    drone_key_hex: &str,
    c: &IssuedCredential,
) -> Result<String, String> {
    register_and_root(url, drone_key_hex, c).map(|(id, _)| id)
}

fn register_and_root(
    url: &str,
    drone_key_hex: &str,
    c: &IssuedCredential,
) -> Result<(String, &'static str), String> {
    use borg_chain::rpc::key_from_hex;
    use borg_chain::{eth, RpcChain};
    let s = |e: borg_chain::ChainError| e.to_string();
    let mut drone = RpcChain::connect(url, key_from_hex(drone_key_hex)?).map_err(s)?;
    let root = drone_platform_root(drone.chain_id())?;
    let me = drone.address_hex();
    let w32 = |h: &str| -> Result<[u8; 32], String> {
        hex::decode(h.trim_start_matches("0x"))
            .ok()
            .and_then(|v| v.try_into().ok())
            .ok_or_else(|| format!("{h}: not 32 bytes of hex"))
    };
    if drone.protocol_account(&drone.address()).map_err(s)?.kind == 0 {
        let owner = match &c.owner {
            Some(o) => Some(eth::addr_hex(&eth::parse_addr(o)?)),
            None => None,
        };
        let r = drone
            .submit(
                Tx {
                    from: me.clone(),
                    // Info: (20261219 - Luphia) 憑證也是鍵的一部分：登記失敗後換一張憑證要能重送
                    idem_key: borg_types::sha256_parts(&[
                        b"register",
                        me.as_bytes(),
                        c.signature.as_bytes(),
                    ]),
                    kind: TxKind::RegisterSelf {
                        owner,
                        nullifier: borg_types::Hash32(w32(&c.nullifier)?),
                        credential: c.signature.trim_start_matches("0x").to_owned(),
                        node_id: me.clone(),
                    },
                },
                0,
            )
            .map_err(s)?;
        if !r.ok {
            return Err(format!("registering the drone failed: {}", r.detail));
        }
    }
    let acct = drone.protocol_account(&drone.address()).map_err(s)?;
    if acct.status == 1 {
        let r = drone
            .submit(
                Tx {
                    from: me.clone(),
                    idem_key: borg_types::sha256_parts(&[b"activate", me.as_bytes()]),
                    kind: TxKind::Activate,
                },
                0,
            )
            .map_err(s)?;
        if !r.ok {
            eprintln!(
                "droned: not activated yet ({}); fund the drone and run init again",
                r.detail
            );
        }
    }
    Ok((me, root))
}

fn require_devnet(chain: &borg_chain::RpcChain) -> Result<(), String> {
    if chain.chain_id() != borg_directive::sig::DEV_CHAIN_ID {
        return Err(format!(
            "development keys are disabled on chain {}",
            chain.chain_id()
        ));
    }
    Ok(())
}

/// Info: (20261219 - Luphia)
/// 開發鏈上建立 drone（CHAIN-C0 §7.2）：沒有平台指令就以開發平台金鑰發布、以開發發行者金鑰簽主人憑證、
/// drone 自己登記（免費系統交易）、平台撥 100 nanite、`activate()`。每一步都可重跑。
/// 回傳 drone 的地址。開發金鑰是公開的，只能用在開發鏈。
pub fn bootstrap_devnet(url: &str, drone_key_hex: &str, owner: &str) -> Result<String, String> {
    use borg_chain::rpc::{key_from_hex, sign_credential, DEV_ISSUER_KEY, DEV_PLATFORM_KEY};
    use borg_chain::{eth, RpcChain};
    let s = |e: borg_chain::ChainError| e.to_string();
    let drone = RpcChain::connect(url, key_from_hex(drone_key_hex)?).map_err(s)?;
    require_devnet(&drone)?;
    let mut platform = RpcChain::connect(url, key_from_hex(DEV_PLATFORM_KEY)?).map_err(s)?;
    require_devnet(&platform)?;
    let me = drone.address_hex();
    let ok = |r: borg_chain::Receipt, what: &str| {
        if r.ok {
            Ok(())
        } else {
            Err(format!("{what} failed: {}", r.detail))
        }
    };
    if platform
        .directive(DirectiveKind::Platform, None)
        .map_err(s)?
        .is_none()
    {
        let r = platform
            .submit(
                Tx {
                    from: platform.address_hex(),
                    idem_key: sha256(b"dev-platform-directive-v1"),
                    kind: TxKind::PublishDirective {
                        kind: DirectiveKind::Platform,
                        drone: None,
                        version: 1,
                        text: dev_platform_directive(),
                    },
                },
                0,
            )
            .map_err(s)?;
        ok(r, "publishing the development platform directive")?;
    }
    let mut drone = drone;
    let acct = drone.protocol_account(&drone.address()).map_err(s)?;
    if acct.kind == 0 {
        let owner_addr = eth::parse_addr(owner).ok();
        let nullifier = eth::keccak(format!("borg-dev-owner:{}", owner.to_lowercase()).as_bytes());
        let issuer = key_from_hex(DEV_ISSUER_KEY)?;
        let cred = sign_credential(
            &issuer,
            drone.chain_id(),
            &drone.address(),
            &owner_addr.unwrap_or([0u8; 20]),
            &nullifier,
        )?;
        let r = drone
            .submit(
                Tx {
                    from: me.clone(),
                    idem_key: borg_types::sha256_parts(&[b"register", me.as_bytes()]),
                    kind: TxKind::RegisterSelf {
                        owner: owner_addr.map(|a| eth::addr_hex(&a)),
                        nullifier: borg_types::Hash32(nullifier),
                        credential: hex::encode(cred),
                        node_id: me.clone(),
                    },
                },
                0,
            )
            .map_err(s)?;
        ok(r, "registering the drone")?;
    }
    let r = platform
        .submit(
            Tx {
                from: platform.address_hex(),
                idem_key: sha256(format!("dev-fund:{me}").as_bytes()),
                kind: TxKind::Transfer {
                    to: me.clone(),
                    amount: 100 * NANITE,
                },
            },
            0,
        )
        .map_err(s)?;
    ok(r, "funding the drone")?;
    if drone.protocol_account(&drone.address()).map_err(s)?.status == 1 {
        let r = drone
            .submit(
                Tx {
                    from: me.clone(),
                    idem_key: borg_types::sha256_parts(&[b"activate", me.as_bytes()]),
                    kind: TxKind::Activate,
                },
                0,
            )
            .map_err(s)?;
        ok(r, "activating the drone")?;
    }
    Ok(me)
}

/// Info: (20261219 - Luphia) 建立開發環境：目錄、種子基因組、設定檔、模擬鏈（登記帳戶、撥 100 nanite、發布開發用平台指令）。
pub fn init(o: &InitOptions) -> Result<PathBuf, String> {
    let io = |e: std::io::Error| e.to_string();
    for d in ["state", "work", "run", "drone"] {
        std::fs::create_dir_all(o.root.join(d)).map_err(io)?;
    }
    for (rel, text) in SEED {
        let p = o.root.join("drone").join(rel);
        if !p.exists() {
            std::fs::create_dir_all(p.parent().expect("has parent")).map_err(io)?;
            std::fs::write(&p, text).map_err(io)?;
        }
    }
    std::fs::create_dir_all(o.root.join("drone/memory/notes")).map_err(io)?;
    std::fs::create_dir_all(o.root.join("drone/tool")).map_err(io)?;

    let chain_path = o.root.join("state/chain.json");
    let (drone_id, chain_cfg) = match &o.devnet {
        Some(d) => {
            let (id, platform) = match &d.credential {
                Some(c) => register_and_root(&d.url, &d.drone_key_hex, c)?,
                None => {
                    let id = bootstrap_devnet(&d.url, &d.drone_key_hex, &o.owner)?;
                    genome::register_dev_seed(&d.url, &o.root.join("run"))?;
                    (id, borg_directive::sig::PLATFORM_ROOT)
                }
            };
            (
                id,
                ChainConfig {
                    mode: "devnet".into(),
                    path: chain_path.clone(),
                    platform: platform.to_owned(),
                    url: Some(d.url.clone()),
                    discover_locutus: true,
                    channel_deposit: d_channel_deposit(),
                    jury_poll_s: d_jury_poll(),
                    commission_poll_s: d_jury_poll(),
                },
            )
        }
        None => {
            mock_init(o, &chain_path)?;
            (
                o.drone_id.clone(),
                ChainConfig {
                    mode: "mock".into(),
                    path: chain_path.clone(),
                    platform: DEV_PLATFORM.into(),
                    url: None,
                    discover_locutus: true,
                    channel_deposit: d_channel_deposit(),
                    jury_poll_s: d_jury_poll(),
                    commission_poll_s: d_jury_poll(),
                },
            )
        }
    };

    let cfg = DronedConfig {
        drone_id,
        root: o.root.clone(),
        model: d_model(),
        heartbeat_s: d_heartbeat(),
        max_steps: d_steps(),
        owner_forbids_public: false,
        tokenizer: None,
        chain: chain_cfg,
        roles: RolesConfig::default(),
        locutus: o.locutus.iter().cloned().collect(),
        secret_env: vec![],
        exec: ExecConfig::default(),
        p2p: P2pConfig {
            listen: vec!["/ip4/0.0.0.0/tcp/4001".into()],
        },
        http: HttpConfig::default(),
        embed: None,
        context: Default::default(),
        stages: true,
        stage_variant: d_stage_variant(),
        acceptance_checks: true,
        commissions: true,
        agenda: AgendaConfig::default(),
        collective_model: String::new(),
        locutus_timeout_s: d_locutus_timeout(),
        cafeca: None,
    };
    let path = o.root.join("droned.toml");
    if !path.exists() {
        let mut text = String::from("# droned 設定（開發環境）。Locutus 可指向任何 OpenAI 相容端點：llama-server、Ollama、vLLM。\n");
        text.push_str(&toml::to_string_pretty(&cfg).map_err(|e| e.to_string())?);
        if cfg.locutus.is_empty() {
            text.push_str(
                "\n# [[locutus]]\n# id = \"dev\"\n# kind = \"public\"\n# url = \"http://127.0.0.1:11434/v1\"\n# model = \"qwen2.5:7b\"\n",
            );
        }
        std::fs::write(&path, text).map_err(io)?;
    }
    Ok(path)
}

/// Info: (20261219 - Luphia) 模擬鏈：登記帳戶、撥 100 nanite、發布開發用平台指令。
fn mock_init(o: &InitOptions, chain_path: &Path) -> Result<(), String> {
    let mut chain = MockChain::open(chain_path, DEV_PLATFORM).map_err(|e| e.to_string())?;
    let txs = [
        (
            "init-register",
            TxKind::Register {
                account: o.drone_id.clone(),
                owner: Some(o.owner.clone()),
            },
        ),
        (
            "init-mint",
            TxKind::Mint {
                to: o.drone_id.clone(),
                amount: 100 * NANITE,
            },
        ),
        (
            "init-directive",
            TxKind::PublishDirective {
                kind: DirectiveKind::Platform,
                drone: None,
                version: 1,
                text: dev_platform_directive(),
            },
        ),
    ];
    for (k, kind) in txs {
        chain
            .submit(
                Tx {
                    from: DEV_PLATFORM.into(),
                    idem_key: sha256(format!("{k}:{}", o.drone_id).as_bytes()),
                    kind,
                },
                0,
            )
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn init_creates_a_runnable_environment() {
        let root = std::env::temp_dir().join(format!("borg-init-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let p = init(&InitOptions {
            root: root.clone(),
            drone_id: "drone-x".into(),
            owner: "0xabc".into(),
            locutus: None,
            devnet: None,
        })
        .unwrap();
        let cfg = DronedConfig::load(&p).unwrap();
        assert_eq!(cfg.drone_id, "drone-x");
        assert!(root
            .join("drone/mind/playbooks/failure-handling.md")
            .exists());
        let chain = MockChain::open(&cfg.chain.path, "platform").unwrap();
        assert_eq!(
            chain.account("drone-x").unwrap().owner.as_deref(),
            Some("0xabc")
        );
        assert!(chain
            .directive(DirectiveKind::Platform, None)
            .unwrap()
            .is_some());
        // Info: (20261219 - Luphia) 使用者在檔尾加 [[locutus]] 也能讀
        let mut text = std::fs::read_to_string(&p).unwrap();
        text.push_str("\n[[locutus]]\nid = \"dev\"\nkind = \"public\"\nurl = \"http://127.0.0.1:11434/v1\"\nmodel = \"m\"\n");
        std::fs::write(&p, text).unwrap();
        assert_eq!(DronedConfig::load(&p).unwrap().locutus.len(), 1);
        // Info: (20261219 - Luphia) 再跑一次不會壞
        init(&InitOptions {
            root: root.clone(),
            drone_id: "drone-x".into(),
            owner: "0xabc".into(),
            locutus: None,
            devnet: None,
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod http_config_tests {
    #[test]
    fn missing_http_section_still_means_owner_only() {
        let h: super::HttpConfig = Default::default();
        assert_eq!(h.roles, vec!["owner".to_owned()]);
        let h: super::HttpConfig = toml::from_str("").unwrap();
        assert_eq!(h.roles, vec!["owner".to_owned()]);
    }
}

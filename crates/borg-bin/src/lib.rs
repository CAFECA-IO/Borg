//! `droned` 的設定、目錄配置與 `droned init`（開發環境）。

use borg_chain::{Chain, DirectiveKind, MockChain, Tx, TxKind};
use borg_types::{sha256, NANITE};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 開發用的模擬鏈上，平台的地址。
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
    /// `mock`：模擬鏈（鏈 C1 交付前的唯一選項）。
    pub mode: String,
    pub path: PathBuf,
    pub platform: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct RolesConfig {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub platform: Vec<String>,
    /// 沒寫時以鏈上帳戶登錄的主人為準。
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LocutusConfig {
    pub id: String,
    /// `public`、`private` 或 `offline`。
    pub kind: String,
    /// OpenAI 相容端點，例如 `http://127.0.0.1:8080/v1`（`gguf` 有值時不用）。
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub model: String,
    /// `kind = "offline"` 時可改用內嵌的 llama.cpp 直接載入 GGUF（需以 `--features offline-llama` 建置）。
    #[serde(default)]
    pub gguf: Option<PathBuf>,
    /// 內嵌模型的上下文長度（預設 4096）。
    #[serde(default)]
    pub n_ctx: Option<u32>,
    /// 內嵌模型放到 GPU 的層數；0 表示只用 CPU。沒寫時用 llama.cpp 的預設（有 GPU 就全放）。
    #[serde(default)]
    pub gpu_layers: Option<u32>,
    #[serde(default)]
    pub api_key_env: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExecConfig {
    /// 模型的 `run` 也在沙箱內執行（需要 Linux 的 user namespace 與 Landlock）。
    #[serde(default)]
    pub sandbox: bool,
    /// 沙箱內可以連的網域（經出口代理）；空的表示完全不能連網。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_domains: Vec<String>,
    /// 主人授權的私有網段（例如 `192.168.1.0/24`）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow_cidrs: Vec<String>,
    /// 憑證：子程序的環境變數只拿到假值，代理送往 `domain` 時才換成真值（HTTP 與 HTTPS）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub credential: Vec<CredentialConfig>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CredentialConfig {
    /// 真值所在的環境變數（droned 的環境）；子程序看到同名變數，值是假值。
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
    pub chain: ChainConfig,
    #[serde(default)]
    pub roles: RolesConfig,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locutus: Vec<LocutusConfig>,
    /// 值視為 secret 的環境變數名稱：任何 Locutus 都不送（LOCUTUS §7）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secret_env: Vec<String>,
    #[serde(default)]
    pub exec: ExecConfig,
    #[serde(default)]
    pub p2p: P2pConfig,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct P2pConfig {
    /// libp2p 監聽位址，例如 `/ip4/0.0.0.0/tcp/4001`；空的表示不開 libp2p。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listen: Vec<String>,
}

/// drone 的金鑰（帳戶簽署者，也是 libp2p 的節點金鑰）；不在基因組裡、不會遺傳。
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

/// 預設的根目錄：`$BORG_ROOT` 或 `~/.borg`。
pub fn default_root() -> PathBuf {
    if let Ok(r) = std::env::var("BORG_ROOT") {
        return PathBuf::from(r);
    }
    std::env::var("HOME")
        .map(|h| PathBuf::from(h).join(".borg"))
        .unwrap_or_else(|_| PathBuf::from(".borg"))
}

/// 種子基因組（編譯時嵌入）。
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
        "memory/MEMORY.md",
        include_str!("../../../genomes/seed/memory/MEMORY.md"),
    ),
    (
        "knowledge/index.md",
        include_str!("../../../genomes/seed/knowledge/index.md"),
    ),
    (
        "lineage.json",
        include_str!("../../../genomes/seed/lineage.json"),
    ),
];

/// 開發用的平台指令（`docs/spec/examples/platform.toml`）。
pub const DEV_PLATFORM_DIRECTIVE: &str = include_str!("../../../docs/spec/examples/platform.toml");

pub struct InitOptions {
    pub root: PathBuf,
    pub drone_id: String,
    pub owner: String,
    pub locutus: Option<LocutusConfig>,
}

/// 建立開發環境：目錄、種子基因組、設定檔、模擬鏈（登記帳戶、撥 100 nanite、發布開發用平台指令）。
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
    let mut chain = MockChain::open(&chain_path, DEV_PLATFORM).map_err(|e| e.to_string())?;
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
                text: DEV_PLATFORM_DIRECTIVE.into(),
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

    let cfg = DronedConfig {
        drone_id: o.drone_id.clone(),
        root: o.root.clone(),
        model: d_model(),
        heartbeat_s: d_heartbeat(),
        max_steps: d_steps(),
        owner_forbids_public: false,
        chain: ChainConfig {
            mode: "mock".into(),
            path: chain_path,
            platform: DEV_PLATFORM.into(),
        },
        roles: RolesConfig::default(),
        locutus: o.locutus.iter().cloned().collect(),
        secret_env: vec![],
        exec: ExecConfig::default(),
        p2p: P2pConfig {
            listen: vec!["/ip4/0.0.0.0/tcp/4001".into()],
        },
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
        assert!(chain.directive(DirectiveKind::Platform, None).is_some());
        // 使用者在檔尾加 [[locutus]] 也能讀
        let mut text = std::fs::read_to_string(&p).unwrap();
        text.push_str("\n[[locutus]]\nid = \"dev\"\nkind = \"public\"\nurl = \"http://127.0.0.1:11434/v1\"\nmodel = \"m\"\n");
        std::fs::write(&p, text).unwrap();
        assert_eq!(DronedConfig::load(&p).unwrap().locutus.len(), 1);
        // 再跑一次不會壞
        init(&InitOptions {
            root: root.clone(),
            drone_id: "drone-x".into(),
            owner: "0xabc".into(),
            locutus: None,
        })
        .unwrap();
        let _ = std::fs::remove_dir_all(&root);
    }
}

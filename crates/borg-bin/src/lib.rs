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
    #[serde(default)]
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
    /// OpenAI 相容端點，例如 `http://127.0.0.1:8080/v1`。
    pub url: String,
    pub model: String,
    #[serde(default)]
    pub api_key_env: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ExecConfig {
    /// 模型的 `run` 也在沙箱內執行（需要 Linux 的 user namespace 與 Landlock）。
    #[serde(default)]
    pub sandbox: bool,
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
    #[serde(default)]
    pub locutus: Vec<LocutusConfig>,
    /// 值視為 secret 的環境變數名稱：任何 Locutus 都不送（LOCUTUS §7）。
    #[serde(default)]
    pub secret_env: Vec<String>,
    #[serde(default)]
    pub exec: ExecConfig,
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

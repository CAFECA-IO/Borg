//! Info: (20261219 - Luphia)
//! `locutusd`：Locutus 節點。
//!
//! ```text
//! locutusd init --config locutus.toml           # 產生節點金鑰（帳戶金鑰），印出地址與節點 ID
//! locutusd register --config locutus.toml       # 在開發鏈的 LocutusRegistry 登記端點與模型價格
//! locutusd run --config locutus.toml            # 提供 /borg/locutus/1
//! locutusd audit --config locutus.toml EVIDENCE.json --accused 0x… [--scorer http://127.0.0.1:8090] [--case N]
//!                                                # 似然稽核（llama.cpp 伺服器逐 token 計分；--case 時投票）
//! ```
//!
//! 設定（TOML）：
//!
//! ```toml
//! key_file     = "locutus.key"                     # 帳戶金鑰：v3 keystore（init 產生，權限 600）
//! # password_seal = "password.seal"                 # 封存在本機 TPM 的 keystore 密碼（borg-chain seal-password）；
//!                                                   # 沒有時在終端機輸入。明文 hex 只在開發鏈或沒有 chain_url 時接受（PLAN §11.5）
//! # password_env = "LOCUTUS_KEYSTORE_PASSWORD"      # 容器內沒有 TPM 與終端機時：keystore 密碼取自這個環境變數。
//!                                                   # 只有沒有 chain_url 的節點可以用（只供應平台）；用了就不接受明文金鑰
//! listen       = ["/ip4/0.0.0.0/tcp/4710"]
//! announce     = "/ip4/211.22.118.147/tcp/4710"     # 登記到鏈上的位址（會加上 /p2p/<節點 ID>）
//! model        = "qwen3.8-flash-next-iq3_s"          # 服務的模型 id
//! model_sha256 = "…"                                # 模型檔的 sha256，簽進每個回覆
//! backend_url  = "http://127.0.0.1:8080/v1"          # OpenAI 相容的推論伺服器（Strata、llama.cpp…）
//! backend_model = "qwen3.8-flash-next-iq3_s"
//! # reasoning_effort = "none"
//! # vision      = true                              # 模型能看圖片（look）
//! # private_owner = "0x…"                           # 私有模式：只服務這個主人的 drone
//! # chain_url = "http://127.0.0.1:8545"              # register 與私有模式查主人用
//! # allow     = ["0x…"]                             # 送出者白名單（不經鏈；空的話不限制）
//! # [platform]                                      # 成為平台的模型供應節點（spec/locutus-platform-link.md）
//! # url     = "wss://platform.example/locutus/link" # 節點主動連到平台；平台後台登錄這個節點的地址後才派單
//! # hub     = "platform.example"                    # 集線器的名稱；不寫的話是 url 的主機名稱，名稱不符就不簽
//! # slots   = 1                                     # 後端同時處理幾個請求
//! # formats = ["openai", "anthropic"]               # 後端支援的格式（Strata 兩種都有；Ollama 只有 openai）
//! # context = 65536
//! # wait_ready = true                               # 後端就緒才連平台，連線中後端停了就斷線（不能和 [on_demand] 一起用）
//! # ready_match = "loaded"                          # 就緒檢查：GET {backend_url}/models 含這段文字（不寫的話成功就算）
//! # stop_grace_s = 30                               # 收到 SIGTERM 後等進行中的請求幾秒，逾時的回 fail
//! # [on_demand]                                     # 有請求才啟動後端、閒置後停止（釋出顯示記憶體）
//! # start = "sudo /srv/strata/start.sh"
//! # stop  = "sudo /srv/strata/stop.sh"
//! # idle_s = 600                                    # 閒置多久停止
//! # ready_match = "loaded"                          # GET {backend_url}/models 含這段文字才算就緒
//! # activity_file = "/srv/strata/serve.log"         # 後端被直接使用時也算使用中
//! meter_file   = "meter.json"
//! # voucher_file = "vouchers.json"                  # 付費模式：收下的憑證；有 chain_url 時每 redeem_every_s 秒兌付
//! # unpaid_limit = 200000                           # 付費模式（有 chain_url、價格不是 0）：先用後付的額度（micro-nanite）；
//!                                                   # 送出者要有對本節點開啟的推論通道，欠款超過額度就拒絕
//! # payment_tolerance_pct = 20                      # drone 以自己重算的 token 數付款，容許少付的比例
//! timeout_s    = 300
//! [price]                                           # 每百萬 token 的 micro-nanite
//! input_per_mtok = 0
//! cached_per_mtok = 0
//! output_per_mtok = 0
//! cache_ttl_s = 300
//! ```

use borg_chain::rpc::{key_from_hex, ModelEntry, RpcChain};
use borg_chain::Chain;
use borg_llm::http::HttpLocutus;
use borg_llm::{Price, Route};
use borg_locutus::server::{Config, LocutusServer, OwnerOf};
use borg_rpc::auth::Key;
use libp2p::Multiaddr;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Deserialize)]
struct Cfg {
    key_file: PathBuf,
    #[serde(default)]
    password_seal: Option<PathBuf>,
    /// Info: (20261219 - Luphia) keystore 密碼取自這個環境變數（PLAN §11.5 的例外：沒有 TPM 與終端機的容器、只供應平台的節點）。
    #[serde(default)]
    password_env: Option<String>,
    listen: Vec<String>,
    #[serde(default)]
    announce: Option<String>,
    model: String,
    model_sha256: String,
    backend_url: String,
    backend_model: String,
    #[serde(default)]
    reasoning_effort: Option<String>,
    /// Info: (20261219 - Luphia) 模型能看圖片（登記時宣告；帶圖片的請求只有這種 Locutus 接受）。
    #[serde(default)]
    vision: bool,
    #[serde(default)]
    private_owner: Option<String>,
    #[serde(default)]
    chain_url: Option<String>,
    #[serde(default)]
    allow: Vec<String>,
    #[serde(default)]
    meter_file: Option<PathBuf>,
    /// Info: (20261219 - Luphia) 收下的付費憑證（JSON）；有 `chain_id` 時，每 `redeem_every_s` 秒兌付各通道最新的一張。
    #[serde(default)]
    voucher_file: Option<PathBuf>,
    #[serde(default = "default_redeem_every")]
    redeem_every_s: u64,
    /// Info: (20261219 - Luphia) 付費模式先用後付的額度（micro-nanite）。
    #[serde(default)]
    unpaid_limit: Option<u64>,
    #[serde(default)]
    payment_tolerance_pct: Option<u8>,
    #[serde(default = "default_timeout")]
    timeout_s: u64,
    #[serde(default)]
    price: Option<Price>,
    /// Info: (20261219 - Luphia) 按需載入：有請求才啟動後端，閒置後停止（釋出顯示記憶體）。
    #[serde(default)]
    on_demand: Option<borg_locutus::ondemand::OnDemandConfig>,
    /// Info: (20261219 - Luphia) 平台連線：成為平台模型轉接的供應節點（spec/locutus-platform-link.md）。
    #[serde(default)]
    platform: Option<PlatformCfg>,
}

#[derive(Deserialize)]
struct PlatformCfg {
    /// Info: (20261219 - Luphia) 集線器位址，由平台公布，例如 `wss://<平台>/locutus/link`。
    url: String,
    /// Info: (20261219 - Luphia) 集線器的名稱（challenge 的 `hub`）；不寫的話是 `url` 的主機名稱。名稱不符時節點不簽 hello。
    #[serde(default)]
    hub: Option<String>,
    /// Info: (20261219 - Luphia) 同時處理幾個請求（後端的並行數；Strata 預設 1）。
    #[serde(default = "one")]
    slots: usize,
    /// Info: (20261219 - Luphia) 後端支援的格式：`openai`（`chat/completions`）、`anthropic`（`messages`）。
    #[serde(default = "openai_only")]
    formats: Vec<String>,
    /// Info: (20261219 - Luphia) 模型的上下文長度（顯示給平台）。
    #[serde(default)]
    context: Option<u64>,
    /// Info: (20261219 - Luphia) 後端需要的金鑰（Strata `--api-key`）；也可以用環境變數 `LOCUTUS_BACKEND_KEY`。
    #[serde(default)]
    backend_key: Option<String>,
    /// Info: (20261219 - Luphia) 後端就緒才連平台；連線中後端停了就斷線，就緒後再連。
    #[serde(default)]
    wait_ready: bool,
    /// Info: (20261219 - Luphia) 就緒檢查：`GET {backend_url}/models` 成功，且回應包含這段文字（有設定時）。
    #[serde(default)]
    ready_match: Option<String>,
    /// Info: (20261219 - Luphia) 收到 SIGTERM／SIGINT 後等進行中的請求幾秒（預設 30）。
    #[serde(default = "default_grace")]
    stop_grace_s: u64,
}

fn default_grace() -> u64 {
    30
}

/// Info: (20261219 - Luphia) 就緒檢查：`GET {backend_url}/models` 成功，且回應包含 `want`（有的話）。後端要金鑰時帶上 `key`。
fn models_probe(
    backend_url: &str,
    want: Option<String>,
    key: Option<String>,
) -> impl Fn() -> bool + Send + Sync {
    let url = format!("{}/models", backend_url.trim_end_matches('/'));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(5)))
        .build()
        .into();
    move || {
        let mut req = agent.get(&url);
        if let Some(k) = &key {
            req = req.header("authorization", &format!("Bearer {k}"));
        }
        let Ok(mut r) = req.call() else {
            return false;
        };
        let body = r.body_mut().read_to_string().unwrap_or_default();
        want.as_deref().is_none_or(|w| body.contains(w))
    }
}

/// Info: (20261219 - Luphia) 等 SIGTERM 或 SIGINT。
fn wait_for_signal() -> Result<(), String> {
    use tokio::signal::unix::{signal, SignalKind};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    rt.block_on(async {
        let mut term = signal(SignalKind::terminate()).map_err(|e| e.to_string())?;
        let mut int = signal(SignalKind::interrupt()).map_err(|e| e.to_string())?;
        tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
        Ok(())
    })
}

fn one() -> usize {
    1
}

fn openai_only() -> Vec<String> {
    vec!["openai".into()]
}

fn default_timeout() -> u64 {
    300
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn default_redeem_every() -> u64 {
    3600
}

fn load(args: &[String]) -> Result<(Cfg, PathBuf), String> {
    let p = PathBuf::from(flag(args, "--config").unwrap_or_else(|| "locutus.toml".into()));
    let text = std::fs::read_to_string(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    let cfg: Cfg = toml::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))?;
    let base = p.parent().map(Path::to_path_buf).unwrap_or_default();
    Ok((cfg, base))
}

fn rel(base: &Path, p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base.join(p)
    }
}

/// Info: (20261219 - Luphia) keystore 密碼的來源。環境變數只給沒有 `chain_url` 的節點：這把金鑰不持有鏈上的資產，只簽 hello 與收據。
fn with_password<T>(
    cfg: &Cfg,
    base: &Path,
    f: impl FnOnce(&borg_keystore::Password) -> Result<T, String>,
) -> Result<T, String> {
    if let Some(name) = &cfg.password_env {
        if cfg.chain_url.is_some() {
            return Err(
                "password_env is only for nodes without chain_url (PLAN §11.5); use password_seal"
                    .into(),
            );
        }
        if cfg.password_seal.is_some() {
            return Err("set password_seal or password_env, not both".into());
        }
        return f(&borg_keystore::Password::Env(name));
    }
    let seal = cfg.password_seal.as_ref().map(|s| rel(base, s));
    f(&borg_keystore::Password::from_seal(seal.as_deref()))
}

/// Info: (20261219 - Luphia) Plaintext key files: without a chain (development) or on a development chain only.
fn plaintext_ok(cfg: &Cfg) -> Result<bool, String> {
    let Some(url) = &cfg.chain_url else {
        return Ok(true);
    };
    let body = ureq::post(url)
        .header("content-type", "application/json")
        .send(r#"{"jsonrpc":"2.0","id":1,"method":"eth_chainId","params":[]}"#)
        .map_err(|e| format!("{url}: {e}"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("{url}: {e}"))?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| format!("{url}: {e}"))?;
    let id = v["result"]
        .as_str()
        .and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())
        .ok_or(format!("{url}: no chain id"))?;
    Ok(borg_keystore::allow_plaintext(id))
}

fn key(cfg: &Cfg, base: &Path) -> Result<Key, String> {
    let p = rel(base, &cfg.key_file);
    let text = std::fs::read_to_string(&p)
        .map_err(|e| format!("{}: {e} (run locutusd init)", p.display()))?;
    // Info: (20261219 - Luphia) 用環境變數的密碼時一律要 keystore，不接受明文金鑰檔
    let plain =
        cfg.password_env.is_none() && !borg_keystore::is_keystore(&text) && plaintext_ok(cfg)?;
    drop(text);
    let k = with_password(cfg, base, |pw| borg_keystore::load_secret(&p, pw, plain))?;
    if let Some(name) = &cfg.password_env {
        // Info: (20261219 - Luphia) 讀完就從自己的環境拿掉，之後啟動的子程序拿不到
        std::env::remove_var(name);
        eprintln!(
            "warning: the keystore password comes from the environment; this key is not hardware-protected"
        );
    }
    Key::from_hex(&hex::encode(*k)).map_err(|e| e.to_string())
}

fn init(args: &[String]) -> Result<(), String> {
    let (cfg, base) = load(args)?;
    let p = rel(&base, &cfg.key_file);
    if !p.exists() {
        let k = Key::generate().map_err(|e| e.to_string())?;
        let secret = unhex(&k.to_hex())?;
        let addr = hex::decode(k.address().trim_start_matches("0x")).map_err(|e| e.to_string())?;
        let pw = with_password(&cfg, &base, |pw| {
            pw.get(&format!("new key {}", p.display()))
        })?;
        let v = borg_keystore::v3::encrypt(
            &secret,
            &addr,
            &pw,
            borg_keystore::v3::LOG_N,
            serde_json::json!({}),
        )?;
        borg_keystore::write_new_private(&p, format!("{v}\n").as_bytes())?;
    }
    let k = key(&cfg, &base)?;
    println!("address {}", k.address());
    println!("node id {}", borg_rpc::p2p::peer_id(&k)?);
    Ok(())
}

fn endpoint(cfg: &Cfg, k: &Key) -> Result<String, String> {
    let a = cfg
        .announce
        .as_deref()
        .ok_or("announce is required to register")?;
    let ma: Multiaddr = a.parse().map_err(|e| format!("announce {a}: {e}"))?;
    Ok(ma
        .with_p2p(borg_rpc::p2p::peer_id(k)?)
        .map_err(|a| format!("{a} already has /p2p"))?
        .to_string())
}

fn register(args: &[String]) -> Result<(), String> {
    let (cfg, base) = load(args)?;
    let k = key(&cfg, &base)?;
    let url = cfg
        .chain_url
        .as_deref()
        .ok_or("chain_url is required to register")?;
    let chain = RpcChain::connect(url, key_from_hex(&k.to_hex())?).map_err(|e| e.to_string())?;
    let ep = endpoint(&cfg, &k)?;
    let p = cfg.price.unwrap_or(Price {
        input_per_mtok: 0,
        cached_per_mtok: 0,
        output_per_mtok: 0,
        cache_ttl_s: 300,
    });
    chain
        .register_locutus(
            &ep,
            cfg.private_owner.is_some(),
            cfg.vision,
            &ModelEntry {
                model: cfg.model.clone(),
                input_price: u128::from(p.input_per_mtok),
                cached_price: u128::from(p.cached_per_mtok),
                output_price: u128::from(p.output_per_mtok),
                cache_ttl: p.cache_ttl_s,
            },
        )
        .map_err(|e| e.to_string())?;
    println!("registered {} serving {} at {ep}", k.address(), cfg.model);
    Ok(())
}

/// Info: (20261219 - Luphia)
/// 似然稽核（LOCUTUS §6）：以自己的後端（同一個登記的模型）計算證據中輸出 token 的名次。
/// `locutusd audit --config locutus.toml EVIDENCE.json… --accused 0x… [--scorer URL] [--case N]`：印出每份與合併的判定；有 `--case` 時
/// 以 `attest(case, 1|2)` 投票（不符的檢舉案件，CHAIN.md §4.11）。
fn audit(args: &[String]) -> Result<(), String> {
    use borg_locutus::audit::{self as au, Evidence, LlamaRanker};
    let (cfg, base) = load(args)?;
    let files: Vec<&String> = args
        .iter()
        .skip(1)
        .filter(|a| a.ends_with(".json"))
        .collect();
    if files.is_empty() {
        return Err("usage: locutusd audit --config locutus.toml EVIDENCE.json… --accused 0x… [--scorer URL] [--case N]".into());
    }
    let accused = flag(args, "--accused").ok_or("--accused 0x… is required")?;
    let chain = match &cfg.chain_url {
        Some(url) => {
            let k = key(&cfg, &base)?;
            Some(RpcChain::connect(url, key_from_hex(&k.to_hex())?).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let ratio = match &chain {
        Some(c) => c
            .param("locutus.fraud_ratio")
            .map(|v| v as u32)
            .unwrap_or(au::FRAUD_RATIO_BP),
        None => au::FRAUD_RATIO_BP,
    };
    // Info: (20261219 - Luphia) 稽核用的後端：可逐 token 計分的 llama.cpp 伺服器（`--scorer URL`；主人決定 2026-11-19），預設是自己的後端
    let scorer = flag(args, "--scorer").unwrap_or_else(|| cfg.backend_url.clone());
    let mut ranker = LlamaRanker::new(
        scorer.trim_end_matches('/').trim_end_matches("/v1"),
        Duration::from_secs(cfg.timeout_s.max(30)),
    );
    // Info: (20261219 - Luphia) 每份證據各自判定，最後合併（同一個 Locutus 的多筆稽核一起算比例）
    let mut all = Vec::new();
    for f in &files {
        let ev: Evidence =
            serde_json::from_str(&std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?)
                .map_err(|e| format!("{f}: {e}"))?;
        let v = au::audit(&ev, &accused, Some(&cfg.model_sha256), &mut ranker, ratio)
            .map_err(|e| format!("{f}: {e}"))?;
        println!(
            "{f} {}",
            serde_json::to_string(&v).map_err(|e| e.to_string())?
        );
        all.push(v);
    }
    let v = au::combine(&all, ratio);
    println!(
        "combined {}",
        serde_json::to_string(&v).map_err(|e| e.to_string())?
    );
    if let Some(case) = flag(args, "--case") {
        let case: u64 = case.parse().map_err(|_| "--case must be a number")?;
        let c = chain.ok_or("chain_url is required to vote")?;
        let mut data = borg_chain::eth::selector("attest(uint64,uint8)").to_vec();
        data.extend_from_slice(&borg_chain::eth::word_u128(case as u128));
        data.extend_from_slice(&borg_chain::eth::word_u128(v.option as u128));
        let r = c
            .send(
                borg_chain::rpc::PROTOCOL,
                0,
                data,
                borg_types::sha256_parts(&[b"audit", &case.to_be_bytes()]),
                false,
            )
            .map_err(|e| e.to_string())?;
        if !r.ok {
            return Err(format!("attest: {}", r.detail));
        }
        println!(
            "attested case {case}: {}",
            if v.option == au::MATCH {
                "match"
            } else {
                "mismatch"
            }
        );
    }
    Ok(())
}

fn run(args: &[String]) -> Result<(), String> {
    let (cfg, base) = load(args)?;
    let k = key(&cfg, &base)?;
    let mut backend = HttpLocutus::new(
        "backend",
        Route::Public,
        cfg.backend_url.clone(),
        cfg.backend_model.clone(),
    );
    if let Some(e) = &cfg.reasoning_effort {
        backend = backend.with_reasoning_effort(e.clone());
    }
    // Info: (20261219 - Luphia) 後端的金鑰（平台連線與就緒檢查用）：`[platform] backend_key` 或環境變數 `LOCUTUS_BACKEND_KEY`
    let backend_key: Option<String> = cfg
        .platform
        .as_ref()
        .and_then(|p| p.backend_key.clone())
        .or_else(|| std::env::var("LOCUTUS_BACKEND_KEY").ok());
    let mut on_demand_ctl: Option<Arc<borg_locutus::ondemand::Control>> = None;
    let backend: Box<dyn borg_llm::pool::Locutus> = match &cfg.on_demand {
        None => Box::new(backend),
        Some(od) => {
            let probe: borg_locutus::ondemand::Probe = Box::new(models_probe(
                &cfg.backend_url,
                od.ready_match.clone(),
                backend_key.clone(),
            ));
            let ctl = borg_locutus::ondemand::Control::new(
                od.clone(),
                probe,
                borg_locutus::ondemand::shell(),
            );
            println!(
                "  on demand: backend {} now; stops after {} s idle",
                if ctl.is_up() { "running" } else { "stopped" },
                od.idle_s
            );
            ctl.watch(Duration::from_secs(30));
            on_demand_ctl = Some(ctl.clone());
            Box::new(borg_locutus::ondemand::OnDemand::new(
                Box::new(backend),
                ctl,
            ))
        }
    };
    let owner_of: Option<OwnerOf> = match (&cfg.private_owner, &cfg.chain_url) {
        (Some(_), Some(url)) => {
            let chain =
                RpcChain::connect(url, key_from_hex(&k.to_hex())?).map_err(|e| e.to_string())?;
            let chain = Mutex::new(chain);
            Some(Box::new(move |a: &str| {
                chain
                    .lock()
                    .ok()
                    .and_then(|c| c.account(a))
                    .and_then(|acct| acct.owner)
            }))
        }
        (Some(_), None) => return Err("private_owner needs chain_url to look up owners".into()),
        _ => None,
    };
    // Info: (20261219 - Luphia) 付費模式：有鏈就收下憑證並定期兌付（CHAIN.md §4.11；開發鏈的免費模式不會收到憑證）
    let redeemer = match &cfg.chain_url {
        Some(url) => {
            Some(RpcChain::connect(url, key_from_hex(&k.to_hex())?).map_err(|e| e.to_string())?)
        }
        None => None,
    };
    let server = LocutusServer::new(
        Config {
            model: cfg.model.clone(),
            model_sha256: cfg.model_sha256.clone(),
            vision: cfg.vision,
            private_owner: cfg.private_owner.clone(),
            allow: cfg.allow.clone(),
            timeout: Duration::from_secs(cfg.timeout_s),
            meter_file: cfg.meter_file.as_ref().map(|p| rel(&base, p)),
            chain_id: redeemer.as_ref().map(|c| c.chain_id()),
            voucher_file: Some(rel(
                &base,
                cfg.voucher_file
                    .as_deref()
                    .unwrap_or(Path::new("vouchers.json")),
            )),
        },
        k256::ecdsa::SigningKey::from_slice(&k.secret_bytes()).map_err(|e| e.to_string())?,
        backend,
        owner_of,
    );
    // Info: (20261219 - Luphia) 付費模式：有鏈、價格不是 0 時，送出者要有開啟的推論通道，欠款不能超過額度（私有模式服務主人自己的 drone，不收費）
    let priced = cfg
        .price
        .as_ref()
        .is_some_and(|p| p.input_per_mtok > 0 || p.cached_per_mtok > 0 || p.output_per_mtok > 0);
    let server = match (&cfg.chain_url, &cfg.price) {
        (Some(url), Some(price)) if priced && cfg.private_owner.is_none() => {
            let chain =
                RpcChain::connect(url, key_from_hex(&k.to_hex())?).map_err(|e| e.to_string())?;
            let me = borg_chain::eth::parse_addr(&k.address()).map_err(|e| e.to_string())?;
            let chain = Mutex::new(chain);
            let d = borg_locutus::server::Payment::default();
            let p = borg_locutus::server::Payment {
                price: *price,
                unpaid_limit: cfg.unpaid_limit.unwrap_or(d.unpaid_limit),
                tolerance_pct: cfg.payment_tolerance_pct.unwrap_or(d.tolerance_pct),
            };
            println!(
                "paid mode: unpaid limit {} micro-nanite, tolerance {}%",
                p.unpaid_limit, p.tolerance_pct
            );
            server.with_payment(
                p,
                Box::new(move |a: &str| {
                    let payer = borg_chain::eth::parse_addr(a).ok()?;
                    let c = chain.lock().ok()?;
                    let id = c.channel_id(&payer, &me).ok().filter(|id| *id != 0)?;
                    let info = c.channel_of(id).ok()?;
                    Some(borg_locutus::server::ChannelState {
                        id,
                        locked: u64::try_from(info.locked_wei / borg_chain::rpc::WEI_PER_MICRO)
                            .unwrap_or(u64::MAX),
                        open: info.status == 1,
                    })
                }),
            )
        }
        _ => server,
    };
    let listen: Vec<Multiaddr> = cfg
        .listen
        .iter()
        .map(|a| a.parse().map_err(|e| format!("listen {a}: {e}")))
        .collect::<Result<_, String>>()?;
    let server = Arc::new(Mutex::new(server));
    if let Some(chain) = redeemer {
        let srv = server.clone();
        let every = Duration::from_secs(cfg.redeem_every_s.max(60));
        std::thread::spawn(move || {
            // Info: (20261219 - Luphia) 已兌付到的累計（通道 → micro-nanite），避免重送同一張
            let mut done: std::collections::HashMap<u64, u64> = Default::default();
            loop {
                std::thread::sleep(every);
                let pending: Vec<(u64, borg_llm::Voucher)> = match srv.lock() {
                    Ok(s) => s
                        .vouchers()
                        .iter()
                        .filter(|(ch, (_, v))| done.get(ch).is_none_or(|d| *d < v.cumulative))
                        .map(|(ch, (_, v))| (*ch, v.clone()))
                        .collect(),
                    Err(_) => continue,
                };
                for (ch, v) in pending {
                    let wei = |m: u64| m as u128 * borg_chain::rpc::WEI_PER_MICRO;
                    let sig = hex::decode(v.sig.trim_start_matches("0x")).unwrap_or_default();
                    match chain.redeem(ch, wei(v.cumulative), wei(v.collective), &sig) {
                        Ok(()) => {
                            done.insert(ch, v.cumulative);
                            println!("redeemed channel {ch}: {} micro-nanite", v.cumulative);
                        }
                        Err(e) => eprintln!("redeem channel {ch}: {e}"),
                    }
                }
            }
        });
    }
    // Info: (20261219 - Luphia) 只供應平台的節點可以不聽任何 libp2p 位址（listen = []）
    let addrs = if listen.is_empty() {
        if cfg.platform.is_none() {
            return Err("nothing to serve: listen is empty and there is no [platform]".into());
        }
        Vec::new()
    } else {
        borg_locutus::p2p::serve(server.clone(), &k, &listen)?.addrs
    };
    println!(
        "locutusd {} serving {} ({})",
        k.address(),
        cfg.model,
        if cfg.private_owner.is_some() {
            "private"
        } else if !cfg.allow.is_empty() {
            "allowlist"
        } else {
            "public"
        }
    );
    for a in &addrs {
        println!("  listening {a}");
    }
    if cfg.announce.is_some() {
        println!("  endpoint  {}", endpoint(&cfg, &k)?);
    }
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut link_thread = None;
    let mut grace = Duration::ZERO;
    if let Some(p) = &cfg.platform {
        if p.wait_ready && cfg.on_demand.is_some() {
            return Err(
                "[platform] wait_ready cannot be used with [on_demand] (the backend is stopped while idle)"
                    .into(),
            );
        }
        grace = Duration::from_secs(p.stop_grace_s);
        let link = borg_locutus::link::LinkConfig {
            url: p.url.clone(),
            hub: p.hub.clone(),
            models: vec![borg_locutus::link::ModelInfo {
                id: cfg.model.clone(),
                sha256: cfg.model_sha256.clone(),
                vision: cfg.vision,
                formats: p.formats.clone(),
                context: p.context,
                backend: cfg.backend_model.clone(),
                reasoning_effort: cfg.reasoning_effort.clone(),
            }],
            slots: p.slots.max(1),
            backend_url: cfg.backend_url.clone(),
            backend_key: backend_key.clone(),
            timeout: Duration::from_secs(cfg.timeout_s.max(600)),
            agent: node_agent(
                std::env::var("LOCUTUS_TAG").ok(),
                std::env::var("LOCUTUS_REV").ok(),
            ),
            ready: p.wait_ready.then(|| {
                Arc::new(models_probe(
                    &cfg.backend_url,
                    p.ready_match.clone(),
                    backend_key.clone(),
                )) as borg_locutus::link::Ready
            }),
            stop: stop.clone(),
            grace,
        };
        let (srv, hub) = (server.clone(), p.url.clone());
        let on_usage: borg_locutus::link::OnUsage = Arc::new(move |i, o| {
            if let Ok(mut s) = srv.lock() {
                s.meter_platform(&hub, i, o);
            }
        });
        link_thread = Some(borg_locutus::link::spawn(
            link,
            k256::ecdsa::SigningKey::from_slice(&k.secret_bytes()).map_err(|e| e.to_string())?,
            on_demand_ctl.clone(),
            Some(on_usage),
        ));
        println!("  platform  {} ({} slot(s))", p.url, p.slots.max(1));
    }
    // Info: (20261219 - Luphia) 收到 SIGTERM／SIGINT：平台連線收尾（等進行中的請求最多 stop_grace_s 秒），然後結束
    wait_for_signal()?;
    eprintln!("locutusd: stopping");
    stop.store(true, std::sync::atomic::Ordering::SeqCst);
    if let Some(t) = link_thread {
        let until = std::time::Instant::now() + grace + Duration::from_secs(5);
        while !t.is_finished() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(())
}

fn unhex(h: &str) -> Result<Vec<u8>, String> {
    hex::decode(h.trim_start_matches("0x")).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    borg_keystore::harden_process();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.first().map(String::as_str) {
        Some("init") => init(&args[1..]),
        Some("register") => register(&args[1..]),
        Some("run") => run(&args[1..]),
        Some("audit") => audit(&args[1..]),
        _ => Err("usage: locutusd (init|register|run|audit) [--config locutus.toml]".into()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("locutusd: {e}");
            ExitCode::FAILURE
        }
    }
}

fn node_agent(tag: Option<String>, rev: Option<String>) -> String {
    let base = format!("locutusd/{}", env!("CARGO_PKG_VERSION"));
    match (tag, rev) {
        (Some(t), Some(r))
            if (1..=36).contains(&t.len())
                && t.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
                && r.len() == 40
                && r.bytes().all(|c| c.is_ascii_hexdigit()) =>
        {
            format!("{base} {t}@{r}")
        }
        _ => base,
    }
}

#[test]
fn node_identity() {
    let rev = "a".repeat(40);
    assert!(node_agent(Some("l007".into()), Some(rev.clone())).ends_with(&format!(" l007@{rev}")));
    assert_eq!(
        node_agent(Some("bad tag".into()), Some(rev)),
        node_agent(None, None)
    );
}

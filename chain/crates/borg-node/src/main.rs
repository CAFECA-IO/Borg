//! Info: (20261219 - Luphia)
//! `borg-chain`: the Borg chain node. BorgChain with the Borg protocol installed
//! (`docs/design/CHAIN-C0.md`).
//!
//! ```text
//! borg-chain genesis --out borg-dev.json [--epoch-slots 14400] [--param regen.maturation=2]
//! borg-chain devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1
//! borg-chain genesis --validators 4 --out borg-4v.json   # HotStuff validators (C1.5)
//! borg-chain validator --genesis borg-4v.json --key v0.key --account-key 0x… [--beacon-share 1:0x…]
//! borg-chain dev-keys
//! borg-chain credential --drone 0x… --owner 0x… --nullifier 0x… [--issuer-key keys/issuer.json --chain-id N] [--expires-block B]
//! borg-chain admin --key keys/platform.json --seal keys/password.seal issuer 0x… [--off]
//! borg-chain admin --key keys/platform.json --seal keys/password.seal reassign-owner DRONE OWNER --nullifier 0x… --credential 0x…
//! borg-chain beacon-deal --seed TEXT --members 4 --threshold 3
//! borg-chain beacon-sign --share 0x… --epoch N
//! borg-chain receipt-sign --key 0x… --tx 0x… --seen-block N
//! ```
//!
//! Keys (PLAN §11.5): `seal-password` seals a random password to this machine's TPM; with
//! `--seal FILE` every keystore (BLS EIP-2335, account and beacon-share v3) opens with it, so no
//! password or key sits in a file, an argument or the environment. Plaintext keys and keys given
//! on the command line are accepted on development chains only (`borg_keystore::DEV_CHAIN_IDS`).

mod bootstrap;

use alloy_primitives::{Address, B256};
use anyhow::{Context, Result};
use borg_node::{
    DEV_CHAIN_ID, DEV_ISSUER_KEY, DEV_PLATFORM_KEY, GenesisArgs, dev_address, genesis, key,
};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "borg-chain", version, about = "Borg chain node (BorgChain + Borg protocol)")]
struct Cli {
    // Info: (20261219 - Luphia)
    /// Keystore password sealed to this machine's TPM (`seal-password`). Without it encrypted
    /// keys are asked for on the terminal.
    #[arg(long, global = true)]
    seal: Option<std::path::PathBuf>,
    // Info: (20261220 - Luphia)
    /// Pin the Explorer network label and optional measurement observer to the genesis hash.
    #[arg(long, global = true)]
    explorer_network: Option<std::path::PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    // Info: (20261220 - Luphia)
    /// Build or verify the public Borg bootstrap release.
    #[command(subcommand)]
    Mainnet(borg_node::mainnet::Command),
    // Info: (20261220 - Luphia)
    /// Provision the public peer identity and a single persistent signing seat.
    #[command(subcommand)]
    Bootstrap(bootstrap::Setup),
    // Info: (20261220 - Luphia)
    /// Sign an off-chain Explorer observation using a dedicated encrypted observer keystore.
    SignBenchmark {
        #[arg(long)]
        report: std::path::PathBuf,
        #[arg(long)]
        observer_key: std::path::PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Verify the observer, signature, block hash and freshness of a downloaded observation.
    VerifyBenchmark {
        #[arg(long)]
        report: std::path::PathBuf,
        #[arg(long)]
        network: std::path::PathBuf,
        #[arg(long)]
        finalized_hash: alloy_primitives::B256,
    },
    // Info: (20261219 - Luphia)
    /// Writes a development genesis with the Borg protocol state.
    Genesis(GenesisArgs),
    // Info: (20261219 - Luphia)
    /// Runs a single-producer development chain with the Borg protocol.
    Devnet(borgchain::devnet::DevnetArgs),
    // Info: (20261219 - Luphia)
    /// Prints the development platform and issuer keys (insecure, public).
    DevKeys,
    // Info: (20261219 - Luphia)
    /// Prints the address of an account key (a keystore, or a plain hex file / value).
    Address { key: String },
    // Info: (20261219 - Luphia)
    /// Makes a random keystore password, seals it to this machine's TPM and writes FILE. Use it
    /// with `--seal FILE`; the sealed file opens on no other machine.
    SealPassword {
        #[arg(long)]
        out: std::path::PathBuf,
    },
    // Info: (20261219 - Luphia)
    /// Encrypts a plain account key (hex) or beacon share (`INDEX:HEX`, with `--beacon`) into a
    /// v3 keystore. BLS keys: `keys encrypt`. Delete the plain file once the node runs with it.
    EncryptKey {
        // Info: (20261219 - Luphia)
        /// Plain key file.
        #[arg(long = "in")]
        input: std::path::PathBuf,
        #[arg(long)]
        out: std::path::PathBuf,
        // Info: (20261219 - Luphia)
        /// The file holds a beacon share `INDEX:HEX`.
        #[arg(long)]
        beacon: bool,
    },
    // Info: (20261219 - Luphia)
    /// Prints the libp2p peer id of a node key (creating the key if missing), for `--bootnode`.
    NodeId {
        #[arg(long)]
        node_key: std::path::PathBuf,
    },
    // Info: (20261219 - Luphia)
    /// BLS validator keys (`new`, `show`, …), as `borgchain keys`.
    #[command(subcommand)]
    Keys(borgchain::keys::KeysCmd),
    // Info: (20261219 - Luphia)
    /// Writes a new random account key (secp256k1; a v3 keystore, 0600) and prints its address
    /// and its compressed public key (for `setEscrowKeys`).
    AccountNew {
        #[arg(long)]
        out: std::path::PathBuf,
        // Info: (20261219 - Luphia)
        /// Write plain hex instead (development chains only).
        #[arg(long)]
        plain: bool,
    },
    // Info: (20261219 - Luphia)
    /// Platform administration on a running node (signed with the platform's key).
    Admin {
        // Info: (20261219 - Luphia)
        /// Platform account key (a keystore; plain hex on development chains).
        #[arg(long)]
        key: String,
        // Info: (20261219 - Luphia)
        /// JSON-RPC of a node.
        #[arg(long, default_value = "http://127.0.0.1:8545")]
        rpc: String,
        #[command(subcommand)]
        cmd: AdminCmd,
    },
    // Info: (20261219 - Luphia)
    /// Signs an owner credential: with the development issuer key, or with `--issuer-key FILE` (a
    /// registered issuer's keystore, opened with `--seal`; e.g. the testnet issuer on .147).
    Credential {
        // Info: (20261219 - Luphia)
        /// Issuer keystore (default: the development issuer key, development chains only).
        #[arg(long)]
        issuer_key: Option<String>,
        // Info: (20261219 - Luphia)
        /// Drone address.
        #[arg(long)]
        drone: Address,
        // Info: (20261219 - Luphia)
        /// Owner address (zero for an unowned drone).
        #[arg(long, default_value_t = Address::ZERO)]
        owner: Address,
        // Info: (20261219 - Luphia)
        /// Identity nullifier (any 32 bytes on development chains).
        #[arg(long)]
        nullifier: B256,
        // Info: (20261219 - Luphia)
        /// Chain id.
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
        // Info: (20261219 - Luphia)
        /// Version 2: valid up to this block. Prints 73 bytes (the signature, then the block as
        /// 8 big-endian bytes), as `register`, `reassignOwner` and `droned` take it.
        #[arg(long)]
        expires_block: Option<u64>,
    },
    // Info: (20261219 - Luphia)
    /// Development only. Use bootstrap deal for encrypted distribution. Prints JSON for
    /// `setBeaconCommittee` and each member's secret share.
    BeaconDeal {
        // Info: (20261219 - Luphia)
        /// Secret seed of the dealing.
        #[arg(long)]
        seed: String,
        #[arg(long, default_value_t = 4)]
        members: usize,
        #[arg(long, default_value_t = 3)]
        threshold: usize,
    },
    // Info: (20261219 - Luphia)
    /// Runs a validator (HotStuff, several nodes) with the Borg protocol, Vinculum object hosting,
    /// and the Borg sidecar: inclusion receipts and automatic beacon shares (C1.5).
    Validator(Box<BorgValidatorArgs>),
    // Info: (20261219 - Luphia)
    /// Signs a member's beacon share for an epoch (submit it with `beaconShare`).
    BeaconSign {
        // Info: (20261219 - Luphia)
        /// The member's secret share (hex).
        #[arg(long)]
        share: String,
        #[arg(long)]
        epoch: u64,
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
    },
    // Info: (20261219 - Luphia)
    /// Signs a validator's inclusion receipt for a Vinculum transaction.
    ReceiptSign {
        // Info: (20261219 - Luphia)
        /// The validator's account key (hex).
        #[arg(long)]
        key: String,
        // Info: (20261219 - Luphia)
        /// Transaction hash.
        #[arg(long)]
        tx: B256,
        // Info: (20261219 - Luphia)
        /// Head block when the transaction was seen.
        #[arg(long)]
        seen_block: u64,
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
    },
}

#[derive(Debug, Subcommand)]
enum AdminCmd {
    // Info: (20261219 - Luphia)
    /// `setBeaconCommittee` from a `beacon-deal` JSON file.
    BeaconCommittee {
        #[arg(long)]
        deal: std::path::PathBuf,
    },
    // Info: (20261219 - Luphia)
    /// `setEscrowKeys`: the platform's compressed key, then validators' (from `account-new`).
    EscrowKeys { keys: Vec<String> },
    // Info: (20261219 - Luphia)
    /// `setParam NAME VALUE`.
    Param { name: String, value: String },
    // Info: (20261219 - Luphia)
    /// Sends nanite from the platform to an account (e.g. a Locutus node, for its fees).
    Fund { to: Address, nanite: u64 },
    // Info: (20261219 - Luphia)
    /// `setCollectiveModel NAME` (the model served for frontier checks, CHAIN.md §4.2).
    CollectiveModel { model: String },
    // Info: (20261219 - Luphia)
    /// `setBootstrapLocutus OPERATOR`: a platform bootstrap Locutus serves paid channels without the
    /// public stake (CHAIN.md §4.11), until the bootstrap exit retires it. `--off` withdraws it.
    BootstrapLocutus {
        operator: Address,
        #[arg(long)]
        off: bool,
    },
    // Info: (20261219 - Luphia)
    /// `setIssuer ISSUER`: adds an owner-credential issuer (bootstrap phase, CHAIN.md §4.3); its
    /// credentials register owners from the next block. `--off` removes it: owners it verified
    /// enter the grace period.
    Issuer {
        issuer: Address,
        #[arg(long)]
        off: bool,
    },
    // Info: (20261219 - Luphia)
    /// `reassignOwner DRONE OWNER`: gives a drone a new owner with an issuer's credential for that
    /// pair (`borg-chain credential`); the previous owner's control ends. OWNER 0x0 leaves it ownerless.
    ReassignOwner {
        drone: Address,
        owner: Address,
        #[arg(long)]
        nullifier: B256,
        #[arg(long)]
        credential: alloy_primitives::Bytes,
    },
    // Info: (20261219 - Luphia)
    /// `publishDirective`: a platform directive already signed with `borg directive sign`.
    PlatformDirective {
        #[arg(long)]
        file: std::path::PathBuf,
        #[arg(long)]
        version: u64,
    },
}

// Info: (20261219 - Luphia)
/// Signs and sends a protocol call; waits for the receipt and fails when it reverted.
fn admin_send(rpc: &str, key: &[u8; 32], data: Vec<u8>) -> Result<()> {
    admin_send_to(rpc, key, borg_protocol::PROTOCOL, alloy_primitives::U256::ZERO, data)
}

fn admin_send_to(
    rpc: &str,
    key: &[u8; 32],
    to: Address,
    value: alloy_primitives::U256,
    data: Vec<u8>,
) -> Result<()> {
    use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
    use alloy_eips::eip2718::Encodable2718;
    use alloy_network::TxSignerSync;
    let call = |m: &str, p: serde_json::Value| -> Result<serde_json::Value> {
        let v: serde_json::Value = ureq::post(rpc)
            .send_json(serde_json::json!({"jsonrpc":"2.0","id":1,"method":m,"params":p}))?
            .into_json()?;
        if let Some(e) = v.get("error") {
            anyhow::bail!("{m}: {e}");
        }
        Ok(v["result"].clone())
    };
    let signer = alloy_signer_local::PrivateKeySigner::from_bytes(&B256::from(*key))?;
    let hexu = |v: &serde_json::Value| {
        u64::from_str_radix(v.as_str().unwrap_or("0x0").trim_start_matches("0x"), 16)
    };
    let nonce =
        hexu(&call("eth_getTransactionCount", serde_json::json!([signer.address(), "pending"]))?)?;
    let chain_id = hexu(&call("eth_chainId", serde_json::json!([]))?)?;
    let price = hexu(&call("eth_gasPrice", serde_json::json!([]))?)?;
    let mut t = TxEip1559 {
        chain_id,
        nonce,
        gas_limit: 2_000_000,
        max_fee_per_gas: u128::from(price.saturating_mul(2).max(1_000_000_000)),
        max_priority_fee_per_gas: 0,
        to: alloy_primitives::TxKind::Call(to),
        value,
        input: data.into(),
        ..Default::default()
    };
    let sig = signer.sign_transaction_sync(&mut t)?;
    let env: TxEnvelope = t.into_signed(sig).into();
    let raw = format!("0x{}", hex::encode(env.encoded_2718()));
    let h = call("eth_sendRawTransaction", serde_json::json!([raw]))?;
    for _ in 0..120 {
        let r = call("eth_getTransactionReceipt", serde_json::json!([h]))?;
        if !r.is_null() {
            if r["status"] == "0x1" {
                println!("ok {h}");
                return Ok(());
            }
            anyhow::bail!("transaction {h} reverted");
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
    anyhow::bail!("transaction {h} not included after 2 minutes")
}

#[derive(Debug, clap::Args)]
struct BorgValidatorArgs {
    #[command(flatten)]
    profile: bootstrap::Profile,
    #[command(flatten)]
    v: borgchain::validator::ValidatorArgs,
    // Info: (20261219 - Luphia)
    /// The validator's account key (hex, or a file holding it): signs inclusion receipts and pays
    /// for `reportOmission` and `beaconShare`. Development chains: `dev-keys` prints them. Without
    /// it the node validates blocks but takes no part in receipts or the beacon.
    #[arg(long)]
    account_key: Option<String>,
    // Info: (20261219 - Luphia)
    /// This node's beacon share, `INDEX:HEX` (from `beacon-deal`, index from 1). Development
    /// chains only: elsewhere use `--beacon-share-file`.
    #[arg(long)]
    beacon_share: Option<String>,
    // Info: (20261219 - Luphia)
    /// This node's beacon share as a keystore (`encrypt-key --beacon`).
    #[arg(long, conflicts_with = "beacon_share")]
    beacon_share_file: Option<std::path::PathBuf>,
}

// Info: (20261219 - Luphia)
/// Loads a 32-byte key: a keystore file (opened with the sealed password or the terminal), or —
/// on development chains (`plaintext_ok`) — a plain hex file or a hex value.
fn key_arg(s: &str, seal: Option<&std::path::Path>, plaintext_ok: bool) -> Result<[u8; 32]> {
    let p = std::path::Path::new(s);
    if p.is_file() {
        let k =
            borg_keystore::load_secret(p, &borg_keystore::Password::from_seal(seal), plaintext_ok)
                .map_err(anyhow::Error::msg)?;
        return Ok(*k);
    }
    anyhow::ensure!(
        plaintext_ok,
        "a key on the command line is accepted on development chains only (PLAN §11.5); give a keystore file"
    );
    hex32(s)
}

fn plaintext_ok(chain_id: u64) -> bool {
    borg_keystore::allow_plaintext(chain_id)
}

// Info: (20261219 - Luphia)
/// A beacon share keystore: the v3 secret plus `beaconIndex`.
fn beacon_share_file(
    p: &std::path::Path,
    seal: Option<&std::path::Path>,
    plain: bool,
) -> Result<(u8, [u8; 32])> {
    let text = std::fs::read_to_string(p).with_context(|| p.display().to_string())?;
    if !borg_keystore::is_keystore(&text) {
        anyhow::ensure!(
            plain,
            "{}: a plaintext beacon share; this chain accepts keystores only",
            p.display()
        );
        let (i, h) = text.trim().split_once(':').context("INDEX:HEX")?;
        return Ok((i.parse()?, hex32(h)?));
    }
    let v: serde_json::Value = serde_json::from_str(&text)?;
    let i = u8::try_from(v["beaconIndex"].as_u64().context("keystore has no beaconIndex")?)?;
    let s = borg_keystore::v3::decrypt(
        &v,
        &borg_keystore::Password::from_seal(seal)
            .get(&p.display().to_string())
            .map_err(anyhow::Error::msg)?,
    )
    .map_err(anyhow::Error::msg)?;
    Ok((i, s.as_slice().try_into().context("a 32-byte share")?))
}

// Info: (20261219 - Luphia)
/// Writes a v3 keystore of `secret` (password from `--seal` or the terminal).
fn write_keystore(
    out: &std::path::Path,
    secret: &[u8],
    address: &[u8],
    extra: serde_json::Value,
    seal: Option<&std::path::Path>,
) -> Result<()> {
    let pw = borg_keystore::Password::from_seal(seal)
        .get(&format!("new keystore {}", out.display()))
        .map_err(anyhow::Error::msg)?;
    let v = borg_keystore::v3::encrypt(secret, address, &pw, borg_keystore::v3::LOG_N, extra)
        .map_err(anyhow::Error::msg)?;
    borg_keystore::write_new_private(
        out,
        format!("{}\n", serde_json::to_string_pretty(&v)?).as_bytes(),
    )
    .map_err(anyhow::Error::msg)
}

fn hex32(s: &str) -> Result<[u8; 32]> {
    let v = hex::decode(s.trim().trim_start_matches("0x"))?;
    v.try_into().map_err(|_| anyhow::anyhow!("expected 32 bytes of hex"))
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,libmdbx=warn".into()),
        )
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    let cli = Cli::parse();
    borg_keystore::harden_process();
    let seal = cli.seal.clone();
    let seal = seal.as_deref();
    if let Some(s) = seal {
        // Info: (20261219 - Luphia) BLS keystores (upstream loader) open with the unsealed password too.
        borgchain::keystore::set_password(
            borg_keystore::SealedPassword::open(s).map_err(anyhow::Error::msg)?.to_string(),
        );
    }
    match cli.command {
        Command::Mainnet(cmd) => borg_node::mainnet::run(cmd)?,
        Command::Bootstrap(cmd) => bootstrap::setup(cmd, seal)?,
        Command::SignBenchmark { report, observer_key } => {
            let key =
                key_arg(observer_key.to_str().context("invalid observer key path")?, seal, false)?;
            println!("{}", borg_node::benchmark::sign(&report, &key)?);
        }
        Command::VerifyBenchmark { report, network, finalized_hash } => {
            let result = borg_node::benchmark::verify_file(&report, &network, finalized_hash)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }
        Command::Genesis(a) => {
            let g = genesis(&a)?;
            let json = serde_json::to_string_pretty(&g)?;
            borgchain_primitives::Genesis::from_json(&json)
                .context("generated genesis is invalid")?;
            std::fs::write(&a.out, json + "\n")?;
            println!("{}", a.out.display());
        }
        Command::Devnet(mut args) => {
            borg_protocol::install();
            if let Some(path) = &cli.explorer_network {
                borg_node::explorer::pin_network(
                    path,
                    &borgchain::devnet::load_genesis(&args.genesis)?,
                )?;
            }
            borg_node::index::set_datadir(args.datadir.clone());
            borg_node::explorer::install();
            // Info: (20261219 - Luphia) Vinculum objects (C1.5): `borgchain_hostBlocks` / `borgchain_getBlocks` on this node.
            let objects = borg_node::objects::ObjectStore::open(&args.datadir.join("objects"))?;
            args.host = Some(std::sync::Arc::new(objects));
            borgchain::raise_open_file_limit();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(borgchain::devnet::run(args))?;
        }
        Command::Validator(mut a) => {
            let startup = bootstrap::prepare(&mut a, seal)?;
            if let Some(path) = &cli.explorer_network {
                borg_node::explorer::pin_network(path, &startup.genesis)?;
            }
            borg_protocol::install();
            borg_node::index::set_datadir(a.v.datadir.clone());
            borg_node::explorer::install();
            let objects = borg_node::objects::ObjectStore::open(&a.v.datadir.join("objects"))?;
            a.v.host = Some(std::sync::Arc::new(objects));
            let chain_id = startup.genesis.config.chain_id;
            let plain = plaintext_ok(chain_id);
            for k in &a.v.key {
                let text = std::fs::read_to_string(k).with_context(|| k.display().to_string())?;
                if !borg_keystore::is_keystore(&text) {
                    anyhow::ensure!(
                        plain,
                        "{}: a plaintext BLS key; chain {chain_id} accepts keystores only (keys encrypt)",
                        k.display()
                    );
                    eprintln!(
                        "warning: {} is a plaintext key (development chains only)",
                        k.display()
                    );
                }
            }
            if let Some(k) = &a.account_key
                && startup.identity.is_none()
            {
                let beacon = match (&a.beacon_share, &a.beacon_share_file) {
                    (Some(b), _) => {
                        anyhow::ensure!(
                            plain,
                            "--beacon-share on the command line is for development chains; use --beacon-share-file"
                        );
                        let (i, h) = b.split_once(':').context("--beacon-share INDEX:HEX")?;
                        Some((i.parse::<u8>()?, hex32(h)?))
                    }
                    (None, Some(f)) => Some(beacon_share_file(f, seal, plain)?),
                    (None, None) => None,
                };
                let side =
                    borg_node::sidecar::Sidecar::new(key_arg(k, seal, plain)?, chain_id, beacon)
                        .map_err(anyhow::Error::msg)?;
                println!("sidecar for validator account {}", side.address());
                a.v.ext = Some(std::sync::Arc::new(side));
            }
            borgchain::raise_open_file_limit();
            tokio::runtime::Builder::new_multi_thread().enable_all().build()?.block_on(
                borgchain::validator::run_checked(a.v, startup.genesis, startup.identity),
            )?;
        }
        Command::Keys(k) => borgchain::keys::run(k)?,
        Command::Address { key } => {
            println!(
                "{}",
                borg_protocol::address_of(&key_arg(&key, seal, true)?)
                    .map_err(anyhow::Error::msg)?
            );
        }
        Command::SealPassword { out } => {
            borg_keystore::SealedPassword::create(&out).map_err(anyhow::Error::msg)?;
            println!("{}", out.display());
            eprintln!("sealed to this machine's TPM; use --seal {}", out.display());
        }
        Command::EncryptKey { input, out, beacon } => {
            let text =
                std::fs::read_to_string(&input).with_context(|| input.display().to_string())?;
            anyhow::ensure!(
                !borg_keystore::is_keystore(&text),
                "{} is already a keystore",
                input.display()
            );
            if beacon {
                let (i, h) = text.trim().split_once(':').context("INDEX:HEX")?;
                let i: u8 = i.parse()?;
                write_keystore(&out, &hex32(h)?, &[], serde_json::json!({"beaconIndex": i}), seal)?;
                println!("beacon share {i} encrypted to {}", out.display());
            } else {
                let k = hex32(&text)?;
                let addr = borg_protocol::address_of(&k).map_err(anyhow::Error::msg)?;
                write_keystore(&out, &k, addr.as_slice(), serde_json::json!({}), seal)?;
                println!("{addr} encrypted to {}", out.display());
            }
            eprintln!("delete {} once the node starts with the keystore", input.display());
        }
        Command::NodeId { node_key } => {
            println!("{}", borgchain_net::load_or_create_key(&node_key)?.public().to_peer_id());
        }
        Command::AccountNew { out, plain } => {
            use rand::RngCore;
            let mut k = [0u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut k);
            let addr = borg_protocol::address_of(&k).map_err(anyhow::Error::msg)?;
            let pk = borg_node::sidecar::ecies::public_key(&k).map_err(anyhow::Error::msg)?;
            if plain {
                borgchain::keys::write_secret(&out, &format!("0x{}", hex::encode(k)))?;
            } else {
                write_keystore(&out, &k, addr.as_slice(), serde_json::json!({}), seal)?;
            }
            println!("address    {addr}");
            println!("public key 0x{}", hex::encode(pk));
            println!("saved to {} (keep it secret)", out.display());
        }
        Command::Admin { key, rpc, cmd } => {
            use alloy_sol_types::SolCall;
            use borg_protocol::abi::IBorgProtocol as I;
            let chain_id: u64 = {
                let v: serde_json::Value = ureq::post(&rpc)
                    .send_json(serde_json::json!({"jsonrpc":"2.0","id":1,"method":"eth_chainId","params":[]}))?
                    .into_json()?;
                u64::from_str_radix(
                    v["result"].as_str().context("eth_chainId")?.trim_start_matches("0x"),
                    16,
                )?
            };
            let k = key_arg(&key, seal, plaintext_ok(chain_id))?;
            if let AdminCmd::Fund { to, nanite } = cmd {
                let v = alloy_primitives::U256::from(nanite)
                    * alloy_primitives::U256::from(borg_protocol::NANITE);
                return admin_send_to(&rpc, &k, to, v, Vec::new());
            }
            let data = match cmd {
                AdminCmd::BeaconCommittee { deal } => {
                    let d: serde_json::Value =
                        serde_json::from_str(&std::fs::read_to_string(deal)?)?;
                    let h = |f: &str| -> Result<Vec<u8>> {
                        Ok(hex::decode(
                            d[f].as_str().context(f.to_owned())?.trim_start_matches("0x"),
                        )?)
                    };
                    I::setBeaconCommitteeCall {
                        groupKey: h("groupKey")?.into(),
                        shareKeys: h("shareKeys")?.into(),
                        threshold: d["threshold"].as_u64().context("threshold")? as u8,
                    }
                    .abi_encode()
                }
                AdminCmd::EscrowKeys { keys } => {
                    let mut b = Vec::new();
                    for x in keys {
                        b.extend(hex::decode(x.trim_start_matches("0x"))?);
                    }
                    I::setEscrowKeysCall { keys: b.into() }.abi_encode()
                }
                AdminCmd::Param { name, value } => I::setParamCall {
                    name,
                    value: value.parse().map_err(|e| anyhow::anyhow!("{e}"))?,
                }
                .abi_encode(),
                AdminCmd::PlatformDirective { file, version } => I::publishDirectiveCall {
                    kind: borg_protocol::DIRECTIVE_PLATFORM,
                    drone: Address::ZERO,
                    version,
                    text: std::fs::read_to_string(&file)
                        .with_context(|| format!("{}", file.display()))?,
                }
                .abi_encode(),
                AdminCmd::CollectiveModel { model } => {
                    I::setCollectiveModelCall { model }.abi_encode()
                }
                AdminCmd::BootstrapLocutus { operator, off } => {
                    I::setBootstrapLocutusCall { operator, on: !off }.abi_encode()
                }
                AdminCmd::Issuer { issuer, off } => {
                    I::setIssuerCall { issuer, on: !off }.abi_encode()
                }
                AdminCmd::ReassignOwner { drone, owner, nullifier, credential } => {
                    I::reassignOwnerCall { drone, newOwner: owner, nullifier, credential }
                        .abi_encode()
                }
                AdminCmd::Fund { .. } => unreachable!("handled above"),
            };
            admin_send(&rpc, &k, data)?;
        }
        Command::DevKeys => {
            for i in 0..7 {
                let k = borg_node::dev_validator_key(i);
                println!(
                    "validator {i} account {} key 0x{}",
                    borg_protocol::address_of(&k).map_err(anyhow::Error::msg)?,
                    hex::encode(k)
                );
            }
            println!("platform {} key 0x{DEV_PLATFORM_KEY}", dev_address(DEV_PLATFORM_KEY));
            println!("issuer   {} key 0x{DEV_ISSUER_KEY}", dev_address(DEV_ISSUER_KEY));
            println!("protocol {}", borg_protocol::PROTOCOL);
            println!("chain id {DEV_CHAIN_ID}");
        }
        Command::Credential { issuer_key, drone, owner, nullifier, chain_id, expires_block } => {
            let issuer = match issuer_key {
                Some(k) => key_arg(&k, seal, plaintext_ok(chain_id))?,
                None => {
                    anyhow::ensure!(
                        plaintext_ok(chain_id),
                        "the development issuer key signs for development chains only; give --issuer-key"
                    );
                    key(DEV_ISSUER_KEY)
                }
            };
            let sig = match expires_block {
                Some(b) => {
                    let mut s = borg_protocol::sign_credential_v2(
                        &issuer, chain_id, drone, owner, nullifier, b,
                    )
                    .map_err(anyhow::Error::msg)?;
                    s.extend_from_slice(&b.to_be_bytes());
                    s
                }
                None => borg_protocol::sign_credential(&issuer, chain_id, drone, owner, nullifier)
                    .map_err(anyhow::Error::msg)?,
            };
            println!("0x{}", hex::encode(sig));
        }
        Command::BeaconDeal { seed, members, threshold } => {
            let d = borg_protocol::beacon::deal(seed.as_bytes(), members, threshold)
                .map_err(anyhow::Error::msg)?;
            let j = serde_json::json!({
                "groupKey": format!("0x{}", hex::encode(d.group_key)),
                "shareKeys": format!("0x{}", hex::encode(d.share_keys.concat())),
                "threshold": threshold,
                "shares": d.shares.iter().map(|s| format!("0x{}", hex::encode(s))).collect::<Vec<_>>(),
            });
            println!("{}", serde_json::to_string_pretty(&j)?);
        }
        Command::BeaconSign { share, epoch, chain_id } => {
            let sig = borg_protocol::beacon::sign_share(&hex32(&share)?, chain_id, epoch)
                .map_err(anyhow::Error::msg)?;
            println!("0x{}", hex::encode(sig));
        }
        Command::ReceiptSign { key, tx, seen_block, chain_id } => {
            let sig =
                borg_protocol::inclusion::sign_receipt(&hex32(&key)?, chain_id, tx, seen_block)
                    .map_err(anyhow::Error::msg)?;
            println!("0x{}", hex::encode(sig));
        }
    }
    Ok(())
}

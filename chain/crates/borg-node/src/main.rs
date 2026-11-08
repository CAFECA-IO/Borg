//! `borg-chain`: the Borg chain node. Boltchain with the Borg protocol installed
//! (`docs/design/CHAIN-C0.md`).
//!
//! ```text
//! borg-chain genesis --out borg-dev.json [--epoch-slots 14400] [--param regen.maturation=2]
//! borg-chain devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1
//! borg-chain genesis --validators 4 --out borg-4v.json   # HotStuff validators (C1.5)
//! borg-chain validator --genesis borg-4v.json --key v0.key --account-key 0x… [--beacon-share 1:0x…]
//! borg-chain dev-keys
//! borg-chain credential --drone 0x… --owner 0x… --nullifier 0x…
//! borg-chain beacon-deal --seed TEXT --members 4 --threshold 3
//! borg-chain beacon-sign --share 0x… --epoch N
//! borg-chain receipt-sign --key 0x… --tx 0x… --seen-block N
//! ```

use alloy_primitives::{Address, B256};
use anyhow::{Context, Result};
use borg_node::{
    DEV_CHAIN_ID, DEV_ISSUER_KEY, DEV_PLATFORM_KEY, GenesisArgs, dev_address, genesis, key,
};
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(name = "borg-chain", version, about = "Borg chain node (Boltchain + Borg protocol)")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Writes a development genesis with the Borg protocol state.
    Genesis(GenesisArgs),
    /// Runs a single-producer development chain with the Borg protocol.
    Devnet(boltchain::devnet::DevnetArgs),
    /// Prints the development platform and issuer keys (insecure, public).
    DevKeys,
    /// Prints the address of an account key (hex, or a file holding it).
    Address { key: String },
    /// Prints the libp2p peer id of a node key (creating the key if missing), for `--bootnode`.
    NodeId {
        #[arg(long)]
        node_key: std::path::PathBuf,
    },
    /// BLS validator keys (`new`, `show`, …), as `boltchain keys`.
    #[command(subcommand)]
    Keys(boltchain::keys::KeysCmd),
    /// Writes a new random account key (secp256k1, hex, 0600) and prints its address and its
    /// compressed public key (for `setEscrowKeys`).
    AccountNew {
        #[arg(long)]
        out: std::path::PathBuf,
    },
    /// Platform administration on a running node (signed with the platform's key).
    Admin {
        /// Platform account key (hex, or a file holding it).
        #[arg(long)]
        key: String,
        /// JSON-RPC of a node.
        #[arg(long, default_value = "http://127.0.0.1:8545")]
        rpc: String,
        #[command(subcommand)]
        cmd: AdminCmd,
    },
    /// Signs an owner credential with the development issuer key.
    Credential {
        /// Drone address.
        #[arg(long)]
        drone: Address,
        /// Owner address (zero for an unowned drone).
        #[arg(long, default_value_t = Address::ZERO)]
        owner: Address,
        /// Identity nullifier (any 32 bytes on development chains).
        #[arg(long)]
        nullifier: B256,
        /// Chain id.
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
    },
    /// Deals threshold-BLS beacon shares (bootstrap: the platform is the dealer). Prints JSON for
    /// `setBeaconCommittee` and each member's secret share.
    BeaconDeal {
        /// Secret seed of the dealing.
        #[arg(long)]
        seed: String,
        #[arg(long, default_value_t = 4)]
        members: usize,
        #[arg(long, default_value_t = 3)]
        threshold: usize,
    },
    /// Runs a validator (HotStuff, several nodes) with the Borg protocol, Vinculum object hosting,
    /// and the Borg sidecar: inclusion receipts and automatic beacon shares (C1.5).
    Validator(Box<BorgValidatorArgs>),
    /// Signs a member's beacon share for an epoch (submit it with `beaconShare`).
    BeaconSign {
        /// The member's secret share (hex).
        #[arg(long)]
        share: String,
        #[arg(long)]
        epoch: u64,
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
    },
    /// Signs a validator's inclusion receipt for a Vinculum transaction.
    ReceiptSign {
        /// The validator's account key (hex).
        #[arg(long)]
        key: String,
        /// Transaction hash.
        #[arg(long)]
        tx: B256,
        /// Head block when the transaction was seen.
        #[arg(long)]
        seen_block: u64,
        #[arg(long, default_value_t = DEV_CHAIN_ID)]
        chain_id: u64,
    },
}

#[derive(Debug, Subcommand)]
enum AdminCmd {
    /// `setBeaconCommittee` from a `beacon-deal` JSON file.
    BeaconCommittee {
        #[arg(long)]
        deal: std::path::PathBuf,
    },
    /// `setEscrowKeys`: the platform's compressed key, then validators' (from `account-new`).
    EscrowKeys { keys: Vec<String> },
    /// `setParam NAME VALUE`.
    Param { name: String, value: String },
    /// Sends nanite from the platform to an account (e.g. a Locutus node, for its fees).
    Fund { to: Address, nanite: u64 },
}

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
    let hexu = |v: &serde_json::Value| u64::from_str_radix(v.as_str().unwrap_or("0x0").trim_start_matches("0x"), 16);
    let nonce = hexu(&call("eth_getTransactionCount", serde_json::json!([signer.address(), "pending"]))?)?;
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
    v: boltchain::validator::ValidatorArgs,
    /// The validator's account key (hex, or a file holding it): signs inclusion receipts and pays
    /// for `reportOmission` and `beaconShare`. Development chains: `dev-keys` prints them. Without
    /// it the node validates blocks but takes no part in receipts or the beacon.
    #[arg(long)]
    account_key: Option<String>,
    /// This node's beacon share, `INDEX:HEX` (from `beacon-deal`, index from 1).
    #[arg(long)]
    beacon_share: Option<String>,
}

fn key_arg(s: &str) -> Result<[u8; 32]> {
    let t =
        if std::path::Path::new(s).is_file() { std::fs::read_to_string(s)? } else { s.to_owned() };
    hex32(&t)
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
    match Cli::parse().command {
        Command::Genesis(a) => {
            let g = genesis(&a)?;
            let json = serde_json::to_string_pretty(&g)?;
            bolt_primitives::Genesis::from_json(&json).context("generated genesis is invalid")?;
            std::fs::write(&a.out, json + "\n")?;
            println!("{}", a.out.display());
        }
        Command::Devnet(mut args) => {
            borg_protocol::install();
            // Vinculum objects (C1.5): `bolt_hostBlocks` / `bolt_getBlocks` on this node.
            let objects = borg_node::objects::ObjectStore::open(&args.datadir.join("objects"))?;
            args.host = Some(std::sync::Arc::new(objects));
            boltchain::raise_open_file_limit();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(boltchain::devnet::run(args))?;
        }
        Command::Validator(mut a) => {
            borg_protocol::install();
            let objects = borg_node::objects::ObjectStore::open(&a.v.datadir.join("objects"))?;
            a.v.host = Some(std::sync::Arc::new(objects));
            if let Some(k) = &a.account_key {
                let genesis =
                    bolt_primitives::Genesis::from_json(&std::fs::read_to_string(&a.v.genesis)?)
                        .context("genesis")?;
                let beacon = match &a.beacon_share {
                    Some(b) => {
                        let (i, h) = b.split_once(':').context("--beacon-share INDEX:HEX")?;
                        Some((i.parse::<u8>()?, hex32(h)?))
                    }
                    None => None,
                };
                let side =
                    borg_node::sidecar::Sidecar::new(key_arg(k)?, genesis.config.chain_id, beacon)
                        .map_err(anyhow::Error::msg)?;
                println!("sidecar for validator account {}", side.address());
                a.v.ext = Some(std::sync::Arc::new(side));
            }
            boltchain::raise_open_file_limit();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(boltchain::validator::run(a.v))?;
        }
        Command::Keys(k) => boltchain::keys::run(k)?,
        Command::Address { key } => {
            println!("{}", borg_protocol::address_of(&key_arg(&key)?).map_err(anyhow::Error::msg)?);
        }
        Command::NodeId { node_key } => {
            println!("{}", bolt_net::load_or_create_key(&node_key)?.public().to_peer_id());
        }
        Command::AccountNew { out } => {
            use rand::RngCore;
            let mut k = [0u8; 32];
            rand::rngs::OsRng.fill_bytes(&mut k);
            let addr = borg_protocol::address_of(&k).map_err(anyhow::Error::msg)?;
            let pk = borg_node::sidecar::ecies::public_key(&k).map_err(anyhow::Error::msg)?;
            boltchain::keys::write_secret(&out, &format!("0x{}", hex::encode(k)))?;
            println!("address    {addr}");
            println!("public key 0x{}", hex::encode(pk));
            println!("saved to {} (keep it secret)", out.display());
        }
        Command::Admin { key, rpc, cmd } => {
            use alloy_sol_types::SolCall;
            use borg_protocol::abi::IBorgProtocol as I;
            let k = key_arg(&key)?;
            if let AdminCmd::Fund { to, nanite } = cmd {
                let v = alloy_primitives::U256::from(nanite) * alloy_primitives::U256::from(borg_protocol::NANITE);
                return admin_send_to(&rpc, &k, to, v, Vec::new());
            }
            let data = match cmd {
                AdminCmd::BeaconCommittee { deal } => {
                    let d: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(deal)?)?;
                    let h = |f: &str| -> Result<Vec<u8>> {
                        Ok(hex::decode(d[f].as_str().context(f.to_owned())?.trim_start_matches("0x"))?)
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
        Command::Credential { drone, owner, nullifier, chain_id } => {
            let sig = borg_protocol::sign_credential(
                &key(DEV_ISSUER_KEY),
                chain_id,
                drone,
                owner,
                nullifier,
            )
            .map_err(anyhow::Error::msg)?;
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

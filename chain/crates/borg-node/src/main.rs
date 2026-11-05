//! `borg-chain`: the Borg chain node. Boltchain with the Borg protocol installed
//! (`docs/design/CHAIN-C0.md`).
//!
//! ```text
//! borg-chain genesis --out borg-dev.json [--epoch-slots 14400] [--param regen.maturation=2]
//! borg-chain devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1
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
        Command::DevKeys => {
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

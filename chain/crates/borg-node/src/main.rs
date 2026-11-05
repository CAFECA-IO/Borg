//! `borg-chain`: the Borg chain node. Boltchain with the Borg protocol installed
//! (`docs/design/CHAIN-C0.md`).
//!
//! ```text
//! borg-chain genesis --out borg-dev.json [--epoch-slots 14400] [--param regen.maturation=2]
//! borg-chain devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1
//! borg-chain dev-keys
//! borg-chain credential --drone 0x… --owner 0x… --nullifier 0x…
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
    }
    Ok(())
}

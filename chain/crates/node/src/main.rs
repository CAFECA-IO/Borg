//! Info: (20261219 - Luphia) BorgChain node binary.

use borgchain::{bench, compute, devnet, follow, keys, swarm, validator, wallet};

use anyhow::{Context, Result};
use borgchain_primitives::Genesis;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(name = "borgchain", version = borgchain::VERSION, about = "BorgChain node")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    // Info: (20261219 - Luphia)
    /// Genesis file tools.
    #[command(subcommand)]
    Genesis(GenesisCmd),
    // Info: (20261219 - Luphia)
    /// Print the protocol constants this binary was built with.
    Params,
    // Info: (20261219 - Luphia)
    /// Validator key tools.
    #[command(subcommand)]
    Keys(keys::KeysCmd),
    // Info: (20261219 - Luphia)
    /// Account wallet: create a key, check balances, send nanite, stake, publish a history peer.
    #[command(subcommand)]
    Wallet(wallet::WalletCmd),
    // Info: (20261219 - Luphia)
    /// SwarmStorage (ADR 0014): store encrypted files with paid providers, offer storage.
    #[command(subcommand)]
    Storage(swarm::StorageCmd),
    // Info: (20261219 - Luphia)
    /// AI compute market (ADR 0011), provider side: register, serve jobs with an
    /// OpenAI-compatible backend (llama.cpp, Ollama, vLLM), collect earnings.
    #[command(subcommand)]
    Provider(compute::ProviderCmd),
    // Info: (20261219 - Luphia)
    /// AI compute market, requester side: post a prompt, read the result, approve or dispute.
    #[command(subcommand)]
    Job(compute::JobCmd),
    // Info: (20261219 - Luphia)
    /// AI model registry (ADR 0011): register a model by its weights CID, list models, declare
    /// which ones a provider serves.
    #[command(subcommand)]
    Model(compute::ModelCmd),
    // Info: (20261219 - Luphia)
    /// Agent runtime images and their measurements (ADR 0013).
    #[command(subcommand)]
    Image(borgchain::tee::ImageCmd),
    // Info: (20261219 - Luphia)
    /// Intel attestation collateral on chain: submit Intel's current documents, show them.
    #[command(subcommand)]
    Collateral(borgchain::tee::CollateralCmd),
    // Info: (20261219 - Luphia)
    /// TEE machine operators: register and offer machines, bond, activate leases, run a
    /// (simulated) agent runtime.
    #[command(subcommand)]
    Enclave(borgchain::tee::EnclaveCmd),
    // Info: (20261219 - Luphia)
    /// Rent a TEE to run an AI agent: offers, leases, local verification, secrets, migration,
    /// the agent's limited wallet.
    #[command(subcommand)]
    Lease(borgchain::tee::LeaseCmd),
    // Info: (20261219 - Luphia)
    /// Verifier program for `--verifier-cmd`: re-runs a disputed compute job on an
    /// OpenAI-compatible backend and prints `fault`, `ok` or `abstain` (job from `BORGCHAIN_*`).
    Judge(compute::JudgeArgs),
    // Info: (20261219 - Luphia)
    /// Run a single-producer development network with JSON-RPC, announcing blocks over IPFS.
    Devnet(devnet::DevnetArgs),
    // Info: (20261219 - Luphia)
    /// Follow a producer: sync blocks over IPFS, serve JSON-RPC, forward transactions.
    Follow(follow::FollowArgs),
    // Info: (20261219 - Luphia)
    /// Run a validator: take part in consensus, produce and finalize blocks.
    Validator(validator::ValidatorArgs),
    // Info: (20261219 - Luphia)
    /// Mine: follow the chain and seal blocks with RandomBORG until PoS starts, then keep
    /// following it (same as `validator --mine` without keys).
    Mine(validator::ValidatorArgs),
    // Info: (20261219 - Luphia)
    /// Print the peer id of a node key (creating the key if missing).
    NodeId {
        // Info: (20261219 - Luphia)
        /// Node key file.
        #[arg(long)]
        node_key: PathBuf,
    },
    // Info: (20261219 - Luphia)
    /// Benchmark block execution (transfers and the worst-case pairing block).
    Bench(bench::BenchArgs),
    // Info: (20261219 - Luphia)
    /// History tools.
    #[command(subcommand)]
    History(HistoryCmd),
}

#[derive(Debug, Subcommand)]
enum HistoryCmd {
    // Info: (20261219 - Luphia)
    /// Export one epoch's blocks (index, envelopes, headers, bodies) as a CAR file, e.g. for
    /// `ipfs dag import` or long-term archiving.
    Export {
        // Info: (20261219 - Luphia)
        /// Genesis file.
        #[arg(long, default_value = "genesis/dev.json")]
        genesis: PathBuf,
        // Info: (20261219 - Luphia)
        /// Data directory (the node must be stopped).
        #[arg(long)]
        datadir: PathBuf,
        // Info: (20261219 - Luphia)
        /// Epoch.
        #[arg(long)]
        epoch: u64,
        // Info: (20261219 - Luphia)
        /// Output file.
        #[arg(long)]
        out: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum GenesisCmd {
    // Info: (20261219 - Luphia)
    /// Validate a genesis file and print its block hash and state root.
    Inspect {
        // Info: (20261219 - Luphia)
        /// Path to genesis.json.
        path: PathBuf,
    },
    // Info: (20261219 - Luphia)
    /// Write a dev-chain genesis. With validators (insecure deterministic dev keys, staked at
    /// genesis) the chain runs PoS from block 1; with `--validators 0` it starts mined.
    MakeDev {
        // Info: (20261219 - Luphia)
        /// Output file.
        #[arg(long)]
        out: PathBuf,
        // Info: (20261219 - Luphia)
        /// Chain id (8017 produces a mainnet-shaped test genesis: no validators, no funds).
        #[arg(long, default_value_t = 1337)]
        chain_id: u64,
        // Info: (20261219 - Luphia)
        /// Number of genesis validators (dev chains only).
        #[arg(long, default_value_t = 7)]
        validators: u32,
        // Info: (20261219 - Luphia)
        /// Accounts to fund with 10,000 nanite each (dev chains only).
        #[arg(long)]
        fund: Vec<alloy_primitives::Address>,
        // Info: (20261219 - Luphia)
        /// Header extra data.
        #[arg(long, default_value = "BorgChain dev")]
        extra: String,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,libmdbx=warn".into()),
        )
        // Info: (20261219 - Luphia) Colours only on a terminal: log files and journald get plain text.
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    borgchain::raise_open_file_limit();
    match Cli::parse().command {
        Command::Devnet(args) => {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(devnet::run(args))?;
        }
        Command::Bench(args) => bench::run(args)?,
        Command::Keys(cmd) => keys::run(cmd)?,
        Command::Wallet(cmd) => wallet::run(cmd)?,
        Command::Storage(cmd) => swarm::run(cmd)?,
        Command::Provider(cmd) => compute::run_provider(cmd)?,
        Command::Job(cmd) => compute::run_job(cmd)?,
        Command::Model(cmd) => compute::run_model(cmd)?,
        Command::Image(cmd) => borgchain::tee::run_image(cmd)?,
        Command::Collateral(cmd) => borgchain::tee::run_collateral(cmd)?,
        Command::Enclave(cmd) => borgchain::tee::run_enclave(cmd)?,
        Command::Lease(cmd) => borgchain::tee::run_lease(cmd)?,
        Command::Judge(args) => {
            let env: std::collections::HashMap<String, String> = std::env::vars().collect();
            match compute::judge(&args, &env) {
                Ok((verdict, notes)) => {
                    println!("{verdict}");
                    for n in notes {
                        println!("{n}");
                    }
                }
                Err(e) => println!("abstain\n{e:#}"),
            }
        }
        Command::Follow(args) => {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(follow::run(args))?;
        }
        Command::Mine(mut args) => {
            args.mining.mine = true;
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(validator::run(args))?;
        }
        Command::Validator(args) => {
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()?
                .block_on(validator::run(args))?;
        }
        Command::History(HistoryCmd::Export { genesis, datadir, epoch, out }) => {
            let genesis = devnet::load_genesis(&genesis)?;
            let chain = borgchain_chain::Chain::open(&datadir, &genesis)?;
            let car = borgchain::gateway::export_epoch(&chain, epoch)?;
            std::fs::write(&out, &car)?;
            println!("wrote epoch {epoch} ({} bytes) to {}", car.len(), out.display());
        }
        Command::NodeId { node_key } => {
            let key = borgchain_net::load_or_create_key(&node_key)?;
            println!("{}", key.public().to_peer_id());
        }
        Command::Genesis(GenesisCmd::MakeDev { out, chain_id, validators, fund, extra }) => {
            let g = make_dev_genesis(chain_id, validators, &fund, &extra)?;
            std::fs::write(&out, serde_json::to_string_pretty(&g)? + "\n")?;
            println!(
                "wrote {} (genesis hash {})",
                out.display(),
                borgchain_system::genesis_hash(&g)?
            );
        }
        Command::Genesis(GenesisCmd::Inspect { path }) => {
            let json = std::fs::read_to_string(&path)
                .with_context(|| format!("reading {}", path.display()))?;
            let genesis = Genesis::from_json(&json)?;
            let header = borgchain_system::genesis_header(&genesis)?;
            println!("genesis valid");
            println!("  chain id          {}", genesis.config.chain_id);
            println!("  block hash        {}", header.hash_slow());
            println!("  state root        {}", header.state_root);
            println!("  initial seed      {}", header.mix_hash);
            if genesis.starts_with_pow() {
                let p = &genesis.config.pow;
                let (stakers, stake, streak) = genesis.config.pos_thresholds();
                println!(
                    "  starts            mined ({:?}, difficulty {}, {}s blocks)",
                    p.algorithm, p.initial_difficulty, p.block_seconds
                );
                let (cp_stakers, cp_stake) = genesis.config.checkpoint_thresholds();
                println!(
                    "  checkpoints when  {cp_stakers} stakers and {cp_stake} nanite staked for {streak} epochs (depth {})",
                    genesis.config.checkpoint_depth()
                );
                println!(
                    "  PoS when          {stakers} stakers and {stake} nanite staked for {streak} epochs"
                );
            } else {
                println!(
                    "  starts            PoS ({} genesis validators)",
                    genesis.dev_validators.len()
                );
            }
            println!("  governance        none (rules change by hard fork only)");
        }
        Command::Params => {
            use borgchain_primitives::params::*;
            println!("evm spec          {:?}", borgchain_exec::SPEC);
            println!("chain id          {CHAIN_ID}");
            println!("slot              {SLOT_SECONDS}s, epoch {EPOCH_SLOTS} slots");
            println!("committee floor   {MIN_COMMITTEE_SIZE}");
            println!("gas limit         {DEFAULT_GAS_LIMIT} (range {GAS_LIMIT_RANGE:?})");
            println!("supply cap        none");
            println!("min stake         {} nanite", MIN_STAKE_WEI / WEI_PER_NANITE);
            println!(
                "emission          per block: consensus 31/15/7/3 then {TAIL_CONSENSUS_REWARD_NANITE} nanite (halving every {} days), storage {STORAGE_BLOCK_REWARD_NANITE} nanite",
                HALVING_SECONDS / 86_400
            );
            println!(
                "mining            RandomBORG, {POW_BLOCK_SECONDS}s blocks, ASERT half-life {POW_HALF_LIFE_SECONDS}s, reorgs <= {MAX_REORG_DEPTH}"
            );
            println!(
                "checkpoints       {CHECKPOINT_MIN_STAKERS} stakers, {CHECKPOINT_MIN_TOTAL_STAKE_NANITE} nanite, held {POS_STREAK_EPOCHS} epochs; depth {CHECKPOINT_DEPTH}; miners {}%",
                CHECKPOINT_MINER_BPS / 100
            );
            println!(
                "PoS starts        {POS_MIN_STAKERS} stakers, {POS_MIN_TOTAL_STAKE_NANITE} nanite, held {POS_STREAK_EPOCHS} epochs"
            );
        }
    }
    Ok(())
}

// Info: (20261219 - Luphia)
/// Dev genesis with deterministic validator keys staked at genesis (PoS from block 1), or a
/// mined start without validators.
fn make_dev_genesis(
    chain_id: u64,
    validators: u32,
    fund: &[alloy_primitives::Address],
    extra: &str,
) -> Result<Genesis> {
    use borgchain_primitives::{bls, genesis::*, params::*};
    let dev = chain_id != CHAIN_ID;
    if !dev && (!fund.is_empty() || validators > 0) {
        anyhow::bail!("chain id {CHAIN_ID} genesis cannot fund accounts or list validators");
    }
    let dev_validators = (0..validators)
        .map(|i| {
            let k = bls::dev_key(i);
            let sk = k256::ecdsa::SigningKey::from_slice(&bls::dev_eth_key(i)).expect("valid key");
            let addr = alloy_primitives::Address::from_public_key(sk.verifying_key());
            DevValidator {
                name: format!("dev-{i}"),
                bls_pubkey: k.public_key(),
                proof_of_possession: k.proof_of_possession(),
                owner: addr,
                fee_recipient: addr,
                stake_nanite: 1_000,
            }
        })
        .collect();
    let alloc = fund
        .iter()
        .map(|a| {
            (
                *a,
                GenesisAccount {
                    balance: alloy_primitives::U256::from(10_000u128 * WEI_PER_NANITE),
                    ..Default::default()
                },
            )
        })
        .collect();
    let g = Genesis {
        dev,
        config: ChainConfig { chain_id, ..ChainConfig::default() },
        timestamp: 0,
        extra_data: extra.as_bytes().to_vec().into(),
        dev_validators,
        // Info: (20261219 - Luphia) Dev chains trust the simulated attestation PKI (ADR 0013), so `enclave runtime
        // Info: (20261219 - Luphia) --simulate` machines verify.
        dev_tee_root: dev.then(|| {
            let (x, y) = borgchain_attest::sim::SimIntel::dev().root_point();
            [alloy_primitives::B256::from(x), alloy_primitives::B256::from(y)]
        }),
        alloc,
    };
    g.validate()?;
    Ok(g)
}

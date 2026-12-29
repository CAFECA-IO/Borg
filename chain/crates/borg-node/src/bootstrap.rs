//! Info: (20261220 - Luphia)
//! Operator-only setup. The validator entry point never creates or replaces a signing identity.
use super::{BorgValidatorArgs, beacon_share_file, key_arg, write_keystore};
use anyhow::{Context, Result, ensure};
use borg_node::mainnet::{Release, verified};
use borgchain_primitives::{Genesis, bls, genesis::BorgSeat};
use libp2p::identity::Keypair;
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone, Copy, clap::ValueEnum, PartialEq, Eq)]
pub enum Role {
    V1,
    V2,
    V3,
    V4,
    Gateway,
}

impl Role {
    fn seat(self) -> Option<usize> {
        match self {
            Self::V1 => Some(0),
            Self::V2 => Some(1),
            Self::V3 => Some(2),
            Self::V4 => Some(3),
            Self::Gateway => None,
        }
    }
}

#[derive(Debug, clap::Args)]
pub struct Profile {
    #[arg(long, requires_all=["release_pin","role"])]
    manifest: Option<PathBuf>,
    #[arg(long, requires = "manifest")]
    release_pin: Option<PathBuf>,
    #[arg(long, value_enum, requires = "manifest")]
    role: Option<Role>,
}

#[derive(Debug, clap::Args)]
pub struct Pinned {
    #[arg(long)]
    manifest: PathBuf,
    #[arg(long)]
    genesis: PathBuf,
    #[arg(long)]
    release_pin: PathBuf,
}

impl Pinned {
    fn release(&self) -> Result<Release> {
        verified(&self.manifest, &self.genesis, &self.release_pin)
    }
}

#[derive(Debug, clap::Subcommand)]
pub enum Setup {
    // Info: (20261220 - Luphia)
    /// Generate a fresh 3-of-4 beacon and encrypt one share to each signed public seat.
    Deal {
        #[arg(long)]
        chain_id: u64,
        #[arg(long)]
        seats: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Import just this seat's share into a new encrypted v3 keystore.
    ImportShare {
        #[command(flatten)]
        pinned: Pinned,
        #[arg(long)]
        role: Role,
        #[arg(long)]
        account_key: PathBuf,
        #[arg(long)]
        deal: PathBuf,
        #[arg(long)]
        out: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Sign the first platform directive offline. Output a signed transaction without submitting it.
    FirstDirective {
        #[command(flatten)]
        pinned: Pinned,
        #[arg(long)]
        platform_key: PathBuf,
        #[arg(long, default_value_t = 0)]
        nonce: u64,
        #[arg(long)]
        text_file: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Generate an encrypted v3 P2P identity and print only its public peer id.
    NodeKey {
        #[arg(long)]
        out: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Print a signed public seat record from encrypted files.
    Seat {
        #[arg(long)]
        chain_id: u64,
        #[arg(long)]
        key: PathBuf,
        #[arg(long)]
        account_key: PathBuf,
        #[arg(long)]
        node_key: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Provision an empty, dedicated signer directory once before genesis.
    Arm {
        #[arg(long)]
        datadir: PathBuf,
        #[arg(long)]
        role: Role,
        #[command(flatten)]
        pinned: Pinned,
    },
}

fn node_key(path: &Path, seal: Option<&Path>) -> Result<Keypair> {
    Ok(Keypair::ed25519_from_bytes(key_arg(
        path.to_str().context("invalid node key path")?,
        seal,
        false,
    )?)?)
}

pub fn setup(command: Setup, seal: Option<&Path>) -> Result<()> {
    use borg_node::ceremony;
    use zeroize::Zeroizing;
    match command {
        Setup::Deal { chain_id, seats, out } => {
            let seats = serde_json::from_slice(&fs::read(seats)?)?;
            let deal = ceremony::distribute(chain_id, &seats)?;
            let mut f = File::create_new(out)?;
            f.write_all(&serde_json::to_vec_pretty(&deal)?)?;
            f.sync_all()?;
            println!(
                "{}",
                serde_json::to_string_pretty(&serde_json::json!({
                    "beaconGroup":deal.beacon_group,"beaconShares":deal.beacon_shares,
                    "beaconThreshold":deal.beacon_threshold
                }))?
            );
        }
        Setup::ImportShare { pinned, role, account_key, deal, out } => {
            let r = pinned.release()?;
            let index = role.seat().context("a gateway cannot import a share")?;
            let secret = Zeroizing::new(key_arg(
                account_key.to_str().context("invalid account key path")?,
                seal,
                false,
            )?);
            let deal: ceremony::Envelopes = serde_json::from_slice(&fs::read(deal)?)?;
            let share = deal.recover(&r, index, &secret)?;
            write_keystore(
                &out,
                share.as_slice(),
                &[],
                serde_json::json!({"beaconIndex":index+1}),
                seal,
            )?;
        }
        Setup::FirstDirective { pinned, platform_key, nonce, text_file } => {
            use alloy_eips::eip2718::Encodable2718;
            let r = pinned.release()?;
            let text = fs::read_to_string(text_file)?;
            let secret = Zeroizing::new(key_arg(
                platform_key.to_str().context("invalid platform key path")?,
                seal,
                false,
            )?);
            let tx = ceremony::first_directive(&r, &secret, nonce, text)?;
            println!("0x{}", hex::encode(tx.encoded_2718()));
        }
        Setup::NodeKey { out } => {
            let secret: [u8; 32] = rand::random();
            let peer = Keypair::ed25519_from_bytes(secret)?.public().to_peer_id();
            write_keystore(
                &out,
                &secret,
                &[],
                serde_json::json!({"peerId":peer.to_string()}),
                seal,
            )?;
            println!("{peer}");
        }
        Setup::Seat { chain_id, key, account_key, node_key: path } => {
            let (k, encrypted) = borgchain::keys::load_key_file(&key)?;
            ensure!(encrypted, "encrypted BLS key required");
            let account_key =
                key_arg(account_key.to_str().context("invalid account path")?, seal, false)?;
            let (account, binding) = bls::sign_binding(&account_key, chain_id, &k.public_key())
                .context("invalid account key")?;
            let seat = BorgSeat {
                account,
                binding,
                bls_pubkey: k.public_key(),
                proof_of_possession: k.proof_of_possession(),
                peer_id: node_key(&path, seal)?.public().to_peer_id().to_string(),
            };
            println!("{}", serde_json::to_string_pretty(&seat)?);
        }
        Setup::Arm { datadir, role, pinned } => {
            let r = pinned.release()?;
            let index = role.seat().context("gateways cannot sign")?;
            ensure!(
                SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() < r.genesis.timestamp,
                "initial signer provisioning closes at genesis"
            );
            fs::create_dir_all(&datadir)?;
            ensure!(fs::read_dir(&datadir)?.next().is_none(), "signer directory must be empty");
            let mut f = File::create_new(datadir.join("signer.lock"))?;
            f.write_all(&binding(&r, index))?;
            f.sync_all()?;
            sync_dir(&datadir)?;
        }
    }
    Ok(())
}

fn sync_dir(dir: &Path) -> Result<()> {
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}

fn binding(r: &Release, index: usize) -> Vec<u8> {
    format!(
        "{} {} {}\n",
        r.fingerprint.genesis_hash,
        index + 1,
        r.manifest.validators[index].bls_pubkey
    )
    .into_bytes()
}

fn acquire(dir: &Path, expected: &[u8], timestamp: u64) -> Result<File> {
    use std::io::Read;
    // Info: (20261229 - Luphia) CM-07 A linked lock or safety directory cannot establish exclusive ownership.
    for item in [
        "",
        "signer.lock",
        "signer.active",
        "consensus",
        "consensus/consensus-state.json",
        "mdbx.dat",
    ] {
        let file = if item.is_empty() { dir.to_owned() } else { dir.join(item) };
        match fs::symlink_metadata(file) {
            Ok(info) => ensure!(!info.is_symlink(), "linked signer state"),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    let mut lock = File::options()
        .read(true)
        .write(true)
        .open(dir.join("signer.lock"))
        .context("missing signer lock, signing cannot be enabled automatically")?;
    lock.try_lock().context("another signer holds this seat")?;
    let mut actual = Vec::new();
    lock.read_to_end(&mut actual)?;
    ensure!(expected == actual, "seat does not match this volume");
    let activated = dir.join("signer.active");
    let state = dir.join("consensus/consensus-state.json");
    if activated.try_exists()? {
        ensure!(
            state.is_file()
                && state.metadata()?.len() > 0
                && dir.join("mdbx.dat").is_file()
                && dir.join("mdbx.dat").metadata()?.len() > 0,
            "previously active seat missing safety state or chain database"
        );
    } else {
        ensure!(
            SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs() < timestamp
                && !state.try_exists()?,
            "refusing a late or reused initial signer"
        );
        // Info: (20261220 - Luphia) A waiting process may already have initialized its verified genesis.
        // Persist the irreversible activation marker only just before the consensus task starts.
    }
    Ok(lock)
}

pub struct Startup {
    pub genesis: Genesis,
    pub identity: Option<borgchain::validator::BootstrapIdentity>,
    pub _guard: Option<(File, File)>,
}

pub fn prepare(a: &mut BorgValidatorArgs, seal: Option<&Path>) -> Result<Startup> {
    let v = &mut a.v;
    let Some(path) = &a.profile.manifest else {
        let genesis = borgchain::devnet::load_genesis(&v.genesis)?;
        ensure!(
            genesis.config.borg_bootstrap.is_empty(),
            "bootstrap requires --manifest, --role and --release-pin"
        );
        ensure!(
            !v.datadir.join("signer.lock").try_exists()?,
            "signer volume cannot be used by another network"
        );
        return Ok(Startup { genesis, identity: None, _guard: None });
    };
    let r = verified(
        path,
        &v.genesis,
        a.profile.release_pin.as_deref().context("missing release pin")?,
    )?;
    let role = a.profile.role.context("missing role")?;
    ensure!(
        !v.p2p.mainnet_bootnodes
            && v.p2p.bootnode.is_empty()
            && !v.mining.mine
            && v.block_time.is_none(),
        "use pinned bootnodes, slot duration and PoS"
    );
    ensure!(
        v.rpc.ip().is_loopback()
            && v.metrics.is_none_or(|s| s.ip().is_loopback())
            && v.storage.gateway.is_none_or(|s| s.ip().is_loopback()),
        "put public services behind the filtered gateway"
    );
    ensure!(
        !v.p2p.relay_server
            && v.storage.storage_accounts.is_empty()
            && v.storage.relay_wallet.is_none()
            && !v.storage.rpc_storage
            && v.storage.verifier_cmd.is_none(),
        "privileged storage and relay options unavailable on public nodes"
    );
    let identity = node_key(
        v.p2p.node_key.as_deref().context("--node-key must be a provisioned encrypted keystore")?,
        seal,
    )?;
    let peer = identity.public().to_peer_id().to_string();
    let index = role.seat();
    let mut signer = None;
    let guard = if let Some(i) = index {
        ensure!(
            v.key.len() == 1
                && a.beacon_share.is_none()
                && v.storage.checkpoint.is_none()
                && v.storage.snapshot.is_none()
                && v.storage.gateway.is_none()
                && v.storage.certificates.is_none()
                && !v.storage.explorer,
            "a signer needs exactly one key, without snapshot sync or gateway services"
        );
        let seat = &r.manifest.validators[i];
        ensure!(seat.peer_id == peer, "peer id differs from assigned seat");
        let key_lock = File::open(&v.key[0])?;
        key_lock.try_lock().context("the BLS keystore is already held by another signer")?;
        let (k, encrypted) = borgchain::keys::load_key_file(&v.key[0])?;
        ensure!(
            encrypted && k.public_key() == seat.bls_pubkey,
            "wrong seat BLS key or plaintext key"
        );
        signer = Some(k);
        let sk = key_arg(a.account_key.as_deref().context("missing seat account")?, seal, false)?;
        ensure!(
            borg_protocol::address_of(&sk).map_err(anyhow::Error::msg)? == seat.account,
            "wrong seat account"
        );
        let (id, share) = beacon_share_file(
            a.beacon_share_file.as_deref().context("missing beacon share")?,
            seal,
            false,
        )?;
        let chain = r.fingerprint.chain_id;
        let sig =
            borg_protocol::beacon::sign_share(&share, chain, 0).map_err(anyhow::Error::msg)?;
        ensure!(
            usize::from(id) == i + 1
                && borg_protocol::beacon::verify(
                    r.manifest.beacon_shares[i].as_slice(),
                    &sig,
                    chain,
                    0
                ),
            "wrong beacon share or index"
        );
        v.ext = Some(std::sync::Arc::new(
            borg_node::sidecar::Sidecar::new(sk, chain, Some((id, share)))
                .map_err(anyhow::Error::msg)?,
        ));
        Some((acquire(&v.datadir, &binding(&r, i), r.genesis.timestamp)?, key_lock))
    } else {
        ensure!(
            v.key.is_empty()
                && a.account_key.is_none()
                && a.beacon_share_file.is_none()
                && a.beacon_share.is_none()
                && r.manifest.validators.iter().all(|v| v.peer_id != peer)
                && !v.datadir.join("signer.lock").try_exists()?
                && !v.datadir.join("signer.active").try_exists()?,
            "gateway cannot hold a seat or signing credentials"
        );
        None
    };
    v.p2p.bootnode = r
        .manifest
        .bootnodes
        .into_iter()
        .enumerate()
        .filter_map(|(j, node)| (Some(j) != index).then_some(node))
        .collect();
    Ok(Startup {
        genesis: r.genesis,
        identity: Some(borgchain::validator::BootstrapIdentity { peer: identity, signer }),
        _guard: guard,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seat_lock_is_exclusive_and_missing_state_stops_signing() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let d = dir.path();
        let take = || acquire(d, b"v2", u64::MAX);
        assert!(take().is_err());
        fs::write(d.join("signer.lock"), b"v2")?;
        assert!(acquire(d, b"v1", u64::MAX).is_err());
        assert!(acquire(d, b"v2", 0).is_err());
        let first = take()?;
        assert!(take().is_err());
        drop(first);
        assert!(take().is_ok());
        fs::write(d.join("mdbx.dat"), b"test")?;
        assert!(take().is_ok());
        assert!(acquire(d, b"v2", 0).is_err());
        File::create_new(d.join("signer.active"))?;
        assert!(take().is_err());
        fs::create_dir(d.join("consensus"))?;
        fs::write(d.join("consensus/consensus-state.json"), "{}")?;
        assert!(acquire(d, b"v2", 0).is_ok());
        fs::write(d.join("mdbx.dat"), b"")?;
        assert!(take().is_err());
        Ok(())
    }
}

//! Info: (20261220 - Luphia)
//! Public inputs for the zero-supply Borg bootstrap profile. No development-genesis overlay.
use alloy_primitives::{Address, B256, Bytes, U256, address, keccak256};
use anyhow::{Context, Result, ensure};
use borgchain_primitives::{
    Genesis, bls,
    genesis::{BlsPublicKey, BorgSeat, ChainConfig, GenesisAccount},
};
use libp2p::{Multiaddr, PeerId, multiaddr::Protocol};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// Info: (20261220 - Luphia) Every input is explicit. Order is the one-based seat and beacon index.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    pub chain_id: u64,
    pub timestamp: u64,
    pub platform: Address,
    pub issuer: Address,
    pub validators: [BorgSeat; 4],
    pub bootnodes: [Multiaddr; 4],
    pub beacon_group: BlsPublicKey,
    pub beacon_shares: [BlsPublicKey; 4],
    pub beacon_threshold: u8,
    pub proposal_bps: u64,
    pub first_directive: FirstDirective,
}

/// Info: (20261220 - Luphia) Changing this policy requires a new profile.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub enum FirstDirective {
    #[serde(rename = "quota-v1")]
    QuotaV1,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Fingerprint {
    pub chain_id: u64,
    pub sha256: B256,
    pub genesis_hash: B256,
    pub state_root: B256,
}

#[derive(Debug)]
pub struct Release {
    pub manifest: Manifest,
    pub genesis: Genesis,
    pub bytes: Vec<u8>,
    pub fingerprint: Fingerprint,
}

fn forbidden() -> &'static (BTreeSet<Address>, BTreeSet<BlsPublicKey>) {
    static KNOWN: OnceLock<(BTreeSet<Address>, BTreeSet<BlsPublicKey>)> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let template: Genesis =
            serde_json::from_str(crate::DEV_TEMPLATE).expect("embedded dev genesis");
        let mut accounts: BTreeSet<_> = template.alloc.into_keys().collect();
        accounts.extend([
            crate::dev_address(crate::DEV_PLATFORM_KEY),
            crate::dev_address(crate::DEV_ISSUER_KEY),
            address!("333ac7c4cf17f67ad6fd1be6f8cacc15f9abc62b"),
            address!("876b21bc5ee17d2c1ec9d27761363d8ac9d2c566"),
            address!("d587908cd9d72eb33c1a81f701adb55f12a53854"),
            address!("17f9efb6778abf0ce77aa733bf0afb5216b72dc3"),
            Address::ZERO,
            borg_protocol::PROTOCOL,
        ]);
        let mut keys = BTreeSet::new();
        for seat in template.dev_validators {
            accounts.extend([seat.owner, seat.fee_recipient]);
            keys.insert(seat.bls_pubkey);
        }
        for i in 0..64 {
            keys.insert(bls::dev_key(i).public_key());
            for secret in [bls::dev_eth_key(i), crate::dev_validator_key(i as usize)] {
                accounts.insert(borg_protocol::address_of(&secret).expect("dev address"));
            }
        }
        (accounts, keys)
    })
}

impl Manifest {
    pub fn load(path: &Path) -> Result<Self> {
        serde_json::from_slice(&fs::read(path)?).context("invalid public bootstrap manifest")
    }

    fn validate_identities(&self) -> Result<()> {
        let (blocked, dev_keys) = forbidden();
        let mut accounts = BTreeSet::new();
        let mut keys = BTreeSet::new();
        let mut endpoints = BTreeSet::new();
        for a in [self.platform, self.issuer]
            .into_iter()
            .chain(self.validators.iter().map(|v| v.account))
        {
            ensure!(
                !blocked.contains(&a) && accounts.insert(a),
                "reserved or duplicate account {a}"
            );
        }
        ensure!(self.beacon_threshold == 3, "expected 3-of-4 beacon");
        for key in self
            .validators
            .iter()
            .map(|v| v.bls_pubkey)
            .chain(self.beacon_shares)
            .chain([self.beacon_group])
        {
            ensure!(
                !dev_keys.contains(&key) && keys.insert(key),
                "development or duplicate BLS key"
            );
        }
        for (v, node) in self.validators.iter().zip(&self.bootnodes) {
            let peer: PeerId = v.peer_id.parse().context("invalid peer id")?;
            let mut endpoint = node.clone();
            ensure!(
                peer.to_string() == v.peer_id && endpoint.pop() == Some(Protocol::P2p(peer)),
                "bootnode does not match seat peer"
            );
            let parts: Vec<_> = endpoint.iter().collect();
            ensure!(
                matches!(&parts[..], [Protocol::Ip4(ip), Protocol::Udp(1..), Protocol::QuicV1]
                if !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast())
                    && endpoints.insert(endpoint.clone()),
                "expected distinct direct IPv4 QUIC bootnodes"
            );
        }
        Ok(())
    }

    pub fn build(self, expected_chain_id: u64) -> Result<Release> {
        ensure!(self.chain_id == expected_chain_id, "wrong chain id");
        self.validate_identities()?;
        let storage = borg_protocol::bootstrap_storage(
            self.platform,
            self.issuer,
            &self.validators.each_ref().map(|v| v.account),
            self.beacon_group.as_slice(),
            &self.beacon_shares.map(|k| k.0).concat(),
            self.proposal_bps,
        )
        .map_err(anyhow::Error::msg)?;
        let word = |u: U256| B256::from(u.to_be_bytes::<32>());
        let protocol = GenesisAccount {
            nonce: 1,
            balance: U256::ZERO,
            code: Bytes::from_static(&[0xfe]),
            storage: storage.into_iter().map(|(k, v)| (word(k), word(v))).collect(),
        };
        let genesis = Genesis {
            dev: false,
            config: ChainConfig {
                chain_id: self.chain_id,
                committee_size: 4,
                borg_bootstrap: self.validators.to_vec(),
                ..Default::default()
            },
            timestamp: self.timestamp,
            extra_data: keccak256(serde_json::to_vec(&self)?).to_vec().into(),
            dev_validators: vec![],
            dev_tee_root: None,
            alloc: BTreeMap::from([(borg_protocol::PROTOCOL, protocol)]),
        };
        genesis.validate()?;
        let mut bytes = serde_json::to_vec_pretty(&genesis)?;
        bytes.push(b'\n');
        let header = borgchain_system::genesis_header(&genesis)?;
        let fingerprint = Fingerprint {
            chain_id: self.chain_id,
            sha256: B256::from_slice(&Sha256::digest(&bytes)),
            genesis_hash: header.hash_slow(),
            state_root: header.state_root,
        };
        Ok(Release { manifest: self, genesis, bytes, fingerprint })
    }
}

impl Release {
    pub fn verify(&self, bytes: &[u8], pin: &Fingerprint) -> Result<()> {
        ensure!(self.bytes == bytes, "genesis differs from the canonical public inputs");
        ensure!(
            &self.fingerprint == pin,
            "wrong chain id, file SHA-256, genesis hash or state root"
        );
        Ok(())
    }
}

pub fn verified(manifest: &Path, genesis: &Path, pin: &Path) -> Result<Release> {
    let pin: Fingerprint =
        serde_json::from_slice(&fs::read(pin)?).context("invalid release pin")?;
    let release = Manifest::load(manifest)?.build(pin.chain_id)?;
    release.verify(&fs::read(genesis)?, &pin)?;
    Ok(release)
}

#[derive(Debug, clap::Subcommand)]
pub enum Command {
    // Info: (20261220 - Luphia)
    /// Build canonical genesis from public inputs and print its independent release pin.
    Build {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        chain_id: u64,
        #[arg(long)]
        out: PathBuf,
    },
    // Info: (20261220 - Luphia)
    /// Rebuild from public inputs and check the exact file and separately approved fingerprint.
    Verify {
        #[arg(long)]
        manifest: PathBuf,
        #[arg(long)]
        genesis: PathBuf,
        #[arg(long)]
        pin: PathBuf,
    },
}

pub fn run(cmd: Command) -> Result<()> {
    let release = match cmd {
        Command::Build { manifest, chain_id, out } => {
            let release = Manifest::load(&manifest)?.build(chain_id)?;
            let mut file = File::create_new(out)?;
            file.write_all(&release.bytes)?;
            file.sync_all()?;
            release
        }
        Command::Verify { manifest, genesis, pin } => verified(&manifest, &genesis, &pin)?,
    };
    println!("{}", serde_json::to_string_pretty(&release.fingerprint)?);
    Ok(())
}

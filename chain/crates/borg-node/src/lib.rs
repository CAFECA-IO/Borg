//! Borg chain node library: development genesis and keys (`docs/design/CHAIN-C0.md`).

pub mod explorer;
pub mod objects;
pub mod receipts;
pub mod sidecar;

use alloy_primitives::{Address, U256};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

/// Development chain id (dev only; the public network registers its own id before launch).
pub const DEV_CHAIN_ID: u64 = 28221;

/// Insecure, publicly known development keys (Hardhat accounts #0 and #1).
pub const DEV_PLATFORM_KEY: &str =
    "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
/// Development owner-credential issuer.
pub const DEV_ISSUER_KEY: &str = "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";

/// BorgChain's development genesis, the template of Borg's.
const DEV_TEMPLATE: &str = include_str!("../../../genesis/dev.json");

#[derive(Debug, Clone, clap::Args)]
pub struct GenesisArgs {
    /// Output file.
    #[arg(long, default_value = "borg-dev.json")]
    pub out: PathBuf,
    /// Chain id.
    #[arg(long, default_value_t = DEV_CHAIN_ID)]
    pub chain_id: u64,
    /// Blocks per epoch (one regen settlement per epoch; 14400 × 6 s = one day).
    #[arg(long, default_value_t = 14400)]
    pub epoch_slots: u64,
    /// Seconds per slot.
    #[arg(long, default_value_t = 6)]
    pub slot_seconds: u64,
    /// Platform address (default: the development platform key).
    #[arg(long)]
    pub platform: Option<Address>,
    /// Owner-credential issuer (default: the development issuer key).
    #[arg(long)]
    pub issuer: Option<Address>,
    /// Protocol parameter override, `name=value` (values in wei for amounts, e.g.
    /// `regen.fee=60000000000000000000`; counts and epochs as integers). Repeatable.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    pub params: Vec<String>,
    /// Extra funded account, `address=nanite`. Repeatable.
    #[arg(long = "fund", value_name = "ADDRESS=NANITE")]
    pub fund: Vec<String>,
    /// Disable the development Locutus free mode (`locutus.free`).
    #[arg(long)]
    pub no_free_locutus: bool,
    /// Keep only the first N of the template's development validators (BLS keys `keys dev N`), fund
    /// their development account keys ([`dev_validator_key`]) and make those accounts the
    /// inclusion-guarantee validators (C1.5). Without it the template's validators stay and no
    /// inclusion validators are set (single-producer devnet).
    #[arg(long)]
    pub validators: Option<usize>,
    /// A validator of a real network, `NAME,BLS_PUBKEY,PROOF_OF_POSSESSION,ACCOUNT` (from
    /// `borg-chain keys new` and `borg-chain account-new`). Repeatable; replaces the template's
    /// development validators. The account receives the fees, signs inclusion receipts and is
    /// funded with 1,000 nanite.
    #[arg(long = "validator", value_name = "NAME,BLS,POP,ACCOUNT")]
    pub real_validators: Vec<String>,
}

/// Development account key of validator `i` (insecure, public): signs inclusion receipts and pays
/// for the validator's protocol transactions.
pub fn dev_validator_key(i: usize) -> [u8; 32] {
    let mut b = b"borg dev validator ".to_vec();
    b.extend_from_slice(&(i as u64).to_be_bytes());
    alloy_primitives::keccak256(b).0
}

/// Parses a hex secret key.
pub fn key(hex_key: &str) -> [u8; 32] {
    let mut k = [0u8; 32];
    hex::decode_to_slice(hex_key, &mut k).expect("constant key");
    k
}

/// Address of a hex secret key.
pub fn dev_address(hex_key: &str) -> Address {
    borg_protocol::address_of(&key(hex_key)).expect("constant key")
}

fn hex_u256(v: U256) -> String {
    format!("{v:#x}")
}

/// Builds the genesis JSON.
pub fn genesis(a: &GenesisArgs) -> Result<serde_json::Value> {
    let mut g: serde_json::Value = serde_json::from_str(DEV_TEMPLATE)?;
    let platform = a.platform.unwrap_or_else(|| dev_address(DEV_PLATFORM_KEY));
    let issuer = a.issuer.unwrap_or_else(|| dev_address(DEV_ISSUER_KEY));
    let mut params: Vec<(String, U256)> = Vec::new();
    if !a.no_free_locutus {
        params.push(("locutus.free".into(), U256::from(1)));
    }
    for p in &a.params {
        let (n, v) =
            p.split_once('=').with_context(|| format!("--param {p}: expected NAME=VALUE"))?;
        if !borg_protocol::PARAMS.contains(&n) {
            bail!("unknown parameter {n}");
        }
        params.push((n.to_owned(), v.parse::<U256>().with_context(|| format!("--param {p}"))?));
    }
    let refs: Vec<(&str, U256)> = params.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    let accounts: Vec<Address> = if !a.real_validators.is_empty() {
        let mut vs = Vec::new();
        let mut accts: Vec<Address> = Vec::new();
        for v in &a.real_validators {
            let parts: Vec<&str> = v.split(',').map(str::trim).collect();
            let [name, bls, pop, account] = parts[..] else {
                bail!("--validator {v}: expected NAME,BLS_PUBKEY,POP,ACCOUNT");
            };
            let account: Address = account.parse().with_context(|| format!("--validator {v}"))?;
            vs.push(serde_json::json!({
                "name": name,
                "blsPubkey": bls,
                "proofOfPossession": pop,
                "owner": format!("{account:#x}"),
                "feeRecipient": format!("{account:#x}"),
                "stakeNanite": 1000,
            }));
            if !accts.contains(&account) {
                accts.push(account);
            }
        }
        g["devValidators"] = vs.into();
        accts
    } else {
        match a.validators {
            Some(n) => {
                let vs = g["devValidators"].as_array_mut().context("template devValidators")?;
                if n > vs.len() {
                    bail!("--validators {n}: the template has {} development validators", vs.len());
                }
                vs.truncate(n);
                let accounts = (0..n)
                    .map(|i| {
                        borg_protocol::address_of(&dev_validator_key(i)).map_err(anyhow::Error::msg)
                    })
                    .collect::<Result<Vec<Address>>>()?;
                // The block producer the protocol records is the fee recipient: make it the account
                // that signs receipts, so faults land on the validator that receipted.
                for (v, a) in vs.iter_mut().zip(&accounts) {
                    v["feeRecipient"] = format!("{a:#x}").into();
                }
                accounts
            }
            None => Vec::new(),
        }
    };
    let storage = borg_protocol::genesis_storage_with(platform, issuer, &refs, &accounts)
        .map_err(anyhow::Error::msg)?;

    let c = &mut g["config"];
    c["chainId"] = a.chain_id.into();
    c["epochSlots"] = a.epoch_slots.into();
    c["slotSeconds"] = a.slot_seconds.into();
    g["extraData"] = format!("0x{}", hex::encode("Borg devnet")).into();

    let nanite = U256::from(borg_protocol::NANITE);
    let alloc = g["alloc"].as_object_mut().context("template alloc")?;
    let mut put = |addr: Address, nanite_amount: U256| {
        alloc.insert(
            format!("{addr:#x}"),
            serde_json::json!({ "nonce": 0, "balance": hex_u256(nanite_amount * nanite), "code": "0x", "storage": {} }),
        );
    };
    put(platform, U256::from(1_000_000_000u64));
    for v in &accounts {
        put(*v, U256::from(1_000u64));
    }
    for f in &a.fund {
        let (ad, n) =
            f.split_once('=').with_context(|| format!("--fund {f}: expected ADDRESS=NANITE"))?;
        put(ad.parse()?, n.parse::<U256>()?);
    }
    let storage: serde_json::Map<String, serde_json::Value> = storage
        .into_iter()
        .map(|(k, v)| (format!("{:#066x}", k), serde_json::Value::from(format!("{:#066x}", v))))
        .collect();
    // Nonce 1 keeps the protocol account from ever being cleared as empty (EIP-161); the code
    // (INVALID) only makes `extcodesize` non-zero for contracts that check it.
    alloc.insert(
        format!("{:#x}", borg_protocol::PROTOCOL),
        serde_json::json!({ "nonce": 1, "balance": "0x0", "code": "0xfe", "storage": storage }),
    );
    Ok(g)
}

impl GenesisArgs {
    /// Defaults with the given epoch length.
    pub fn dev(epoch_slots: u64) -> Self {
        Self {
            out: PathBuf::from("borg-dev.json"),
            chain_id: DEV_CHAIN_ID,
            epoch_slots,
            slot_seconds: 6,
            platform: None,
            issuer: None,
            params: Vec::new(),
            fund: Vec::new(),
            no_free_locutus: false,
            validators: None,
            real_validators: Vec::new(),
        }
    }
}

/// Genesis as BorgChain's type.
pub fn genesis_typed(a: &GenesisArgs) -> Result<borgchain_primitives::Genesis> {
    let json = serde_json::to_string_pretty(&genesis(a)?)?;
    borgchain_primitives::Genesis::from_json(&json).context("generated genesis is invalid")
}

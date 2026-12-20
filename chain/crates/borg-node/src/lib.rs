//! Info: (20261219 - Luphia) Borg chain node library: development genesis and keys (`docs/design/CHAIN-C0.md`).

pub mod benchmark;
pub mod catalog;
pub mod ceremony;
pub mod explorer;
pub mod index;
pub mod mainnet;
pub mod objects;
pub mod receipts;
pub mod sidecar;

use alloy_primitives::{Address, U256};
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

// Info: (20261219 - Luphia)
/// Development chain id (dev only; the public network registers its own id before launch).
pub const DEV_CHAIN_ID: u64 = 28221;

// Info: (20261219 - Luphia)
/// Insecure, publicly known development keys (Hardhat accounts #0 and #1).
pub const DEV_PLATFORM_KEY: &str =
    "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";
// Info: (20261219 - Luphia)
/// Development owner-credential issuer.
pub const DEV_ISSUER_KEY: &str = "59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d";

// Info: (20261219 - Luphia)
/// BorgChain's development genesis, the template of Borg's.
const DEV_TEMPLATE: &str = include_str!("../../../genesis/dev.json");

#[derive(Debug, Clone, clap::Args)]
pub struct GenesisArgs {
    // Info: (20261219 - Luphia)
    /// Output file.
    #[arg(long, default_value = "borg-dev.json")]
    pub out: PathBuf,
    // Info: (20261219 - Luphia)
    /// Chain id.
    #[arg(long, default_value_t = DEV_CHAIN_ID)]
    pub chain_id: u64,
    // Info: (20261219 - Luphia)
    /// Blocks per epoch (one regen settlement per epoch; 14400 × 6 s = one day).
    #[arg(long, default_value_t = 14400)]
    pub epoch_slots: u64,
    // Info: (20261219 - Luphia)
    /// Seconds per slot.
    #[arg(long, default_value_t = 6)]
    pub slot_seconds: u64,
    // Info: (20261219 - Luphia)
    /// Platform address (default: the development platform key).
    #[arg(long)]
    pub platform: Option<Address>,
    // Info: (20261219 - Luphia)
    /// Owner-credential issuer (default: the development issuer key).
    #[arg(long)]
    pub issuer: Option<Address>,
    // Info: (20261219 - Luphia)
    /// Protocol parameter override, `name=value` (values in wei for amounts, e.g.
    /// `regen.fee=60000000000000000000`; counts and epochs as integers). Repeatable.
    #[arg(long = "param", value_name = "NAME=VALUE")]
    pub params: Vec<String>,
    // Info: (20261219 - Luphia)
    /// Extra funded account, `address=nanite`. Repeatable.
    #[arg(long = "fund", value_name = "ADDRESS=NANITE")]
    pub fund: Vec<String>,
    // Info: (20261219 - Luphia)
    /// Disable the development Locutus free mode (`locutus.free`).
    #[arg(long)]
    pub no_free_locutus: bool,
    // Info: (20261219 - Luphia)
    /// Keep only the first N of the template's development validators (BLS keys `keys dev N`), fund
    /// their development account keys ([`dev_validator_key`]) and make those accounts the
    /// inclusion-guarantee validators (C1.5). Without it the template's validators stay and no
    /// inclusion validators are set (single-producer devnet).
    #[arg(long)]
    pub validators: Option<usize>,
    // Info: (20261219 - Luphia)
    /// A validator of a real network, `NAME,BLS_PUBKEY,PROOF_OF_POSSESSION,ACCOUNT` (from
    /// `borg-chain keys new` and `borg-chain account-new`). Repeatable; replaces the template's
    /// development validators. The account receives the fees, signs inclusion receipts and is
    /// funded with 1,000 nanite.
    #[arg(long = "validator", value_name = "NAME,BLS,POP,ACCOUNT")]
    pub real_validators: Vec<String>,
    // Info: (20261219 - Luphia)
    /// The platform's genesis balance in nanite (default 1,000,000,000 for development chains).
    #[arg(long)]
    pub platform_nanite: Option<u64>,
    // Info: (20261219 - Luphia)
    /// Leave out the template's development accounts (the well-known test keys whose private keys
    /// are public): any chain reachable by others, e.g. the testnet with a public RPC.
    #[arg(long)]
    pub no_dev_accounts: bool,
    // Info: (20261220 - Luphia)
    /// Enable typed data work and detailed inference receipts on a fresh development chain.
    #[arg(long)]
    pub markets_v2: bool,
}

// Info: (20261219 - Luphia)
/// Development account key of validator `i` (insecure, public): signs inclusion receipts and pays
/// for the validator's protocol transactions.
pub fn dev_validator_key(i: usize) -> [u8; 32] {
    let mut b = b"borg dev validator ".to_vec();
    b.extend_from_slice(&(i as u64).to_be_bytes());
    alloy_primitives::keccak256(b).0
}

// Info: (20261219 - Luphia)
/// Parses a hex secret key.
pub fn key(hex_key: &str) -> [u8; 32] {
    let mut k = [0u8; 32];
    hex::decode_to_slice(hex_key, &mut k).expect("constant key");
    k
}

// Info: (20261219 - Luphia)
/// Address of a hex secret key.
pub fn dev_address(hex_key: &str) -> Address {
    borg_protocol::address_of(&key(hex_key)).expect("constant key")
}

fn hex_u256(v: U256) -> String {
    format!("{v:#x}")
}

// Info: (20261219 - Luphia)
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
                // Info: (20261219 - Luphia) The block producer the protocol records is the fee recipient: make it the account
                // Info: (20261219 - Luphia) that signs receipts, so faults land on the validator that receipted.
                for (v, a) in vs.iter_mut().zip(&accounts) {
                    v["feeRecipient"] = format!("{a:#x}").into();
                }
                accounts
            }
            None => Vec::new(),
        }
    };
    let mut storage = borg_protocol::genesis_storage_with(platform, issuer, &refs, &accounts)
        .map_err(anyhow::Error::msg)?;
    if a.markets_v2 {
        storage.insert(borg_protocol::store::slot("borg.market.v2", &[]), U256::ONE);
    }

    let c = &mut g["config"];
    c["chainId"] = a.chain_id.into();
    c["epochSlots"] = a.epoch_slots.into();
    c["slotSeconds"] = a.slot_seconds.into();
    g["extraData"] = format!("0x{}", hex::encode("Borg devnet")).into();

    let nanite = U256::from(borg_protocol::NANITE);
    let alloc = g["alloc"].as_object_mut().context("template alloc")?;
    if a.no_dev_accounts {
        alloc.clear();
    }
    let mut put = |addr: Address, nanite_amount: U256| {
        alloc.insert(
            format!("{addr:#x}"),
            serde_json::json!({ "nonce": 0, "balance": hex_u256(nanite_amount * nanite), "code": "0x", "storage": {} }),
        );
    };
    put(platform, U256::from(a.platform_nanite.unwrap_or(1_000_000_000)));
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
    // Info: (20261219 - Luphia) Nonce 1 keeps the protocol account from ever being cleared as empty (EIP-161); the code
    // Info: (20261219 - Luphia) (INVALID) only makes `extcodesize` non-zero for contracts that check it.
    alloc.insert(
        format!("{:#x}", borg_protocol::PROTOCOL),
        serde_json::json!({ "nonce": 1, "balance": "0x0", "code": "0xfe", "storage": storage }),
    );
    Ok(g)
}

impl GenesisArgs {
    // Info: (20261219 - Luphia)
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
            platform_nanite: None,
            no_dev_accounts: false,
            markets_v2: false,
        }
    }
}

// Info: (20261219 - Luphia)
/// Genesis as BorgChain's type.
pub fn genesis_typed(a: &GenesisArgs) -> Result<borgchain_primitives::Genesis> {
    let json = serde_json::to_string_pretty(&genesis(a)?)?;
    borgchain_primitives::Genesis::from_json(&json).context("generated genesis is invalid")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Info: (20261219 - Luphia)
    /// 對外開放的網路不放範本的開發帳戶（私鑰公開的測試金鑰），平台的初始額度可以指定（2026-12-07）。
    #[test]
    fn public_genesis_has_no_dev_accounts() {
        let v = "n146,0x8b21444457291a7f6a282410707fd6ec9698f8078c4beb24416dbd6fb4dec8fc3064cdd64971289ef68136209da1f742,0xb587ad8c31434cb758a7f5453a75cae7a9476bf352cfe02fa143f28dab3a8db94706cee2a8fbe702e009ba6e02cff3f80732f18484f41822ad87fbbcfce78b47e780f576ed51b8379a321f4ee093e697842abc3a480f6294e6f197bedf3c723d,0xcDbb5DEd6e754Ff5Be201213fD92a07f027d676E";
        let platform: Address = "0x333aC7C4cf17f67AD6fd1bE6F8CACc15f9abC62b".parse().unwrap();
        let a = GenesisArgs {
            platform: Some(platform),
            real_validators: vec![v.into()],
            platform_nanite: Some(10_000),
            no_dev_accounts: true,
            ..GenesisArgs::dev(14_400)
        };
        let g = genesis(&a).unwrap();
        let alloc = g["alloc"].as_object().unwrap();
        let mut keys: Vec<&String> = alloc.keys().collect();
        keys.sort();
        assert_eq!(keys.len(), 3, "{keys:?}");
        let bal = |k: &str| alloc[k]["balance"].as_str().unwrap().to_owned();
        assert_eq!(
            bal("0x333ac7c4cf17f67ad6fd1be6f8cacc15f9abc62b"),
            hex_u256(U256::from(10_000u64) * U256::from(borg_protocol::NANITE))
        );
        assert!(alloc.contains_key("0xcdbb5ded6e754ff5be201213fd92a07f027d676e"));
        // Info: (20261219 - Luphia) 開發鏈照舊：開發帳戶與 10 億
        let d = genesis(&GenesisArgs::dev(32)).unwrap();
        assert!(d["alloc"].as_object().unwrap().len() > 3);
        assert!(genesis_typed(&a).is_ok());
    }
}

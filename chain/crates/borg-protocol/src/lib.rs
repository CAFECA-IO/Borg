//! Info: (20261219 - Luphia)
//! Borg protocol modules (CHAIN.md §4; C1 scope in `docs/design/CHAIN-C0.md`).
//!
//! Installed into BorgChain through the Borg patch in `borgchain_exec::hooks`:
//!
//! - **protocol-native accounts** (§4.3): drone and human accounts, owner and controller, spending
//!   limits, the transfer floor, status checks and idempotency keys, enforced *before* the EVM;
//! - **owner registry**: owners are registered automatically from an issuer's credential (on
//!   development chains the dev issuer key);
//! - **`DirectiveRegistry`**: platform and owner directives with monotonic versions;
//! - **regen** (§4.8): `activate()`, maturation, the per-epoch regen fee, debt and death;
//! - **`Params`** (§5.3) with defaults linked to `regen.fee`;
//! - **`LocutusRegistry`**, minimal: endpoints, models and prices, and the development free mode.
//!
//! Everything is stored in the storage of [`PROTOCOL`] ([`store`]); the precompile at the same
//! address is the read and write interface ([`abi::IBorgProtocol`]).

pub mod abi;
pub mod beacon;
pub mod commission;
pub mod device;
pub mod economy;
pub mod escrow;
pub mod frontier;
pub mod hire;
pub mod inclusion;
pub mod jury;
pub mod keys;
pub mod locutus;
pub mod rewards;
pub mod store;
pub mod vinculum;

use abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use alloy_primitives::{Address, B256, Bytes, Log, Signature, U256, address, keccak256};
use alloy_sol_types::{SolCall, SolError, SolEvent, SolInterface, SolValue};
use borgchain_exec::hooks::{
    BlockInfo, CallInfo, CallResult, ProtocolHooks, StateAccess, TxClass, TxInfo,
};
use store::{Field, GenesisState, Store, slot};

/// Info: (20261219 - Luphia) Address of the protocol precompile and its storage.
pub const PROTOCOL: Address = address!("0x000000000000000000000000000000000000b046");

/// Info: (20261219 - Luphia) One nanite in wei (18 decimals). One micro-nanite (the body's unit) is 10^12 wei.
pub const NANITE: u128 = 1_000_000_000_000_000_000;

/// Info: (20261219 - Luphia) Marker of the idempotency-key suffix: calldata ends with `BORGIDEM ‖ key (32 bytes)`.
pub const IDEM_MAGIC: &[u8; 8] = b"BORGIDEM";

/// Info: (20261219 - Luphia) Account kinds.
pub const KIND_DRONE: u8 = 1;
/// Info: (20261219 - Luphia) Human account (owners are registered as human accounts).
pub const KIND_HUMAN: u8 = 2;

/// Info: (20261219 - Luphia) Registered, not yet activated.
pub const STATUS_REGISTERED: u8 = 1;
/// Info: (20261219 - Luphia) Activated: heartbeat, maturation, regen fee.
pub const STATUS_ACTIVE: u8 = 2;
/// Info: (20261219 - Luphia) Dead (final).
pub const STATUS_DEAD: u8 = 3;
/// Info: (20261219 - Luphia) Frozen by the platform.
pub const STATUS_FROZEN: u8 = 4;

/// Info: (20261219 - Luphia) Directive kinds.
pub const DIRECTIVE_PLATFORM: u8 = 0;
/// Info: (20261219 - Luphia) Owner directive (per drone).
pub const DIRECTIVE_OWNER: u8 = 1;

/// Info: (20261219 - Luphia) Longest directive text.
pub const MAX_DIRECTIVE_BYTES: usize = 64 * 1024;

/// Info: (20261219 - Luphia) Largest gas limit of a free system transaction.
pub const FREE_GAS_MAX: u64 = 1_000_000;

/// Info: (20261219 - Luphia)
/// Parameters the platform may set. Unset values follow their default, several of which are
/// multiples of `regen.fee` (PARAMS.md).
pub const PARAMS: &[&str] = &[
    "regen.fee",
    "regen.maturation",
    "regen.maturation_credit",
    "regen.death_line",
    "account.min_balance",
    "account.floor_decay",
    "account.free_tx",
    "tx.idem_ttl",
    "commission.free_below",
    "jury.bond",
    "locutus.stake",
    "locutus.free",
    "vinculum.inclusion_blocks",
    "escrow.delay",
    "reward.think",
    "reward.min_score",
    "reward.hold_days",
    "settle.delay",
    "settle.max_unsettled",
    "settle.halt",
    "bootstrap.share",
    "recovery.delay",
    "jury.deadline",
    "ask.answer_days",
    "commission.deposit",
    "commission.assign_window",
    "commission.review",
    "commission.min_reward",
    "locutus.unbond",
    "channel.close_delay",
    "device.drone_cap",
    "device.unlock_days",
    "device.drone_max",
    "host.notice",
    "device.downtime_blocks",
    "hire.max_days",
    "hire.notice",
    "owner.new_drones_per_day",
    "owner.credential_ttl",
    "bootstrap.locutus_share",
    "commission.arbitration_fee",
    "bootstrap.locutus_exit_days",
    "owner.issuer_grace",
    "frontier.locutus",
    "frontier.subsidy_cap",
    "unit.template_max",
    "collective.fee_bp",
    "locutus.fraud_ratio",
    "locutus.audit",
];

// Info: (20261219 - Luphia) Gas of precompile calls (provisional schedule, C0 §5.4).
const G_VIEW: u64 = 2_000;
pub(crate) const G_WRITE: u64 = 25_000;
const G_REGISTER: u64 = 60_000;
pub(crate) const G_PER_WORD: u64 = 5_000;

/// Info: (20261219 - Luphia) The Borg protocol.
#[derive(Debug, Default)]
pub struct BorgProtocol;

/// Info: (20261219 - Luphia) Installs the protocol into this process's BorgChain (once; later calls are no-ops).
pub fn install() {
    static P: BorgProtocol = BorgProtocol;
    borgchain_exec::hooks::install(&P);
}

/// Info: (20261219 - Luphia) The idempotency key carried by calldata, if any.
pub fn idem_key(input: &[u8]) -> Option<B256> {
    let n = input.len();
    (n >= 40 && &input[n - 40..n - 32] == IDEM_MAGIC).then(|| B256::from_slice(&input[n - 32..]))
}

fn strip_idem(input: &[u8]) -> &[u8] {
    if idem_key(input).is_some() { &input[..input.len() - 40] } else { input }
}

/// Info: (20261219 - Luphia) Digest an issuer signs to vouch that `owner` (identified by `nullifier`) owns `drone`.
pub fn credential_digest(chain_id: u64, drone: Address, owner: Address, nullifier: B256) -> B256 {
    let mut b = Vec::with_capacity(21 + 32 + 20 + 20 + 32);
    b.extend_from_slice(b"borg-owner-credential");
    b.extend_from_slice(&U256::from(chain_id).to_be_bytes::<32>());
    b.extend_from_slice(drone.as_slice());
    b.extend_from_slice(owner.as_slice());
    b.extend_from_slice(nullifier.as_slice());
    keccak256(&b)
}

/// Info: (20261219 - Luphia)
/// Version 2 of the credential digest (pairing, 2026-12-11): the credential expires after block
/// `expires_block`. `claimOwner` takes only this version; `register` and `reassignOwner` take it
/// as 73 bytes, the signature followed by `expires_block` (8 bytes, big-endian).
pub fn credential_digest_v2(
    chain_id: u64,
    drone: Address,
    owner: Address,
    nullifier: B256,
    expires_block: u64,
) -> B256 {
    let mut b = Vec::with_capacity(24 + 32 + 20 + 20 + 32 + 8);
    b.extend_from_slice(b"borg-owner-credential-v2");
    b.extend_from_slice(&U256::from(chain_id).to_be_bytes::<32>());
    b.extend_from_slice(drone.as_slice());
    b.extend_from_slice(owner.as_slice());
    b.extend_from_slice(nullifier.as_slice());
    b.extend_from_slice(&expires_block.to_be_bytes());
    keccak256(&b)
}

/// Info: (20261219 - Luphia)
/// Signs a version-2 credential: 65 bytes, as `claimOwner` takes it (append `expires_block` as 8
/// big-endian bytes for `register`).
pub fn sign_credential_v2(
    issuer_key: &[u8; 32],
    chain_id: u64,
    drone: Address,
    owner: Address,
    nullifier: B256,
    expires_block: u64,
) -> Result<Vec<u8>, String> {
    let d = credential_digest_v2(chain_id, drone, owner, nullifier, expires_block);
    Ok(sign_digest(issuer_key, d)?.to_vec())
}

/// Info: (20261219 - Luphia) Signs a credential (development issuer, tests and tooling): 65 bytes `r ‖ s ‖ v` (v = 27/28).
pub fn sign_credential(
    issuer_key: &[u8; 32],
    chain_id: u64,
    drone: Address,
    owner: Address,
    nullifier: B256,
) -> Result<Vec<u8>, String> {
    let key = k256::ecdsa::SigningKey::from_bytes(issuer_key.into()).map_err(|e| e.to_string())?;
    let digest = credential_digest(chain_id, drone, owner, nullifier);
    let (sig, rec) = key.sign_prehash_recoverable(digest.as_slice()).map_err(|e| e.to_string())?;
    let mut out = sig.to_bytes().to_vec();
    out.push(27 + rec.to_byte());
    Ok(out)
}

/// Info: (20261219 - Luphia) Signs a 32-byte digest (65 bytes, `v` = 27 or 28).
pub fn sign_digest(key: &[u8; 32], digest: B256) -> Result<[u8; 65], String> {
    let key = k256::ecdsa::SigningKey::from_bytes(key.into()).map_err(|e| e.to_string())?;
    let (sig, rec) = key.sign_prehash_recoverable(digest.as_slice()).map_err(|e| e.to_string())?;
    let mut out = [0u8; 65];
    out[..64].copy_from_slice(&sig.to_bytes());
    out[64] = 27 + rec.to_byte();
    Ok(out)
}

/// Info: (20261219 - Luphia) Address of a secp256k1 secret key.
pub fn address_of(secret: &[u8; 32]) -> Result<Address, String> {
    let key = k256::ecdsa::SigningKey::from_bytes(secret.into()).map_err(|e| e.to_string())?;
    let p = key.verifying_key().to_encoded_point(false);
    Ok(Address::from_slice(&keccak256(&p.as_bytes()[1..])[12..]))
}

pub(crate) fn recover(sig: &[u8], digest: B256) -> Option<Address> {
    if sig.len() != 65 {
        return None;
    }
    Signature::from_raw(sig).ok()?.recover_address_from_prehash(&digest).ok()
}

fn u(v: u128) -> U256 {
    U256::from(v)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- params

fn param_slots(name: &str) -> (U256, U256) {
    (slot("param.set", &[name.as_bytes()]), slot("param", &[name.as_bytes()]))
}

/// Info: (20261219 - Luphia) Current value of a parameter (set value or linked default).
pub fn param(st: &mut Store<'_>, name: &str) -> Result<U256, String> {
    let (set, val) = param_slots(name);
    if !st.get(set)?.is_zero() {
        return st.get(val);
    }
    let fee = |st: &mut Store<'_>| param(st, "regen.fee");
    Ok(match name {
        "regen.fee" => u(48 * NANITE),
        "regen.maturation" => U256::from(14),
        "regen.maturation_credit" | "regen.death_line" => fee(st)? * U256::from(3),
        "account.min_balance" => param(st, "regen.maturation")? * fee(st)?,
        "account.floor_decay" => U256::from(28),
        "account.free_tx" => U256::from(50),
        "tx.idem_ttl" => U256::from(30),
        "commission.free_below" | "jury.bond" => fee(st)?,
        "locutus.stake" => fee(st)? * U256::from(30),
        // Info: (20261219 - Luphia) a bootstrap Locutus redeems at most 50 regeneration fees a day (CHAIN.md §4.6)
        "bootstrap.locutus_share" => fee(st)? * U256::from(50),
        // Info: (20261219 - Luphia) the bootstrap Locutus retire after public ones served half the network this many epochs
        "bootstrap.locutus_exit_days" => U256::from(14),
        "locutus.free" => U256::ZERO,
        "vinculum.inclusion_blocks" => U256::from(20),
        // Info: (20261219 - Luphia) 48 hours of 6-second slots (CHAIN.md §4.3)
        "escrow.delay" | "recovery.delay" => U256::from(28_800),
        "owner.new_drones_per_day" => U256::from(5),
        // Info: (20261219 - Luphia) epochs (days): a verification is valid for a year; owners of a removed issuer have 30 days
        "owner.credential_ttl" => U256::from(365),
        "owner.issuer_grace" => U256::from(30),
        other => match economy::default_param(st, other)?
            .or(device::default_param(st, other)?)
            .or(frontier::default_param(st, other)?)
        {
            Some(v) => v,
            None => match jury::default_param(other)
                .or_else(|| commission::default_param(other))
                .or_else(|| locutus::default_param(other))
                .or_else(|| hire::default_param(other))
            {
                Some(v) => v,
                None => return Err(format!("unknown parameter {other}")),
            },
        },
    })
}

pub(crate) fn param_u64(st: &mut Store<'_>, name: &str) -> Result<u64, String> {
    Ok(param(st, name)?.saturating_to())
}

fn set_param(st: &mut Store<'_>, name: &str, value: U256) -> Result<(), String> {
    if !PARAMS.contains(&name) {
        return Err(format!("unknown parameter {name}"));
    }
    let (set, val) = param_slots(name);
    st.set(set, U256::from(1))?;
    st.set(val, value)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- roles, epoch

pub(crate) fn platform(st: &mut Store<'_>) -> Result<Address, String> {
    st.get_addr(slot("role", &[b"platform"]))
}

fn issuer(st: &mut Store<'_>) -> Result<Address, String> {
    st.get_addr(slot("role", &[b"issuer"]))
}

pub(crate) fn epoch(st: &mut Store<'_>) -> Result<u64, String> {
    st.get_u64(slot("epoch", &[]))
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- owners

fn owner_address(st: &mut Store<'_>, id: u64) -> Result<Address, String> {
    if id == 0 {
        return Ok(Address::ZERO);
    }
    st.get_addr(slot("owner.addr", &[&id.to_be_bytes()]))
}

/// Info: (20261219 - Luphia) The drone's current owner (zero when ownerless or the owner id is banned).
pub(crate) fn owner_of(st: &mut Store<'_>, drone: Address) -> Result<Address, String> {
    let id = st.acct_u64(drone, Field::OwnerId)?;
    if id != 0 && owner_banned(st, id)? {
        return Ok(Address::ZERO);
    }
    owner_address(st, id)
}

/// Info: (20261219 - Luphia)
/// Banned, directly or through the id that replaced it (re-verification after an issuer was removed
/// carries the ban over, CHAIN.md §4.3).
pub(crate) fn owner_banned(st: &mut Store<'_>, id: u64) -> Result<bool, String> {
    let mut id = id;
    for _ in 0..8 {
        if st.get_u64(slot("owner.banned", &[&id.to_be_bytes()]))? != 0 {
            return Ok(true);
        }
        let next = st.get_u64(slot("owner.replaced", &[&id.to_be_bytes()]))?;
        if next == 0 {
            break;
        }
        id = next;
    }
    Ok(false)
}

/// Info: (20261219 - Luphia) Whether `a` is an accepted issuer now.
fn issuer_ok(st: &mut Store<'_>, a: Address) -> Result<bool, String> {
    Ok((a == issuer(st)? && !a.is_zero())
        || st.get_u64(slot("owner.issuerOk", &[a.as_slice()]))? != 0)
}

pub const OWNER_VALID: u8 = 1;
pub const OWNER_EXPIRED: u8 = 2;
/// Info: (20261219 - Luphia) The issuer was removed; the owner must re-verify with another issuer within the grace period.
pub const OWNER_GRACE: u8 = 3;
pub const OWNER_BANNED: u8 = 4;
/// Info: (20261219 - Luphia) Re-verified under a new id (`replacedBy`).
pub const OWNER_REPLACED: u8 = 5;

/// Info: (20261219 - Luphia)
/// (status, epoch the verification lapses, replacing id) of owner `id` (CHAIN.md §4.3 OwnerRegistry):
/// a verification lasts `owner.credential_ttl` epochs and is renewed by any new credential; when its
/// issuer is removed it lapses `owner.issuer_grace` epochs later at the latest. An expired owner
/// cannot add drones or devices without a new credential; existing ones keep running.
pub fn owner_status(st: &mut Store<'_>, id: u64) -> Result<(u8, u64, u64), String> {
    let idb = id.to_be_bytes();
    let replaced = st.get_u64(slot("owner.replaced", &[&idb]))?;
    let verified = st.get_u64(slot("owner.verified", &[&idb]))?.saturating_sub(1);
    let mut expires = verified + param_u64(st, "owner.credential_ttl")?;
    let iss = st.get_addr(slot("owner.issuer", &[&idb]))?;
    let removed = st.get_u64(slot("owner.issuerRemoved", &[iss.as_slice()]))?;
    let in_grace = removed != 0 && !issuer_ok(st, iss)?;
    if in_grace {
        expires = expires.min(removed - 1 + param_u64(st, "owner.issuer_grace")?);
    }
    let e = epoch(st)?;
    let status = if owner_banned(st, id)? {
        OWNER_BANNED
    } else if replaced != 0 {
        OWNER_REPLACED
    } else if e >= expires {
        OWNER_EXPIRED
    } else if in_grace {
        OWNER_GRACE
    } else {
        OWNER_VALID
    };
    Ok((status, expires, replaced))
}

/// Info: (20261219 - Luphia) Records which issuer verified owner `id` and when (OwnerRegistry, CHAIN.md §4.3).
pub(crate) fn note_issuer(st: &mut Store<'_>, id: u64, issuer: Address) -> Result<(), String> {
    if id == 0 {
        return Ok(());
    }
    st.set_addr(slot("owner.issuer", &[&id.to_be_bytes()]), issuer)?;
    let e = epoch(st)?;
    st.set_u64(slot("owner.verified", &[&id.to_be_bytes()]), e + 1)
}

/// Info: (20261219 - Luphia) `owner.new_drones_per_day` new drones per owner and epoch.
fn count_new_drone(st: &mut Store<'_>, id: u64) -> Result<(), String> {
    if id == 0 {
        return Ok(());
    }
    let e = epoch(st)?;
    let k = slot("owner.new", &[&id.to_be_bytes(), &e.to_be_bytes()]);
    let n = st.get_u64(k)?;
    if n >= param_u64(st, "owner.new_drones_per_day")? {
        return Err("this owner registered its new drones for today".into());
    }
    st.set_u64(k, n + 1)
}

/// Info: (20261219 - Luphia) Owner id for a credential, registering the owner on first use.
pub(crate) fn bind_owner(
    st: &mut Store<'_>,
    owner: Address,
    nullifier: B256,
) -> Result<u64, String> {
    let by_null = slot("owner.null", &[nullifier.as_slice()]);
    let by_addr = slot("owner.id", &[owner.as_slice()]);
    let known = st.get_u64(by_null)?;
    if known != 0 && owner_banned(st, known)? {
        return Err("this owner is banned".into());
    }
    if known != 0 {
        if owner_address(st, known)? != owner {
            return Err("credential belongs to another owner address".into());
        }
        return Ok(known);
    }
    let old = st.get_u64(by_addr)?;
    if old != 0 {
        // Info: (20261219 - Luphia) Re-verification with another issuer after the old one was removed: a new id replaces the
        // Info: (20261219 - Luphia) old one; the ban and the drones (which keep the old id) follow.
        let iss = st.get_addr(slot("owner.issuer", &[&old.to_be_bytes()]))?;
        let removed = st.get_u64(slot("owner.issuerRemoved", &[iss.as_slice()]))? != 0;
        if !removed || issuer_ok(st, iss)? {
            return Err("owner address already has another identity".into());
        }
        if owner_banned(st, old)? {
            return Err("this owner is banned".into());
        }
    }
    let next = slot("owner.next", &[]);
    let id = st.get_u64(next)? + 1;
    st.set_u64(next, id)?;
    st.set_u64(by_null, id)?;
    st.set_u64(by_addr, id)?;
    st.set_addr(slot("owner.addr", &[&id.to_be_bytes()]), owner)?;
    if old != 0 {
        st.set_u64(slot("owner.replaced", &[&old.to_be_bytes()]), id)?;
    }
    if st.acct_u64(owner, Field::Kind)? == 0 {
        st.set_acct_u64(owner, Field::Kind, KIND_HUMAN as u64)?;
    }
    Ok(id)
}

pub(crate) fn check_credential(
    st: &mut Store<'_>,
    chain_id: u64,
    drone: Address,
    owner: Address,
    nullifier: B256,
    credential: &[u8],
) -> Result<Address, String> {
    let (credential, digest) = if credential.len() == 65 + 8 {
        // Info: (20261219 - Luphia) Version 2: the signature, then the expiry block.
        let exp = u64::from_be_bytes(credential[65..].try_into().expect("8 bytes"));
        if st.get_u64(slot("block", &[]))? > exp {
            return Err("owner credential expired".into());
        }
        (&credential[..65], credential_digest_v2(chain_id, drone, owner, nullifier, exp))
    } else {
        (credential, credential_digest(chain_id, drone, owner, nullifier))
    };
    let issuer = issuer(st)?;
    match recover(credential, digest) {
        Some(a) if a == issuer && !issuer.is_zero() => Ok(a),
        Some(a) if st.get_u64(slot("owner.issuerOk", &[a.as_slice()]))? != 0 => Ok(a),
        _ => Err("invalid owner credential".into()),
    }
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- accounts

/// Info: (20261219 - Luphia) Effective controller: only the drone's current owner can control it.
pub(crate) fn controller(st: &mut Store<'_>, drone: Address) -> Result<Address, String> {
    let c = st.get_addr(store::acct(drone, Field::Controller))?;
    let owner = owner_of(st, drone)?;
    Ok(if !c.is_zero() && c == owner { c } else { Address::ZERO })
}

const FUND_IN: &str = "fund.in";
const FUND_OUT: &str = "fund.out";

/// Info: (20261219 - Luphia) Adds to a drone's cumulative owner funding or withdrawals (`fundingOf`).
fn add_funding(
    st: &mut Store<'_>,
    which: &str,
    drone: Address,
    amount: U256,
) -> Result<(), String> {
    let k = slot(which, &[drone.as_slice()]);
    let cur = st.get(k)?;
    st.set(k, cur + amount)
}

/// Info: (20261219 - Luphia) Transfer floor of `a` at the current epoch (CHAIN.md §4.8).
pub fn floor(st: &mut Store<'_>, a: Address) -> Result<U256, String> {
    if st.acct_u64(a, Field::Kind)? != KIND_DRONE as u64
        || st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64
    {
        return Ok(U256::ZERO);
    }
    let k = epoch(st)?.saturating_sub(st.acct_u64(a, Field::Activated)?);
    let m = param_u64(st, "regen.maturation")?;
    let min = param(st, "account.min_balance")?;
    if k < m {
        return Ok(min);
    }
    let d = param_u64(st, "account.floor_decay")?;
    let j = k - m;
    Ok(if j < d { min * U256::from(d - j) / U256::from(d) } else { U256::ZERO })
}

fn min_nonzero(a: U256, b: U256) -> U256 {
    match (a.is_zero(), b.is_zero()) {
        (true, _) => b,
        (_, true) => a,
        _ => a.min(b),
    }
}

/// Info: (20261219 - Luphia) (per transaction, per epoch, spent this epoch); zero limit = none.
fn limits(st: &mut Store<'_>, a: Address) -> Result<(U256, U256, U256), String> {
    let per_tx = min_nonzero(st.acct(a, Field::LimitTxPlatform)?, st.acct(a, Field::LimitTxOwner)?);
    let daily =
        min_nonzero(st.acct(a, Field::LimitDayPlatform)?, st.acct(a, Field::LimitDayOwner)?);
    let spent = if st.acct_u64(a, Field::SpentEpoch)? == epoch(st)? {
        st.acct(a, Field::Spent)?
    } else {
        U256::ZERO
    };
    Ok((per_tx, daily, spent))
}

/// Info: (20261219 - Luphia)
/// Moves `amount` from `a` into the protocol (bonds, deposits, rewards locked in a call), under
/// the same rules as a transfer: a drone's debt, floor and spending limits.
pub(crate) fn spend(st: &mut Store<'_>, a: Address, amount: U256) -> Result<(), String> {
    if amount.is_zero() {
        return Ok(());
    }
    if st.acct_u64(a, Field::Kind)? == KIND_DRONE as u64 {
        check_spend(st, a, amount, amount)?;
        let e = epoch(st)?;
        let cur = if st.acct_u64(a, Field::SpentEpoch)? == e {
            st.acct(a, Field::Spent)?
        } else {
            U256::ZERO
        };
        st.set_acct_u64(a, Field::SpentEpoch, e)?;
        st.set_acct(a, Field::Spent, cur + amount)?;
    }
    st.state().transfer(a, Some(PROTOCOL), amount).map_err(|e| format!("insufficient balance: {e}"))
}

/// Info: (20261219 - Luphia) Burns `amount` held by the protocol at the start of the next block (calls cannot burn).
pub(crate) fn burn_from_protocol(st: &mut Store<'_>, amount: U256) -> Result<(), String> {
    let k = slot("burn.pending", &[]);
    let v = st.get(k)?;
    st.set(k, v + amount)
}

/// Info: (20261219 - Luphia) Rules a drone's own spending must satisfy.
fn check_spend(st: &mut Store<'_>, a: Address, value: U256, max_cost: U256) -> Result<(), String> {
    if !value.is_zero() && !st.acct(a, Field::Debt)?.is_zero() {
        return Err("account is in debt: spending is refused".into());
    }
    let floor = floor(st, a)?;
    let balance = st.state().balance(a)?;
    // Info: (20261219 - Luphia) The floor limits what leaves the account; a transaction that cannot spend anything (a
    // Info: (20261219 - Luphia) free system transaction) is not a transfer.
    if !floor.is_zero() && !max_cost.is_zero() && balance.saturating_sub(max_cost) < floor {
        return Err(format!(
            "transfer floor: the balance must stay at least {floor} wei (has {balance}, spends up to {max_cost})"
        ));
    }
    let (per_tx, daily, spent) = limits(st, a)?;
    if !per_tx.is_zero() && value > per_tx {
        return Err(format!("spending limit: {value} exceeds {per_tx} per transaction"));
    }
    if !daily.is_zero() && spent + value > daily {
        return Err(format!("spending limit: {} exceeds {daily} per epoch", spent + value));
    }
    Ok(())
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- directives

fn dir_slots(kind: u8, drone: Address) -> (U256, U256, U256, U256) {
    let k = [&[kind][..], drone.as_slice()];
    (slot("dir.v", &k), slot("dir.b", &k), slot("dir.t", &k), slot("dir.last", &k))
}

pub(crate) fn has_platform_directive(st: &mut Store<'_>) -> Result<bool, String> {
    let (v, ..) = dir_slots(DIRECTIVE_PLATFORM, Address::ZERO);
    Ok(st.get_u64(v)? != 0)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- regen

pub(crate) fn burn(st: &mut Store<'_>, a: Address, amount: U256) -> Result<(), String> {
    if amount.is_zero() {
        return Ok(());
    }
    st.state().transfer(a, None, amount)?;
    let k = slot("stats.burned", &[]);
    let b = st.get(k)?;
    st.set(k, b + amount)
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- precompile

fn revert(msg: impl Into<String>, gas: u64) -> CallResult {
    let output = alloy_sol_types::Revert::from(msg.into()).abi_encode().into();
    CallResult::Revert { output, gas }
}

pub(crate) fn words(n: usize) -> u64 {
    n.div_ceil(32) as u64
}

pub(crate) fn log(st: &mut Store<'_>, ev: &impl SolEvent) {
    st.state().log(Log { address: PROTOCOL, data: ev.encode_log_data() });
}

impl BorgProtocol {
    fn view(&self, st: &mut Store<'_>, call: Call) -> Result<Option<Vec<u8>>, String> {
        if let Some(out) = frontier::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = vinculum::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = beacon::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = inclusion::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = escrow::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = economy::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = keys::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = jury::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = commission::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = locutus::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = device::view(st, &call)? {
            return Ok(Some(out));
        }
        if let Some(out) = hire::view(st, &call)? {
            return Ok(Some(out));
        }
        Ok(Some(match call {
            Call::accountOf(c) => {
                let a = c.account;
                let owner_id = st.acct_u64(a, Field::OwnerId)?;
                let owner = owner_address(st, owner_id)?;
                let ret = I::accountOfReturn {
                    kind: st.acct_u64(a, Field::Kind)? as u8,
                    status: st.acct_u64(a, Field::Status)? as u8,
                    ownerId: owner_id,
                    owner,
                    controller: controller(st, a)?,
                    activatedEpoch: st.acct_u64(a, Field::Activated)?,
                    debt: st.acct(a, Field::Debt)?,
                    floor: floor(st, a)?,
                    anchorHead: st.get_b256(store::acct(a, Field::AnchorHead))?,
                    anchorEvents: st.acct_u64(a, Field::AnchorEvents)?,
                };
                I::accountOfCall::abi_encode_returns(&ret)
            }
            Call::limitsOf(c) => {
                let (per_tx, daily, spent) = limits(st, c.drone)?;
                I::limitsOfCall::abi_encode_returns(&I::limitsOfReturn {
                    perTx: per_tx,
                    daily,
                    spentThisEpoch: spent,
                })
            }
            Call::fundingOf(c) => I::fundingOfCall::abi_encode_returns(&I::fundingOfReturn {
                funded: st.get(slot(FUND_IN, &[c.drone.as_slice()]))?,
                withdrawn: st.get(slot(FUND_OUT, &[c.drone.as_slice()]))?,
            }),
            Call::param(c) => I::paramCall::abi_encode_returns(&param(st, &c.name)?),
            Call::directive(c) => {
                let (v, b, t, _) = dir_slots(c.kind, c.drone);
                let version = st.get_u64(v)?;
                let ret = I::directiveReturn {
                    version,
                    blockNumber: st.get_u64(b)?,
                    text: if version == 0 {
                        String::new()
                    } else {
                        String::from_utf8_lossy(&st.get_bytes(t)?).into_owned()
                    },
                };
                I::directiveCall::abi_encode_returns(&ret)
            }
            Call::epoch(_) => I::epochCall::abi_encode_returns(&I::epochReturn {
                current: epoch(st)?,
                slots: st.get_u64(slot("epoch.slots", &[]))?,
            }),
            Call::idemTx(c) => {
                let k = slot("idem", &[c.sender.as_slice(), c.key.as_slice()]);
                let ttl = param_u64(st, "tx.idem_ttl")?;
                let at =
                    st.get_u64(slot("idem.epoch", &[c.sender.as_slice(), c.key.as_slice()]))?;
                let h = st.get_b256(k)?;
                let live = !h.is_zero() && epoch(st)?.saturating_sub(at) < ttl;
                I::idemTxCall::abi_encode_returns(&if live { h } else { B256::ZERO })
            }
            Call::ownerIdOf(c) => I::ownerIdOfCall::abi_encode_returns(
                &st.get_u64(slot("owner.id", &[c.owner.as_slice()]))?,
            ),
            Call::roles(_) => I::rolesCall::abi_encode_returns(&I::rolesReturn {
                platform: platform(st)?,
                issuer: issuer(st)?,
            }),
            Call::locutusCount(_) => {
                I::locutusCountCall::abi_encode_returns(&st.get(slot("loc.len", &[]))?)
            }
            Call::locutusAt(c) => {
                let i: u64 = c.index.saturating_to();
                if i >= st.get_u64(slot("loc.len", &[]))? {
                    return Err("no such Locutus".into());
                }
                let op = st.get_addr(slot("loc", &[&i.to_be_bytes()]))?;
                let ret = I::locutusAtReturn {
                    operator: op,
                    endpoint: String::from_utf8_lossy(
                        &st.get_bytes(slot("loc.endpoint", &[op.as_slice()]))?,
                    )
                    .into_owned(),
                    isPrivate: !st.get(slot("loc.private", &[op.as_slice()]))?.is_zero(),
                    vision: !st.get(slot("loc.vision", &[op.as_slice()]))?.is_zero(),
                    models: st.get(slot("loc.models", &[op.as_slice()]))?,
                };
                I::locutusAtCall::abi_encode_returns(&ret)
            }
            Call::modelAt(c) => {
                let op = c.operator;
                let i: u64 = c.index.saturating_to();
                if i >= st.get_u64(slot("loc.models", &[op.as_slice()]))? {
                    return Err("no such model".into());
                }
                let k =
                    |f: &str| slot("loc.model", &[op.as_slice(), &i.to_be_bytes(), f.as_bytes()]);
                let ret = I::modelAtReturn {
                    model: String::from_utf8_lossy(&st.get_bytes(k("name"))?).into_owned(),
                    inputPrice: st.get(k("in"))?,
                    cachedPrice: st.get(k("cached"))?,
                    outputPrice: st.get(k("out"))?,
                    cacheTtl: st.get_u64(k("ttl"))?,
                };
                I::modelAtCall::abi_encode_returns(&ret)
            }
            Call::ownerInfo(c) => {
                let id = c.ownerId;
                let e = epoch(st)?;
                let ret = I::ownerInfoReturn {
                    owner: owner_address(st, id)?,
                    issuer: st.get_addr(slot("owner.issuer", &[&id.to_be_bytes()]))?,
                    verifiedEpoch: st
                        .get_u64(slot("owner.verified", &[&id.to_be_bytes()]))?
                        .saturating_sub(1),
                    banned: owner_banned(st, id)?,
                    newToday: st
                        .get_u64(slot("owner.new", &[&id.to_be_bytes(), &e.to_be_bytes()]))?,
                };
                I::ownerInfoCall::abi_encode_returns(&ret)
            }
            Call::ownerStatus(c) => {
                let (status, expires, replaced) = owner_status(st, c.ownerId)?;
                I::ownerStatusCall::abi_encode_returns(&I::ownerStatusReturn {
                    status,
                    expiresEpoch: expires,
                    replacedBy: replaced,
                })
            }
            Call::credentialVersion(_) => I::credentialVersionCall::abi_encode_returns(&2u8),
            Call::isIssuer(c) => {
                let ok = (c.issuer == issuer(st)? && !c.issuer.is_zero())
                    || st.get_u64(slot("owner.issuerOk", &[c.issuer.as_slice()]))? != 0;
                I::isIssuerCall::abi_encode_returns(&ok)
            }
            Call::burned(_) => {
                I::burnedCall::abi_encode_returns(&st.get(slot("stats.burned", &[]))?)
            }
            _ => return Ok(None),
        }))
    }

    /// Info: (20261219 - Luphia) State-changing calls. `Err` reverts the call.
    fn write(&self, st: &mut Store<'_>, c: &CallInfo<'_>, call: Call) -> Result<u64, String> {
        let me = c.caller;
        let is_drone = |st: &mut Store<'_>| -> Result<bool, String> {
            Ok(st.acct_u64(me, Field::Kind)? == KIND_DRONE as u64)
        };
        let status = |st: &mut Store<'_>, a: Address| st.acct_u64(a, Field::Status);
        if let Call::sponsorHistory(r) = &call {
            rewards::sponsor(st, me, r.epoch, r.amount)?;
            log(st, &I::HistorySponsored { epoch: r.epoch, sponsor: me, amount: r.amount });
            return Ok(G_WRITE * 3);
        }
        if let Some(g) = frontier::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = vinculum::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = beacon::write(st, me, c.chain_id, &call)? {
            return Ok(g);
        }
        if let Some(g) = inclusion::write(st, me, c.chain_id, &call)? {
            return Ok(g);
        }
        if let Some(g) = escrow::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = economy::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = keys::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = jury::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = commission::write(st, me, &call)? {
            return Ok(g);
        }
        if let Some(g) = locutus::write(st, me, c.chain_id, &call)? {
            return Ok(g);
        }
        if let Some(g) = device::write(st, me, c.chain_id, &call)? {
            return Ok(g);
        }
        if let Some(g) = hire::write(st, me, &call)? {
            return Ok(g);
        }
        match call {
            Call::register(r) => {
                if st.acct_u64(me, Field::Kind)? != 0 {
                    return Err("account already exists".into());
                }
                let iss =
                    check_credential(st, c.chain_id, me, r.owner, r.nullifier, &r.credential)?;
                let owner_id =
                    if r.owner.is_zero() { 0 } else { bind_owner(st, r.owner, r.nullifier)? };
                note_issuer(st, owner_id, iss)?;
                count_new_drone(st, owner_id)?;
                st.set_acct_u64(me, Field::Kind, KIND_DRONE as u64)?;
                st.set_acct_u64(me, Field::Status, STATUS_REGISTERED as u64)?;
                st.set_acct_u64(me, Field::OwnerId, owner_id)?;
                let block = st.get_u64(slot("block", &[]))?;
                st.set_acct_u64(me, Field::Registered, block)?;
                st.set_bytes(store::acct(me, Field::NodeId), &r.nodeId)?;
                log(st, &I::Registered { drone: me, ownerId: owner_id });
                Ok(G_REGISTER + G_PER_WORD * words(r.nodeId.len()))
            }
            Call::activate(_) => {
                if !is_drone(st)? || status(st, me)? != STATUS_REGISTERED as u64 {
                    return Err("only a registered, not yet active drone can activate".into());
                }
                if !has_platform_directive(st)? {
                    return Err("no valid platform directive".into());
                }
                device::check_activate(st, me)?;
                let e = epoch(st)?;
                let b = st.get_u64(slot("block", &[]))?;
                st.set_acct_u64(me, Field::AnchorBlock, b)?;
                st.set_acct_u64(me, Field::Status, STATUS_ACTIVE as u64)?;
                st.set_acct_u64(me, Field::Activated, e)?;
                let len = slot("active.len", &[]);
                let n = st.get_u64(len)?;
                st.set_addr(slot("active", &[&n.to_be_bytes()]), me)?;
                st.set_u64(len, n + 1)?;
                economy::on_activate(st, me)?;
                log(st, &I::Activated { drone: me, epoch: e });
                Ok(G_WRITE * 2)
            }
            Call::setController(r) => {
                if !is_drone(st)? {
                    return Err("only a drone has a controller".into());
                }
                let owner = owner_of(st, me)?;
                if !r.controller.is_zero() && r.controller != owner {
                    return Err("only the drone's current owner can be its controller".into());
                }
                st.set_addr(store::acct(me, Field::Controller), r.controller)?;
                Ok(G_WRITE)
            }
            Call::setLimits(r) => {
                let d = r.drone;
                let owner = owner_of(st, d)?;
                let (ftx, fday) = if me == platform(st)? {
                    (Field::LimitTxPlatform, Field::LimitDayPlatform)
                } else if !owner.is_zero() && me == owner {
                    (Field::LimitTxOwner, Field::LimitDayOwner)
                } else {
                    return Err("only the platform or the drone's owner sets limits".into());
                };
                st.set_acct(d, ftx, r.perTx)?;
                st.set_acct(d, fday, r.daily)?;
                Ok(G_WRITE * 2)
            }
            Call::transferFrom(r) => {
                let d = r.drone;
                if controller(st, d)? != me || me.is_zero() {
                    return Err("caller is not the drone's controller".into());
                }
                let s = status(st, d)?;
                if s == STATUS_DEAD as u64 || s == STATUS_FROZEN as u64 {
                    return Err("account is dead or frozen".into());
                }
                if !st.acct(d, Field::Debt)?.is_zero() {
                    return Err("account is in debt: spending is refused".into());
                }
                let floor = floor(st, d)?;
                let balance = st.state().balance(d)?;
                if balance < r.amount || balance - r.amount < floor {
                    return Err(format!(
                        "transfer floor: the balance must stay at least {floor} wei (has {balance})"
                    ));
                }
                st.state().transfer(d, Some(r.to), r.amount)?;
                add_funding(st, FUND_OUT, d, r.amount)?;
                Ok(G_WRITE * 2)
            }
            // Info: (20261219 - Luphia) Funding through a call (2026-12-10, owner's decision on contract-account owners):
            // Info: (20261219 - Luphia) `fundingOf` counts plain transfers by the transaction's sender, which a contract
            // Info: (20261219 - Luphia) wallet is not; `fund(drone)` carries the value and counts it when the immediate
            // Info: (20261219 - Luphia) caller is the drone's owner or the platform. Anyone may fund; only those count.
            Call::fund(r) => {
                let d = r.drone;
                if st.acct_u64(d, Field::Kind)? != KIND_DRONE as u64 {
                    return Err("fund: not a drone".into());
                }
                if c.value.is_zero() {
                    return Err("fund: no value".into());
                }
                st.state().transfer(PROTOCOL, Some(d), c.value)?;
                let owner = owner_of(st, d)?;
                if me == platform(st)? || (!owner.is_zero() && me == owner) {
                    add_funding(st, FUND_IN, d, c.value)?;
                }
                Ok(G_WRITE * 2)
            }
            Call::setIssuer(r) => {
                if me != platform(st)? {
                    return Err("only the platform keeps the issuer list (bootstrap phase)".into());
                }
                st.set_u64(slot("owner.issuerOk", &[r.issuer.as_slice()]), r.on as u64)?;
                // Info: (20261219 - Luphia) Owners it verified enter the grace period from now (cleared when re-listed)
                let mark = if r.on { 0 } else { epoch(st)? + 1 };
                st.set_u64(slot("owner.issuerRemoved", &[r.issuer.as_slice()]), mark)?;
                Ok(G_WRITE)
            }
            Call::banOwner(r) => {
                if me != platform(st)? {
                    return Err("only the platform bans owners".into());
                }
                st.set_u64(slot("owner.banned", &[&r.ownerId.to_be_bytes()]), r.banned as u64)?;
                Ok(G_WRITE)
            }
            Call::anchor(r) => {
                if !is_drone(st)? || status(st, me)? == STATUS_DEAD as u64 {
                    return Err("only a living drone anchors".into());
                }
                st.set_b256(store::acct(me, Field::AnchorHead), r.head)?;
                st.set_acct_u64(me, Field::AnchorEvents, r.events)?;
                let b = st.get_u64(slot("block", &[]))?;
                st.set_acct_u64(me, Field::AnchorBlock, b)?;
                log(st, &I::Anchored { drone: me, head: r.head, events: r.events });
                Ok(G_WRITE)
            }
            Call::reassignOwner(r) => {
                if me != platform(st)? {
                    return Err("only the platform reassigns owners".into());
                }
                if st.acct_u64(r.drone, Field::Kind)? != KIND_DRONE as u64 {
                    return Err("not a drone".into());
                }
                let iss = check_credential(
                    st,
                    c.chain_id,
                    r.drone,
                    r.newOwner,
                    r.nullifier,
                    &r.credential,
                )?;
                let id =
                    if r.newOwner.is_zero() { 0 } else { bind_owner(st, r.newOwner, r.nullifier)? };
                note_issuer(st, id, iss)?;
                st.set_acct_u64(r.drone, Field::OwnerId, id)?;
                // Info: (20261219 - Luphia) The previous owner's control ends now.
                st.set_addr(store::acct(r.drone, Field::Controller), Address::ZERO)?;
                st.set_acct(r.drone, Field::LimitTxOwner, U256::ZERO)?;
                st.set_acct(r.drone, Field::LimitDayOwner, U256::ZERO)?;
                Ok(G_WRITE * 3)
            }
            Call::claimOwner(r) => {
                if !is_drone(st)? {
                    return Err("only a drone claims an owner".into());
                }
                if st.acct_u64(me, Field::OwnerId)? != 0 {
                    return Err("the drone already has an owner".into());
                }
                if r.owner.is_zero() {
                    return Err("no owner".into());
                }
                if st.acct_u64(me, Field::Hired)? != 0 {
                    return Err("the drone is hired; claim an owner after the hire ends".into());
                }
                if r.credential.len() != 65 {
                    return Err(
                        "claimOwner takes a version-2 credential (65 bytes and expiresBlock)"
                            .into(),
                    );
                }
                let mut v2 = r.credential.to_vec();
                v2.extend_from_slice(&r.expiresBlock.to_be_bytes());
                let iss = check_credential(st, c.chain_id, me, r.owner, r.nullifier, &v2)?;
                let id = bind_owner(st, r.owner, r.nullifier)?;
                note_issuer(st, id, iss)?;
                count_new_drone(st, id)?;
                st.set_acct_u64(me, Field::OwnerId, id)?;
                st.set_addr(store::acct(me, Field::Controller), Address::ZERO)?;
                st.set_acct(me, Field::LimitTxOwner, U256::ZERO)?;
                st.set_acct(me, Field::LimitDayOwner, U256::ZERO)?;
                log(st, &I::OwnerClaimed { drone: me, ownerId: id });
                Ok(G_WRITE * 4)
            }
            Call::publishDirective(r) => {
                self.directive_auth(st, me, r.kind, r.drone)?;
                if r.text.len() > MAX_DIRECTIVE_BYTES {
                    return Err("directive text too long".into());
                }
                let (v, b, t, last) = dir_slots(r.kind, r.drone);
                if r.version <= st.get_u64(last)? {
                    return Err("directive version must increase".into());
                }
                st.set_u64(v, r.version)?;
                st.set_u64(last, r.version)?;
                let block = st.get_u64(slot("block", &[]))?;
                st.set_u64(b, block)?;
                st.set_bytes(t, r.text.as_bytes())?;
                log(
                    st,
                    &I::DirectivePublished { kind: r.kind, drone: r.drone, version: r.version },
                );
                Ok(G_WRITE + G_PER_WORD * words(r.text.len()))
            }
            Call::revokeDirective(r) => {
                self.directive_auth(st, me, r.kind, r.drone)?;
                let (v, ..) = dir_slots(r.kind, r.drone);
                st.set_u64(v, 0)?;
                Ok(G_WRITE)
            }
            Call::setParam(r) => {
                if me != platform(st)? {
                    return Err("only the platform sets parameters".into());
                }
                set_param(st, &r.name, r.value)?;
                Ok(G_WRITE)
            }
            Call::registerLocutus(r) => {
                // Info: (20261219 - Luphia) Anyone registers; paid channels need a stake (C2, `locutus::serves`).
                let op = me.as_slice();
                let idx = slot("loc.index", &[op]);
                if st.get_u64(idx)? == 0 {
                    let len = slot("loc.len", &[]);
                    let n = st.get_u64(len)?;
                    st.set_addr(slot("loc", &[&n.to_be_bytes()]), me)?;
                    st.set_u64(len, n + 1)?;
                    st.set_u64(idx, n + 1)?;
                }
                st.set_bytes(slot("loc.endpoint", &[op]), r.endpoint.as_bytes())?;
                st.set(slot("loc.private", &[op]), U256::from(r.isPrivate as u8))?;
                st.set(slot("loc.vision", &[op]), U256::from(r.vision as u8))?;
                Ok(G_WRITE * 2 + G_PER_WORD * words(r.endpoint.len()))
            }
            Call::setModel(r) => {
                let op = me.as_slice();
                if st.get_u64(slot("loc.index", &[op]))? == 0 {
                    return Err("register as a Locutus first".into());
                }
                if r.cachedPrice > r.inputPrice {
                    return Err("cached-read price must not exceed the input price".into());
                }
                let name_key =
                    slot("loc.modelidx", &[op, keccak256(r.model.as_bytes()).as_slice()]);
                let mut i = st.get_u64(name_key)?;
                if i == 0 {
                    let len = slot("loc.models", &[op]);
                    let n = st.get_u64(len)?;
                    st.set_u64(len, n + 1)?;
                    i = n + 1;
                    st.set_u64(name_key, i)?;
                }
                let i = i - 1;
                let k = |f: &str| slot("loc.model", &[op, &i.to_be_bytes(), f.as_bytes()]);
                st.set_bytes(k("name"), r.model.as_bytes())?;
                st.set(k("in"), r.inputPrice)?;
                st.set(k("cached"), r.cachedPrice)?;
                st.set(k("out"), r.outputPrice)?;
                st.set_u64(k("ttl"), r.cacheTtl)?;
                Ok(G_WRITE * 3 + G_PER_WORD * words(r.model.len()))
            }
            _ => Err("not a state-changing call".into()),
        }
    }

    fn directive_auth(
        &self,
        st: &mut Store<'_>,
        me: Address,
        kind: u8,
        drone: Address,
    ) -> Result<(), String> {
        match kind {
            DIRECTIVE_PLATFORM if drone.is_zero() && me == platform(st)? => Ok(()),
            DIRECTIVE_PLATFORM => Err("only the platform publishes platform directives".into()),
            DIRECTIVE_OWNER => {
                let owner = owner_of(st, drone)?;
                if !owner.is_zero() && owner == me {
                    Ok(())
                } else {
                    Err("only the drone's current owner publishes its owner directive".into())
                }
            }
            _ => Err("unknown directive kind".into()),
        }
    }
}

impl ProtocolHooks for BorgProtocol {
    fn record_committee(
        &self,
        state: &mut dyn StateAccess,
        e: u64,
        work: &[borgchain_exec::hooks::SeatWork],
        passes: &[u32],
        rewards: Address,
    ) -> Result<U256, String> {
        rewards::snapshot(&mut Store::new(state), e, work, passes, rewards)
    }
    fn close_accounts(
        &self,
        state: &mut dyn StateAccess,
        delta: &borgchain_exec::hooks::BlockDelta,
    ) -> Result<U256, String> {
        rewards::close(&mut Store::new(state), delta)
    }

    fn rotation_marker(&self) -> Option<U256> {
        Some(slot("borg.rotation", &[]))
    }

    fn address(&self) -> Address {
        PROTOCOL
    }

    fn call(&self, state: &mut dyn StateAccess, c: &CallInfo<'_>) -> CallResult {
        let input = strip_idem(c.input);
        let Ok(call) = Call::abi_decode(input) else {
            return revert("unknown call", G_VIEW);
        };
        let mut st = Store::new(state);
        // Info: (20261220 - Luphia) On older chains both selectors retain the exact historical unknown-call result and gas.
        if (matches!(call, Call::dataTerms(_)) && !rewards::markets(&mut st).unwrap_or(false))
            || (matches!(call, Call::sponsorHistory(_))
                && !rewards::active(&mut st).unwrap_or(false))
        {
            return revert("unknown call", G_VIEW);
        }
        let base = G_VIEW + G_PER_WORD / 8 * words(input.len());
        // Info: (20261219 - Luphia) Only `fund` takes value (a contract-account owner's funding, 2026-12-10). Checked before
        // Info: (20261219 - Luphia) the views too: a view sent with value used to keep the value in the protocol's account.
        if !c.value.is_zero() && !matches!(call, Call::fund(_)) {
            return revert("the protocol does not accept value", base.min(c.gas_limit));
        }
        match self.view(&mut st, call.clone()) {
            Ok(Some(out)) => {
                return if base > c.gas_limit {
                    revert("out of gas", c.gas_limit)
                } else {
                    CallResult::Ok { output: Bytes::from(out), gas: base }
                };
            }
            Ok(None) => {}
            Err(e) => return revert(e, base.min(c.gas_limit)),
        }
        if c.is_static {
            return revert("state change in a static call", base.min(c.gas_limit));
        }
        match self.write(&mut st, c, call) {
            Ok(g) if base + g <= c.gas_limit => {
                CallResult::Ok { output: Bytes::new(), gas: base + g }
            }
            Ok(_) => revert("out of gas", c.gas_limit),
            Err(e) => revert(e, base.min(c.gas_limit)),
        }
    }

    fn resolve_sender(
        &self,
        state: &mut dyn StateAccess,
        signer: Address,
    ) -> Result<Address, String> {
        keys::resolve_sender(&mut Store::new(state), signer)
    }

    fn validate_tx(&self, state: &mut dyn StateAccess, tx: &TxInfo<'_>) -> Result<TxClass, String> {
        let mut st = Store::new(state);
        let sender = tx.sender;
        keys::check_signer(&mut st, sender, tx.signer)?;
        let kind = st.acct_u64(sender, Field::Kind)?;
        let calldata = strip_idem(tx.input);
        let selector: Option<[u8; 4]> = calldata.get(..4).and_then(|s| s.try_into().ok());
        let to_protocol = tx.to == Some(PROTOCOL);
        let is_anchor = to_protocol && selector == Some(I::anchorCall::SELECTOR);
        // Info: (20261219 - Luphia) A repeated idempotency key is answered first: the transaction already ran.
        if let Some(key) = idem_key(tx.input) {
            let k = [sender.as_slice(), key.as_slice()];
            let h = st.get_b256(slot("idem", &k))?;
            if !h.is_zero() {
                let at = st.get_u64(slot("idem.epoch", &k))?;
                if epoch(&mut st)?.saturating_sub(at) < param_u64(&mut st, "tx.idem_ttl")? {
                    return Err(format!("duplicate idempotency key; original transaction {h}"));
                }
            }
        }
        if kind == KIND_DRONE as u64 {
            let s = st.acct_u64(sender, Field::Status)?;
            if s == STATUS_DEAD as u64 {
                return Err("account is dead".into());
            }
            if s == STATUS_FROZEN as u64 && !is_anchor {
                return Err("account is frozen".into());
            }
            check_spend(&mut st, sender, tx.value, tx.max_cost())?;
        }
        // Info: (20261219 - Luphia) System-transaction quota (CHAIN.md §4.3): zero-fee register, activate and anchor.
        let free_call = match selector {
            // Info: (20261220 - Luphia) The only additional zero-fee bootstrap operations. Normal quotas apply.
            Some(s) if s == I::publishDirectiveCall::SELECTOR => {
                st.get_u64(slot("borg.bootstrap", &[]))? == 1
                    && sender == platform(&mut st)?
                    && !has_platform_directive(&mut st)?
                    && I::publishDirectiveCall::abi_decode_validate(calldata).is_ok_and(|r| {
                        r.kind == DIRECTIVE_PLATFORM
                            && r.drone.is_zero()
                            && r.version == 1
                            && !r.text.is_empty()
                    })
            }
            Some(s) if s == I::beaconShareCall::SELECTOR => {
                let seat = st.get_u64(slot("borg.seat", &[sender.as_slice()]))?;
                let e = epoch(&mut st)?;
                seat > 0
                    && I::beaconShareCall::abi_decode_validate(calldata).is_ok_and(|r| {
                        u64::from(r.index) == seat && r.epoch == e && r.sig.len() == 96
                    })
            }
            Some(s) if s == I::registerCall::SELECTOR => kind == 0,
            Some(s) if s == I::registerDeviceCall::SELECTOR => kind == 0,
            Some(s) if s == I::activateCall::SELECTOR || s == I::anchorCall::SELECTOR => {
                kind == KIND_DRONE as u64
            }
            Some(s) if vinculum::free_for_drones(s) => kind == KIND_DRONE as u64,
            // Info: (20261219 - Luphia) Opening an inference channel: a drone below its transfer floor (every maturing
            // Info: (20261219 - Luphia) drone) cannot pay gas, yet must be able to lock maturation credit on its first day.
            Some(s) if s == I::openChannelCall::SELECTOR => kind == KIND_DRONE as u64,
            // Info: (20261219 - Luphia) Recusing from a jury case costs nothing (CHAIN.md §4.10); nor does publishing the
            // Info: (20261219 - Luphia) node id that deliveries are encrypted to (§4.1).
            Some(s) if s == I::setNodeIdCall::SELECTOR => kind == KIND_DRONE as u64,
            Some(s) if s == I::recuseCall::SELECTOR => kind == KIND_DRONE as u64,
            // Info: (20261219 - Luphia) An ownerless drone binding the owner it paired with (2026-12-11).
            Some(s) if s == I::claimOwnerCall::SELECTOR => kind == KIND_DRONE as u64,
            _ => false,
        };
        let free = tx.max_fee_per_gas == 0
            && to_protocol
            && tx.value.is_zero()
            && tx.gas_limit <= FREE_GAS_MAX
            && free_call
            && {
                let e = epoch(&mut st)?;
                let used = if st.acct_u64(sender, Field::FreeEpoch)? == e {
                    st.acct_u64(sender, Field::FreeCount)?
                } else {
                    0
                };
                used < param_u64(&mut st, "account.free_tx")?
            };
        Ok(TxClass { free })
    }

    fn after_tx(
        &self,
        state: &mut dyn StateAccess,
        tx: &TxInfo<'_>,
        class: TxClass,
        success: bool,
    ) -> Result<(), String> {
        let mut st = Store::new(state);
        let sender = tx.sender;
        let e = epoch(&mut st)?;
        inclusion::after_tx(&mut st, tx)?;
        if let Some(key) = idem_key(tx.input) {
            let k = [sender.as_slice(), key.as_slice()];
            st.set_b256(slot("idem", &k), tx.hash)?;
            st.set_u64(slot("idem.epoch", &k), e)?;
        }
        let per_epoch = |st: &mut Store<'_>, ef: Field, cf: Field, add: U256| {
            let cur = if st.acct_u64(sender, ef)? == e { st.acct(sender, cf)? } else { U256::ZERO };
            st.set_acct_u64(sender, ef, e)?;
            st.set_acct(sender, cf, cur + add)
        };
        if success && !tx.value.is_zero() && st.acct_u64(sender, Field::Kind)? == KIND_DRONE as u64
        {
            per_epoch(&mut st, Field::SpentEpoch, Field::Spent, tx.value)?;
        }
        if class.free {
            per_epoch(&mut st, Field::FreeEpoch, Field::FreeCount, U256::from(1))?;
        }
        // Info: (20261219 - Luphia) Owner funding and withdrawals by plain transfers (CHAIN.md §4.8, `fundingOf`).
        if let (true, false, Some(to)) = (success, tx.value.is_zero(), tx.to) {
            let is_drone = |st: &mut Store<'_>, a: Address| -> Result<bool, String> {
                Ok(st.acct_u64(a, Field::Kind)? == KIND_DRONE as u64)
            };
            if is_drone(&mut st, to)? {
                let (owner, plat) = (owner_of(&mut st, to)?, platform(&mut st)?);
                if sender == plat || (!owner.is_zero() && sender == owner) {
                    add_funding(&mut st, FUND_IN, to, tx.value)?;
                }
            }
            if is_drone(&mut st, sender)? {
                let owner = owner_of(&mut st, sender)?;
                if !owner.is_zero() && to == owner {
                    add_funding(&mut st, FUND_OUT, sender, tx.value)?;
                }
            }
        }
        Ok(())
    }

    fn begin_block(
        &self,
        state: &mut dyn StateAccess,
        number: u64,
        _timestamp: u64,
        epoch_slots: u64,
        block: &BlockInfo,
    ) -> Result<(), String> {
        if number == 0 || epoch_slots == 0 {
            return Ok(());
        }
        let mut st = Store::new(state);
        let e = (number - 1) / epoch_slots;
        st.set_u64(slot("block", &[]), number)?;
        inclusion::begin_block(&mut st, number, block)?;
        let prev = epoch(&mut st)?;
        if e != prev || st.get_u64(slot("epoch.slots", &[]))? != epoch_slots {
            st.set_u64(slot("epoch", &[]), e)?;
            st.set_u64(slot("epoch.slots", &[]), epoch_slots)?;
        }
        // Info: (20261219 - Luphia) Burns collected inside calls (forfeited bonds, commission fees) happen here.
        let pk = slot("burn.pending", &[]);
        let pending = st.get(pk)?;
        if !pending.is_zero() {
            st.state().transfer(PROTOCOL, None, pending)?;
            st.set(pk, U256::ZERO)?;
            let k = slot("stats.burned", &[]);
            let b = st.get(k)?;
            st.set(k, b + pending)?;
        }
        economy::begin_block(&mut st, number, epoch_slots)?;
        Ok(())
    }
}

/// Info: (20261219 - Luphia) Initial protocol storage for the genesis `alloc` of [`PROTOCOL`].
pub fn genesis_storage(
    platform: Address,
    issuer: Address,
    params: &[(&str, U256)],
) -> Result<std::collections::BTreeMap<U256, U256>, String> {
    genesis_storage_with(platform, issuer, params, &[])
}

/// Info: (20261219 - Luphia)
/// [`genesis_storage`] with the bootstrap validators of the inclusion guarantee (C1.5) already set,
/// as `setValidators` would.
pub fn genesis_storage_with(
    platform: Address,
    issuer: Address,
    params: &[(&str, U256)],
    validators: &[Address],
) -> Result<std::collections::BTreeMap<U256, U256>, String> {
    let mut g = GenesisState::default();
    {
        let mut st = Store::new(&mut g);
        st.set_addr(slot("role", &[b"platform"]), platform)?;
        st.set_addr(slot("role", &[b"issuer"]), issuer)?;
        for (name, value) in params {
            set_param(&mut st, name, *value)?;
        }
        if !validators.is_empty() {
            let b: Vec<u8> = validators.iter().flat_map(|a| a.to_vec()).collect();
            st.set_bytes(slot("inc.validators", &[]), &b)?;
        }
    }
    Ok(g.storage)
}

/// Info: (20261220 - Luphia) Install only public identities, accounting rules and the bootstrap beacon.
pub fn bootstrap_storage(
    platform: Address,
    issuer: Address,
    validators: &[Address; 4],
    group: &[u8],
    shares: &[u8],
    proposal_bps: u64,
) -> Result<std::collections::BTreeMap<U256, U256>, String> {
    if proposal_bps > 10_000 {
        return Err("proposal weight exceeds 10000 basis points".into());
    }
    beacon::validate_bootstrap(group, shares)?;
    let mut state =
        GenesisState { storage: genesis_storage_with(platform, issuer, &[], validators)? };
    let mut st = Store::new(&mut state);
    st.set_u64(slot("borg.bootstrap", &[]), 1)?;
    st.set_u64(slot("borg.proposalBps", &[]), proposal_bps)?;
    for (i, a) in validators.iter().enumerate() {
        st.set_u64(slot("borg.seat", &[a.as_slice()]), i as u64 + 1)?;
    }
    beacon::write(
        &mut st,
        platform,
        0,
        &Call::setBeaconCommittee(I::setBeaconCommitteeCall {
            groupKey: Bytes::copy_from_slice(group),
            shareKeys: Bytes::copy_from_slice(shares),
            threshold: 3,
        }),
    )?;
    Ok(state.storage)
}

// Info: (20261231 - Luphia) CM-07 Only transition keys, never balances, issuance or protocol roles.
pub fn rotation_storage(
    retired: Address,
    accounts: [Address; 4],
    group: &[u8],
    shares: &[u8],
    digest: B256,
) -> Result<Vec<(U256, U256)>, String> {
    beacon::validate_bootstrap(group, shares)?;
    if accounts.contains(&retired) || digest.is_zero() {
        return Err("retired seat or empty rotation".into());
    }
    let mut state = GenesisState::default();
    let mut st = Store::new(&mut state);
    st.set_b256(slot("borg.rotation", &[]), digest)?;
    st.set_u64(slot("borg.retired", &[retired.as_slice()]), 1)?;
    st.set_bytes(
        slot("inc.validators", &[]),
        &accounts.iter().flat_map(|a| a.to_vec()).collect::<Vec<_>>(),
    )?;
    for (i, a) in accounts.iter().enumerate() {
        st.set_u64(slot("borg.seat", &[a.as_slice()]), i as u64 + 1)?;
    }
    let version = 2u64;
    st.set_u64(slot("bc.version", &[]), version)?;
    st.set_bytes(slot("bc.group", &[]), group)?;
    for (i, k) in shares.chunks_exact(48).enumerate() {
        st.set_bytes(slot("bc.key", &[&version.to_be_bytes(), &(i as u64 + 1).to_be_bytes()]), k)?;
    }
    state.storage.insert(slot("borg.seat", &[retired.as_slice()]), U256::ZERO);
    Ok(state.storage.into_iter().collect())
}

/// Info: (20261219 - Luphia) ABI-encoded calldata with an idempotency-key suffix.
pub fn with_idem(mut calldata: Vec<u8>, key: B256) -> Vec<u8> {
    calldata.extend_from_slice(IDEM_MAGIC);
    calldata.extend_from_slice(key.as_slice());
    calldata
}

/// Info: (20261219 - Luphia) Encodes a value as its ABI word sequence (re-exported for tests and tools).
pub fn abi_encode<T: SolValue>(v: &T) -> Vec<u8> {
    v.abi_encode()
}

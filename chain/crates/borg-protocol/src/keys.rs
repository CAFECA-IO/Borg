//! Info: (20261219 - Luphia)
//! Key rotation and social recovery (CHAIN.md §4.3; C2 part ①): a drone changes its key but
//! keeps its address, so its identity, nanite, Hive account and work record stay.
//!
//! - The protocol maps a rotated key to its account ([`resolve_sender`], through the Borg patch
//!   in `borgchain_exec`): transactions signed by the new key run *as the account* (same address and
//!   nonce); the account's previous key is refused from then on.
//! - The **controller** (the current owner) or the drone itself rotates at once.
//! - **Social recovery**: 3 of the drone's 5 guardians approve the same new key — or the platform,
//!   for a drone without guardians — and after `recovery.delay` blocks (48 hours) anyone completes
//!   it. Meanwhile the current key or the controller can cancel, and the regen fee is paused for
//!   at most 7 epochs.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_PER_WORD, G_WRITE, KIND_DRONE, STATUS_DEAD, controller, log, param_u64, platform};
use alloy_primitives::{Address, U256};
use alloy_sol_types::SolCall;

/// Info: (20261219 - Luphia) Number of guardians and approvals a recovery needs.
pub const GUARDIANS: usize = 5;
pub const RECOVERY_APPROVALS: u32 = 3;
/// Info: (20261219 - Luphia) Longest regen pause while a recovery is pending (epochs).
const RECOVERY_PAUSE: u64 = 7;

fn key_of(k: Address) -> U256 {
    slot("key.of", &[k.as_slice()])
}

fn guard(a: Address, i: usize) -> U256 {
    slot("key.guard", &[a.as_slice(), &[i as u8]])
}

fn rec(a: Address, f: &[u8]) -> U256 {
    slot("key.rec", &[a.as_slice(), f])
}

fn approvals(a: Address, new_key: Address) -> U256 {
    slot("key.appr", &[a.as_slice(), new_key.as_slice()])
}

/// Info: (20261219 - Luphia) The account a transaction signed by `signer` acts for.
pub fn resolve_sender(st: &mut Store<'_>, signer: Address) -> Result<Address, String> {
    let a = st.get_addr(key_of(signer))?;
    if !a.is_zero() && st.get_addr(crate::store::acct(a, Field::Signer))? == signer {
        return Ok(a);
    }
    Ok(signer)
}

/// Info: (20261219 - Luphia) Rejects a transaction signed by an account's own original key after a rotation.
pub fn check_signer(st: &mut Store<'_>, sender: Address, signer: Address) -> Result<(), String> {
    if signer == sender && !st.get_addr(crate::store::acct(sender, Field::Signer))?.is_zero() {
        return Err("this account's key was rotated: sign with its current key".into());
    }
    Ok(())
}

fn guardians(st: &mut Store<'_>, a: Address) -> Result<Vec<Address>, String> {
    let mut out = Vec::new();
    for i in 0..GUARDIANS {
        let g = st.get_addr(guard(a, i))?;
        if !g.is_zero() {
            out.push(g);
        }
    }
    Ok(out)
}

fn rotate(st: &mut Store<'_>, a: Address, new_key: Address) -> Result<(), String> {
    if new_key.is_zero() || new_key == a {
        return Err("the new key must be a new address".into());
    }
    if st.acct_u64(new_key, Field::Kind)? != 0
        || !st.get_addr(key_of(new_key))?.is_zero()
        || st.state().balance(new_key)? != U256::ZERO
    {
        return Err("the new key must be unused (no account, key mapping or balance)".into());
    }
    let old = st.get_addr(crate::store::acct(a, Field::Signer))?;
    if !old.is_zero() {
        st.set_addr(key_of(old), Address::ZERO)?;
    }
    st.set_addr(key_of(new_key), a)?;
    st.set_addr(crate::store::acct(a, Field::Signer), new_key)?;
    clear_recovery(st, a)?;
    log(st, &I::KeyRotated { account: a, newKey: new_key });
    Ok(())
}

fn clear_recovery(st: &mut Store<'_>, a: Address) -> Result<(), String> {
    let pending = st.get_addr(rec(a, b"key"))?;
    if pending.is_zero() {
        return Ok(());
    }
    // Info: (20261219 - Luphia) End the regen pause this recovery started (if nothing extended it since).
    let until = st.get_u64(rec(a, b"pause"))?;
    if until != 0 && st.acct_u64(a, Field::PauseUntil)? == until {
        let e = crate::epoch(st)?;
        st.set_acct_u64(a, Field::PauseUntil, e.min(until))?;
    }
    for f in [&b"key"[..], b"at", b"pause", b"appr"] {
        st.set(rec(a, f), U256::ZERO)?;
    }
    Ok(())
}

fn drone_alive(st: &mut Store<'_>, a: Address) -> Result<(), String> {
    if st.acct_u64(a, Field::Kind)? != KIND_DRONE as u64
        || st.acct_u64(a, Field::Status)? == STATUS_DEAD as u64
    {
        return Err("not a living drone".into());
    }
    Ok(())
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        // Info: (20261219 - Luphia) The account's node id: for drones the compressed secp256k1 public key of the current
        // Info: (20261219 - Luphia) signer, which is also the libp2p identity and the key commissions encrypt to (v0.44).
        Call::nodeIdOf(c) => I::nodeIdOfCall::abi_encode_returns(
            &st.get_bytes(crate::store::acct(c.account, Field::NodeId))?.into(),
        ),
        Call::keysOf(c) => {
            let gs = guardians(st, c.account)?;
            I::keysOfCall::abi_encode_returns(&I::keysOfReturn {
                signer: st.get_addr(crate::store::acct(c.account, Field::Signer))?,
                guardians: gs.iter().flat_map(|g| g.0).collect::<Vec<u8>>().into(),
            })
        }
        Call::accountOfKey(c) => {
            I::accountOfKeyCall::abi_encode_returns(&resolve_sender(st, c.key)?)
        }
        Call::recoveryOf(c) => {
            let a = c.drone;
            let key = st.get_addr(rec(a, b"key"))?;
            let at = st.get_u64(rec(a, b"at"))?;
            let delay = param_u64(st, "recovery.delay")?;
            I::recoveryOfCall::abi_encode_returns(&I::recoveryOfReturn {
                newKey: key,
                approvals: st.get_u64(rec(a, b"appr"))?.count_ones() as u8,
                establishedAt: at,
                readyAt: if key.is_zero() { 0 } else { at + delay },
            })
        }
        Call::approvalsFor(c) => I::approvalsForCall::abi_encode_returns(
            &(st.get_u64(approvals(c.drone, c.newKey))?.count_ones() as u8),
        ),
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    let block = st.get_u64(slot("block", &[]))?;
    Ok(Some(match call {
        Call::setGuardians(c) => {
            drone_alive(st, me)?;
            let g = &c.guardians;
            if !(g.is_empty() || g.len() == 20 * GUARDIANS) {
                return Err(format!("give {GUARDIANS} guardians (or none to clear)"));
            }
            let list: Vec<Address> = g.chunks(20).map(Address::from_slice).collect();
            for (i, a) in list.iter().enumerate() {
                if a.is_zero() || *a == me || list[..i].contains(a) {
                    return Err("guardians are distinct accounts other than the drone".into());
                }
            }
            for i in 0..GUARDIANS {
                st.set_addr(guard(me, i), list.get(i).copied().unwrap_or_default())?;
            }
            G_WRITE * GUARDIANS as u64
        }
        Call::rotateKey(c) => {
            let a = c.drone;
            drone_alive(st, a)?;
            if me != a && (me.is_zero() || me != controller(st, a)?) {
                return Err("only the drone itself or its controller rotates its key".into());
            }
            rotate(st, a, c.newKey)?;
            G_WRITE * 4
        }
        Call::setNodeId(c) => {
            drone_alive(st, me)?;
            st.set_bytes(crate::store::acct(me, Field::NodeId), &c.nodeId)?;
            G_WRITE + G_PER_WORD * crate::words(c.nodeId.len())
        }
        Call::approveRecovery(c) => {
            let a = c.drone;
            drone_alive(st, a)?;
            if !st.get_addr(rec(a, b"key"))?.is_zero() {
                return Err("a recovery is already established; cancel or complete it first".into());
            }
            let gs = guardians(st, a)?;
            let (bit, needed) = if gs.is_empty() {
                if me != platform(st)? {
                    return Err("a drone without guardians is recovered by the platform".into());
                }
                (1u64, 1u32)
            } else {
                let i =
                    gs.iter().position(|g| *g == me).ok_or("only the drone's guardians approve")?;
                (1u64 << i, RECOVERY_APPROVALS)
            };
            if c.newKey.is_zero() || c.newKey == a {
                return Err("the new key must be a new address".into());
            }
            let k = approvals(a, c.newKey);
            let m = st.get_u64(k)? | bit;
            st.set_u64(k, m)?;
            if m.count_ones() >= needed {
                st.set_addr(rec(a, b"key"), c.newKey)?;
                st.set_u64(rec(a, b"at"), block)?;
                st.set_u64(k, 0)?;
                st.set_u64(rec(a, b"appr"), m)?;
                let e = crate::epoch(st)?;
                let until = e + RECOVERY_PAUSE;
                if st.acct_u64(a, Field::PauseUntil)? < until {
                    st.set_acct_u64(a, Field::PauseUntil, until)?;
                    st.set_u64(rec(a, b"pause"), until)?;
                }
                let ready = block + param_u64(st, "recovery.delay")?;
                log(st, &I::RecoveryEstablished { account: a, newKey: c.newKey, readyAt: ready });
            }
            G_WRITE * 3
        }
        Call::cancelRecovery(c) => {
            let a = c.drone;
            if me != a && (me.is_zero() || me != controller(st, a)?) {
                return Err("only the drone's current key or its controller cancels".into());
            }
            if st.get_addr(rec(a, b"key"))?.is_zero() {
                return Err("no recovery to cancel".into());
            }
            clear_recovery(st, a)?;
            log(st, &I::RecoveryCancelled { account: a });
            G_WRITE * 3
        }
        Call::completeRecovery(c) => {
            let a = c.drone;
            let key = st.get_addr(rec(a, b"key"))?;
            if key.is_zero() {
                return Err("no recovery established".into());
            }
            let ready = st.get_u64(rec(a, b"at"))? + param_u64(st, "recovery.delay")?;
            if block < ready {
                return Err(format!("the recovery completes at block {ready}"));
            }
            drone_alive(st, a)?;
            rotate(st, a, key)?;
            G_WRITE * 4
        }
        _ => return Ok(None),
    }))
}

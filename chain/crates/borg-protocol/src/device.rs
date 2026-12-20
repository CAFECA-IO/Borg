//! Info: (20261219 - Luphia)
//! `DeviceRegistry` and hosts of ownerless drones (CHAIN.md §4.12; C2 part ③).
//!
//! - A device registers itself with its manager's owner credential (its own key, kind device).
//! - A drone moves to a device in two steps: the drone chooses it, the device hosts it. Active
//!   drones on a device never exceed its cap (checked when hosting and at `activate()`).
//! - **Unlock**: when every active drone on the device has been active `device.unlock_days` with
//!   no incident in that time, and at least that long after the last unlock, the cap rises by 1,
//!   up to `device.drone_max`. An established `flag` or `bad_faith` of one of its drones resets
//!   the cap to the active count and restarts the clock.
//! - **Ownerless drones**: the device's owner is the host and receives `host.share` (10%, at most
//!   20%, only lowered) of what the drone earns from commissions and hires. Removing one needs
//!   `notifyRemoval` and `host.notice` epochs; an ownerless drone without an anchor for a day and
//!   no notice due can be reported, and the device stops unlocking for 90 epochs.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, KIND_DRONE, STATUS_ACTIVE, log, param_u64};
use alloy_primitives::{Address, U256};
use alloy_sol_types::SolCall;

/// Info: (20261219 - Luphia) Account kind of a device key.
pub const KIND_DEVICE: u8 = 3;
const HOST_SHARE_DEFAULT: u64 = 10;
const HOST_SHARE_MAX: u64 = 20;

fn dk(d: Address, f: &str) -> U256 {
    slot("dev", &[d.as_slice(), f.as_bytes()])
}

fn di(d: Address, i: u64) -> U256 {
    slot("dev.list", &[d.as_slice(), &i.to_be_bytes()])
}

/// Info: (20261219 - Luphia) Drones on `d` (hosted there now).
fn drones(st: &mut Store<'_>, d: Address) -> Result<Vec<Address>, String> {
    let n = st.get_u64(dk(d, "n"))?;
    let mut out = Vec::new();
    for i in 0..n {
        let a = st.get_addr(di(d, i))?;
        if st.get_addr(crate::store::acct(a, Field::Device))? == d {
            out.push(a);
        }
    }
    Ok(out)
}

fn active_on(st: &mut Store<'_>, d: Address) -> Result<u64, String> {
    let mut n = 0;
    for a in drones(st, d)? {
        n += (st.acct_u64(a, Field::Status)? == STATUS_ACTIVE as u64) as u64;
    }
    Ok(n)
}

/// Info: (20261219 - Luphia) Checked at `activate()`: room on the drone's device.
pub(crate) fn check_activate(st: &mut Store<'_>, drone: Address) -> Result<(), String> {
    let d = st.get_addr(crate::store::acct(drone, Field::Device))?;
    if !d.is_zero() && active_on(st, d)? >= st.get_u64(dk(d, "cap"))? {
        return Err("the device is at its drone cap".into());
    }
    Ok(())
}

/// Info: (20261219 - Luphia) An established `flag` or `bad_faith` resets the cap of the drone's device.
pub(crate) fn on_incident(st: &mut Store<'_>, drone: Address) -> Result<(), String> {
    let d = st.get_addr(crate::store::acct(drone, Field::Device))?;
    if d.is_zero() {
        return Ok(());
    }
    let n = active_on(st, d)?.max(1);
    st.set_u64(dk(d, "cap"), n)?;
    let e = crate::epoch(st)?;
    st.set_u64(dk(d, "lastUnlock"), e)
}

/// Info: (20261219 - Luphia) The host of an ownerless drone (its device's owner) and its share in percent.
pub(crate) fn host_of(
    st: &mut Store<'_>,
    drone: Address,
) -> Result<Option<(Address, u64)>, String> {
    if st.acct_u64(drone, Field::Kind)? != KIND_DRONE as u64
        || st.acct_u64(drone, Field::OwnerId)? != 0
    {
        return Ok(None);
    }
    let d = st.get_addr(crate::store::acct(drone, Field::Device))?;
    if d.is_zero() {
        return Ok(None);
    }
    let host = st.get_addr(dk(d, "owner"))?;
    Ok(Some((host, st.acct_u64(drone, Field::HostShare)?)))
}

/// Info: (20261219 - Luphia)
/// Pays earned nanite held by the protocol to `drone`: 2% (at least 0.1 nanite) burnt, then the
/// host's share for an ownerless drone. Returns the fee.
pub(crate) fn pay_earned(
    st: &mut Store<'_>,
    drone: Address,
    amount: U256,
) -> Result<(U256, Address, U256), String> {
    if amount.is_zero() {
        return Ok((U256::ZERO, Address::ZERO, U256::ZERO));
    }
    let fee =
        (amount * U256::from(2) / U256::from(100)).max(U256::from(crate::NANITE / 10)).min(amount);
    crate::burn_from_protocol(st, fee)?;
    let mut rest = amount - fee;
    let mut beneficiary = Address::ZERO;
    if let Some((host, share)) = host_of(st, drone)? {
        let h = rest * U256::from(share) / U256::from(100);
        st.state().transfer(crate::PROTOCOL, Some(host), h)?;
        beneficiary = host;
        rest -= h;
    }
    st.state().transfer(crate::PROTOCOL, Some(drone), rest)?;
    Ok((fee, beneficiary, amount - fee - rest))
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::deviceOf(x) => {
            let d = x.device;
            let active = active_on(st, d)?;
            I::deviceOfCall::abi_encode_returns(&I::deviceOfReturn {
                owner: st.get_addr(dk(d, "owner"))?,
                cap: st.get_u64(dk(d, "cap"))?,
                active,
                lastUnlock: st.get_u64(dk(d, "lastUnlock"))?,
                noUnlockUntil: st.get_u64(dk(d, "noUnlock"))?,
                attestation: st.get_b256(dk(d, "attest"))?,
            })
        }
        Call::hostingOf(x) => {
            let a = x.drone;
            let host = host_of(st, a)?;
            I::hostingOfCall::abi_encode_returns(&I::hostingOfReturn {
                device: st.get_addr(crate::store::acct(a, Field::Device))?,
                host: host.map(|h| h.0).unwrap_or_default(),
                share: host.map(|h| h.1 as u8).unwrap_or(0),
                removalEpoch: st.acct_u64(a, Field::RemovalAt)?,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(
    st: &mut Store<'_>,
    me: Address,
    chain_id: u64,
    call: &Call,
) -> Result<Option<u64>, String> {
    let e = crate::epoch(st)?;
    let now = st.get_u64(slot("block", &[]))?;
    Ok(Some(match call {
        Call::registerDevice(x) => {
            if st.acct_u64(me, Field::Kind)? != 0 {
                return Err("this key is already an account".into());
            }
            if x.owner.is_zero() {
                return Err("a device is registered by its manager's owner credential".into());
            }
            let issuer =
                crate::check_credential(st, chain_id, me, x.owner, x.nullifier, &x.credential)?;
            let id = crate::bind_owner(st, x.owner, x.nullifier)?;
            crate::note_issuer(st, id, issuer)?;
            st.set_acct_u64(me, Field::Kind, KIND_DEVICE as u64)?;
            st.set_acct_u64(me, Field::OwnerId, id)?;
            st.set_addr(dk(me, "owner"), x.owner)?;
            let cap = param_u64(st, "device.drone_cap")?;
            st.set_u64(dk(me, "cap"), cap)?;
            st.set_u64(dk(me, "lastUnlock"), e)?;
            st.set_b256(dk(me, "attest"), x.attestation)?;
            log(st, &I::DeviceRegistered { device: me, owner: x.owner });
            G_WRITE * 6
        }
        Call::chooseDevice(x) => {
            if st.acct_u64(me, Field::Kind)? != KIND_DRONE as u64 {
                return Err("only a drone chooses its device".into());
            }
            st.set_addr(crate::store::acct(me, Field::DeviceWanted), x.device)?;
            G_WRITE
        }
        Call::hostDrone(x) => {
            let a = x.drone;
            if st.acct_u64(me, Field::Kind)? != KIND_DEVICE as u64 {
                return Err("only a registered device hosts drones".into());
            }
            if st.get_addr(crate::store::acct(a, Field::DeviceWanted))? != me {
                return Err("the drone has not chosen this device".into());
            }
            if st.get_addr(crate::store::acct(a, Field::Device))? == me {
                return Err("already hosted here".into());
            }
            if st.acct_u64(a, Field::Status)? == STATUS_ACTIVE as u64
                && active_on(st, me)? >= st.get_u64(dk(me, "cap"))?
            {
                return Err("the device is at its drone cap".into());
            }
            let n = st.get_u64(dk(me, "n"))?;
            st.set_addr(di(me, n), a)?;
            st.set_u64(dk(me, "n"), n + 1)?;
            st.set_addr(crate::store::acct(a, Field::Device), me)?;
            st.set_addr(crate::store::acct(a, Field::DeviceWanted), Address::ZERO)?;
            st.set_acct_u64(a, Field::RemovalAt, 0)?;
            st.set_acct_u64(a, Field::AnchorBlock, now)?;
            if st.acct_u64(a, Field::OwnerId)? == 0 && st.acct_u64(a, Field::HostShare)? == 0 {
                st.set_acct_u64(a, Field::HostShare, HOST_SHARE_DEFAULT)?;
            }
            log(st, &I::DroneHosted { drone: a, device: me });
            G_WRITE * 6
        }
        Call::setHostShare(x) => {
            let (host, share) = host_of(st, x.drone)?.ok_or("not an ownerless hosted drone")?;
            if me != host {
                return Err("only the host sets its share".into());
            }
            if x.percent as u64 > share.min(HOST_SHARE_MAX) {
                return Err("the host share can only be lowered".into());
            }
            st.set_acct_u64(x.drone, Field::HostShare, x.percent as u64)?;
            G_WRITE
        }
        Call::notifyRemoval(x) => {
            let (host, _) = host_of(st, x.drone)?.ok_or("not an ownerless hosted drone")?;
            if me != host {
                return Err("only the host gives notice".into());
            }
            let at = e + param_u64(st, "host.notice")?;
            st.set_acct_u64(x.drone, Field::RemovalAt, at)?;
            log(st, &I::RemovalNotified { drone: x.drone, epoch: at });
            G_WRITE
        }
        Call::reportDowntime(x) => {
            let a = x.drone;
            host_of(st, a)?.ok_or("only an ownerless hosted drone's downtime is reported")?;
            if st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64 {
                return Err("the drone is not active".into());
            }
            let removal = st.acct_u64(a, Field::RemovalAt)?;
            if removal != 0 && e >= removal {
                return Err("the host gave notice: the removal is regular".into());
            }
            let last = st.acct_u64(a, Field::AnchorBlock)?;
            if now < last + param_u64(st, "device.downtime_blocks")? {
                return Err("the drone anchored within a day".into());
            }
            let d = st.get_addr(crate::store::acct(a, Field::Device))?;
            st.set_u64(dk(d, "noUnlock"), e + 90)?;
            st.set_acct_u64(a, Field::AnchorBlock, now)?; // Info: (20261219 - Luphia) one report per silent day
            log(st, &I::DowntimeRecorded { device: d, drone: a });
            G_WRITE * 3
        }
        Call::unlockDevice(x) => {
            let d = x.device;
            if st.acct_u64(d, Field::Kind)? != KIND_DEVICE as u64 {
                return Err("not a device".into());
            }
            let oid = st.acct_u64(d, Field::OwnerId)?;
            if crate::owner_banned(st, oid)? {
                return Err("the device's owner is banned".into());
            }
            let days = param_u64(st, "device.unlock_days")?;
            let cap = st.get_u64(dk(d, "cap"))?;
            if cap >= param_u64(st, "device.drone_max")? {
                return Err("the device is at the largest cap".into());
            }
            if e < st.get_u64(dk(d, "lastUnlock"))? + days || e < st.get_u64(dk(d, "noUnlock"))? {
                return Err("not yet: the last unlock or a downtime record is too recent".into());
            }
            for a in drones(st, d)? {
                if st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64 {
                    continue;
                }
                if e < st.acct_u64(a, Field::Activated)? + days {
                    return Err(format!("{a} has not been active {days} epochs"));
                }
                if crate::jury::incident_since(st, a, e.saturating_sub(days))? {
                    return Err(format!("{a} has an incident in the last {days} epochs"));
                }
            }
            st.set_u64(dk(d, "cap"), cap + 1)?;
            st.set_u64(dk(d, "lastUnlock"), e)?;
            G_WRITE * 2
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Default parameters (CHAIN.md §5.3).
pub(crate) fn default_param(st: &mut Store<'_>, name: &str) -> Result<Option<U256>, String> {
    Ok(Some(match name {
        "device.drone_cap" => U256::from(5),
        "device.unlock_days" => {
            crate::param(st, "regen.maturation")? + crate::param(st, "account.floor_decay")?
        }
        "device.drone_max" => U256::from(20),
        "host.notice" => U256::from(7),
        // Info: (20261219 - Luphia) a day of 6-second slots
        "device.downtime_blocks" => U256::from(14_400),
        _ => return Ok(None),
    }))
}

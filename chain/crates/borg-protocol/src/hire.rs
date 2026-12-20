//! Info: (20261219 - Luphia)
//! `Hire`: hiring a drone by the day (CHAIN.md §4.12; C2 part ③).
//!
//! The employer offers days × daily pay plus an inference budget, all locked. The drone accepts
//! (an ownerless drone in good standing, or an owned one whose owner directive says
//! `allow_hire = true`; one active hire at a time; not in conflict with the employer). Each
//! settlement pays one day (2% burnt, the host's share for an ownerless drone). The employer may
//! dispute the current day: that day's pay waits for a k = 3 jury that awards a share of it.
//! The drone opens inference channels from the budget (refunds go to the employer). Either side
//! ends it with `hire.notice` epochs of notice; at the end, or when the drone dies, is paused or
//! stops being active, unpaid days and the unused budget return to the employer.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{DIRECTIVE_OWNER, G_WRITE, KIND_DRONE, STATUS_ACTIVE, log, param_u64};
use alloy_primitives::{Address, B256, U256};
use alloy_sol_types::SolCall;

pub const OFFERED: u8 = 1;
pub const ACTIVE: u8 = 2;
pub const ENDED: u8 = 3;
pub const WITHDRAWN: u8 = 4;

fn hk(id: u64, f: &str) -> U256 {
    slot("hire", &[&id.to_be_bytes(), f.as_bytes()])
}

fn day_key(id: u64, e: u64, f: &str) -> U256 {
    slot("hire.day", &[&id.to_be_bytes(), &e.to_be_bytes(), f.as_bytes()])
}

/// Info: (20261219 - Luphia) Case subject of a disputed day: `(hire id, epoch)`, tagged so it cannot be a commission id.
fn subject(id: u64, e: u64) -> B256 {
    let mut b = [0u8; 32];
    b[0] = 0x48; // Info: (20261219 - Luphia) 'H'
    b[16..24].copy_from_slice(&id.to_be_bytes());
    b[24..].copy_from_slice(&e.to_be_bytes());
    B256::from(b)
}

fn parse_subject(s: B256) -> Option<(u64, u64)> {
    (s.0[0] == 0x48).then(|| {
        (
            u64::from_be_bytes(s.0[16..24].try_into().expect("8 bytes")),
            u64::from_be_bytes(s.0[24..].try_into().expect("8 bytes")),
        )
    })
}

/// Info: (20261219 - Luphia) Whether the owner directive of `drone` allows hiring (`allow_hire = true`).
fn owner_allows(st: &mut Store<'_>, drone: Address) -> Result<bool, String> {
    let k = [&[DIRECTIVE_OWNER][..], drone.as_slice()];
    if st.get_u64(slot("dir.v", &k))? == 0 {
        return Ok(false);
    }
    let text = st.get_bytes(slot("dir.t", &k))?;
    Ok(String::from_utf8_lossy(&text)
        .lines()
        .any(|l| l.split('#').next().unwrap_or("").replace(' ', "") == "allow_hire=true"))
}

fn finish(st: &mut Store<'_>, id: u64) -> Result<(), String> {
    let employer = st.get_addr(hk(id, "employer"))?;
    let drone = st.get_addr(hk(id, "drone"))?;
    let days = st.get_u64(hk(id, "days"))?;
    let paid = st.get_u64(hk(id, "paid"))?;
    let daily = st.get(hk(id, "daily"))?;
    let budget = st.get(hk(id, "budget"))?;
    let refund = daily * U256::from(days - paid) + budget;
    st.state().transfer(crate::PROTOCOL, Some(employer), refund)?;
    st.set(hk(id, "budget"), U256::ZERO)?;
    st.set_u64(hk(id, "status"), ENDED as u64)?;
    if st.acct_u64(drone, Field::Hired)? == id {
        st.set_acct_u64(drone, Field::Hired, 0)?;
    }
    log(st, &I::HireState { id, status: ENDED });
    Ok(())
}

/// Info: (20261219 - Luphia) Settles day `ended` of every active hire (called from the epoch settlement).
pub(crate) fn settle(st: &mut Store<'_>, ended: u64) -> Result<(), String> {
    let n = st.get_u64(slot("hire.next", &[]))?;
    for id in 1..=n {
        if st.get_u64(hk(id, "status"))? != ACTIVE as u64 {
            continue;
        }
        let drone = st.get_addr(hk(id, "drone"))?;
        let ok = st.acct_u64(drone, Field::Status)? == STATUS_ACTIVE as u64
            && st.acct_u64(drone, Field::PauseUntil)? <= ended;
        if !ok {
            finish(st, id)?;
            continue;
        }
        if ended < st.get_u64(hk(id, "start"))? {
            continue;
        }
        let daily = st.get(hk(id, "daily"))?;
        let paid = st.get_u64(hk(id, "paid"))?;
        if st.get_u64(day_key(id, ended, "case"))? != 0 {
            let decided = st.get_u64(day_key(id, ended, "outcome"))?;
            if decided != 0 {
                // Info: (20261219 - Luphia) The jury already decided before this day was settled.
                let root = st.get_u64(day_key(id, ended, "case"))?;
                award(st, id, daily, decided as u8 - 1, root)?;
            } else {
                // Info: (20261219 - Luphia) Disputed: the day's pay waits in custody for the jury.
                st.set(day_key(id, ended, "held"), daily)?;
            }
        } else {
            crate::device::pay_earned(st, drone, daily)?;
        }
        st.set_u64(hk(id, "paid"), paid + 1)?;
        let d = st.acct_u64(drone, Field::HiredDays)?;
        st.set_acct_u64(drone, Field::HiredDays, d + 1)?;
        let end = st.get_u64(hk(id, "endAt"))?;
        if paid + 1 >= st.get_u64(hk(id, "days"))? || (end != 0 && ended + 1 >= end) {
            finish(st, id)?;
        }
    }
    Ok(())
}

/// Info: (20261219 - Luphia)
/// A closed dispute about one day: option 1..5 gives the drone 0..100% of that day's pay.
/// The jury can close before the disputed day is settled (settlement runs `settle.delay` epochs
/// later); the outcome is then recorded and applied when the day settles.
pub(crate) fn dispute_result(
    st: &mut Store<'_>,
    s: B256,
    outcome: u8,
    root: u64,
) -> Result<(), String> {
    let Some((id, e)) = parse_subject(s) else { return Ok(()) };
    st.set_u64(day_key(id, e, "outcome"), outcome as u64 + 1)?;
    let held = st.get(day_key(id, e, "held"))?;
    if held.is_zero() {
        return Ok(());
    }
    st.set(day_key(id, e, "held"), U256::ZERO)?;
    award(st, id, held, outcome, root)
}

/// Info: (20261219 - Luphia)
/// Splits a disputed day's pay: option 1..5 gives the drone 0..100% (no decision: half).
/// The arbitration fee is paid by each side in proportion to what it lost (CHAIN.md §4.1).
fn award(st: &mut Store<'_>, id: u64, amount: U256, outcome: u8, root: u64) -> Result<(), String> {
    let share = if outcome == 0 { 2 } else { outcome as u64 - 1 };
    let to_drone = amount * U256::from(share) / U256::from(4);
    let drone = st.get_addr(hk(id, "drone"))?;
    let employer = st.get_addr(hk(id, "employer"))?;
    let (from_employer, from_drone) = crate::jury::arbitration_fee(
        st,
        root,
        amount,
        share,
        (employer, amount - to_drone),
        (drone, to_drone),
    )?
    .custody;
    crate::device::pay_earned(st, drone, to_drone - from_drone)?;
    st.state().transfer(crate::PROTOCOL, Some(employer), amount - to_drone - from_employer)
}

/// Info: (20261219 - Luphia) Whether `s` is a hire-day subject (jury effects dispatch).
pub(crate) fn is_hire_subject(s: B256) -> bool {
    parse_subject(s).is_some()
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::hireScopeOf(x) => I::hireScopeOfCall::abi_encode_returns(&I::hireScopeOfReturn {
            scope: st.get_b256(hk(x.id, "scope"))?,
            start: st.get_u64(hk(x.id, "start"))?,
        }),
        Call::hireOf(x) => {
            let id = x.id;
            I::hireOfCall::abi_encode_returns(&I::hireOfReturn {
                employer: st.get_addr(hk(id, "employer"))?,
                drone: st.get_addr(hk(id, "drone"))?,
                days: st.get_u64(hk(id, "days"))?,
                paid: st.get_u64(hk(id, "paid"))?,
                daily: st.get(hk(id, "daily"))?,
                budget: st.get(hk(id, "budget"))?,
                status: st.get_u64(hk(id, "status"))? as u8,
                endAt: st.get_u64(hk(id, "endAt"))?,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    let e = crate::epoch(st)?;
    Ok(Some(match call {
        Call::offerHire(x) => {
            if x.days == 0 || x.days > param_u64(st, "hire.max_days")? {
                return Err("days are 1 to hire.max_days".into());
            }
            if st.acct_u64(x.drone, Field::Kind)? != KIND_DRONE as u64 {
                return Err("only drones are hired".into());
            }
            if crate::jury::conflict(st, me, x.drone)? {
                return Err("employer and drone have the same owner".into());
            }
            let total = x.daily * U256::from(x.days) + x.budget;
            crate::spend(st, me, total)?;
            let nk = slot("hire.next", &[]);
            let id = st.get_u64(nk)? + 1;
            st.set_u64(nk, id)?;
            st.set_addr(hk(id, "employer"), me)?;
            st.set_addr(hk(id, "drone"), x.drone)?;
            st.set_u64(hk(id, "days"), x.days)?;
            st.set(hk(id, "daily"), x.daily)?;
            st.set(hk(id, "budget"), x.budget)?;
            st.set_b256(hk(id, "scope"), x.scope)?;
            st.set_u64(hk(id, "status"), OFFERED as u64)?;
            log(st, &I::HireState { id, status: OFFERED });
            G_WRITE * 8
        }
        Call::withdrawOffer(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != OFFERED as u64
                || st.get_addr(hk(id, "employer"))? != me
            {
                return Err("only the employer withdraws an open offer".into());
            }
            st.set_u64(hk(id, "status"), WITHDRAWN as u64)?;
            let days = st.get_u64(hk(id, "days"))?;
            let total = st.get(hk(id, "daily"))? * U256::from(days) + st.get(hk(id, "budget"))?;
            st.state().transfer(crate::PROTOCOL, Some(me), total)?;
            G_WRITE * 2
        }
        Call::acceptHire(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != OFFERED as u64
                || st.get_addr(hk(id, "drone"))? != me
            {
                return Err("only the offered drone accepts".into());
            }
            let ownerless = st.acct_u64(me, Field::OwnerId)? == 0;
            let ok =
                if ownerless { crate::jury::good_standing(st, me)? } else { owner_allows(st, me)? };
            if !ok {
                return Err(
                    "a hired drone is ownerless in good standing, or its owner directive says allow_hire = true"
                        .into(),
                );
            }
            if st.acct_u64(me, Field::Hired)? != 0 {
                return Err("already hired".into());
            }
            st.set_acct_u64(me, Field::Hired, id)?;
            st.set_u64(hk(id, "start"), e)?;
            st.set_u64(hk(id, "status"), ACTIVE as u64)?;
            log(st, &I::HireState { id, status: ACTIVE });
            G_WRITE * 3
        }
        Call::disputeHireDay(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != ACTIVE as u64
                || st.get_addr(hk(id, "employer"))? != me
            {
                return Err("only the employer disputes an active hire".into());
            }
            if st.get_u64(day_key(id, e, "case"))? != 0 {
                return Err("today is already disputed".into());
            }
            let drone = st.get_addr(hk(id, "drone"))?;
            let case = crate::jury::open_commission(st, subject(id, e), me, drone)?;
            st.set_u64(day_key(id, e, "case"), case)?;
            G_WRITE * 12
        }
        Call::topUpHire(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != ACTIVE as u64
                || st.get_addr(hk(id, "employer"))? != me
            {
                return Err("only the employer tops up an active hire".into());
            }
            crate::spend(st, me, x.amount)?;
            let b = st.get(hk(id, "budget"))?;
            st.set(hk(id, "budget"), b + x.amount)?;
            G_WRITE * 2
        }
        Call::hireChannel(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != ACTIVE as u64 || st.get_addr(hk(id, "drone"))? != me
            {
                return Err("only the hired drone opens channels from the budget".into());
            }
            let b = st.get(hk(id, "budget"))?;
            if x.amount > b {
                return Err("more than the remaining inference budget".into());
            }
            st.set(hk(id, "budget"), b - x.amount)?;
            let employer = st.get_addr(hk(id, "employer"))?;
            // Info: (20261219 - Luphia) An open hire channel to this Locutus is topped up (v0.45); otherwise one is opened.
            let open = st.get_u64(crate::locutus::hire_key(me, x.operator))?;
            if open != 0 {
                crate::locutus::top_up_hire(st, open, employer, x.amount)?;
            } else {
                crate::locutus::open_channel(st, me, x.operator, x.amount, U256::ZERO, employer)?;
            }
            G_WRITE * 8
        }
        Call::endHire(x) => {
            let id = x.id;
            if st.get_u64(hk(id, "status"))? != ACTIVE as u64 {
                return Err("the hire is not active".into());
            }
            if me != st.get_addr(hk(id, "employer"))? && me != st.get_addr(hk(id, "drone"))? {
                return Err("only the employer or the drone ends it".into());
            }
            if st.get_u64(hk(id, "endAt"))? == 0 {
                let at = e + param_u64(st, "hire.notice")?.max(1);
                st.set_u64(hk(id, "endAt"), at)?;
            }
            G_WRITE
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Default parameters (CHAIN.md §5.3).
pub(crate) fn default_param(name: &str) -> Option<U256> {
    Some(match name {
        "hire.max_days" => U256::from(30),
        "hire.notice" => U256::from(1),
        _ => return None,
    })
}

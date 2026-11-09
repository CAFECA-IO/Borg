//! Settlement, identity rewards and issuance (CHAIN.md §4.6, §4.8, §5.2–§5.3; C2 part ①).
//!
//! Each epoch `E` is settled `settle.delay` blocks into epoch `E + 1` (at most half an epoch), by
//! every validator with the same deterministic, linear pass over the active drones:
//!
//! 1. **Score**: a claimed training unit is 1 point (stored as 2 half-points; jury attests are
//!    0.5, part ②). A drone with at least `reward.min_score` points in `E` gets a *held* identity
//!    reward of `regen.fee + reward.think`, paid after `reward.hold_days` epochs (the sampling
//!    window).
//! 2. **Release before fee**: the reward held for `E − hold_days` is minted first (less any used
//!    maturation credit, which was an advance), then the regen fee is burnt — so a drone that just
//!    breaks even never shows a debt.
//! 3. **Issuance**: with every release, 20% of its regen-fee part is minted on top: 15% to the
//!    training fund (13% [`TRAINING_POOL`], 2% [`SUBSIDY_POOL`]) and 5% to the validators — in the
//!    bootstrap phase at most `bootstrap.share` per epoch, split among the inclusion validators,
//!    the rest to the training pool.
//! 4. **Exemptions**: no fee during maturation, an owner or platform pause, or without a platform
//!    directive; no death while paused.
//!
//! A settlement that cannot run (`settle.halt`, for emergencies and tests) leaves its epochs
//! *pending*: fees, rewards and deaths wait together and are settled in order once it runs again,
//! so the net result is the same and nobody dies in between.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{
    G_WRITE, KIND_DRONE, NANITE, STATUS_ACTIVE, STATUS_DEAD, has_platform_directive, log, param,
    param_u64, platform,
};
use alloy_primitives::{Address, U256, address};
use alloy_sol_types::SolCall;

/// Training fund pool (13% of the regen part of released rewards, plus the bootstrap excess).
pub const TRAINING_POOL: Address = address!("0x000000000000000000000000000000000000b0a1");
/// Frontier-check and audit subsidy pool (2%).
pub const SUBSIDY_POOL: Address = address!("0x000000000000000000000000000000000000b0a2");

/// Owner pauses: at most this many epochs at once …
const OWNER_PAUSE_MAX: u64 = 30;
/// … and this many in any 365-epoch window (CHAIN.md §4.8).
const OWNER_PAUSE_YEAR: u64 = 60;

fn e8(e: u64) -> [u8; 8] {
    e.to_be_bytes()
}

fn score_slot(a: Address, e: u64) -> alloy_primitives::U256 {
    slot("eco.score", &[a.as_slice(), &e8(e)])
}

fn held_slots(a: Address, e: u64) -> (U256, U256) {
    (slot("eco.held", &[a.as_slice(), &e8(e)]), slot("eco.heldfee", &[a.as_slice(), &e8(e)]))
}

/// Adds `half_points` (or removes, when negative) to `a`'s score in the current epoch.
pub(crate) fn add_score(
    st: &mut Store<'_>,
    a: Address,
    e: u64,
    half_points: i64,
) -> Result<(), String> {
    let k = score_slot(a, e);
    let v = st.get_u64(k)?;
    let n = if half_points >= 0 {
        v.saturating_add(half_points as u64)
    } else {
        v.saturating_sub(half_points.unsigned_abs())
    };
    st.set_u64(k, n)
}

/// Starts the maturation credit of a drone that just activated.
pub(crate) fn on_activate(st: &mut Store<'_>, a: Address) -> Result<(), String> {
    let c = param(st, "regen.maturation_credit")?;
    st.set_acct(a, Field::CreditAvail, c)
}

fn pct(v: U256, p: u64) -> U256 {
    v * U256::from(p) / U256::from(100)
}

struct Plan {
    a: Address,
    /// Minted into the account (released reward less repaid credit).
    mint: U256,
    repaid: U256,
    release_epoch: Option<u64>,
    /// Newly held reward (amount, regen part).
    hold: Option<(U256, U256)>,
    fee: bool,
    pause_counts: bool,
    missed: u64,
}

/// Runs due settlements at block `number` (start of block, before transactions).
pub(crate) fn begin_block(st: &mut Store<'_>, number: u64, slots: u64) -> Result<(), String> {
    let e = (number - 1) / slots;
    if e == 0 {
        return Ok(());
    }
    let delay = param_u64(st, "settle.delay")?.min(slots / 2);
    if (number - 1) % slots != delay {
        return Ok(());
    }
    let next_k = slot("eco.next", &[]);
    let mut next = st.get_u64(next_k)?;
    if !param(st, "settle.halt")?.is_zero() {
        st.set_u64(slot("eco.pending", &[]), e - next)?;
        return Ok(());
    }
    while next < e {
        settle_epoch(st, next)?;
        next += 1;
        st.set_u64(next_k, next)?;
    }
    st.set_u64(slot("eco.pending", &[]), 0)?;
    Ok(())
}

fn settle_epoch(st: &mut Store<'_>, ended: u64) -> Result<(), String> {
    if !has_platform_directive(st)? {
        return Ok(()); // no valid platform directive: nobody pays, earns or dies
    }
    let fee = param(st, "regen.fee")?;
    let think = param(st, "reward.think")?;
    let m = param_u64(st, "regen.maturation")?;
    let death = param(st, "regen.death_line")?;
    let min_score = param_u64(st, "reward.min_score")?.saturating_mul(2);
    let hold = param_u64(st, "reward.hold_days")?;
    let release = ended.checked_sub(hold);

    // Phase 1: read only.
    let n = st.get_u64(slot("active.len", &[]))?;
    let mut plans = Vec::new();
    for i in 0..n {
        let a = st.get_addr(slot("active", &[&i.to_be_bytes()]))?;
        if st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64 {
            continue;
        }
        let act = st.acct_u64(a, Field::Activated)?;
        if ended < act {
            continue;
        }
        let maturing = ended - act < m;
        let paused = st.acct_u64(a, Field::PauseUntil)? > ended;
        let score = st.get_u64(score_slot(a, ended))?;
        let earned = !paused && score >= min_score.max(1);
        let (mut mint, mut repaid) = (U256::ZERO, U256::ZERO);
        if let Some(r) = release {
            let h = st.get(held_slots(a, r).0)?;
            let owed = st.acct(a, Field::CreditOwed)?;
            repaid = owed.min(h);
            mint = h - repaid;
        }
        let missed = if paused {
            st.acct_u64(a, Field::Missed)?
        } else if earned {
            0
        } else {
            st.acct_u64(a, Field::Missed)? + 1
        };
        plans.push(Plan {
            a,
            mint,
            repaid,
            release_epoch: release,
            hold: earned.then_some((fee + think, fee)),
            fee: !maturing && !paused,
            pause_counts: paused,
            missed,
        });
    }

    // Phase 2: apply.
    let (mut minted, mut burned, mut rewarded, mut died) = (U256::ZERO, U256::ZERO, 0u64, 0u64);
    let mut regen_part = U256::ZERO;
    for p in &plans {
        let a = p.a;
        if let Some(r) = p.release_epoch {
            let (hk, hfk) = held_slots(a, r);
            let hf = st.get(hfk)?;
            if !st.get(hk)?.is_zero() {
                regen_part += hf;
                st.set(hk, U256::ZERO)?;
                st.set(hfk, U256::ZERO)?;
            }
        }
        if !p.repaid.is_zero() {
            let owed = st.acct(a, Field::CreditOwed)?;
            st.set_acct(a, Field::CreditOwed, owed - p.repaid)?;
        }
        st.state().mint(a, p.mint)?;
        minted += p.mint;
        if let Some((amount, regen)) = p.hold {
            let (hk, hfk) = held_slots(a, ended);
            st.set(hk, amount)?;
            st.set(hfk, regen)?;
            rewarded += 1;
        }
        st.set_acct_u64(a, Field::Missed, p.missed)?;
        if p.fee {
            let mut balance = st.state().balance(a)?;
            let mut debt = st.acct(a, Field::Debt)?;
            let repay = debt.min(balance);
            crate::burn(st, a, repay)?;
            debt -= repay;
            balance -= repay;
            let paid = fee.min(balance);
            crate::burn(st, a, paid)?;
            burned += repay + paid;
            debt += fee - paid;
            st.set_acct(a, Field::Debt, debt)?;
            if debt > death && !p.pause_counts {
                st.set_acct_u64(a, Field::Status, STATUS_DEAD as u64)?;
                died += 1;
            }
        }
    }

    // Issuance on top of the released regen parts.
    if !regen_part.is_zero() {
        let training = pct(regen_part, 13);
        let subsidy = pct(regen_part, 2);
        let mut to_validators = pct(regen_part, 5);
        let cap = param(st, "bootstrap.share")?;
        let mut excess = U256::ZERO;
        if to_validators > cap {
            excess = to_validators - cap;
            to_validators = cap;
        }
        let vs = crate::inclusion::validators(st)?;
        let mut paid_validators = U256::ZERO;
        if vs.is_empty() {
            excess += to_validators;
        } else {
            let each = to_validators / U256::from(vs.len());
            for v in &vs {
                st.state().mint(*v, each)?;
            }
            paid_validators = each * U256::from(vs.len());
            excess += to_validators - paid_validators;
        }
        st.state().mint(TRAINING_POOL, training + excess)?;
        st.state().mint(SUBSIDY_POOL, subsidy)?;
        minted += training + excess + subsidy + paid_validators;
        let vk = slot("eco.validators", &[]);
        let v = st.get(vk)?;
        st.set(vk, v + paid_validators)?;
    }
    let mk = slot("eco.minted", &[]);
    let total = st.get(mk)?;
    st.set(mk, total + minted)?;
    log(st, &I::Settled { epoch: ended, minted, burned, rewarded, died });
    Ok(())
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::settlement(_) => {
            let next = st.get_u64(slot("eco.next", &[]))?;
            I::settlementCall::abi_encode_returns(&I::settlementReturn {
                nextEpoch: next,
                pending: st.get_u64(slot("eco.pending", &[]))?,
                halted: !param(st, "settle.halt")?.is_zero(),
            })
        }
        Call::scoreOf(c) => {
            I::scoreOfCall::abi_encode_returns(&st.get_u64(score_slot(c.account, c.epoch))?)
        }
        Call::heldOf(c) => {
            let (h, hf) = held_slots(c.account, c.epoch);
            I::heldOfCall::abi_encode_returns(&I::heldOfReturn {
                amount: st.get(h)?,
                feePart: st.get(hf)?,
            })
        }
        Call::creditOf(c) => I::creditOfCall::abi_encode_returns(&I::creditOfReturn {
            available: st.acct(c.drone, Field::CreditAvail)?,
            owed: st.acct(c.drone, Field::CreditOwed)?,
        }),
        Call::pauseOf(c) => I::pauseOfCall::abi_encode_returns(&I::pauseOfReturn {
            until: st.acct_u64(c.drone, Field::PauseUntil)?,
            ownerUsed: st.acct_u64(c.drone, Field::PauseUsed)?,
            missed: st.acct_u64(c.drone, Field::Missed)?,
        }),
        Call::pools(_) => {
            let b = |st: &mut Store<'_>, a| st.state().balance(a);
            I::poolsCall::abi_encode_returns(&I::poolsReturn {
                minted: st.get(slot("eco.minted", &[]))?,
                training: b(st, TRAINING_POOL)?,
                subsidy: b(st, SUBSIDY_POOL)?,
                validators: st.get(slot("eco.validators", &[]))?,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    let e = crate::epoch(st)?;
    Ok(Some(match call {
        Call::pause(c) => {
            let d = c.drone;
            if st.acct_u64(d, Field::Kind)? != KIND_DRONE as u64
                || st.acct_u64(d, Field::Status)? != STATUS_ACTIVE as u64
            {
                return Err("only an active drone can be paused".into());
            }
            if c.epochs == 0 {
                return Err("pause for at least one epoch".into());
            }
            if me != platform(st)? {
                if me.is_zero() || me != crate::owner_of(st, d)? {
                    return Err("only the drone's owner or the platform can pause it".into());
                }
                if c.epochs > OWNER_PAUSE_MAX {
                    return Err(format!("an owner pause is at most {OWNER_PAUSE_MAX} epochs"));
                }
                let mut used = st.acct_u64(d, Field::PauseUsed)?;
                let win = st.acct_u64(d, Field::PauseWindow)?;
                if used == 0 || e.saturating_sub(win) >= 365 {
                    st.set_acct_u64(d, Field::PauseWindow, e)?;
                    used = 0;
                }
                if used + c.epochs > OWNER_PAUSE_YEAR {
                    return Err(format!(
                        "owner pauses are at most {OWNER_PAUSE_YEAR} epochs a year ({used} used)"
                    ));
                }
                st.set_acct_u64(d, Field::PauseUsed, used + c.epochs)?;
            }
            let until = e + c.epochs;
            st.set_acct_u64(d, Field::PauseUntil, until)?;
            log(st, &I::Paused { drone: d, until });
            G_WRITE * 2
        }
        Call::unpause(c) => {
            let d = c.drone;
            if me != platform(st)? && (me.is_zero() || me != crate::owner_of(st, d)?) {
                return Err("only the drone's owner or the platform can end its pause".into());
            }
            if st.acct_u64(d, Field::PauseUntil)? > e {
                st.set_acct_u64(d, Field::PauseUntil, e)?;
                log(st, &I::Paused { drone: d, until: e });
            }
            G_WRITE
        }
        _ => return Ok(None),
    }))
}

/// Default issuance parameters (CHAIN.md §5.3).
pub(crate) fn default_param(st: &mut Store<'_>, name: &str) -> Result<Option<U256>, String> {
    let fee = |st: &mut Store<'_>| param(st, "regen.fee");
    Ok(Some(match name {
        // 0.25 nanite (docs/decisions/2026-11-06-reward-think.md)
        "reward.think" => U256::from(NANITE / 4),
        "reward.min_score" => U256::from(3),
        "reward.hold_days" => U256::from(7),
        "settle.delay" => U256::from(100),
        "settle.max_unsettled" => U256::from(3),
        "settle.halt" => U256::ZERO,
        "bootstrap.share" => fee(st)? * U256::from(50),
        _ => return Ok(None),
    }))
}

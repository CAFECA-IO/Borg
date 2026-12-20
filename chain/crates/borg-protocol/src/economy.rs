//! Info: (20261219 - Luphia)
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
use alloy_primitives::{Address, B256, U256, address};
use alloy_sol_types::SolCall;

/// Info: (20261219 - Luphia) Training fund pool (13% of the regen part of released rewards, plus the bootstrap excess).
pub const TRAINING_POOL: Address = address!("0x000000000000000000000000000000000000b0a1");
/// Info: (20261219 - Luphia) Frontier-check and audit subsidy pool (2%).
pub const SUBSIDY_POOL: Address = address!("0x000000000000000000000000000000000000b0a2");

/// Info: (20261219 - Luphia) Owner pauses: at most this many epochs at once …
const OWNER_PAUSE_MAX: u64 = 30;
/// Info: (20261219 - Luphia) … and this many in any 365-epoch window (CHAIN.md §4.8).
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

/// Info: (20261219 - Luphia) Adds `half_points` (or removes, when negative) to `a`'s score in the current epoch.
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

fn item(a: Address, e: u64, i: u64) -> U256 {
    slot("eco.item", &[a.as_slice(), &e8(e), &i.to_be_bytes()])
}

fn items_n(a: Address, e: u64) -> U256 {
    slot("eco.items", &[a.as_slice(), &e8(e)])
}

fn sample(a: Address, e: u64, i: u64) -> U256 {
    slot("eco.sample", &[a.as_slice(), &e8(e), &i.to_be_bytes()])
}

fn samples_n(a: Address, e: u64) -> U256 {
    slot("eco.samples", &[a.as_slice(), &e8(e)])
}

fn late_slots(a: Address, at: u64) -> (U256, U256, U256) {
    let k = |f: &str| slot("eco.late", &[a.as_slice(), &e8(at), f.as_bytes()]);
    (k("amount"), k("fee"), k("epoch"))
}

/// Info: (20261219 - Luphia) A claimed unit: 1 point and an item that sampling can audit.
pub(crate) fn add_unit(st: &mut Store<'_>, a: Address, e: u64, unit: B256) -> Result<(), String> {
    add_score(st, a, e, 2)?;
    let nk = items_n(a, e);
    let n = st.get_u64(nk)?;
    st.set_b256(item(a, e, n), unit)?;
    st.set_u64(nk, n + 1)
}

/// Info: (20261219 - Luphia) A unit taken by an earlier promise: its point and item leave `a`'s epoch `e`.
pub(crate) fn remove_unit(
    st: &mut Store<'_>,
    a: Address,
    e: u64,
    unit: B256,
) -> Result<(), String> {
    add_score(st, a, e, -2)?;
    let nk = items_n(a, e);
    let n = st.get_u64(nk)?;
    for i in 0..n {
        if st.get_b256(item(a, e, i))? == unit {
            let last = st.get_b256(item(a, e, n - 1))?;
            st.set_b256(item(a, e, i), last)?;
            st.set_b256(item(a, e, n - 1), B256::ZERO)?;
            st.set_u64(nk, n - 1)?;
            break;
        }
    }
    Ok(())
}

enum Audit {
    /// Info: (20261219 - Luphia) A sampled unit's case is not closed yet.
    Pending,
    /// Info: (20261219 - Luphia) The epoch's score after rejected samples and the proportional deduction.
    Score(u64),
}

/// Info: (20261219 - Luphia)
/// Audit state of `a`'s epoch `r` (CHAIN.md §4.6): sampled cases closed? Over the 30-epoch window
/// with `n` sampled and `k` rejected, unsampled units count `(1 − k/n)`, rejected ones 0.
fn audit(st: &mut Store<'_>, a: Address, r: u64) -> Result<Audit, String> {
    let (mut n, mut k) = (0u64, 0u64);
    let mut rejected_here = 0u64;
    let mut sampled_here = 0u64;
    for x in r.saturating_sub(29)..=r {
        let s = st.get_u64(samples_n(a, x))?;
        for i in 0..s {
            let case = st.get_u64(sample(a, x, i))?;
            let (closed, outcome) = crate::jury::final_outcome(st, case)?;
            if !closed {
                if x == r {
                    return Ok(Audit::Pending);
                }
                continue;
            }
            n += 1;
            let rej = outcome == crate::jury::REJECT;
            k += rej as u64;
            if x == r {
                sampled_here += 1;
                rejected_here += rej as u64;
            }
        }
    }
    let score = st.get_u64(score_slot(a, r))?;
    let units = st.get_u64(items_n(a, r))?;
    let unsampled = units.saturating_sub(sampled_here);
    let cut = if n == 0 { 0 } else { (2 * unsampled * k).div_ceil(n) };
    Ok(Audit::Score(score.saturating_sub(2 * rejected_here).saturating_sub(cut)))
}

/// Info: (20261219 - Luphia)
/// A closed audit case (jury effects): `flag` voids every held reward of `a`, blocks rewards
/// for 90 epochs and records an incident; `reject` triples `a`'s sampling for 30 epochs.
pub(crate) fn audit_result(
    st: &mut Store<'_>,
    a: Address,
    _unit: B256,
    outcome: u8,
    case: u64,
) -> Result<(), String> {
    let e = crate::epoch(st)?;
    if outcome == crate::jury::FLAG {
        let hold = param_u64(st, "reward.hold_days")?;
        for x in e.saturating_sub(hold + 1)..=e {
            let (h, f) = held_slots(a, x);
            st.set(h, U256::ZERO)?;
            st.set(f, U256::ZERO)?;
        }
        for y in e..=e + 8 {
            let (h, f, _) = late_slots(a, y);
            st.set(h, U256::ZERO)?;
            st.set(f, U256::ZERO)?;
        }
        st.set_acct_u64(a, Field::NoRewardUntil, e + 90)?;
        crate::jury::add_incident(st, a, crate::jury::INCIDENT_FLAG, case)?;
    }
    if outcome == crate::jury::REJECT || outcome == crate::jury::FLAG {
        st.set_acct_u64(a, Field::AuditBoostUntil, e + 30)?;
    }
    Ok(())
}

/// Info: (20261219 - Luphia)
/// Samples `a`'s units of epoch `e` (at least 10%, ×3 after a `reject`, at least one a week) and
/// opens a k = 3 audit for each. Without a beacon or enough jurors nothing is sampled.
fn sample_units(st: &mut Store<'_>, a: Address, e: u64) -> Result<(), String> {
    let units = st.get_u64(items_n(a, e))?;
    if units == 0 {
        return Ok(());
    }
    let rate = if st.acct_u64(a, Field::AuditBoostUntil)? > e { 30 } else { 10 };
    let mut want = (units * rate).div_ceil(100);
    let last = st.acct_u64(a, Field::LastSampled)?;
    if want == 0 && (last == 0 || e >= last + 6) {
        want = 1;
    }
    let want = want.min(units);
    let mut picked: Vec<u64> = Vec::new();
    let mut j = 0u64;
    while (picked.len() as u64) < want && j < 16 * want {
        let mut buf = a.to_vec();
        buf.extend_from_slice(&e8(e));
        buf.extend_from_slice(&j.to_be_bytes());
        j += 1;
        let Ok(seed) = crate::jury::seed(st) else { return Ok(()) };
        let i = crate::beacon::draw(seed, alloy_primitives::keccak256(&buf), units);
        if !picked.contains(&i) {
            picked.push(i);
        }
    }
    for i in picked {
        let unit = st.get_b256(item(a, e, i))?;
        let Ok(case) = crate::jury::open_audit(st, a, unit) else { return Ok(()) };
        let nk = samples_n(a, e);
        let n = st.get_u64(nk)?;
        st.set_u64(sample(a, e, n), case)?;
        st.set_u64(nk, n + 1)?;
        st.set_acct_u64(a, Field::LastSampled, e)?;
    }
    Ok(())
}

/// Info: (20261219 - Luphia) Starts the maturation credit of a drone that just activated.
pub(crate) fn on_activate(st: &mut Store<'_>, a: Address) -> Result<(), String> {
    let c = param(st, "regen.maturation_credit")?;
    st.set_acct(a, Field::CreditAvail, c)
}

fn pct(v: U256, p: u64) -> U256 {
    v * U256::from(p) / U256::from(100)
}

enum Rel {
    /// Info: (20261219 - Luphia) Pay out the held reward in these slots.
    Pay(U256, U256),
    /// Info: (20261219 - Luphia) Audit pending: move it to the late slots of this epoch (once, 7 epochs later).
    Defer(U256, U256, u64, u64),
    /// Info: (20261219 - Luphia) Not paid (rejected below the threshold, or still pending when already late).
    Void(U256, U256),
}

struct Plan {
    a: Address,
    /// Info: (20261219 - Luphia) Minted into the account (released reward less repaid credit).
    mint: U256,
    repaid: U256,
    rels: Vec<Rel>,
    /// Info: (20261219 - Luphia) Newly held reward (amount, regen part).
    hold: Option<(U256, U256)>,
    fee: bool,
    pause_counts: bool,
    missed: u64,
}

/// Info: (20261219 - Luphia) Runs due settlements at block `number` (start of block, before transactions).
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
    let bootstrap = crate::rewards::active(st)?;
    if !has_platform_directive(st)? {
        if bootstrap {
            let cap = param(st, "bootstrap.share")?;
            crate::rewards::pay(st, ended, U256::ZERO, cap)?;
        }
        return Ok(()); // Info: (20261219 - Luphia) no valid platform directive: nobody pays, earns or dies
    }
    let fee = param(st, "regen.fee")?;
    let think = param(st, "reward.think")?;
    let m = param_u64(st, "regen.maturation")?;
    let death = param(st, "regen.death_line")?;
    let min_score = param_u64(st, "reward.min_score")?.saturating_mul(2);
    let hold = param_u64(st, "reward.hold_days")?;
    let release = ended.checked_sub(hold);

    // Info: (20261219 - Luphia) Phase 1: read only.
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
        let earned = !paused
            && score >= min_score.max(1)
            && ended >= st.acct_u64(a, Field::NoRewardUntil)?;
        let mut rels = Vec::new();
        let mut total = U256::ZERO;
        let mut due = Vec::new();
        if let Some(r) = release {
            let (h, f) = held_slots(a, r);
            due.push((h, f, r, true));
        }
        let (lh, lf, le) = late_slots(a, ended);
        let late_epoch = st.get_u64(le)?;
        if !st.get(lh)?.is_zero() {
            due.push((lh, lf, late_epoch, false));
        }
        for (h, f, r, can_defer) in due {
            let amount = st.get(h)?;
            if amount.is_zero() {
                continue;
            }
            match audit(st, a, r)? {
                Audit::Pending if can_defer => rels.push(Rel::Defer(h, f, ended + 7, r)),
                Audit::Pending => rels.push(Rel::Void(h, f)),
                Audit::Score(s) if s < min_score.max(1) => rels.push(Rel::Void(h, f)),
                Audit::Score(_) => {
                    total += amount;
                    rels.push(Rel::Pay(h, f));
                }
            }
        }
        let owed = st.acct(a, Field::CreditOwed)?;
        let repaid = owed.min(total);
        let mint = total - repaid;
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
            rels,
            hold: earned.then_some((fee + think, fee)),
            fee: !maturing && !paused,
            pause_counts: paused,
            missed,
        });
    }

    // Info: (20261219 - Luphia) Phase 2: apply.
    let (mut minted, mut burned, mut rewarded, mut died) = (U256::ZERO, U256::ZERO, 0u64, 0u64);
    let mut regen_part = U256::ZERO;
    for p in &plans {
        let a = p.a;
        for r in &p.rels {
            match *r {
                Rel::Pay(h, f) => {
                    regen_part += st.get(f)?;
                    st.set(h, U256::ZERO)?;
                    st.set(f, U256::ZERO)?;
                }
                Rel::Void(h, f) => {
                    st.set(h, U256::ZERO)?;
                    st.set(f, U256::ZERO)?;
                }
                Rel::Defer(h, f, at, r) => {
                    let (lh, lf, le) = late_slots(a, at);
                    let (amount, fee_part) = (st.get(h)?, st.get(f)?);
                    st.set(lh, amount)?;
                    st.set(lf, fee_part)?;
                    st.set_u64(le, r)?;
                    st.set(h, U256::ZERO)?;
                    st.set(f, U256::ZERO)?;
                }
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
            sample_units(st, a, ended)?;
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
            if paid == fee {
                let n = st.acct_u64(a, Field::FeesPaid)?;
                st.set_acct_u64(a, Field::FeesPaid, n + 1)?;
            }
            burned += repay + paid;
            debt += fee - paid;
            st.set_acct(a, Field::Debt, debt)?;
            if debt > death && !p.pause_counts {
                st.set_acct_u64(a, Field::Status, STATUS_DEAD as u64)?;
                died += 1;
            }
        }
    }

    // Info: (20261219 - Luphia) Issuance on top of the released regen parts.
    if bootstrap || !regen_part.is_zero() {
        let training = pct(regen_part, 13);
        let subsidy = pct(regen_part, 2);
        let mut to_validators = pct(regen_part, 5);
        let cap = param(st, "bootstrap.share")?;
        let mut excess = U256::ZERO;
        if to_validators > cap {
            excess = to_validators - cap;
            to_validators = cap;
        }
        let mut paid_validators = U256::ZERO;
        if bootstrap {
            (paid_validators, excess) = crate::rewards::pay(st, ended, regen_part, cap)?;
        } else {
            let vs = crate::inclusion::validators(st)?;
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
        }
        if !bootstrap || !regen_part.is_zero() {
            st.state().mint(TRAINING_POOL, training + excess)?;
            st.state().mint(SUBSIDY_POOL, subsidy)?;
        }
        minted += training + excess + subsidy + paid_validators;
        let vk = slot("eco.validators", &[]);
        let v = st.get(vk)?;
        st.set(vk, v + paid_validators)?;
    }
    let mk = slot("eco.minted", &[]);
    let total = st.get(mk)?;
    st.set(mk, total + minted)?;
    crate::hire::settle(st, ended)?;
    crate::locutus::settle(st, ended)?;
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

/// Info: (20261219 - Luphia) Default issuance parameters (CHAIN.md §5.3).
pub(crate) fn default_param(st: &mut Store<'_>, name: &str) -> Result<Option<U256>, String> {
    let fee = |st: &mut Store<'_>| param(st, "regen.fee");
    Ok(Some(match name {
        // Info: (20261219 - Luphia) 0.25 nanite (docs/decisions/2026-11-06-reward-think.md)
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

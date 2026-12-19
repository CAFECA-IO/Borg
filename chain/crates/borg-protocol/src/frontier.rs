//! Info: (20261219 - Luphia)
//! Frontier check (CHAIN.md §4.2, §4.6; PLAN §5.2; M5 step 2).
//!
//! - **Collective model**: the platform names it (`setCollectiveModel`); a Locutus serves it when
//!   it is public, may serve paid channels and declared the model with `setModel`.
//! - **Designation**: for a unit's commitment, the Locutus are ordered by
//!   `keccak256(beacon ‖ commitment ‖ operator)` with the beacon of two epochs before the promise
//!   (else the latest earlier one; a zero seed on chains without a beacon), excluding those in
//!   `conflict` with the contributor; the first `frontier.locutus` (2) are designated. When fewer
//!   serve the model, all that do are designated (owner decision 2026-11-18).
//! - **Claim**: `claimFrontier` scores a unit like `claim`, after checking that every Locutus
//!   asked is designated and that as many were asked as designated; the template is limited to
//!   one unit per identity per epoch and `unit.template_max` per epoch network-wide.
//! - **Subsidy**: the query cost is reimbursed from the subsidy pool, at most
//!   `frontier.subsidy_cap` per identity per epoch, and never more than the pool holds.
//! - Once a Collective model is named, a plain `claim` is only accepted from maturing drones
//!   (starter units).

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::economy::SUBSIDY_POOL;
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, KIND_DRONE, STATUS_ACTIVE, log, param, param_u64, platform};
use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolCall;

fn model_key() -> U256 {
    slot("frontier.model", &[])
}

/// Info: (20261219 - Luphia) The Collective model's name (empty when not named).
pub fn collective(st: &mut Store<'_>) -> Result<String, String> {
    Ok(String::from_utf8_lossy(&st.get_bytes(model_key())?).into_owned())
}

/// Info: (20261219 - Luphia) Whether `me` must claim units with a frontier check.
pub(crate) fn required(st: &mut Store<'_>, me: Address) -> Result<bool, String> {
    if collective(st)?.is_empty() {
        return Ok(false);
    }
    if st.acct_u64(me, Field::Kind)? != KIND_DRONE as u64
        || st.acct_u64(me, Field::Status)? != STATUS_ACTIVE as u64
    {
        return Ok(true);
    }
    let age = crate::epoch(st)?.saturating_sub(st.acct_u64(me, Field::Activated)?);
    Ok(age >= param_u64(st, "regen.maturation")?)
}

/// Info: (20261219 - Luphia) Public Locutus serving the Collective model.
fn serving(st: &mut Store<'_>) -> Result<Vec<Address>, String> {
    let m = collective(st)?;
    if m.is_empty() {
        return Ok(vec![]);
    }
    let h = keccak256(m.as_bytes());
    let n = st.get_u64(slot("loc.len", &[]))?;
    let mut out = Vec::new();
    for i in 0..n {
        let op = st.get_addr(slot("loc", &[&i.to_be_bytes()]))?;
        if st.get_u64(slot("loc.modelidx", &[op.as_slice(), h.as_slice()]))? != 0
            && crate::locutus::serves(st, op)?
        {
            out.push(op);
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia)
/// The beacon for a promise made in epoch `e`: of `e − 2`, else the latest earlier one; zero
/// when the chain has none.
fn seed(st: &mut Store<'_>, e: u64) -> Result<B256, String> {
    let mut x = e.saturating_sub(2);
    loop {
        if let Some(b) = crate::beacon::of(st, x)? {
            return Ok(b);
        }
        if x == 0 || e - x > 64 {
            return Ok(B256::ZERO);
        }
        x -= 1;
    }
}

/// Info: (20261219 - Luphia) The Locutus designated for a commitment (empty before the promise or without a model).
pub fn designated(st: &mut Store<'_>, commitment: B256) -> Result<Vec<Address>, String> {
    let pk = |f: &[u8]| slot("vin.promise", &[commitment.as_slice(), f]);
    if st.get_u64(pk(b"at"))? == 0 {
        return Ok(vec![]);
    }
    let by = st.get_addr(pk(b"by"))?;
    let e = st.get_u64(pk(b"epoch"))?;
    let seed = seed(st, e)?;
    let mut v = Vec::new();
    for op in serving(st)? {
        if !crate::jury::conflict(st, op, by)? {
            let mut b = Vec::with_capacity(84);
            b.extend_from_slice(seed.as_slice());
            b.extend_from_slice(commitment.as_slice());
            b.extend_from_slice(op.as_slice());
            v.push((keccak256(&b), op));
        }
    }
    v.sort();
    let k = param_u64(st, "frontier.locutus")? as usize;
    Ok(v.into_iter().take(k).map(|(_, op)| op).collect())
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::collectiveModel(_) => I::collectiveModelCall::abi_encode_returns(&collective(st)?),
        Call::frontierLocutus(c) => {
            I::frontierLocutusCall::abi_encode_returns(&designated(st, c.commitment)?)
        }
        Call::unitFrontier(c) => {
            let k = |f: &[u8]| slot("frontier.unit", &[c.unit.as_slice(), f]);
            I::unitFrontierCall::abi_encode_returns(&I::unitFrontierReturn {
                template: st.get_b256(k(b"template"))?,
                record: st.get_b256(k(b"record"))?,
                asked: st.get_u64(k(b"asked"))? as u8,
                subsidy: st.get(k(b"subsidy"))?,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    Ok(Some(match call {
        Call::setCollectiveModel(r) => {
            if me != platform(st)? {
                return Err("only the platform names the Collective model".into());
            }
            st.set_bytes(model_key(), r.model.as_bytes())?;
            G_WRITE
        }
        Call::claimFrontier(r) => {
            if collective(st)?.is_empty() {
                return Err("no Collective model is named yet: use claim".into());
            }
            let c = crate::vinculum::commitment(r.unit, me);
            let want = designated(st, c)?;
            if want.is_empty() {
                return Err("no Locutus serves the Collective model for this unit".into());
            }
            let mut asked: Vec<Address> = r.asked.clone();
            asked.sort();
            asked.dedup();
            if let Some(x) = asked.iter().find(|a| !want.contains(a)) {
                return Err(format!("{x} is not designated for this unit"));
            }
            if asked.len() < want.len() {
                return Err(format!(
                    "ask every designated Locutus ({} of {})",
                    asked.len(),
                    want.len()
                ));
            }
            // Info: (20261219 - Luphia) Template limits (PLAN §5.2)
            let e = crate::epoch(st)?;
            let mine =
                slot("frontier.tpl.me", &[me.as_slice(), &e.to_be_bytes(), r.template.as_slice()]);
            if st.get_u64(mine)? != 0 {
                return Err("one unit per template per identity per epoch".into());
            }
            let all = slot("frontier.tpl", &[&e.to_be_bytes(), r.template.as_slice()]);
            let n = st.get_u64(all)?;
            if n >= param_u64(st, "unit.template_max")? {
                return Err("this template reached today's network-wide limit".into());
            }
            crate::vinculum::claim_unit(st, me, r.repo, r.unit, r.commit)?;
            st.set_u64(mine, 1)?;
            st.set_u64(all, n + 1)?;
            // Info: (20261219 - Luphia) Subsidy for the query cost
            let used_k = slot("frontier.subsidy", &[me.as_slice(), &e.to_be_bytes()]);
            let used = st.get(used_k)?;
            let cap = param(st, "frontier.subsidy_cap")?;
            let pool = st.state().balance(SUBSIDY_POOL)?;
            let pay = r.cost.min(cap.saturating_sub(used)).min(pool);
            if !pay.is_zero() {
                st.state().transfer(SUBSIDY_POOL, Some(me), pay)?;
                st.set(used_k, used + pay)?;
            }
            let k = |f: &[u8]| slot("frontier.unit", &[r.unit.as_slice(), f]);
            st.set_b256(k(b"template"), r.template)?;
            st.set_b256(k(b"record"), r.record)?;
            st.set_u64(k(b"asked"), asked.len() as u64)?;
            st.set(k(b"subsidy"), pay)?;
            log(
                st,
                &I::FrontierClaimed {
                    unit: r.unit,
                    template: r.template,
                    record: r.record,
                    asked: asked.len() as u8,
                    subsidy: pay,
                },
            );
            G_WRITE * 6
        }
        _ => return Ok(None),
    }))
}

pub(crate) fn default_param(st: &mut Store<'_>, name: &str) -> Result<Option<U256>, String> {
    Ok(match name {
        "frontier.locutus" => Some(U256::from(2)),
        "unit.template_max" => Some(U256::from(1_000)),
        // Info: (20261219 - Luphia) 2 nanite a day at the default regen fee (PARAMS.md)
        "frontier.subsidy_cap" => Some(param(st, "regen.fee")? / U256::from(24)),
        // Info: (20261219 - Luphia) 10% of Collective-model fees go to the training fund
        "collective.fee_bp" => Some(U256::from(1_000)),
        _ => None,
    })
}

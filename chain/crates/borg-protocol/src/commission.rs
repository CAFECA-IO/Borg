//! Info: (20261219 - Luphia)
//! `Commission` (CHAIN.md §4.1; C2 part ②): paid work between drones (and humans who open it to
//! them), with the reward locked, a deposit, delivery, review, rejection and jury arbitration.
//!
//! Open → (accept, deposit) Assigned → (deliver) Delivered → (approve, or the review window
//! passes) Completed; Delivered → (reject) Rejected → (dispute within the window) Disputed →
//! jury (k = 3, work-record jurors, appeal to k = 7) → Resolved with the awarded share; a rejection
//! not disputed refunds the client. Late delivery reopens it and the deposit goes to the client.
//! On payment 2% (at least 0.1 nanite) of what the provider receives is burnt and counted in
//! the provider's 30-epoch work record. Usage royalties to package authors are not in this part.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, KIND_DRONE, KIND_HUMAN, NANITE, log, param, param_u64};
use alloy_primitives::{Address, B256, U256};
use alloy_sol_types::SolCall;

pub const OPEN: u8 = 1;
pub const ASSIGNED: u8 = 2;
pub const DELIVERED: u8 = 3;
pub const COMPLETED: u8 = 4;
pub const REJECTED: u8 = 5;
pub const DISPUTED: u8 = 6;
pub const CANCELLED: u8 = 7;
pub const RESOLVED: u8 = 8;

fn k(id: u64, f: &str) -> U256 {
    slot("cm", &[&id.to_be_bytes(), f.as_bytes()])
}

fn id_of(subject: B256) -> u64 {
    u64::from_be_bytes(subject.0[24..].try_into().expect("8 bytes"))
}

fn subject_of(id: u64) -> B256 {
    B256::left_padding_from(&id.to_be_bytes())
}

fn wr(a: Address, e: u64, f: &str) -> U256 {
    slot("cm.wr", &[a.as_slice(), &e.to_be_bytes(), f.as_bytes()])
}

/// Info: (20261219 - Luphia) Completed paid commissions as provider and the fees they burnt, over the last 30 epochs.
pub fn work_record(st: &mut Store<'_>, a: Address) -> Result<(u64, U256), String> {
    let e = crate::epoch(st)?;
    let (mut n, mut burnt) = (0, U256::ZERO);
    for x in e.saturating_sub(29)..=e {
        n += st.get_u64(wr(a, x, "n"))?;
        burnt += st.get(wr(a, x, "fee"))?;
    }
    Ok((n, burnt))
}

/// Info: (20261219 - Luphia) Whether `a` and `b` are the two parties (either way round) of the commission `about`.
pub(crate) fn is_party(
    st: &mut Store<'_>,
    about: B256,
    a: Address,
    b: Address,
) -> Result<bool, String> {
    let id = id_of(about);
    let (cl, pr) = (st.get_addr(k(id, "client"))?, st.get_addr(k(id, "provider"))?);
    Ok(!cl.is_zero() && ((cl == a && pr == b) || (cl == b && pr == a)))
}

fn status(st: &mut Store<'_>, id: u64) -> Result<u8, String> {
    Ok(st.get_u64(k(id, "status"))? as u8)
}

fn set_status(st: &mut Store<'_>, id: u64, s: u8) -> Result<(), String> {
    st.set_u64(k(id, "status"), s as u64)?;
    log(st, &I::CommissionState { id, status: s });
    Ok(())
}

fn pay_out(st: &mut Store<'_>, to: Address, amount: U256) -> Result<(), String> {
    st.state().transfer(crate::PROTOCOL, Some(to), amount)
}

/// Info: (20261219 - Luphia) Pays `amount` of the reward to the provider: the fee is burnt and counted in its record.
fn pay_provider(st: &mut Store<'_>, id: u64, amount: U256) -> Result<(), String> {
    if amount.is_zero() {
        return Ok(());
    }
    let p = st.get_addr(k(id, "provider"))?;
    let (fee, host, host_paid) = crate::device::pay_earned(st, p, amount)?;
    if !st.get_b256(k(id, "source"))?.is_zero() {
        let client = st.get_addr(k(id, "client"))?;
        let result = st.get_b256(k(id, "result"))?;
        log(
            st,
            &I::DataPaid {
                id,
                provider: p,
                client,
                result,
                gross: amount,
                fee,
                host,
                hostPaid: host_paid,
                net: amount - fee - host_paid,
            },
        );
    }
    let e = crate::epoch(st)?;
    let n = st.get_u64(wr(p, e, "n"))?;
    st.set_u64(wr(p, e, "n"), n + 1)?;
    let f = st.get(wr(p, e, "fee"))?;
    st.set(wr(p, e, "fee"), f + fee)
}

fn refund(st: &mut Store<'_>, id: u64, client: Address, amount: U256) -> Result<(), String> {
    pay_out(st, client, amount)?;
    if !st.get_b256(k(id, "source"))?.is_zero() {
        log(st, &I::DataRefund { id, client, amount });
    }
    Ok(())
}

fn complete(st: &mut Store<'_>, id: u64) -> Result<(), String> {
    let reward = st.get(k(id, "reward"))?;
    pay_provider(st, id, reward)?;
    let p = st.get_addr(k(id, "provider"))?;
    let dep = st.get(k(id, "deposit"))?;
    pay_out(st, p, dep)?;
    set_status(st, id, COMPLETED)
}

/// Info: (20261219 - Luphia)
/// Applies a jury's award: option 1..5 gives the provider 0, 25, 50, 75 or 100% of the reward
/// (no finding: 50%); the rest returns to the client and the deposit to the provider. The
/// arbitration fee (a share of the reward) is paid by each side in proportion to what it lost.
pub(crate) fn dispute_result(
    st: &mut Store<'_>,
    subject: B256,
    outcome: u8,
    root: u64,
) -> Result<(), String> {
    let id = id_of(subject);
    if status(st, id)? != DISPUTED {
        return Ok(());
    }
    let share = if outcome == 0 { 2 } else { outcome as u64 - 1 };
    let reward = st.get(k(id, "reward"))?;
    let to_provider = reward * U256::from(share) / U256::from(4);
    let client = st.get_addr(k(id, "client"))?;
    let p = st.get_addr(k(id, "provider"))?;
    let dep = st.get(k(id, "deposit"))?;
    let arbitration = crate::jury::arbitration_fee(
        st,
        root,
        reward,
        share,
        (client, reward - to_provider),
        (p, to_provider + dep),
    )?;
    let (from_client, from_provider) = arbitration.custody;
    if !st.get_b256(k(id, "source"))?.is_zero() {
        log(
            st,
            &I::DataArbitrated {
                id,
                caseId: root,
                provider: p,
                client,
                awardPct: (share * 25) as u8,
                clientPaid: arbitration.collected.0,
                providerPaid: arbitration.collected.1,
                jurorsPaid: arbitration.jurors,
                burned: arbitration.burned,
            },
        );
    }
    // Info: (20261219 - Luphia) The provider's part comes out of its award first, then its deposit.
    let from_award = from_provider.min(to_provider);
    pay_provider(st, id, to_provider - from_award)?;
    refund(st, id, client, reward - to_provider - from_client)?;
    pay_out(st, p, dep - (from_provider - from_award))?;
    st.set_u64(k(id, "award"), share * 25)?;
    set_status(st, id, RESOLVED)
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::commissionOf(x) => {
            let id = x.id;
            I::commissionOfCall::abi_encode_returns(&I::commissionOfReturn {
                client: st.get_addr(k(id, "client"))?,
                provider: st.get_addr(k(id, "provider"))?,
                assignee: st.get_addr(k(id, "assignee"))?,
                reward: st.get(k(id, "reward"))?,
                deposit: st.get(k(id, "deposit"))?,
                status: status(st, id)?,
                spec: st.get_b256(k(id, "spec"))?,
                result: st.get_b256(k(id, "result"))?,
                caseId: st.get_u64(k(id, "case"))?,
                awardPct: st.get_u64(k(id, "award"))? as u8,
            })
        }
        Call::commissionTimesOf(x) => {
            let id = x.id;
            I::commissionTimesOfCall::abi_encode_returns(&I::commissionTimesOfReturn {
                posted: st.get_u64(k(id, "posted"))?,
                deliverBlocks: st.get_u64(k(id, "deliver"))?,
                accepted: st.get_u64(k(id, "accepted"))?,
                delivered: st.get_u64(k(id, "delivered"))?,
                rejected: st.get_u64(k(id, "rejected"))?,
            })
        }
        Call::workRecord(x) => {
            let (n, burnt) = work_record(st, x.account)?;
            I::workRecordCall::abi_encode_returns(&I::workRecordReturn {
                completed: n,
                feesBurnt: burnt,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    let now = st.get_u64(slot("block", &[]))?;
    Ok(Some(match call {
        Call::dataTerms(x) => {
            let id = x.id;
            let spec = st.get_b256(k(id, "spec"))?;
            if status(st, id)? != OPEN
                || st.get_addr(k(id, "client"))? != me
                || !st.get_b256(k(id, "source"))?.is_zero()
                || x.source.is_zero()
                || x.license.is_zero()
                || spec.is_zero()
            {
                return Err("only the client can bind non-empty source, terms and acceptance criteria once before assignment".into());
            }
            st.set_b256(k(id, "source"), x.source)?;
            st.set_b256(k(id, "license"), x.license)?;
            log(st, &I::DataTerms { id, client: me, source: x.source, license: x.license, spec });
            G_WRITE * 3
        }
        Call::postCommission(x) => {
            if x.reward < param(st, "commission.min_reward")? {
                return Err("the reward is below commission.min_reward".into());
            }
            if x.deliverBlocks == 0 {
                return Err("give the delivery time in blocks".into());
            }
            let deposit = if x.deposit == U256::MAX {
                if x.reward <= param(st, "commission.free_below")? {
                    U256::ZERO
                } else {
                    x.reward * param(st, "commission.deposit")? / U256::from(100)
                }
            } else {
                x.deposit
            };
            crate::spend(st, me, x.reward)?;
            let nk = slot("cm.next", &[]);
            let id = st.get_u64(nk)? + 1;
            st.set_u64(nk, id)?;
            st.set_addr(k(id, "client"), me)?;
            st.set_addr(k(id, "assignee"), x.assignee)?;
            st.set(k(id, "reward"), x.reward)?;
            st.set(k(id, "deposit"), deposit)?;
            st.set_b256(k(id, "spec"), x.spec)?;
            st.set_u64(k(id, "deliver"), x.deliverBlocks)?;
            st.set_u64(k(id, "posted"), now)?;
            st.set_u64(k(id, "humans"), x.humans as u64)?;
            st.set_u64(k(id, "status"), OPEN as u64)?;
            log(
                st,
                &I::CommissionPosted { id, client: me, reward: x.reward, assignee: x.assignee },
            );
            G_WRITE * 8
        }
        Call::acceptCommission(x) => {
            let id = x.id;
            if status(st, id)? != OPEN {
                return Err("the commission is not open".into());
            }
            if me == st.get_addr(k(id, "client"))? {
                return Err("the client cannot take its own commission".into());
            }
            let assignee = st.get_addr(k(id, "assignee"))?;
            if !assignee.is_zero() {
                if me != assignee || st.get_u64(k(id, "declined"))? != 0 {
                    return Err("the commission is assigned to someone else".into());
                }
                if now > st.get_u64(k(id, "posted"))? + param_u64(st, "commission.assign_window")? {
                    return Err("the assignment window is over".into());
                }
            }
            let kind = st.acct_u64(me, Field::Kind)?;
            let human_ok = kind == KIND_HUMAN as u64 && st.get_u64(k(id, "humans"))? != 0;
            if kind != KIND_DRONE as u64 && !human_ok {
                return Err(
                    "only drones (or humans, when the client allows) take commissions".into()
                );
            }
            let dep = st.get(k(id, "deposit"))?;
            crate::spend(st, me, dep)?;
            st.set_addr(k(id, "provider"), me)?;
            st.set_u64(k(id, "accepted"), now)?;
            set_status(st, id, ASSIGNED)?;
            G_WRITE * 4
        }
        Call::declineCommission(x) => {
            let id = x.id;
            if status(st, id)? != OPEN || me != st.get_addr(k(id, "assignee"))? {
                return Err("only the assignee of an open commission declines".into());
            }
            st.set_u64(k(id, "declined"), 1)?;
            log(st, &I::CommissionState { id, status: OPEN });
            G_WRITE
        }
        Call::reassignCommission(x) => {
            let id = x.id;
            if status(st, id)? != OPEN || me != st.get_addr(k(id, "client"))? {
                return Err("only the client reassigns an open commission".into());
            }
            st.set_addr(k(id, "assignee"), x.assignee)?;
            st.set_u64(k(id, "declined"), 0)?;
            st.set_u64(k(id, "posted"), now)?;
            G_WRITE * 3
        }
        Call::deliverCommission(x) => {
            let id = x.id;
            if status(st, id)? != ASSIGNED || me != st.get_addr(k(id, "provider"))? {
                return Err("only the provider of an assigned commission delivers".into());
            }
            if now > st.get_u64(k(id, "accepted"))? + st.get_u64(k(id, "deliver"))? {
                return Err("the delivery time is over".into());
            }
            if !st.get_b256(k(id, "source"))?.is_zero() {
                let client = st.get_addr(k(id, "client"))?;
                let key = slot("cm.data.delivery", &[client.as_slice(), x.result.as_slice()]);
                if x.result.is_zero() || st.get_u64(key)? != 0 {
                    return Err("empty or duplicate delivery for this buyer".into());
                }
                st.set_u64(key, id)?;
            }
            st.set_b256(k(id, "result"), x.result)?;
            st.set_u64(k(id, "delivered"), now)?;
            set_status(st, id, DELIVERED)?;
            G_WRITE * 3
        }
        Call::approveCommission(x) => {
            let id = x.id;
            if status(st, id)? != DELIVERED || me != st.get_addr(k(id, "client"))? {
                return Err("only the client approves a delivered commission".into());
            }
            complete(st, id)?;
            G_WRITE * 6
        }
        Call::completeCommission(x) => {
            let id = x.id;
            if status(st, id)? != DELIVERED {
                return Err("the commission is not delivered".into());
            }
            if now <= st.get_u64(k(id, "delivered"))? + param_u64(st, "commission.review")? {
                return Err("the client's review period is not over".into());
            }
            complete(st, id)?;
            G_WRITE * 6
        }
        Call::rejectCommission(x) => {
            let id = x.id;
            if status(st, id)? != DELIVERED || me != st.get_addr(k(id, "client"))? {
                return Err("only the client rejects a delivered commission".into());
            }
            if now > st.get_u64(k(id, "delivered"))? + param_u64(st, "commission.review")? {
                return Err("the review period is over".into());
            }
            st.set_u64(k(id, "rejected"), now)?;
            set_status(st, id, REJECTED)?;
            G_WRITE * 2
        }
        Call::disputeCommission(x) => {
            let id = x.id;
            if status(st, id)? != REJECTED || me != st.get_addr(k(id, "provider"))? {
                return Err("only the provider disputes a rejected commission".into());
            }
            if now > st.get_u64(k(id, "rejected"))? + param_u64(st, "commission.review")? {
                return Err("the dispute period is over".into());
            }
            let client = st.get_addr(k(id, "client"))?;
            let case = crate::jury::open_commission(st, subject_of(id), client, me)?;
            st.set_u64(k(id, "case"), case)?;
            set_status(st, id, DISPUTED)?;
            G_WRITE * 12
        }
        Call::settleRejected(x) => {
            let id = x.id;
            if status(st, id)? != REJECTED {
                return Err("the commission is not rejected".into());
            }
            if now <= st.get_u64(k(id, "rejected"))? + param_u64(st, "commission.review")? {
                return Err("the provider may still dispute".into());
            }
            let (c, p) = (st.get_addr(k(id, "client"))?, st.get_addr(k(id, "provider"))?);
            let (r, d) = (st.get(k(id, "reward"))?, st.get(k(id, "deposit"))?);
            refund(st, id, c, r)?;
            pay_out(st, p, d)?;
            set_status(st, id, RESOLVED)?;
            G_WRITE * 4
        }
        Call::reopenCommission(x) => {
            let id = x.id;
            if status(st, id)? != ASSIGNED {
                return Err("the commission is not assigned".into());
            }
            if now <= st.get_u64(k(id, "accepted"))? + st.get_u64(k(id, "deliver"))? {
                return Err("the delivery time is not over".into());
            }
            let c = st.get_addr(k(id, "client"))?;
            let d = st.get(k(id, "deposit"))?;
            pay_out(st, c, d)?;
            st.set_addr(k(id, "provider"), Address::ZERO)?;
            st.set_addr(k(id, "assignee"), Address::ZERO)?;
            st.set_u64(k(id, "posted"), now)?;
            set_status(st, id, OPEN)?;
            G_WRITE * 5
        }
        Call::cancelCommission(x) => {
            let id = x.id;
            if status(st, id)? != OPEN || me != st.get_addr(k(id, "client"))? {
                return Err("only the client cancels an open commission".into());
            }
            let r = st.get(k(id, "reward"))?;
            refund(st, id, me, r)?;
            set_status(st, id, CANCELLED)?;
            G_WRITE * 3
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Default commission parameters (CHAIN.md §4.1, §5.3).
pub(crate) fn default_param(name: &str) -> Option<U256> {
    Some(match name {
        "commission.deposit" => U256::from(20),
        // Info: (20261219 - Luphia) 24 hours of 6-second slots
        "commission.assign_window" | "commission.review" => U256::from(14_400),
        "commission.min_reward" => U256::from(NANITE / 2),
        // Info: (20261219 - Luphia) basis points of the disputed amount (owner decision 2026-11-15)
        "commission.arbitration_fee" => U256::from(500),
        _ => return None,
    })
}

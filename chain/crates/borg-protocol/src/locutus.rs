//! Info: (20261219 - Luphia)
//! Locutus staking, `InferChannel` and fraud slashing (CHAIN.md §4.11; C2 part ③).
//!
//! - **Stake**: a public Locutus serves paid channels with at least `locutus.stake` staked (or
//!   as a platform bootstrap Locutus, or on a chain with `locutus.free`). Unstaking waits
//!   `locutus.unbond` epochs, during which the stake can still be slashed.
//! - **Channels**: the payer locks nanite for one Locutus (custody, not a transfer: the floor
//!   does not apply; the maturation credit can only be used here and is minted as it is
//!   locked). Off chain the payer signs cumulative vouchers; the Locutus redeems the latest at
//!   most once an epoch — not while the payer's transfer floor is above 0, and never for a dead
//!   payer. Closing returns the rest after `channel.close_delay` blocks; unused credit is burnt
//!   and becomes available again. Payer and operator must not be in conflict.
//! - **Fraud**: a report goes to 3 jurors drawn from the other staked public Locutus (appeal:
//!   7 drones in good standing). A mismatch slashes 50% of the stake, the second time 100% and
//!   the operator is delisted; half goes to the reporter, half is burnt; an incident is recorded.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, PROTOCOL, STATUS_DEAD, log, param, param_u64, platform};
use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolCall;

pub const MATCH: u8 = 1;
pub const MISMATCH: u8 = 2;

const OPEN: u64 = 1;
const CLOSING: u64 = 2;
const CLOSED: u64 = 3;

fn lk(op: Address, f: &str) -> U256 {
    slot("loc", &[op.as_slice(), f.as_bytes()])
}

fn ck(id: u64, f: &str) -> U256 {
    slot("ch", &[&id.to_be_bytes(), f.as_bytes()])
}

fn of_key(payer: Address, op: Address) -> U256 {
    slot("ch.of", &[payer.as_slice(), op.as_slice()])
}

/// Info: (20261219 - Luphia)
/// The hire channel of `payer` to `op` (v0.45): funded from a hire's inference budget, beside the
/// drone's own channel to the same Locutus; refunds go to the employer.
pub(crate) fn hire_key(payer: Address, op: Address) -> U256 {
    slot("ch.hire", &[payer.as_slice(), op.as_slice()])
}

fn key_of(payer: Address, op: Address, refund_to: Address) -> U256 {
    if refund_to.is_zero() { of_key(payer, op) } else { hire_key(payer, op) }
}

/// Info: (20261219 - Luphia) Voucher digest the payer signs: the channel's cumulative total.
pub fn voucher_digest(chain_id: u64, channel: u64, cumulative: U256) -> B256 {
    let mut b = b"BORG-VOUCHER\0".to_vec();
    b.extend_from_slice(&chain_id.to_be_bytes());
    b.extend_from_slice(&channel.to_be_bytes());
    b.extend_from_slice(&cumulative.to_be_bytes::<32>());
    keccak256(b)
}

/// Info: (20261219 - Luphia) Digest of a voucher that also states the cumulative Collective-model part (`redeemSplit`).
pub fn split_voucher_digest(
    chain_id: u64,
    channel: u64,
    cumulative: U256,
    collective: U256,
) -> B256 {
    let mut b = b"BORG-VOUCHER2\0".to_vec();
    b.extend_from_slice(&chain_id.to_be_bytes());
    b.extend_from_slice(&channel.to_be_bytes());
    b.extend_from_slice(&cumulative.to_be_bytes::<32>());
    b.extend_from_slice(&collective.to_be_bytes::<32>());
    keccak256(b)
}

/// Info: (20261219 - Luphia) Signs a split voucher (off chain; tests and clients).
pub fn sign_split_voucher(
    key: &[u8; 32],
    chain_id: u64,
    channel: u64,
    cumulative: U256,
    collective: U256,
) -> Result<[u8; 65], String> {
    crate::sign_digest(key, split_voucher_digest(chain_id, channel, cumulative, collective))
}

/// Info: (20261219 - Luphia) Signs a voucher (off chain; tests and clients).
pub fn sign_voucher(
    key: &[u8; 32],
    chain_id: u64,
    channel: u64,
    cumulative: U256,
) -> Result<[u8; 65], String> {
    crate::sign_digest(key, voucher_digest(chain_id, channel, cumulative))
}

fn registered(st: &mut Store<'_>, op: Address) -> Result<bool, String> {
    Ok(st.get_u64(slot("loc.index", &[op.as_slice()]))? != 0)
}

/// Info: (20261219 - Luphia) A public, not delisted Locutus that may serve paid channels now.
pub(crate) fn serves(st: &mut Store<'_>, op: Address) -> Result<bool, String> {
    if !registered(st, op)?
        || !st.get(slot("loc.private", &[op.as_slice()]))?.is_zero()
        || st.get_u64(lk(op, "delisted"))? != 0
        || st.get_u64(lk(op, "unbond"))? != 0
    {
        return Ok(false);
    }
    let bootstrap =
        st.get_u64(lk(op, "bootstrap"))? != 0 && st.get_u64(slot("loc.bootRetired", &[]))? == 0;
    Ok(bootstrap
        || !param(st, "locutus.free")?.is_zero()
        || st.get(lk(op, "stake"))? >= param(st, "locutus.stake")?)
}

/// Info: (20261219 - Luphia) Staked public Locutus other than `accused` (fraud jurors).
pub(crate) fn auditors(st: &mut Store<'_>, accused: Address) -> Result<Vec<Address>, String> {
    let n = st.get_u64(slot("loc.len", &[]))?;
    let mut out = Vec::new();
    for i in 0..n {
        let op = st.get_addr(slot("loc", &[&i.to_be_bytes()]))?;
        if op != accused
            && st.get(lk(op, "stake"))? >= param(st, "locutus.stake")?
            && st.get_u64(lk(op, "delisted"))? == 0
            && st.get(slot("loc.private", &[op.as_slice()]))?.is_zero()
        {
            out.push(op);
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) A closed fraud case: slash on a mismatch.
pub(crate) fn fraud_result(
    st: &mut Store<'_>,
    reporter: Address,
    op: Address,
    outcome: u8,
    case: u64,
) -> Result<(), String> {
    if outcome != MISMATCH {
        return Ok(());
    }
    let n = st.get_u64(lk(op, "slashes"))? + 1;
    st.set_u64(lk(op, "slashes"), n)?;
    let stake = st.get(lk(op, "stake"))?;
    let cut = if n == 1 { stake / U256::from(2) } else { stake };
    st.set(lk(op, "stake"), stake - cut)?;
    let half = cut / U256::from(2);
    st.state().transfer(PROTOCOL, Some(reporter), half)?;
    crate::burn_from_protocol(st, cut - half)?;
    if n >= 2 {
        st.set_u64(lk(op, "delisted"), 1)?;
    }
    crate::jury::add_incident(st, op, crate::jury::INCIDENT_FRAUD, case)?;
    log(st, &I::LocutusSlashed { operator: op, amount: cut, delisted: n >= 2 });
    Ok(())
}

fn close_channel(st: &mut Store<'_>, id: u64) -> Result<(), String> {
    let payer = st.get_addr(ck(id, "payer"))?;
    let op = st.get_addr(ck(id, "op"))?;
    let locked = st.get(ck(id, "locked"))?;
    let redeemed = st.get(ck(id, "redeemed"))?;
    let credit = st.get(ck(id, "credit"))?;
    let rest = locked - redeemed;
    // Info: (20261219 - Luphia) Credit is spent first; what is left of it is burnt and becomes available again.
    let credit_unused = credit.saturating_sub(redeemed).min(rest);
    if !credit_unused.is_zero() {
        crate::burn_from_protocol(st, credit_unused)?;
        let owed = st.acct(payer, Field::CreditOwed)?;
        st.set_acct(payer, Field::CreditOwed, owed.saturating_sub(credit_unused))?;
        let avail = st.acct(payer, Field::CreditAvail)?;
        st.set_acct(payer, Field::CreditAvail, avail + credit_unused)?;
    }
    let refund = rest - credit_unused;
    if st.acct_u64(payer, Field::Status)? == STATUS_DEAD as u64 {
        crate::burn_from_protocol(st, refund)?; // Info: (20261219 - Luphia) a dead payer's vouchers are void
    } else {
        let to = st.get_addr(ck(id, "refundTo"))?;
        let to = if to.is_zero() { payer } else { to };
        st.state().transfer(PROTOCOL, Some(to), refund)?;
    }
    st.set_u64(ck(id, "status"), CLOSED)?;
    let refund_to = st.get_addr(ck(id, "refundTo"))?;
    st.set_u64(key_of(payer, op, refund_to), 0)?;
    log(st, &I::ChannelState { id, status: CLOSED as u8 });
    Ok(())
}

/// Info: (20261219 - Luphia) Opens a channel funded from `amount` already moved into the protocol (and `credit` minted).
pub(crate) fn open_channel(
    st: &mut Store<'_>,
    payer: Address,
    op: Address,
    amount: U256,
    credit: U256,
    refund_to: Address,
) -> Result<u64, String> {
    if !serves(st, op)? {
        return Err("this Locutus does not serve paid channels (stake, private or delisted)".into());
    }
    if crate::jury::conflict(st, payer, op)? {
        return Err("payer and Locutus have the same owner".into());
    }
    if st.get_u64(key_of(payer, op, refund_to))? != 0 {
        return Err("a channel to this Locutus is already open".into());
    }
    let nk = slot("ch.next", &[]);
    let id = st.get_u64(nk)? + 1;
    st.set_u64(nk, id)?;
    st.set_addr(ck(id, "payer"), payer)?;
    st.set_addr(ck(id, "op"), op)?;
    st.set(ck(id, "locked"), amount + credit)?;
    st.set(ck(id, "credit"), credit)?;
    st.set_addr(ck(id, "refundTo"), refund_to)?;
    st.set_u64(ck(id, "status"), OPEN)?;
    st.set_u64(key_of(payer, op, refund_to), id)?;
    log(st, &I::ChannelState { id, status: OPEN as u8 });
    Ok(id)
}

/// Info: (20261219 - Luphia)
/// Adds `amount` (already in custody, from a hire budget) to the open hire channel `id` whose
/// refunds go to `employer`.
pub(crate) fn top_up_hire(
    st: &mut Store<'_>,
    id: u64,
    employer: Address,
    amount: U256,
) -> Result<(), String> {
    if st.get_u64(ck(id, "status"))? != OPEN || st.get_addr(ck(id, "refundTo"))? != employer {
        return Err("the hire channel is not open for this employer".into());
    }
    let l = st.get(ck(id, "locked"))?;
    st.set(ck(id, "locked"), l + amount)
}

/// Info: (20261219 - Luphia) Moves `amount` of `a`'s nanite into custody (not a transfer: no floor, but no debt).
pub(crate) fn lock(st: &mut Store<'_>, a: Address, amount: U256) -> Result<(), String> {
    if !st.acct(a, Field::Debt)?.is_zero() {
        return Err("account is in debt".into());
    }
    st.state().transfer(a, Some(PROTOCOL), amount).map_err(|e| format!("insufficient balance: {e}"))
}

/// Info: (20261219 - Luphia)
/// Redeems a voucher. `collective` is the cumulative part paid for the Collective model: of what
/// is new since the last redemption, `collective.fee_bp` goes to the training fund (CHAIN.md §4.2).
#[allow(clippy::too_many_arguments)]
fn redeem(
    st: &mut Store<'_>,
    me: Address,
    e: u64,
    id: u64,
    cumulative: U256,
    collective: U256,
    digest: B256,
    sig: &[u8],
) -> Result<u64, String> {
    let status = st.get_u64(ck(id, "status"))?;
    if status != OPEN && status != CLOSING {
        return Err("the channel is closed".into());
    }
    if st.get_addr(ck(id, "op"))? != me {
        return Err("only the channel's Locutus redeems".into());
    }
    if st.get_u64(ck(id, "lastEpoch"))? == e + 1 {
        return Err("one redemption per epoch".into());
    }
    let payer = st.get_addr(ck(id, "payer"))?;
    if st.acct_u64(payer, Field::Status)? == STATUS_DEAD as u64 {
        return Err("the payer is dead: its vouchers are void".into());
    }
    if !crate::floor(st, payer)?.is_zero() {
        return Err("deferred: vouchers redeem once the payer's transfer floor is 0".into());
    }
    let signer = crate::recover(sig, digest).ok_or("bad voucher signature")?;
    if crate::keys::resolve_sender(st, signer)? != payer {
        return Err("the voucher is not signed by the payer".into());
    }
    let locked = st.get(ck(id, "locked"))?;
    let redeemed = st.get(ck(id, "redeemed"))?;
    let total = cumulative.min(locked);
    if total <= redeemed {
        return Err("nothing new to redeem".into());
    }
    let mut amount = total - redeemed;
    let boot = st.get_u64(lk(me, "bootstrap"))? != 0
        && st.get(lk(me, "stake"))? < param(st, "locutus.stake")?;
    if boot {
        // Info: (20261219 - Luphia) A bootstrap Locutus earns at most `bootstrap.locutus_share` a day; the rest of the
        // Info: (20261219 - Luphia) voucher stays redeemable on later days.
        let k = slot("loc.bootEarned", &[me.as_slice(), &e.to_be_bytes()]);
        let earned = st.get(k)?;
        let cap = param(st, "bootstrap.locutus_share")?;
        if earned >= cap {
            return Err("this bootstrap Locutus reached today's income cap".into());
        }
        amount = amount.min(cap - earned);
        st.set(k, earned + amount)?;
    }
    // Info: (20261219 - Luphia) Service volume per epoch, for the bootstrap exit
    let sk = slot(if boot { "loc.servedBoot" } else { "loc.servedPublic" }, &[&e.to_be_bytes()]);
    let served = st.get(sk)?;
    st.set(sk, served + amount)?;
    st.set(ck(id, "redeemed"), redeemed + amount)?;
    st.set_u64(ck(id, "lastEpoch"), e + 1)?;
    // Info: (20261219 - Luphia) The Collective-model part not yet taxed, within what this redemption pays
    let ck_done = ck(id, "collective");
    let done = st.get(ck_done)?;
    let new_coll = collective.saturating_sub(done).min(amount);
    let fee = new_coll * param(st, "collective.fee_bp")? / U256::from(10_000);
    st.set(ck_done, done + new_coll)?;
    if !fee.is_zero() {
        st.state().transfer(PROTOCOL, Some(crate::economy::TRAINING_POOL), fee)?;
    }
    st.state().transfer(PROTOCOL, Some(me), amount - fee)?;
    log(st, &I::Redeemed { id, amount });
    if crate::rewards::markets(st)? {
        log(
            st,
            &I::InferencePaid {
                id,
                operator: me,
                payer,
                gross: amount,
                collective: new_coll,
                training: fee,
                net: amount - fee,
            },
        );
    }
    Ok(G_WRITE * 3)
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::channelOf(x) => {
            let id = x.id;
            I::channelOfCall::abi_encode_returns(&I::channelOfReturn {
                payer: st.get_addr(ck(id, "payer"))?,
                operator: st.get_addr(ck(id, "op"))?,
                locked: st.get(ck(id, "locked"))?,
                redeemed: st.get(ck(id, "redeemed"))?,
                credit: st.get(ck(id, "credit"))?,
                status: st.get_u64(ck(id, "status"))? as u8,
                closeAt: st.get_u64(ck(id, "closeAt"))?,
            })
        }
        Call::hireChannelId(x) => {
            I::hireChannelIdCall::abi_encode_returns(&st.get_u64(hire_key(x.drone, x.operator))?)
        }
        Call::channelId(x) => {
            I::channelIdCall::abi_encode_returns(&st.get_u64(of_key(x.payer, x.operator))?)
        }
        Call::bootstrapLocutus(_) => {
            I::bootstrapLocutusCall::abi_encode_returns(&I::bootstrapLocutusReturn {
                retired: st.get_u64(slot("loc.bootRetired", &[]))? != 0,
                halfStreak: st.get_u64(slot("loc.halfStreak", &[]))?,
            })
        }
        Call::locutusOf(x) => {
            let op = x.operator;
            let s = serves(st, op)?;
            I::locutusOfCall::abi_encode_returns(&I::locutusOfReturn {
                stake: st.get(lk(op, "stake"))?,
                unbondEpoch: st.get_u64(lk(op, "unbond"))?,
                bootstrap: st.get_u64(lk(op, "bootstrap"))? != 0,
                delisted: st.get_u64(lk(op, "delisted"))? != 0,
                slashes: st.get_u64(lk(op, "slashes"))?,
                serves: s,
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
    let now = st.get_u64(slot("block", &[]))?;
    let e = crate::epoch(st)?;
    Ok(Some(match call {
        Call::stakeLocutus(x) => {
            if !registered(st, me)? {
                return Err("register as a Locutus first".into());
            }
            if st.get_u64(lk(me, "unbond"))? != 0 {
                return Err("withdraw the unbonding stake first".into());
            }
            crate::spend(st, me, x.amount)?;
            let s = st.get(lk(me, "stake"))?;
            st.set(lk(me, "stake"), s + x.amount)?;
            G_WRITE * 2
        }
        Call::unstakeLocutus(_) => {
            if st.get(lk(me, "stake"))?.is_zero() || st.get_u64(lk(me, "unbond"))? != 0 {
                return Err("nothing staked to unbond".into());
            }
            let until = e + param_u64(st, "locutus.unbond")?.max(1);
            st.set_u64(lk(me, "unbond"), until)?;
            G_WRITE
        }
        Call::withdrawStake(_) => {
            let u = st.get_u64(lk(me, "unbond"))?;
            if u == 0 || e < u {
                return Err("the stake is still bonded".into());
            }
            let s = st.get(lk(me, "stake"))?;
            st.set(lk(me, "stake"), U256::ZERO)?;
            st.set_u64(lk(me, "unbond"), 0)?;
            st.state().transfer(PROTOCOL, Some(me), s)?;
            G_WRITE * 2
        }
        Call::setBootstrapLocutus(x) => {
            if me != platform(st)? {
                return Err("only the platform runs bootstrap Locutus".into());
            }
            st.set_u64(lk(x.operator, "bootstrap"), x.on as u64)?;
            G_WRITE
        }
        Call::openChannel(x) => {
            let credit = x.credit;
            if !credit.is_zero() {
                let avail = st.acct(me, Field::CreditAvail)?;
                if credit > avail {
                    return Err(format!("only {avail} of maturation credit is available"));
                }
            }
            lock(st, me, x.amount)?;
            if !credit.is_zero() {
                st.state().mint(PROTOCOL, credit)?;
                let avail = st.acct(me, Field::CreditAvail)?;
                st.set_acct(me, Field::CreditAvail, avail - credit)?;
                let owed = st.acct(me, Field::CreditOwed)?;
                st.set_acct(me, Field::CreditOwed, owed + credit)?;
                let mk = slot("eco.minted", &[]);
                let m = st.get(mk)?;
                st.set(mk, m + credit)?;
            }
            open_channel(st, me, x.operator, x.amount, credit, Address::ZERO)?;
            G_WRITE * 8
        }
        Call::topUpChannel(x) => {
            let id = x.id;
            if st.get_u64(ck(id, "status"))? != OPEN || st.get_addr(ck(id, "payer"))? != me {
                return Err("only the payer tops up an open channel".into());
            }
            lock(st, me, x.amount)?;
            let l = st.get(ck(id, "locked"))?;
            st.set(ck(id, "locked"), l + x.amount)?;
            G_WRITE * 2
        }
        Call::redeem(x) => redeem(
            st,
            me,
            e,
            x.id,
            x.cumulative,
            U256::ZERO,
            voucher_digest(chain_id, x.id, x.cumulative),
            &x.sig,
        )?,
        Call::redeemSplit(x) => {
            if x.collective > x.cumulative {
                return Err("the Collective part exceeds the total".into());
            }
            let d = split_voucher_digest(chain_id, x.id, x.cumulative, x.collective);
            redeem(st, me, e, x.id, x.cumulative, x.collective, d, &x.sig)?
        }
        Call::requestClose(x) => {
            let id = x.id;
            let payer = st.get_addr(ck(id, "payer"))?;
            let refund_to = st.get_addr(ck(id, "refundTo"))?;
            if st.get_u64(ck(id, "status"))? != OPEN || (me != payer && me != refund_to) {
                return Err("only the payer closes an open channel".into());
            }
            st.set_u64(ck(id, "status"), CLOSING)?;
            let at = now + param_u64(st, "channel.close_delay")?;
            st.set_u64(ck(id, "closeAt"), at)?;
            log(st, &I::ChannelState { id, status: CLOSING as u8 });
            G_WRITE * 2
        }
        Call::finishClose(x) => {
            let id = x.id;
            if st.get_u64(ck(id, "status"))? != CLOSING || now < st.get_u64(ck(id, "closeAt"))? {
                return Err("the channel is not ready to close".into());
            }
            close_channel(st, id)?;
            G_WRITE * 6
        }
        Call::reportFraud(x) => {
            if !registered(st, x.operator)? {
                return Err("not a Locutus".into());
            }
            let subject = keccak256([x.operator.as_slice(), x.evidence.as_slice()].concat());
            crate::jury::open_fraud(st, subject, me, x.operator)?;
            G_WRITE * 10
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia)
/// Default parameters (CHAIN.md §5.3).
/// Epoch end: once public Locutus have redeemed at least half of the network's inference volume
/// for `bootstrap.locutus_exit_days` epochs in a row, the bootstrap Locutus retire (CHAIN.md §4.6):
/// they open no new paid channels; vouchers already signed stay redeemable.
pub(crate) fn settle(st: &mut Store<'_>, ended: u64) -> Result<(), String> {
    let e = ended.to_be_bytes();
    let public = st.get(slot("loc.servedPublic", &[&e]))?;
    let boot = st.get(slot("loc.servedBoot", &[&e]))?;
    let sk = slot("loc.halfStreak", &[]);
    let streak = if !public.is_zero() && public >= boot { st.get_u64(sk)? + 1 } else { 0 };
    st.set_u64(sk, streak)?;
    if streak >= param_u64(st, "bootstrap.locutus_exit_days")? {
        st.set_u64(slot("loc.bootRetired", &[]), 1)?;
    }
    Ok(())
}

pub(crate) fn default_param(name: &str) -> Option<U256> {
    Some(match name {
        "locutus.unbond" => U256::from(14),
        // Info: (20261219 - Luphia) 24 hours of 6-second slots
        "channel.close_delay" => U256::from(14_400),
        // Info: (20261219 - Luphia) likelihood audit (LOCUTUS §6): share of output tokens outside the top 5, in basis points,
        // Info: (20261219 - Luphia) above which a reply mismatches; jurors read it
        "locutus.fraud_ratio" => U256::from(500),
        // Info: (20261219 - Luphia) active audit: requests per public Locutus per epoch
        "locutus.audit" => U256::from(20),
        _ => return None,
    })
}

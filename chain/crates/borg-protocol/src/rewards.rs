//! Info: (20261220 - Luphia)
//! Single-budget receipts in protocol state. A settlement can lag its work and monetary epochs.
use crate::{
    PROTOCOL,
    store::{Store, slot},
};
use alloy_primitives::{Address, U256};
use borgchain_exec::hooks::{BlockDelta, SeatWork};

pub fn total(epoch: u64, field: &str) -> U256 {
    slot("borg.ledger", &[&epoch.to_be_bytes(), field.as_bytes()])
}

pub fn member(epoch: u64, index: u64, field: &str) -> U256 {
    slot("borg.work", &[&epoch.to_be_bytes(), &index.to_be_bytes(), field.as_bytes()])
}

fn account(epoch: u64, who: Address, field: &str) -> U256 {
    slot("borg.producer", &[&epoch.to_be_bytes(), who.as_slice(), field.as_bytes()])
}

fn add(st: &mut Store<'_>, key: U256, amount: U256) -> Result<(), String> {
    if !amount.is_zero() {
        let value = st.get(key)?.checked_add(amount).ok_or("ledger overflow")?;
        st.set(key, value)?;
    }
    Ok(())
}

pub(crate) fn active(st: &mut Store<'_>) -> Result<bool, String> {
    Ok(st.get_u64(slot("borg.bootstrap", &[]))? == 1)
}

pub(crate) fn markets(st: &mut Store<'_>) -> Result<bool, String> {
    Ok(active(st)? || st.get_u64(slot("borg.market.v2", &[]))? == 1)
}

/// Info: (20261220 - Luphia) A contribution must arrive before the period being purchased begins.
pub(crate) fn sponsor(
    st: &mut Store<'_>,
    who: Address,
    epoch: u64,
    amount: U256,
) -> Result<(), String> {
    if !active(st)? || amount.is_zero() || epoch <= crate::epoch(st)? {
        return Err("sponsorship requires a future bootstrap epoch and a positive amount".into());
    }
    crate::spend(st, who, amount)?;
    add(st, total(epoch, "sponsored"), amount)
}

/// Info: (20261220 - Luphia) The returned storage budget is already backed by a transfer into the distributor.
pub(crate) fn snapshot(
    st: &mut Store<'_>,
    e: u64,
    work: &[SeatWork],
    passes: &[u32],
    rewards: Address,
) -> Result<U256, String> {
    if !active(st)? || work.len() != 4 || st.get_u64(total(e, "members"))? != 0 {
        return Err("missing or duplicate bootstrap committee".into());
    }
    st.set_u64(total(e, "members"), work.len() as u64)?;
    let mut recipients = std::collections::BTreeSet::new();
    let mut ids = std::collections::BTreeSet::new();
    for (i, v) in work.iter().enumerate() {
        if v.id == 0
            || v.recipient.is_zero()
            || v.weight == 0
            || !recipients.insert(v.recipient)
            || !ids.insert(v.id)
        {
            return Err("invalid or duplicate committee member".into());
        }
        let key = |f| member(e, i as u64, f);
        st.set_addr(key("recipient"), v.recipient)?;
        st.set_u64(key("id"), u64::from(v.id))?;
        st.set_u64(key("weight"), u64::from(v.weight))?;
        st.set_u64(key("votes"), v.votes)?;
        st.set_u64(key("eligible"), u64::from(v.eligible))?;
        for f in ["proposals", "tips"] {
            let k = account(e, v.recipient, f);
            let value = st.get(k)?;
            st.set(key(f), value)?;
            st.set(k, U256::ZERO)?;
        }
    }
    let budget = st.get(total(e, "sponsored"))? + st.get(total(e, "carried"))?;
    let n = passes.len() as u64;
    let each = budget.checked_div(U256::from(n)).unwrap_or_default();
    let paid = each * U256::from(n);
    st.set_u64(total(e, "passes"), n)?;
    for (i, &id) in passes.iter().enumerate() {
        st.set_u64(member(e, i as u64, "historyProvider"), u64::from(id))?;
    }
    st.set(total(e, "historyPaid"), paid)?;
    st.set(total(e + 1, "carried"), budget - paid)?;
    if !paid.is_zero() {
        st.state().transfer(PROTOCOL, Some(rewards), paid)?;
    }
    Ok(paid)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Effort {
    pub proposals: u64,
    pub weighted_votes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Distribution {
    pub budget: U256,
    pub excess: U256,
    pub paid: Vec<U256>,
    pub unissued: U256,
    pub rounding: U256,
}

fn fraction(v: U256, numerator: u64, denominator: u64) -> U256 {
    let (n, d) = (U256::from(numerator), U256::from(denominator));
    v / d * n + v % d * n / d
}

/// Info: (20261220 - Luphia) Split once, then floor each contribution; never recycle a missing work category.
pub fn distribute(
    regen: U256,
    cap: U256,
    proposal_bps: u64,
    work: &[Effort],
) -> Result<Distribution, String> {
    if proposal_bps > 10_000 {
        return Err("invalid proposal weight".into());
    }
    let budget = regen / U256::from(20);
    let available = budget.min(cap);
    let proposals = fraction(available, proposal_bps, 10_000);
    let mut paid = vec![U256::ZERO; work.len()];
    let mut unissued = U256::ZERO;
    let mut rounding = U256::ZERO;
    for (pool, vote) in [(proposals, false), (available - proposals, true)] {
        let score = |w: &Effort| if vote { w.weighted_votes } else { w.proposals };
        let sum =
            work.iter().map(score).try_fold(0u64, u64::checked_add).ok_or("score overflow")?;
        if sum == 0 {
            unissued += pool;
            continue;
        }
        let mut left = pool;
        for (amount, effort) in paid.iter_mut().zip(work) {
            let share = fraction(pool, score(effort), sum);
            *amount += share;
            left -= share;
        }
        rounding += left;
    }
    Ok(Distribution { budget, excess: budget - available, paid, unissued, rounding })
}

pub(crate) fn pay(
    st: &mut Store<'_>,
    e: u64,
    regen: U256,
    cap: U256,
) -> Result<(U256, U256), String> {
    let n = st.get_u64(total(e, "members"))?;
    if n != 4 || st.get_u64(total(e, "settlementBlock"))? != 0 {
        return Err("missing or already paid work snapshot".into());
    }
    let mut work = Vec::new();
    for i in 0..n {
        let get = |st: &mut Store<'_>, f| st.get_u64(member(e, i, f));
        work.push(if get(st, "eligible")? == 1 {
            Effort {
                proposals: get(st, "proposals")?,
                weighted_votes: get(st, "votes")?
                    .checked_mul(get(st, "weight")?)
                    .ok_or("invalid vote total")?,
            }
        } else {
            Effort::default()
        });
    }
    let bps = st.get_u64(slot("borg.proposalBps", &[]))?;
    let result = distribute(regen, cap, bps, &work)?;
    let mut paid = U256::ZERO;
    for (i, &amount) in result.paid.iter().enumerate() {
        let i = i as u64;
        if !amount.is_zero() {
            let to = st.get_addr(member(e, i, "recipient"))?;
            st.state().mint(to, amount)?;
            st.set(member(e, i, "paid"), amount)?;
            paid += amount;
        }
    }
    let block = st.get(slot("block", &[]))?;
    for (field, value) in [
        ("settlementBlock", block),
        ("regen", regen),
        ("budget", result.budget),
        ("cap", cap),
        ("proposalBps", U256::from(bps)),
        ("excess", result.excess),
        ("paid", paid),
        ("unissued", result.unissued),
        ("rounding", result.rounding),
    ] {
        st.set(total(e, field), value)?;
    }
    Ok((paid, result.excess))
}

/// Info: (20261220 - Luphia) Native issuance, protocol burns, paid gas and impounded stake are disjoint.
pub(crate) fn close(st: &mut Store<'_>, d: &BlockDelta) -> Result<U256, String> {
    if !active(st)? {
        return Err("missing Borg release state".into());
    }
    let e = crate::epoch(st)?;
    let supply_key = slot("borg.supply", &[]);
    let old = st.get(supply_key)?;
    let penalties = old.checked_sub(d.after_penalties).ok_or("unexpected upstream issuance")?;
    let supply = if d.after >= d.before {
        d.after_penalties.checked_add(d.after - d.before)
    } else {
        d.after_penalties.checked_sub(d.before - d.after)
    }
    .ok_or("invalid block supply")?;
    let mut change = |counter, last| -> Result<U256, String> {
        let cumulative = st.get(slot(counter, &[]))?;
        let k = slot(last, &[]);
        let inc = cumulative.checked_sub(st.get(k)?).ok_or("non-monotone monetary counter")?;
        if !inc.is_zero() {
            st.set(k, cumulative)?;
        }
        Ok(inc)
    };
    let minted = change("eco.minted", "borg.minted")?;
    let protocol = change("stats.burned", "borg.burned")?;
    let burned = old
        .checked_add(minted)
        .and_then(|v| v.checked_sub(supply))
        .ok_or("unaccounted issuance")?;
    let other =
        burned.checked_sub(penalties + protocol + d.fee_burn).ok_or("supply does not reconcile")?;
    let slots = st.get_u64(slot("epoch.slots", &[]))?;
    let number = st.get_u64(slot("block", &[]))?;
    if (number - 1).is_multiple_of(slots) {
        st.set(total(e, "opening"), old)?;
    }
    for (f, v) in [
        ("minted", minted),
        ("burned", burned),
        ("penalties", penalties),
        ("protocolBurn", protocol),
        ("feeBurn", d.fee_burn),
        ("otherBurn", other),
        ("tips", d.tips),
    ] {
        add(st, total(e, f), v)?;
    }
    add(st, account(e, d.beneficiary, "proposals"), U256::ONE)?;
    add(st, account(e, d.beneficiary, "tips"), d.tips)?;
    if old != supply {
        st.set(supply_key, supply)?;
    }
    if number.is_multiple_of(slots) {
        st.set(total(e, "closing"), supply)?;
    }
    Ok(supply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use borgchain_exec::hooks::StateAccess;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Memory {
        slots: BTreeMap<U256, U256>,
        balances: BTreeMap<Address, U256>,
    }
    impl StateAccess for Memory {
        fn storage(&mut self, a: Address, k: U256) -> Result<U256, String> {
            assert_eq!(a, PROTOCOL);
            Ok(self.slots.get(&k).copied().unwrap_or_default())
        }
        fn set_storage(&mut self, a: Address, k: U256, v: U256) -> Result<(), String> {
            assert_eq!(a, PROTOCOL);
            self.slots.insert(k, v);
            Ok(())
        }
        fn balance(&mut self, a: Address) -> Result<U256, String> {
            Ok(*self.balances.entry(a).or_default())
        }
        fn transfer(
            &mut self,
            from: Address,
            to: Option<Address>,
            amount: U256,
        ) -> Result<(), String> {
            let balance = self.balance(from)?.checked_sub(amount).ok_or("insufficient funds")?;
            self.balances.insert(from, balance);
            if let Some(a) = to {
                self.mint(a, amount)?
            }
            Ok(())
        }
        fn mint(&mut self, a: Address, amount: U256) -> Result<(), String> {
            *self.balances.entry(a).or_default() += amount;
            Ok(())
        }
    }

    fn state() -> Memory {
        let mut state = Memory::default();
        for (key, v) in
            [("borg.bootstrap", 1), ("epoch.slots", 4), ("block", 1), ("borg.proposalBps", 2000)]
        {
            state.slots.insert(slot(key, &[]), U256::from(v));
        }
        state
    }
    fn seats(offset: u32) -> [SeatWork; 4] {
        std::array::from_fn(|i| SeatWork {
            id: offset + i as u32,
            recipient: Address::repeat_byte(offset as u8 + i as u8),
            weight: 1,
            votes: 2,
            eligible: i != 3,
        })
    }
    #[test]
    fn prepaid_storage_rolls_over_without_minting() -> Result<(), String> {
        let mut state = state();
        let sponsor_address = Address::repeat_byte(82);
        let distributor = Address::repeat_byte(83);
        let funds = U256::from(101);
        state.mint(sponsor_address, funds)?;
        let mut st = Store::new(&mut state);
        assert!(sponsor(&mut st, sponsor_address, 0, funds).is_err());
        sponsor(&mut st, sponsor_address, 1, funds)?;
        assert!(sponsor(&mut st, sponsor_address, 1, funds).is_err());
        assert_eq!(st.state().balance(PROTOCOL)?, funds);
        assert_eq!(snapshot(&mut st, 1, &seats(1), &[], distributor)?, U256::ZERO);
        assert_eq!(st.get(total(2, "carried"))?, funds);
        assert_eq!(snapshot(&mut st, 2, &seats(2), &[7, 7, 9], distributor)?, U256::from(99));
        assert!(snapshot(&mut st, 2, &seats(2), &[7, 7, 9], distributor).is_err());
        assert_eq!(st.get(total(3, "carried"))?, U256::from(2));
        assert_eq!(st.get(member(2, 2, "historyProvider"))?, U256::from(9));
        assert_eq!(st.state().balance(distributor)?, U256::from(99));
        assert_eq!(st.state().balance(PROTOCOL)?, U256::from(2));
        assert_eq!(st.state().balance(sponsor_address)?, U256::ZERO);
        Ok(())
    }
    #[test]
    fn pays_work_epoch_once_even_after_turnover() -> Result<(), String> {
        let mut state = state();
        let mut st = Store::new(&mut state);
        let old = seats(1);
        st.set_u64(account(0, old[0].recipient, "proposals"), 1)?;
        st.set_u64(account(0, old[3].recipient, "proposals"), 9)?;
        snapshot(&mut st, 0, &old, &[], Address::ZERO)?;
        snapshot(&mut st, 1, &seats(5), &[], Address::ZERO)?;
        st.set_u64(slot("block", &[]), 12)?;
        st.set_u64(slot("epoch", &[]), 2)?;
        let amount = U256::from(24_000);
        assert_eq!(pay(&mut st, 0, amount, U256::from(600))?, (U256::from(600), U256::from(600)));
        assert!(pay(&mut st, 0, amount, U256::from(600)).is_err());
        for (seat, expected) in old.iter().zip([280, 160, 160, 0]) {
            assert_eq!(st.state().balance(seat.recipient)?, U256::from(expected));
        }
        for seat in seats(5) {
            assert_eq!(st.state().balance(seat.recipient)?, U256::ZERO);
        }
        assert_eq!(st.get_u64(total(0, "settlementBlock"))?, 12);
        assert_eq!(pay(&mut st, 1, U256::ZERO, U256::MAX)?, (U256::ZERO, U256::ZERO));
        Ok(())
    }
    #[test]
    fn held_regen_is_the_only_basis_for_real_issuance() -> Result<(), String> {
        use crate::{NANITE, economy, store::Field};
        let mut state = state();
        let mut st = Store::new(&mut state);
        let bolt = |n: u128| U256::from(n * NANITE);
        st.set_u64(crate::dir_slots(crate::DIRECTIVE_PLATFORM, Address::ZERO).0, 1)?;
        crate::set_param(&mut st, "reward.hold_days", U256::ONE)?;
        st.set_u64(slot("active.len", &[]), 100)?;
        let drone = |i: u64| Address::repeat_byte(100 + i as u8);
        for i in 0u64..100 {
            let a = drone(i);
            st.set_addr(slot("active", &[&i.to_be_bytes()]), a)?;
            st.set_acct_u64(a, Field::Status, u64::from(crate::STATUS_ACTIVE))?;
            economy::add_score(&mut st, a, 0, 6)?;
        }
        // Info: (20261220 - Luphia) A prior advance reduces the actual mint, never the held fee basis.
        st.set_acct(drone(0), Field::CreditOwed, bolt(10))?;
        for e in 0..=1 {
            let mut work = seats(1 + e as u32 * 4);
            for w in &mut work {
                w.eligible = true;
                st.set_u64(account(e, w.recipient, "proposals"), 1)?;
            }
            snapshot(&mut st, e, &work, &[], Address::ZERO)?;
            let block = 4 * (e + 1) + 3;
            st.set_u64(slot("epoch", &[]), e + 1)?;
            st.set_u64(slot("block", &[]), block)?;
            economy::begin_block(&mut st, block, 4)?;
            if e == 0 {
                assert!(st.get(slot("eco.minted", &[]))?.is_zero());
                assert!(st.get(total(0, "paid"))?.is_zero());
                crate::set_param(&mut st, "regen.fee", bolt(50))?;
            }
        }
        assert_eq!(st.get(total(1, "regen"))?, bolt(4800));
        assert_eq!(st.get(total(1, "paid"))?, bolt(240));
        assert_eq!(st.state().balance(economy::TRAINING_POOL)?, bolt(624));
        assert_eq!(st.state().balance(economy::SUBSIDY_POOL)?, bolt(96));
        for w in seats(1) {
            assert_eq!(st.state().balance(w.recipient)?, U256::ZERO);
        }
        for w in seats(5) {
            assert_eq!(st.state().balance(w.recipient)?, bolt(60));
        }
        assert_eq!(st.acct(drone(0), Field::CreditOwed)?, U256::ZERO);
        assert_eq!(st.state().balance(drone(0))?, bolt(38) + U256::from(NANITE / 4));
        // Info: (20261220 - Luphia) Include 25 BOLT of thinking rewards and exclude the 10 BOLT advance.
        let actual = bolt(4800 + 25 - 10 + 624 + 96 + 240);
        assert_eq!(st.get(slot("eco.minted", &[]))?, actual);
        assert_eq!(state.balances.values().copied().sum::<U256>(), actual);
        Ok(())
    }

    #[test]
    fn reconcile_ignores_transfers_and_classifies_burns() -> Result<(), String> {
        let mut state = state();
        let mut st = Store::new(&mut state);
        st.set_u64(slot("borg.supply", &[]), 1000)?;
        st.set_u64(slot("eco.minted", &[]), 150)?;
        st.set_u64(slot("stats.burned", &[]), 30)?;
        let who = Address::repeat_byte(1);
        let delta = BlockDelta {
            before: U256::from(500),
            after: U256::from(610),
            fee_burn: U256::from(8),
            tips: U256::from(11),
            after_penalties: U256::from(980),
            beneficiary: who,
        };
        let supply = close(&mut st, &delta)?;
        assert_eq!(supply, U256::from(1090));
        for i in 2..=4 {
            st.set_u64(slot("block", &[]), i)?;
            assert_eq!(
                close(
                    &mut st,
                    &BlockDelta { after_penalties: supply, beneficiary: who, ..Default::default() }
                )?,
                supply
            );
        }
        for (name, expected) in [
            ("opening", 1000),
            ("closing", 1090),
            ("burned", 60),
            ("minted", 150),
            ("protocolBurn", 30),
            ("feeBurn", 8),
            ("otherBurn", 2),
            ("penalties", 20),
            ("tips", 11),
        ] {
            assert_eq!(st.get_u64(total(0, name))?, expected, "{name}");
        }
        assert_eq!(st.get_u64(account(0, who, "proposals"))?, 4);
        assert!(
            close(
                &mut st,
                &BlockDelta { after_penalties: supply + U256::ONE, ..Default::default() }
            )
            .is_err()
        );
        assert!(
            close(
                &mut st,
                &BlockDelta { after_penalties: supply, after: U256::ONE, ..Default::default() }
            )
            .is_err()
        );
        Ok(())
    }
    #[test]
    fn extreme_rewards_use_full_width_integer_arithmetic() {
        let issued = distribute(
            U256::MAX,
            U256::MAX,
            9999,
            &[Effort { proposals: 1, weighted_votes: u64::MAX }],
        )
        .unwrap();
        assert_eq!(issued.paid, [U256::MAX / U256::from(20)]);
        assert_eq!(issued.rounding, U256::ZERO);
        assert!(distribute(U256::ZERO, U256::ZERO, 10001, &[]).is_err());
    }
}

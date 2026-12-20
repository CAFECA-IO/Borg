//! Info: (20261219 - Luphia)
//! Jury primitive, good standing, incidents and ask-before-accusing (CHAIN.md §4.10; C2 part ②).
//!
//! - **`good_standing(a)`**: a living active drone, no debt, not paused, at least 6 regen fees
//!   paid, no established `flag` or `bad_faith` in 90 epochs, fewer than 3 missed epochs in a row.
//! - **`conflict(a, b)`**: the same owner (by owner id; all ownerless drones count as one owner).
//! - **Cases**: `k` jurors drawn with the random beacon (the beacon of two epochs earlier, or the
//!   latest one before it) from a weighted pool, excluding conflicts with the parties, at most
//!   one ownerless drone. Each juror locks `jury.bond` (doubled per level) with its attest; a
//!   juror that lets the deadline pass is counted and drawn less. Level 1 is `k = 3` with a
//!   simple majority; an appeal (or an automatic escalation for `flag` and `bad_faith`) opens
//!   level 2, `k = 7` with 2/3; the platform rules at level 3. When a higher level overturns a
//!   result, the lower level's majority forfeits its bonds (burnt). Bonds are held until the
//!   case is closed.
//! - **Check cases**: the platform opens cases with a committed answer (`keccak256(option ‖
//!   salt)`); jurors' last 30 check answers give their accuracy. An attest that agrees with the
//!   final outcome of a closed case scores 0.5 points when the juror's accuracy is ≥ 80%.
//! - **`ask`**: before claiming `bad_faith`, the accuser asks the respondent about the interaction
//!   and waits `ask.answer_days` epochs; the protocol checks only that.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, KIND_DRONE, STATUS_ACTIVE, log, param, param_u64, platform};

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolCall;

pub const KIND_AUDIT: u8 = 1;
pub const KIND_COMMISSION: u8 = 2;
pub const KIND_BAD_FAITH: u8 = 3;
pub const KIND_REPORT: u8 = 4;
/// Info: (20261219 - Luphia) A Locutus fraud report (options: `locutus::MATCH`, `locutus::MISMATCH`).
pub const KIND_LOCUTUS: u8 = 5;

/// Info: (20261219 - Luphia) Audit options.
pub const ACCEPT: u8 = 1;
pub const REJECT: u8 = 2;
pub const FLAG: u8 = 3;
/// Info: (20261219 - Luphia) `bad_faith` options.
pub const NO: u8 = 1;
pub const BAD_FAITH: u8 = 2;

const STATUS_OPEN: u64 = 1;
const STATUS_DECIDED: u64 = 2;
const STATUS_CLOSED: u64 = 3;

/// Info: (20261219 - Luphia) Incident kinds.
pub const INCIDENT_FLAG: u8 = 1;
pub const INCIDENT_BAD_FAITH: u8 = 2;
pub const INCIDENT_FRAUD: u8 = 3;

const LEVEL_K: [u64; 3] = [3, 7, 0];

fn c(id: u64, f: &str) -> U256 {
    slot("jc", &[&id.to_be_bytes(), f.as_bytes()])
}

fn ci(id: u64, f: &str, i: u64) -> U256 {
    slot("jc", &[&id.to_be_bytes(), f.as_bytes(), &i.to_be_bytes()])
}

fn block(st: &mut Store<'_>) -> Result<u64, String> {
    st.get_u64(slot("block", &[]))
}

/// Info: (20261219 - Luphia)
/// Owner identity for conflicts: drones by owner id (ownerless = one shared owner), humans by
/// their own owner id.
fn owner_key(st: &mut Store<'_>, a: Address) -> Result<u64, String> {
    if st.acct_u64(a, Field::Kind)? == KIND_DRONE as u64 {
        let id = st.acct_u64(a, Field::OwnerId)?;
        return Ok(if id == 0 { u64::MAX } else { id });
    }
    let id = st.get_u64(slot("owner.id", &[a.as_slice()]))?;
    // Info: (20261219 - Luphia) A human without an owner id conflicts only with itself.
    Ok(if id == 0 {
        u64::from_be_bytes(a.0[..8].try_into().expect("8 bytes")) | 1 << 63
    } else {
        id
    })
}

/// Info: (20261219 - Luphia) Same owner (CHAIN.md §4.10).
pub fn conflict(st: &mut Store<'_>, a: Address, b: Address) -> Result<bool, String> {
    Ok(a == b || owner_key(st, a)? == owner_key(st, b)?)
}

/// Info: (20261219 - Luphia) Last epoch with an established incident and the count in the last 365 epochs.
fn incident_epoch(st: &mut Store<'_>, a: Address) -> Result<Option<u64>, String> {
    let n = st.get_u64(slot("inc.n", &[a.as_slice()]))?;
    if n == 0 {
        return Ok(None);
    }
    Ok(Some(st.get_u64(slot("inc", &[a.as_slice(), &(n - 1).to_be_bytes(), b"epoch"]))?))
}

/// Info: (20261219 - Luphia) Whether `a` has an incident recorded at or after epoch `since`.
pub(crate) fn incident_since(st: &mut Store<'_>, a: Address, since: u64) -> Result<bool, String> {
    Ok(matches!(incident_epoch(st, a)?, Some(i) if i >= since))
}

/// Info: (20261219 - Luphia) CHAIN.md §4.10.
pub fn good_standing(st: &mut Store<'_>, a: Address) -> Result<bool, String> {
    if st.acct_u64(a, Field::Kind)? != KIND_DRONE as u64
        || st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64
        || !st.acct(a, Field::Debt)?.is_zero()
    {
        return Ok(false);
    }
    let e = crate::epoch(st)?;
    if st.acct_u64(a, Field::PauseUntil)? > e
        || st.acct_u64(a, Field::FeesPaid)? < 6
        || st.acct_u64(a, Field::Missed)? >= 3
    {
        return Ok(false);
    }
    Ok(!matches!(incident_epoch(st, a)?, Some(i) if e < i + 90))
}

/// Info: (20261219 - Luphia) Records an established incident (`flag` or `bad_faith`) against `a`.
pub(crate) fn add_incident(
    st: &mut Store<'_>,
    a: Address,
    kind: u8,
    case: u64,
) -> Result<(), String> {
    let e = crate::epoch(st)?;
    let nk = slot("inc.n", &[a.as_slice()]);
    let n = st.get_u64(nk)?;
    let f = |f: &[u8]| slot("inc", &[a.as_slice(), &n.to_be_bytes(), f]);
    st.set_u64(f(b"kind"), kind as u64)?;
    st.set_u64(f(b"epoch"), e)?;
    st.set_u64(f(b"case"), case)?;
    st.set_u64(nk, n + 1)?;
    if kind == INCIDENT_FLAG || kind == INCIDENT_BAD_FAITH {
        crate::device::on_incident(st, a)?;
    }
    // Info: (20261219 - Luphia) A second bad_faith within a year goes to the platform for a suspension review.
    let mut recent = 0;
    for i in 0..=n {
        let g = |f: &[u8]| slot("inc", &[a.as_slice(), &i.to_be_bytes(), f]);
        if st.get_u64(g(b"kind"))? == INCIDENT_BAD_FAITH as u64
            && e < st.get_u64(g(b"epoch"))? + 365
        {
            recent += 1;
        }
    }
    log(
        st,
        &I::Incident {
            account: a,
            kind,
            caseId: case,
            review: kind == INCIDENT_BAD_FAITH && recent >= 2,
        },
    );
    Ok(())
}

/// Info: (20261219 - Luphia) The beacon for draws in the current epoch: of two epochs earlier, else the latest before it.
pub(crate) fn seed(st: &mut Store<'_>) -> Result<B256, String> {
    let e = crate::epoch(st)?;
    let mut x = e.checked_sub(2).ok_or("no beacon yet for drawing a jury")?;
    loop {
        if let Some(b) = crate::beacon::of(st, x)? {
            return Ok(b);
        }
        if x == 0 || e - x > 64 {
            return Err("no beacon yet for drawing a jury".into());
        }
        x -= 1;
    }
}

/// Info: (20261219 - Luphia)
/// Candidate pool: good-standing drones with weight 1, or — for commission disputes — drones
/// with a work record, weighted by the fees they burnt (at most 3× the average), topped up with
/// good-standing drones when fewer than `k`.
fn pool(st: &mut Store<'_>, kind: u8, k: u64) -> Result<Vec<(Address, U256)>, String> {
    let n = st.get_u64(slot("active.len", &[]))?;
    let mut good = Vec::new();
    let mut work = Vec::new();
    for i in 0..n {
        let a = st.get_addr(slot("active", &[&i.to_be_bytes()]))?;
        if st.acct_u64(a, Field::Status)? != STATUS_ACTIVE as u64 {
            continue;
        }
        if kind == KIND_COMMISSION {
            let (count, burnt) = crate::commission::work_record(st, a)?;
            if count > 0 && st.acct(a, Field::Debt)?.is_zero() {
                work.push((a, burnt));
                continue;
            }
        }
        if good_standing(st, a)? {
            good.push((a, U256::from(1)));
        }
    }
    // Info: (20261219 - Luphia) Missed deadlines lower the weight (halved per miss, at least 1 in 2^8).
    let lower = |st: &mut Store<'_>, a: Address, w: U256| -> Result<U256, String> {
        let m = st.acct_u64(a, Field::JuryMissed)?.min(8);
        Ok((w >> m as usize).max(U256::from(1)))
    };
    let mut out = Vec::new();
    if !work.is_empty() {
        let total: U256 = work.iter().map(|(_, w)| *w).fold(U256::ZERO, |s, w| s + w);
        let cap = (total * U256::from(3) / U256::from(work.len())).max(U256::from(1));
        for (a, w) in work {
            let w = lower(st, a, w.min(cap).max(U256::from(1)))?;
            out.push((a, w));
        }
    }
    if (out.len() as u64) < k {
        // Info: (20261219 - Luphia) Weighted work-record jurors keep their weight; good-standing drones weigh the average.
        let avg = if out.is_empty() {
            U256::from(1)
        } else {
            out.iter().map(|(_, w)| *w).fold(U256::ZERO, |s, w| s + w) / U256::from(out.len())
        };
        for (a, _) in good {
            let w = lower(st, a, avg)?;
            out.push((a, w));
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) Opens a case and draws its jurors. `parties` are excluded with everyone in conflict with them.
pub(crate) fn open(
    st: &mut Store<'_>,
    kind: u8,
    subject: B256,
    parties: [Address; 2],
    level: u8,
    parent: u64,
    answer: B256,
) -> Result<u64, String> {
    let idk = slot("jc.next", &[]);
    let id = st.get_u64(idk)? + 1;
    let k = LEVEL_K[level as usize - 1];
    let b = block(st)?;
    let write_head = |st: &mut Store<'_>| -> Result<(), String> {
        st.set_u64(idk, id)?;
        st.set_u64(c(id, "kind"), kind as u64)?;
        st.set_b256(c(id, "subject"), subject)?;
        st.set_addr(c(id, "a"), parties[0])?;
        st.set_addr(c(id, "b"), parties[1])?;
        st.set_u64(c(id, "level"), level as u64)?;
        st.set_u64(c(id, "parent"), parent)?;
        st.set_b256(c(id, "answer"), answer)?;
        st.set_u64(c(id, "status"), STATUS_OPEN)?;
        st.set_u64(c(id, "opened"), b)
    };
    if k == 0 {
        write_head(st)?;
        st.set_u64(c(id, "k"), 0)?; // Info: (20261219 - Luphia) the platform rules
        log(st, &I::CaseOpened { caseId: id, kind, subject, level, jurors: Vec::new().into() });
        return Ok(id);
    }
    // Info: (20261219 - Luphia) An appeal is heard by new jurors: the lower levels' jurors are excluded.
    let exclude = lower_jurors(st, parent)?;
    let chosen = draw(st, kind, subject, id, &parties, level, k as usize, &exclude, &[], 0)?;
    if (chosen.len() as u64) < k {
        return Err(format!("not enough eligible jurors ({} of {k})", chosen.len()));
    }
    // Info: (20261219 - Luphia) Nothing is written before the draw succeeded.
    write_head(st)?;
    let deadline = b + param_u64(st, "jury.deadline")?;
    st.set_u64(c(id, "k"), k)?;
    st.set_u64(c(id, "deadline"), deadline)?;
    for (i, a) in chosen.iter().enumerate() {
        st.set_addr(ci(id, "juror", i as u64), *a)?;
    }
    log(
        st,
        &I::CaseOpened {
            caseId: id,
            kind,
            subject,
            level,
            jurors: chosen.iter().flat_map(|a| a.0).collect::<Vec<u8>>().into(),
        },
    );
    Ok(id)
}

/// Info: (20261219 - Luphia) Jurors of the lower levels of an escalation chain (`parent` and below).
fn lower_jurors(st: &mut Store<'_>, parent: u64) -> Result<Vec<Address>, String> {
    let mut exclude = Vec::new();
    let mut p = parent;
    while p != 0 {
        for i in 0..st.get_u64(c(p, "k"))? {
            exclude.push(st.get_addr(ci(p, "juror", i))?);
        }
        p = st.get_u64(c(p, "parent"))?;
    }
    Ok(exclude)
}

/// Info: (20261219 - Luphia)
/// Draws up to `k` jurors with the beacon, skipping `exclude`, the `seated` jurors, conflicts with
/// the parties and a second ownerless drone (the seated jurors count toward that rule). `salt`
/// separates the redraws that replace a recused juror.
#[allow(clippy::too_many_arguments)]
fn draw(
    st: &mut Store<'_>,
    kind: u8,
    subject: B256,
    id: u64,
    parties: &[Address; 2],
    level: u8,
    k: usize,
    exclude: &[Address],
    seated: &[Address],
    salt: u64,
) -> Result<Vec<Address>, String> {
    let beacon = seed(st)?;
    let raw = if kind == KIND_LOCUTUS && level == 1 {
        // Info: (20261219 - Luphia) A fraud report is checked by other staked public Locutus.
        crate::locutus::auditors(st, parties[1])?.into_iter().map(|a| (a, U256::from(1))).collect()
    } else {
        pool(st, kind, k as u64)?
    };
    let candidates: Vec<(Address, U256)> =
        raw.into_iter().filter(|(a, _)| !exclude.contains(a) && !seated.contains(a)).collect();
    let total: U256 = candidates.iter().map(|(_, w)| *w).fold(U256::ZERO, |s, w| s + w);
    let is_ownerless = |st: &mut Store<'_>, a: Address| -> Result<bool, String> {
        Ok(st.acct_u64(a, Field::Kind)? == KIND_DRONE as u64
            && st.acct_u64(a, Field::OwnerId)? == 0)
    };
    // Info: (20261219 - Luphia) The case's remaining jurors count toward the one-ownerless-drone rule.
    let mut ownerless = false;
    for a in seated {
        ownerless |= is_ownerless(st, *a)?;
    }
    let mut chosen: Vec<Address> = Vec::new();
    let mut attempt = 0u64;
    while chosen.len() < k && !total.is_zero() && attempt < 64 * k as u64 {
        let mut buf = Vec::with_capacity(64);
        buf.extend_from_slice(subject.as_slice());
        buf.extend_from_slice(&id.to_be_bytes());
        buf.extend_from_slice(&attempt.to_be_bytes());
        if salt != 0 {
            buf.extend_from_slice(&salt.to_be_bytes());
        }
        attempt += 1;
        let r = U256::from_be_bytes(
            keccak256([beacon.as_slice(), keccak256(&buf).as_slice()].concat()).0,
        ) % total;
        let mut acc = U256::ZERO;
        let mut pick = Address::ZERO;
        for (a, w) in &candidates {
            acc += *w;
            if r < acc {
                pick = *a;
                break;
            }
        }
        if chosen.contains(&pick) {
            continue;
        }
        let mut bad = false;
        for p in parties.iter().filter(|p| !p.is_zero()) {
            if conflict(st, pick, *p)? {
                bad = true;
            }
        }
        let no_owner = is_ownerless(st, pick)?;
        if bad || (no_owner && ownerless) {
            continue;
        }
        ownerless |= no_owner;
        chosen.push(pick);
    }
    Ok(chosen)
}

fn bond(st: &mut Store<'_>, level: u64) -> Result<U256, String> {
    Ok(param(st, "jury.bond")? << (level.saturating_sub(1) as usize))
}

fn juror_index(st: &mut Store<'_>, id: u64, me: Address) -> Result<Option<u64>, String> {
    let k = st.get_u64(c(id, "k"))?;
    for i in 0..k {
        if st.get_addr(ci(id, "juror", i))? == me {
            return Ok(Some(i));
        }
    }
    Ok(None)
}

fn options(kind: u64) -> u8 {
    match kind as u8 {
        KIND_COMMISSION => 5, // Info: (20261219 - Luphia) provider gets 0, 25, 50, 75 or 100%
        KIND_AUDIT | KIND_REPORT => 3,
        _ => 2,
    }
}

/// Info: (20261219 - Luphia) Decides an open case: majority (level 1) or 2/3 (level 2); 0 = no finding.
fn decide(st: &mut Store<'_>, id: u64) -> Result<u8, String> {
    let k = st.get_u64(c(id, "k"))?;
    let level = st.get_u64(c(id, "level"))?;
    let mut counts = [0u64; 8];
    for i in 0..k {
        let v = st.get_u64(ci(id, "vote", i))?;
        if v == 0 {
            let a = st.get_addr(ci(id, "juror", i))?;
            let m = st.acct_u64(a, Field::JuryMissed)?;
            st.set_acct_u64(a, Field::JuryMissed, m + 1)?;
        } else {
            counts[v as usize] += 1;
        }
    }
    let need = if level == 1 { k / 2 + 1 } else { (2 * k).div_ceil(3) };
    Ok(counts.iter().position(|&n| n >= need).map_or(0, |o| o as u8))
}

/// Info: (20261219 - Luphia) The case at the top of an escalation chain starting at `id`.
fn top(st: &mut Store<'_>, mut id: u64) -> Result<u64, String> {
    loop {
        let up = st.get_u64(c(id, "appeal"))?;
        if up == 0 {
            return Ok(id);
        }
        id = up;
    }
}

/// Info: (20261219 - Luphia)
/// Closes the chain whose final case is `last` with `outcome`: bonds back (forfeited by a lower
/// level's majority that was overturned), 0.5 points to accurate jurors who agreed, check
/// answers recorded; returns the root case id for the kind-specific effects.
fn close(st: &mut Store<'_>, last: u64, outcome: u8) -> Result<u64, String> {
    let e = crate::epoch(st)?;
    let mut id = last;
    let root;
    loop {
        let k = st.get_u64(c(id, "k"))?;
        let level = st.get_u64(c(id, "level"))?;
        let own = st.get_u64(c(id, "outcome"))? as u8;
        let b = bond(st, level)?;
        for i in 0..k {
            let a = st.get_addr(ci(id, "juror", i))?;
            let v = st.get_u64(ci(id, "vote", i))? as u8;
            if v == 0 {
                continue;
            }
            let overturned = id != last && own != 0 && own != outcome && v == own;
            if overturned {
                crate::burn_from_protocol(st, b)?;
            } else {
                st.state().transfer(crate::PROTOCOL, Some(a), b)?;
            }
            if v == outcome && accurate(st, a)? {
                crate::economy::add_score(st, a, e, 1)?;
            }
        }
        let ab = st.get(c(id, "appealBond"))?;
        if !ab.is_zero() {
            if own != outcome {
                let who = st.get_addr(c(id, "appellant"))?;
                st.state().transfer(crate::PROTOCOL, Some(who), ab)?;
            } else {
                crate::burn_from_protocol(st, ab)?;
            }
        }
        st.set_u64(c(id, "status"), STATUS_CLOSED)?;
        let parent = st.get_u64(c(id, "parent"))?;
        if parent == 0 {
            root = id;
            break;
        }
        id = parent;
    }
    st.set_u64(c(root, "final"), outcome as u64)?;
    log(st, &I::CaseClosed { caseId: root, outcome });
    Ok(root)
}

/// Info: (20261219 - Luphia)
/// Arbiters of a closed chain rooted at `root`: the jurors of its final level who voted for the final
/// outcome (none when the platform ruled).
pub(crate) fn arbiters(st: &mut Store<'_>, root: u64) -> Result<Vec<Address>, String> {
    let last = top(st, root)?;
    if st.get_u64(c(last, "level"))? == 3 {
        return Ok(vec![]);
    }
    let outcome = st.get_u64(c(root, "final"))?;
    let k = st.get_u64(c(last, "k"))?;
    let mut out = Vec::new();
    for i in 0..k {
        if st.get_u64(ci(last, "vote", i))? == outcome && outcome != 0 {
            out.push(st.get_addr(ci(last, "juror", i))?);
        }
    }
    Ok(out)
}

/// Info: (20261220 - Luphia) Distinguish withheld custody, collected payments, jury transfers and the burnt remainder.
#[derive(Default)]
pub(crate) struct Arbitration {
    pub custody: (U256, U256),
    pub collected: (U256, U256),
    pub jurors: U256,
    pub burned: U256,
}

/// Info: (20261220 - Luphia)
/// The arbitration fee of a dispute over `amount` (CHAIN.md §4.1; owner decision 2026-11-15: a share
/// of the disputed amount, `commission.arbitration_fee` basis points). The losing side pays in
/// proportion to what it lost: `a` (who keeps `1 − won` of the amount) and `b` (who gets `won`
/// quarters of four). Taken from what each side receives from custody first, then from its balance
/// (under the usual spending rules); what cannot be collected is waived. Paid to the arbiters in
/// equal parts (the remainder burnt). The caller deducts only the custody portion from the award.
pub(crate) fn arbitration_fee(
    st: &mut Store<'_>,
    root: u64,
    amount: U256,
    won_quarters: u64,
    a: (Address, U256),
    b: (Address, U256),
) -> Result<Arbitration, String> {
    let arb = arbiters(st, root)?;
    let bps = crate::param(st, "commission.arbitration_fee")?;
    let fee = amount * bps / U256::from(10_000);
    if arb.is_empty() || fee.is_zero() {
        return Ok(Arbitration::default());
    }
    // Info: (20261219 - Luphia) b won `won_quarters`/4 of the amount: a lost that much, b lost the rest
    let fee_a = fee * U256::from(won_quarters) / U256::from(4);
    let fee_b = fee - fee_a;
    let take = |st: &mut Store<'_>, who: Address, due: U256, custody: U256| {
        let from_custody = due.min(custody);
        let rest = due - from_custody;
        let paid =
            if !rest.is_zero() && crate::spend(st, who, rest).is_ok() { due } else { from_custody };
        (from_custody, paid)
    };
    let (ta, paid_a) = take(st, a.0, fee_a, a.1);
    let (tb, paid_b) = take(st, b.0, fee_b, b.1);
    let collected = paid_a + paid_b;
    let each = collected / U256::from(arb.len());
    for j in &arb {
        st.state().transfer(crate::PROTOCOL, Some(*j), each)?;
    }
    let rem = collected - each * U256::from(arb.len());
    if !rem.is_zero() {
        crate::burn_from_protocol(st, rem)?;
    }
    Ok(Arbitration {
        custody: (ta, tb),
        collected: (paid_a, paid_b),
        jurors: collected - rem,
        burned: rem,
    })
}

/// Info: (20261219 - Luphia) Last 30 check answers: (answered, right).
fn checks(st: &mut Store<'_>, a: Address) -> Result<(u32, u32), String> {
    let h = st.acct(a, Field::Checks)?;
    let n = (h >> 32usize).to::<u64>().min(30) as u32;
    let bits = (h & U256::from(0xffff_ffffu64)).to::<u64>() as u32;
    Ok((n, (bits & ((1u64 << n) as u32).wrapping_sub(1)).count_ones()))
}

fn record_check(st: &mut Store<'_>, a: Address, right: bool) -> Result<(), String> {
    let h = st.acct(a, Field::Checks)?;
    let n = (h >> 32usize).to::<u64>();
    let bits = (h & U256::from(0xffff_ffffu64)).to::<u64>();
    let bits = ((bits << 1) | right as u64) & 0x3fff_ffff;
    st.set_acct(a, Field::Checks, (U256::from(n + 1) << 32usize) | U256::from(bits))
}

/// Info: (20261219 - Luphia) At least one check answered and ≥ 80% of the last 30 right.
fn accurate(st: &mut Store<'_>, a: Address) -> Result<bool, String> {
    let (n, r) = checks(st, a)?;
    Ok(n > 0 && r * 5 >= n * 4)
}

fn effects(st: &mut Store<'_>, root: u64, outcome: u8) -> Result<(), String> {
    let kind = st.get_u64(c(root, "kind"))? as u8;
    let subject = st.get_b256(c(root, "subject"))?;
    let (a, b) = (st.get_addr(c(root, "a"))?, st.get_addr(c(root, "b"))?);
    match kind {
        KIND_AUDIT => crate::economy::audit_result(st, a, subject, outcome, root),
        KIND_COMMISSION if crate::hire::is_hire_subject(subject) => {
            crate::hire::dispute_result(st, subject, outcome, root)
        }
        KIND_COMMISSION => crate::commission::dispute_result(st, subject, outcome, root),
        KIND_LOCUTUS => crate::locutus::fraud_result(st, a, b, outcome, root),
        KIND_BAD_FAITH => {
            if outcome == BAD_FAITH {
                add_incident(st, b, INCIDENT_BAD_FAITH, root)?;
            }
            let _ = a;
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Info: (20261219 - Luphia) Escalates `id` to the next level (appeal or automatic).
fn escalate(st: &mut Store<'_>, id: u64) -> Result<u64, String> {
    let level = st.get_u64(c(id, "level"))?;
    if level >= 3 {
        return Err("the platform's ruling is final".into());
    }
    let kind = st.get_u64(c(id, "kind"))? as u8;
    let subject = st.get_b256(c(id, "subject"))?;
    let parties = [st.get_addr(c(id, "a"))?, st.get_addr(c(id, "b"))?];
    let answer = st.get_b256(c(id, "answer"))?;
    let up = open(st, kind, subject, parties, level as u8 + 1, id, answer)?;
    st.set_u64(c(id, "appeal"), up)?;
    Ok(up)
}

/// Info: (20261219 - Luphia) Opens a `bad_faith` case after an `ask` (CHAIN.md §4.10).
fn bad_faith(
    st: &mut Store<'_>,
    me: Address,
    respondent: Address,
    about: B256,
) -> Result<u64, String> {
    let k = slot("ask", &[me.as_slice(), respondent.as_slice(), about.as_slice()]);
    let at = st.get_u64(k)?;
    if at == 0 {
        return Err("ask first: ask(respondent, about), then wait for the answer period".into());
    }
    if crate::epoch(st)? < at - 1 + param_u64(st, "ask.answer_days")? {
        return Err("the respondent's answer period is not over".into());
    }
    if !crate::commission::is_party(st, about, me, respondent)? {
        return Err("only a party to the interaction can claim bad_faith".into());
    }
    open(st, KIND_BAD_FAITH, about, [me, respondent], 1, 0, B256::ZERO)
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::caseOf(x) => {
            let id = x.caseId;
            let k = st.get_u64(c(id, "k"))?;
            let mut jurors = Vec::new();
            let mut votes = Vec::new();
            for i in 0..k {
                jurors.extend_from_slice(st.get_addr(ci(id, "juror", i))?.as_slice());
                votes.push(st.get_u64(ci(id, "vote", i))? as u8);
            }
            I::caseOfCall::abi_encode_returns(&I::caseOfReturn {
                kind: st.get_u64(c(id, "kind"))? as u8,
                level: st.get_u64(c(id, "level"))? as u8,
                status: st.get_u64(c(id, "status"))? as u8,
                subject: st.get_b256(c(id, "subject"))?,
                jurors: jurors.into(),
                votes: votes.into(),
                deadline: st.get_u64(c(id, "deadline"))?,
                outcome: st.get_u64(c(id, "outcome"))? as u8,
                appeal: st.get_u64(c(id, "appeal"))?,
                finalOutcome: st.get_u64(c(id, "final"))? as u8,
            })
        }
        Call::goodStanding(x) => {
            I::goodStandingCall::abi_encode_returns(&good_standing(st, x.account)?)
        }
        Call::conflictOf(x) => I::conflictOfCall::abi_encode_returns(&conflict(st, x.a, x.b)?),
        Call::incidentsOf(x) => {
            let n = st.get_u64(slot("inc.n", &[x.account.as_slice()]))?;
            let mut out = Vec::new();
            for i in 0..n {
                let g = |f: &[u8]| slot("inc", &[x.account.as_slice(), &i.to_be_bytes(), f]);
                out.push(st.get_u64(g(b"kind"))? as u8);
                out.extend_from_slice(&st.get_u64(g(b"epoch"))?.to_be_bytes());
                out.extend_from_slice(&st.get_u64(g(b"case"))?.to_be_bytes());
            }
            I::incidentsOfCall::abi_encode_returns(&out.into())
        }
        Call::checksOf(x) => {
            let (n, r) = checks(st, x.account)?;
            I::checksOfCall::abi_encode_returns(&I::checksOfReturn {
                answered: n as u8,
                right: r as u8,
            })
        }
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    let now = block(st)?;
    Ok(Some(match call {
        Call::attest(x) => {
            let id = x.caseId;
            if st.get_u64(c(id, "status"))? != STATUS_OPEN {
                return Err("the case is not open".into());
            }
            if now > st.get_u64(c(id, "deadline"))? {
                return Err("the deadline has passed".into());
            }
            let i = juror_index(st, id, me)?.ok_or("you are not a juror of this case")?;
            let kind = st.get_u64(c(id, "kind"))?;
            if x.option == 0 || x.option > options(kind) {
                return Err(format!("options are 1 to {}", options(kind)));
            }
            if st.get_u64(ci(id, "vote", i))? != 0 {
                return Err("already attested".into());
            }
            let level = st.get_u64(c(id, "level"))?;
            let b = bond(st, level)?;
            crate::spend(st, me, b)?;
            st.set_u64(ci(id, "vote", i), x.option as u64)?;
            G_WRITE * 2
        }
        Call::recuse(x) => {
            // Info: (20261219 - Luphia) A drawn juror that must stay out (its owner forbids contributing, or it has a
            // Info: (20261219 - Luphia) private stake with a party) steps aside before voting: no bond, no penalty, and a
            // Info: (20261219 - Luphia) replacement is drawn with a full period (CHAIN.md §4.10, v0.43).
            let id = x.caseId;
            if st.get_u64(c(id, "status"))? != STATUS_OPEN {
                return Err("the case is not open".into());
            }
            let deadline = st.get_u64(c(id, "deadline"))?;
            if now > deadline {
                return Err("the deadline has passed".into());
            }
            let i = juror_index(st, id, me)?.ok_or("you are not a juror of this case")?;
            if st.get_u64(ci(id, "vote", i))? != 0 {
                return Err("already attested".into());
            }
            let k = st.get_u64(c(id, "k"))?;
            let mut seated = Vec::new();
            for j in (0..k).filter(|j| *j != i) {
                seated.push(st.get_addr(ci(id, "juror", j))?);
            }
            let n = st.get_u64(c(id, "recused.n"))?;
            let parent = st.get_u64(c(id, "parent"))?;
            let mut exclude = lower_jurors(st, parent)?;
            for j in 0..n {
                exclude.push(st.get_addr(ci(id, "recused", j))?);
            }
            exclude.push(me);
            let parties = [st.get_addr(c(id, "a"))?, st.get_addr(c(id, "b"))?];
            let kind = st.get_u64(c(id, "kind"))? as u8;
            let level = st.get_u64(c(id, "level"))? as u8;
            let subject = st.get_b256(c(id, "subject"))?;
            let pick = draw(st, kind, subject, id, &parties, level, 1, &exclude, &seated, n + 1)?;
            let Some(&juror) = pick.first() else {
                return Err("no other eligible juror: attest or let the deadline pass".into());
            };
            st.set_addr(ci(id, "juror", i), juror)?;
            st.set_addr(ci(id, "recused", n), me)?;
            st.set_u64(c(id, "recused.n"), n + 1)?;
            let full = now + param_u64(st, "jury.deadline")?;
            st.set_u64(c(id, "deadline"), deadline.max(full))?;
            log(st, &I::JurorReplaced { caseId: id, recused: me, juror });
            G_WRITE * 6
        }
        Call::finalizeCase(x) => {
            let id = x.caseId;
            if st.get_u64(c(id, "status"))? != STATUS_OPEN {
                return Err("the case is not open".into());
            }
            let k = st.get_u64(c(id, "k"))?;
            if k == 0 {
                return Err("the platform rules this case (rule)".into());
            }
            let mut all = true;
            for i in 0..k {
                all &= st.get_u64(ci(id, "vote", i))? != 0;
            }
            if !all && now <= st.get_u64(c(id, "deadline"))? {
                return Err("waiting for attests until the deadline".into());
            }
            let outcome = decide(st, id)?;
            st.set_u64(c(id, "outcome"), outcome as u64)?;
            st.set_u64(c(id, "status"), STATUS_DECIDED)?;
            st.set_u64(c(id, "decided"), now)?;
            // Info: (20261219 - Luphia) Check case: score the jurors against the committed answer, once revealed.
            let kind = st.get_u64(c(id, "kind"))? as u8;
            let level = st.get_u64(c(id, "level"))?;
            log(st, &I::CaseDecided { caseId: id, outcome });
            // Info: (20261219 - Luphia) Automatic escalation of a flag or bad_faith finding at level 1.
            let auto = level == 1
                && ((kind == KIND_AUDIT && outcome == FLAG)
                    || (kind == KIND_BAD_FAITH && outcome == BAD_FAITH));
            if auto && st.get_b256(c(id, "answer"))?.is_zero() {
                escalate(st, id)?;
            }
            G_WRITE * (k + 2)
        }
        Call::appeal(x) => {
            let id = x.caseId;
            if st.get_u64(c(id, "status"))? != STATUS_DECIDED || st.get_u64(c(id, "appeal"))? != 0 {
                return Err("only a decided case without appeal can be appealed".into());
            }
            let a = st.get_addr(c(id, "a"))?;
            let b = st.get_addr(c(id, "b"))?;
            if me != a && me != b {
                return Err("only a party appeals".into());
            }
            if now > st.get_u64(c(id, "decided"))? + param_u64(st, "jury.deadline")? {
                return Err("the appeal period is over".into());
            }
            // Info: (20261219 - Luphia) The appellant's bond: returned if the result changes, burnt if it stands.
            let level = st.get_u64(c(id, "level"))?;
            let fee = bond(st, level + 1)?;
            crate::spend(st, me, fee)?;
            st.set_addr(c(id, "appellant"), me)?;
            st.set(c(id, "appealBond"), fee)?;
            escalate(st, id)?;
            G_WRITE * 10
        }
        Call::closeCase(x) => {
            let id = x.caseId;
            if !st.get_b256(c(id, "answer"))?.is_zero() {
                return Err("a check case closes with revealCheck".into());
            }
            let last = top(st, id)?;
            if last != id {
                return Err(format!("close the top of the chain, case {last}"));
            }
            if st.get_u64(c(id, "status"))? != STATUS_DECIDED {
                return Err("the case is not decided".into());
            }
            if now <= st.get_u64(c(id, "decided"))? + param_u64(st, "jury.deadline")? {
                return Err("the appeal period is not over".into());
            }
            let outcome = st.get_u64(c(id, "outcome"))? as u8;
            let root = close(st, id, outcome)?;
            effects(st, root, outcome)?;
            G_WRITE * 12
        }
        Call::rule(x) => {
            if me != platform(st)? {
                return Err("only the platform rules".into());
            }
            let id = x.caseId;
            if st.get_u64(c(id, "level"))? != 3 || st.get_u64(c(id, "status"))? != STATUS_OPEN {
                return Err("the platform rules open level-3 cases".into());
            }
            let kind = st.get_u64(c(id, "kind"))?;
            if x.option > options(kind) {
                return Err("no such option".into());
            }
            st.set_u64(c(id, "outcome"), x.option as u64)?;
            st.set_u64(c(id, "status"), STATUS_DECIDED)?;
            let root = close(st, id, x.option)?;
            effects(st, root, x.option)?;
            G_WRITE * 12
        }
        Call::openCheck(x) => {
            if me != platform(st)? {
                return Err("only the platform opens check cases".into());
            }
            if x.answer.is_zero() {
                return Err("commit the answer: keccak256(option ‖ salt)".into());
            }
            open(st, x.kind, x.subject, [Address::ZERO, Address::ZERO], 1, 0, x.answer)?;
            G_WRITE * 10
        }
        Call::revealCheck(x) => {
            let id = x.caseId;
            if me != platform(st)? {
                return Err("only the platform reveals".into());
            }
            if st.get_u64(c(id, "status"))? != STATUS_DECIDED {
                return Err("finalize the check case first".into());
            }
            let mut pre = Vec::with_capacity(33);
            pre.push(x.option);
            pre.extend_from_slice(x.salt.as_slice());
            if keccak256(&pre) != st.get_b256(c(id, "answer"))? {
                return Err("the answer does not match its commitment".into());
            }
            let k = st.get_u64(c(id, "k"))?;
            let b = bond(st, 1)?;
            for i in 0..k {
                let a = st.get_addr(ci(id, "juror", i))?;
                let v = st.get_u64(ci(id, "vote", i))? as u8;
                if v != 0 {
                    record_check(st, a, v == x.option)?;
                    st.state().transfer(crate::PROTOCOL, Some(a), b)?;
                }
            }
            st.set_u64(c(id, "status"), STATUS_CLOSED)?;
            st.set_u64(c(id, "final"), x.option as u64)?;
            log(st, &I::CaseClosed { caseId: id, outcome: x.option });
            G_WRITE * (k + 2)
        }
        Call::ask(x) => {
            if x.respondent == me || x.respondent.is_zero() {
                return Err("ask someone else".into());
            }
            let e = crate::epoch(st)?;
            st.set_u64(
                slot("ask", &[me.as_slice(), x.respondent.as_slice(), x.about.as_slice()]),
                e + 1,
            )?;
            log(st, &I::Asked { asker: me, respondent: x.respondent, about: x.about });
            G_WRITE
        }
        Call::claimBadFaith(x) => {
            bad_faith(st, me, x.respondent, x.about)?;
            G_WRITE * 10
        }
        Call::report(x) => {
            // Info: (20261219 - Luphia) Generic reports (Hive, Vinculum hiding, file takedown): a k = 3 case on a subject.
            if !good_standing(st, me)? && st.acct_u64(me, Field::Kind)? == KIND_DRONE as u64 {
                return Err("only drones in good standing report".into());
            }
            open(st, KIND_REPORT, x.subject, [me, x.accused], 1, 0, B256::ZERO)?;
            G_WRITE * 10
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Default jury parameters (CHAIN.md §5.3).
pub(crate) fn default_param(name: &str) -> Option<U256> {
    Some(match name {
        // Info: (20261219 - Luphia) 3 days of 6-second slots
        "jury.deadline" => U256::from(43_200),
        "ask.answer_days" => U256::from(3),
        _ => return None,
    })
}

/// Info: (20261219 - Luphia) Opens a k = 3 audit of a sampled unit (economy).
pub(crate) fn open_audit(st: &mut Store<'_>, account: Address, unit: B256) -> Result<u64, String> {
    open(st, KIND_AUDIT, unit, [account, Address::ZERO], 1, 0, B256::ZERO)
}

/// Info: (20261219 - Luphia) Opens a fraud report against Locutus `op` (other Locutus judge it).
pub(crate) fn open_fraud(
    st: &mut Store<'_>,
    subject: B256,
    reporter: Address,
    op: Address,
) -> Result<u64, String> {
    open(st, KIND_LOCUTUS, subject, [reporter, op], 1, 0, B256::ZERO)
}

/// Info: (20261219 - Luphia) Opens a k = 3 commission dispute (work-record jurors).
pub(crate) fn open_commission(
    st: &mut Store<'_>,
    subject: B256,
    client: Address,
    provider: Address,
) -> Result<u64, String> {
    open(st, KIND_COMMISSION, subject, [client, provider], 1, 0, B256::ZERO)
}

/// Info: (20261219 - Luphia) (closed, final outcome) of the chain rooted at `case`.
pub(crate) fn final_outcome(st: &mut Store<'_>, case: u64) -> Result<(bool, u8), String> {
    Ok((st.get_u64(c(case, "status"))? == STATUS_CLOSED, st.get_u64(c(case, "final"))? as u8))
}

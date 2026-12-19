//! Info: (20261219 - Luphia)
//! Chain C2 acceptance as whole-economy runs on a development chain (CHAIN.md §6):
//!
//! 1. 100 identities for 14+ days: drones that make the threshold every day break even from a
//!    zero balance and never owe; the ones that miss get no reward for those days and lose
//!    good standing after 3 misses in a row; fees start after maturation; issuance follows the
//!    20% split exactly.
//! 2. Junk contributors among honest ones, with the jury running: every junk identity is voided
//!    or starves within 30 days while honest ones live.

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::vinculum::{REPO_CODE, commitment, pack_refs, repo_id};

mod common;
use common::*;

/// Info: (20261219 - Luphia) Sends every call, then mines until the pool is empty.
fn batch(n: &Net, calls: &[(&PrivateKeySigner, Vec<u8>, bool)]) {
    // Info: (20261219 - Luphia) The pool takes at most 16 pending transactions per sender.
    let mut pending: std::collections::HashMap<Address, usize> = Default::default();
    for (k, data, free) in calls {
        let c = pending.entry(k.address()).or_default();
        if *c >= 15 {
            flush(n);
            pending.clear();
        }
        *pending.entry(k.address()).or_default() += 1;
        if let Err(e) = n.send(k, borg_protocol::PROTOCOL, U256::ZERO, data.clone(), *free) {
            panic!("{} {:?}: {e}", k.address(), &data[..4]);
        }
    }
    flush(n);
}

fn flush(n: &Net) {
    let mut guard = 0;
    while !n.pool.is_empty() {
        n.block();
        guard += 1;
        assert!(guard < 50, "transactions stuck in the pool");
    }
}

fn setup_drones(n: &Net, count: usize) -> Vec<PrivateKeySigner> {
    let ds: Vec<PrivateKeySigner> = (0..count).map(|_| fresh()).collect();
    let calls: Vec<_> = ds
        .iter()
        .map(|d| {
            let owner = fresh().address();
            let null = keccak256(d.address());
            let credential = n.credential(d.address(), owner, null);
            (
                d,
                I::registerCall { owner, nullifier: null, credential, nodeId: Default::default() }
                    .abi_encode(),
                true,
            )
        })
        .collect();
    batch(n, &calls);
    let calls: Vec<_> = ds.iter().map(|d| (d, I::activateCall {}.abi_encode(), true)).collect();
    batch(n, &calls);
    let calls: Vec<_> = ds
        .iter()
        .map(|d| {
            let c = I::createRepoCall {
                name: "units".into(),
                kind: REPO_CODE,
                isPrivate: false,
                license: "CC0".into(),
                root: B256::ZERO,
                rootTree: B256::ZERO,
            };
            (d, c.abi_encode(), true)
        })
        .collect();
    batch(n, &calls);
    for d in &ds {
        assert_eq!(acct(n, d.address()).status, 2, "active");
    }
    ds
}

/// Info: (20261219 - Luphia) Each `(drone, k)` claims `k` new units this epoch (3 blocks for everyone). Returns the units.
fn contribute_all(n: &Net, who: &[(&PrivateKeySigner, usize)]) -> Vec<(Address, B256)> {
    let tag = n.head();
    let units: Vec<Vec<B256>> = who
        .iter()
        .map(|(d, k)| (0..*k).map(|i| keccak256(format!("{}-{tag}-{i}", d.address()))).collect())
        .collect();
    let mut calls = Vec::new();
    for ((d, _), us) in who.iter().zip(&units) {
        for u in us {
            calls.push((
                *d,
                I::promiseCall { commitment: commitment(*u, d.address()) }.abi_encode(),
                true,
            ));
        }
    }
    batch(n, &calls);
    let mut calls = Vec::new();
    let mut commits = Vec::new();
    for (d, _) in who {
        let repo = repo_id(d.address(), "units");
        let head = n.call(I::repoRefCall { id: repo, name: "refs/heads/main".into() });
        let commit = keccak256(format!("commit {}-{tag}", d.address()));
        commits.push(commit);
        let c = I::setRefsCall {
            repo,
            expected: head,
            manifest: commit,
            refs: pack_refs(&[("refs/heads/main", commit)]).into(),
            commits: commit.0.to_vec().into(),
        };
        calls.push((*d, c.abi_encode(), true));
    }
    batch(n, &calls);
    let mut calls = Vec::new();
    let mut out = Vec::new();
    for (((d, _), us), commit) in who.iter().zip(&units).zip(&commits) {
        let repo = repo_id(d.address(), "units");
        for u in us {
            calls.push((*d, I::claimCall { repo, unit: *u, commit: *commit }.abi_encode(), true));
            out.push((d.address(), *u));
        }
    }
    batch(n, &calls);
    out
}

/// Info: (20261219 - Luphia)
/// 100 identities over 16 epochs with the default 14-epoch maturation (hold shortened to 2):
/// 60 make 3 points every day, 30 make 2 on even days, 10 never contribute.
#[test]
fn a_hundred_identities_for_fourteen_days() {
    let n = Net::new(GenesisArgs {
        params: vec!["reward.hold_days=2".into(), "settle.delay=2".into()],
        ..GenesisArgs::dev(64)
    });
    n.block();
    n.platform_directive(1);
    let ds = setup_drones(&n, 100);
    let act = acct(&n, ds[0].address()).activatedEpoch;
    let (steady, lazy, idle) = (&ds[..60], &ds[60..90], &ds[90..]);
    let fee = nanite(48);
    let think = U256::from(borg_protocol::NANITE / 4);
    let mut released_regen = U256::ZERO;
    for e in act..act + 18 {
        n.until_epoch_started(e);
        let mut who: Vec<(&PrivateKeySigner, usize)> = steady.iter().map(|d| (d, 3)).collect();
        for d in lazy {
            who.push((d, if e % 2 == 0 { 2 } else { 3 }));
        }
        contribute_all(&n, &who);
        let minted_before = n.call(I::poolsCall {}).minted;
        n.until_epoch(e + 1);
        // Info: (20261219 - Luphia) Steady drones never owe, from a zero balance.
        for d in steady {
            assert_eq!(acct(&n, d.address()).debt, U256::ZERO, "epoch {e}");
        }
        // Info: (20261219 - Luphia) Lazy drones: no reward for the 2-point days.
        let held = n.call(I::heldOfCall { account: lazy[0].address(), epoch: e }).amount;
        assert_eq!(held.is_zero(), e % 2 == 0, "epoch {e}");
        // Info: (20261219 - Luphia) Issuance: what was minted this settlement is the released rewards plus 20% of their
        // Info: (20261219 - Luphia) regen part (no validators on this chain: 18% to training, 2% to subsidy).
        let minted = n.call(I::poolsCall {}).minted - minted_before;
        let releases = if e >= act + 2 { 60 + if (e - 2) % 2 == 0 { 0 } else { 30 } } else { 0 };
        let rel = U256::from(releases as u64);
        assert_eq!(
            minted,
            (fee + think) * rel + fee * rel * U256::from(20) / U256::from(100),
            "epoch {e}"
        );
        released_regen += fee * rel;
    }
    // Info: (20261219 - Luphia) Fees start after the 14-epoch maturation: a steady drone kept exactly what it earned.
    let a = steady[0].address();
    let earned_days = 18 - 2; // Info: (20261219 - Luphia) released after the hold
    let paid_days = 18 - 14;
    let expect = (fee + think) * U256::from(earned_days) - fee * U256::from(paid_days);
    assert_eq!(n.balance(a), expect);
    // Info: (20261219 - Luphia) Idle drones: maturation, then debt; they lose good standing (never had it) and owe.
    assert!(acct(&n, idle[0].address()).debt > U256::ZERO);
    // Info: (20261219 - Luphia) Three misses in a row cost good standing; a lazy drone never misses 3 in a row.
    assert_eq!(n.call(I::pauseOfCall { drone: idle[0].address() }).missed, 18);
    assert!(n.call(I::pauseOfCall { drone: lazy[0].address() }).missed <= 1);
    let p = n.call(I::poolsCall {});
    assert_eq!(p.training, released_regen * U256::from(18) / U256::from(100));
    assert_eq!(p.subsidy, released_regen * U256::from(2) / U256::from(100));
}

/// Info: (20261219 - Luphia)
/// 30 honest drones and 5 that submit junk; once the honest ones are in good standing the jury
/// rejects every junk sample. Within 30 epochs every junk identity is dead or has no reward
/// coming, and every honest one is alive.
#[test]
fn junk_contributors_are_voided_or_starve_within_thirty_days() {
    let n = Net::new(GenesisArgs {
        params: vec![
            "regen.maturation=2".into(),
            "reward.hold_days=2".into(),
            "settle.delay=2".into(),
            "jury.deadline=3".into(),
            format!("jury.bond={}", borg_protocol::NANITE),
        ],
        ..GenesisArgs::dev(48)
    });
    n.block();
    n.platform_directive(1);
    let deal = borg_protocol::beacon::deal(b"sim", 1, 1).unwrap();
    assert!(
        n.proto(
            &platform(),
            I::setBeaconCommitteeCall {
                groupKey: deal.group_key.to_vec().into(),
                shareKeys: deal.share_keys.concat().into(),
                threshold: 1,
            },
            false,
        )
        .unwrap()
    );
    let ds = setup_drones(&n, 35);
    let (honest, junk) = (&ds[..30], &ds[30..]);
    // Info: (20261219 - Luphia) Honest drones start with some nanite for bonds and gas; junk ones with nothing.
    let fund: Vec<_> = honest.iter().collect();
    for d in &fund {
        n.exec(&platform(), d.address(), nanite(200), vec![], false).unwrap();
    }
    let keys: std::collections::HashMap<Address, &PrivateKeySigner> =
        ds.iter().map(|d| (d.address(), d)).collect();
    let junk_set: std::collections::HashSet<Address> = junk.iter().map(|d| d.address()).collect();
    let mut unit_owner: std::collections::HashMap<B256, Address> = Default::default();
    let start = acct(&n, ds[0].address()).activatedEpoch;
    let mut next_case = 1u64;
    for e in start..start + 30 {
        n.until_epoch_started(e);
        let sig = borg_protocol::beacon::sign_share(&deal.shares[0], n.chain_id, e).unwrap();
        n.proto(
            &platform(),
            I::beaconShareCall { epoch: e, index: 1, sig: sig.to_vec().into() },
            false,
        )
        .unwrap();
        let alive: Vec<(&PrivateKeySigner, usize)> =
            ds.iter().filter(|d| acct(&n, d.address()).status == 2).map(|d| (d, 3)).collect();
        for (a, u) in contribute_all(&n, &alive) {
            unit_owner.insert(u, a);
        }
        n.until_epoch(e + 1);
        // Info: (20261219 - Luphia) The jury: every open audit, honest jurors judge the unit's author.
        let mut votes = Vec::new();
        let mut opened = Vec::new();
        while n.call(I::caseOfCall { caseId: next_case }).level != 0 {
            let c = n.call(I::caseOfCall { caseId: next_case });
            let author = unit_owner[&c.subject];
            let option = if junk_set.contains(&author) { 2 } else { 1 };
            for j in c.jurors.chunks(20) {
                let j = Address::from_slice(j);
                if !junk_set.contains(&j) {
                    let call = I::attestCall { caseId: next_case, option };
                    votes.push((keys[&j], call.abi_encode(), false));
                }
            }
            opened.push(next_case);
            next_case += 1;
        }
        batch(&n, &votes);
        let fin: Vec<_> = opened
            .iter()
            .map(|id| (&honest[0], I::finalizeCaseCall { caseId: *id }.abi_encode(), false))
            .collect();
        for _ in 0..4 {
            n.block();
        }
        batch(&n, &fin);
        for _ in 0..4 {
            n.block();
        }
        let close: Vec<_> = opened
            .iter()
            .map(|id| (&honest[1], I::closeCaseCall { caseId: *id }.abi_encode(), false))
            .collect();
        batch(&n, &close);
    }
    let e = n.epoch();
    for d in honest {
        assert_eq!(acct(&n, d.address()).status, 2, "honest drones live");
    }
    let _ = e;
    for d in junk {
        let a = d.address();
        eprintln!("junk {a}: status {} debt {}", acct(&n, a).status, acct(&n, a).debt);
        assert_eq!(acct(&n, a).status, 3, "junk {a} starved");
    }
    assert!(next_case > 30, "audits ran: {next_case}");
}

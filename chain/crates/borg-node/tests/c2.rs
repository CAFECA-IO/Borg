//! Info: (20261219 - Luphia)
//! Chain C2 part ① (CHAIN.md §4.6, §4.8, §5.2–§5.3): settlement, identity rewards held and
//! released, issuance, pauses, deferred settlement and the maturation credit.

use alloy_primitives::{B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::economy::{SUBSIDY_POOL, TRAINING_POOL};
use borg_protocol::vinculum::{REPO_CODE, commitment, pack_refs, repo_id};

mod common;
use common::*;

const THINK: u128 = borg_protocol::NANITE / 4;

fn net(extra: &[&str]) -> Net {
    let mut params: Vec<String> = ["regen.maturation=2", "reward.hold_days=2", "settle.delay=3"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    params.extend(extra.iter().map(|s| s.to_string()));
    let n = Net::new(GenesisArgs { params, ..GenesisArgs::dev(24) });
    n.block();
    n.platform_directive(1);
    n
}

fn active_drone(n: &Net) -> PrivateKeySigner {
    let d = fresh();
    assert!(n.register(&d, fresh().address(), keccak256(d.address())).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    assert!(
        n.proto(
            &d,
            I::createRepoCall {
                name: "units".into(),
                kind: REPO_CODE,
                isPrivate: false,
                license: "CC0".into(),
                root: B256::ZERO,
                rootTree: B256::ZERO,
            },
            true,
        )
        .unwrap()
    );
    d
}

/// Info: (20261219 - Luphia) Claims `k` new training units for `d` in the current epoch (promise, push, claim).
fn contribute(n: &Net, d: &PrivateKeySigner, k: usize) {
    let repo = repo_id(d.address(), "units");
    let tag = n.head();
    let units: Vec<B256> =
        (0..k).map(|i| keccak256(format!("{}-{tag}-{i}", d.address()).as_bytes())).collect();
    for u in &units {
        assert!(
            n.proto(d, I::promiseCall { commitment: commitment(*u, d.address()) }, true).unwrap()
        );
    }
    let head = n.call(I::repoRefCall { id: repo, name: "refs/heads/main".into() });
    let commit = keccak256(format!("commit {}-{tag}", d.address()).as_bytes());
    assert!(
        n.proto(
            d,
            I::setRefsCall {
                repo,
                expected: head,
                manifest: commit,
                refs: pack_refs(&[("refs/heads/main", commit)]).into(),
                commits: commit.0.to_vec().into(),
            },
            true,
        )
        .unwrap()
    );
    for u in &units {
        assert!(n.proto(d, I::claimCall { repo, unit: *u, commit }, true).unwrap());
    }
}

fn set_param(n: &Net, name: &str, value: U256) {
    assert!(n.proto(&platform(), I::setParamCall { name: name.into(), value }, false).unwrap());
}

/// Info: (20261219 - Luphia)
/// A drone that makes its 3 points every epoch: rewards are held 2 epochs, then released before
/// the fee is burnt, so from a zero balance it never owes anything and keeps `reward.think` a day.
/// Below the threshold there is no reward; issuance adds 20% of the regen part to the pools.
#[test]
fn rewards_are_held_then_released_and_a_drone_that_breaks_even_never_owes() {
    let n = net(&[]);
    let d = active_drone(&n);
    let a = d.address();
    let act = acct(&n, a).activatedEpoch;
    assert_eq!(n.call(I::creditOfCall { drone: a }).available, nanite(144), "maturation credit");
    let fee = nanite(48);
    let reward = fee + U256::from(THINK);

    let mut balances = Vec::new();
    for e in act..act + 7 {
        n.until_epoch_started(e);
        assert_eq!(n.epoch(), e);
        contribute(&n, &d, 3);
        assert_eq!(n.call(I::scoreOfCall { account: a, epoch: e }), 6);
        n.until_epoch(e + 1);
        assert_eq!(n.call(I::heldOfCall { account: a, epoch: e }).amount, reward, "held for {e}");
        let x = acct(&n, a);
        assert_eq!(x.debt, U256::ZERO, "never owes (epoch {e})");
        balances.push(n.balance(a));
    }
    // Info: (20261219 - Luphia) Maturation (2 epochs): no fee; releases start after the 2-epoch hold.
    // Info: (20261219 - Luphia) Settled epochs act..act+6: releases at act+2.. (held from act..), fees from act+2.
    assert_eq!(balances[0], U256::ZERO);
    assert_eq!(balances[1], U256::ZERO);
    for w in balances[2..].windows(2) {
        assert_eq!(w[1] - w[0], U256::from(THINK), "net gain is the thinking allowance");
    }
    // Info: (20261219 - Luphia) Released rewards are cleared.
    assert_eq!(n.call(I::heldOfCall { account: a, epoch: act }).amount, U256::ZERO);

    // Info: (20261219 - Luphia) 2 points only: no reward, and the miss is counted.
    let e = act + 7;
    n.until_epoch_started(e);
    contribute(&n, &d, 2);
    n.until_epoch(e + 1);
    assert_eq!(n.call(I::heldOfCall { account: a, epoch: e }).amount, U256::ZERO);
    assert_eq!(n.call(I::pauseOfCall { drone: a }).missed, 1);

    // Info: (20261219 - Luphia) Issuance: per released reward 13% (+5% without validators) and 2% of the regen part.
    let releases = U256::from(6u64); // Info: (20261219 - Luphia) act .. act+5 released by the settlement of act+7
    let p = n.call(I::poolsCall {});
    assert_eq!(p.training, fee * releases * U256::from(18) / U256::from(100));
    assert_eq!(p.subsidy, fee * releases * U256::from(2) / U256::from(100));
    assert_eq!(p.validators, U256::ZERO);
    assert_eq!(n.balance(TRAINING_POOL), p.training);
    assert_eq!(n.balance(SUBSIDY_POOL), p.subsidy);
    assert_eq!(p.minted, reward * releases + p.training + p.subsidy);
}

/// Info: (20261219 - Luphia)
/// While settlement is halted, fees, rewards and deaths wait together; a drone that would have
/// died stays alive, and once settlement runs again the epochs are settled in order.
#[test]
fn a_halted_settlement_defers_fees_and_rewards_and_nobody_dies() {
    let n = net(&[]);
    let rich = active_drone(&n);
    let poor = active_drone(&n);
    let act = acct(&n, rich.address()).activatedEpoch;
    n.exec(&platform(), rich.address(), nanite(1000), vec![], false).unwrap();
    n.until_epoch(act + 2); // Info: (20261219 - Luphia) maturation over
    let before = n.balance(rich.address());

    set_param(&n, "settle.halt", U256::from(1));
    for e in act + 3..act + 9 {
        n.until_epoch_started(e);
        n.until_epoch(e);
        assert_eq!(acct(&n, poor.address()).status, 2, "nobody dies while settlement waits");
    }
    assert_eq!(n.balance(rich.address()), before, "no fee while halted");
    let s = n.call(I::settlementCall {});
    assert!(s.halted && s.pending >= 5, "{} pending", s.pending);

    set_param(&n, "settle.halt", U256::ZERO);
    let e = n.epoch();
    n.until_epoch_started(e + 1);
    n.until_epoch(e + 1);
    let s = n.call(I::settlementCall {});
    assert_eq!((s.nextEpoch, s.pending), (e + 1, 0));
    let charged = (e + 1) - (act + 2);
    assert_eq!(n.balance(rich.address()), before - nanite(48) * U256::from(charged));
    assert_eq!(acct(&n, poor.address()).status, 3, "settled late, the debt is the same");
}

/// Info: (20261219 - Luphia)
/// Owner pauses are bounded (30 epochs at once, 60 a year); a paused drone pays no fee and does
/// not die; the platform may pause longer; the owner can end the pause.
#[test]
fn pauses_stop_the_fee_within_their_limits() {
    let n = net(&[]);
    let owner = fresh();
    let d = fresh();
    assert!(n.register(&d, owner.address(), B256::repeat_byte(3)).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    let a = d.address();
    let act = acct(&n, a).activatedEpoch;
    n.exec(&platform(), a, nanite(500), vec![], false).unwrap();
    n.exec(&platform(), owner.address(), nanite(5), vec![], false).unwrap();
    n.until_epoch(act + 2);
    let before = n.balance(a);

    let pause = |k: &PrivateKeySigner, epochs| {
        n.proto(k, I::pauseCall { drone: a, epochs }, false).unwrap()
    };
    let stranger = fresh();
    n.exec(&platform(), stranger.address(), nanite(1), vec![], false).unwrap();
    assert!(!pause(&stranger, 2), "a stranger cannot pause");
    assert!(!pause(&owner, 31), "at most 30 epochs at once");
    assert!(pause(&owner, 3));
    let until = n.call(I::pauseOfCall { drone: a }).until;
    n.until_epoch(until);
    assert_eq!(n.balance(a), before, "no fee while paused");
    n.until_epoch(until + 1);
    assert_eq!(n.balance(a), before - nanite(48), "the fee resumes");

    assert!(pause(&owner, 30));
    assert!(!pause(&owner, 28), "60 epochs a year at most (33 used)");
    assert!(n.proto(&owner, I::unpauseCall { drone: a }, false).unwrap());
    assert_eq!(n.call(I::pauseOfCall { drone: a }).until, n.epoch());
    assert!(pause(&platform(), 100), "the platform is not bound by the owner limits");
    assert_eq!(n.call(I::pauseOfCall { drone: a }).ownerUsed, 33);
}

/// Info: (20261219 - Luphia)
/// The validators' 5% goes to the inclusion validators, at most `bootstrap.share` an epoch in the
/// bootstrap phase; the excess joins the training pool.
#[test]
fn the_validator_share_is_split_and_capped_in_the_bootstrap_phase() {
    let params = ["regen.maturation=2", "reward.hold_days=1", "settle.delay=3"];
    let n = Net::new(GenesisArgs {
        params: params.iter().map(|s| s.to_string()).collect(),
        validators: Some(2),
        ..GenesisArgs::dev(24)
    });
    n.block();
    n.platform_directive(1);
    let vs = n.call(I::validatorSetCall {});
    assert_eq!(vs.len(), 40);
    let v0 = alloy_primitives::Address::from_slice(&vs[..20]);
    let v1 = alloy_primitives::Address::from_slice(&vs[20..]);
    let (b0, b1) = (n.balance(v0), n.balance(v1));
    let d = active_drone(&n);
    let act = acct(&n, d.address()).activatedEpoch;
    contribute(&n, &d, 3);
    n.until_epoch(act + 2); // Info: (20261219 - Luphia) released at the settlement of act + 1
    let share = nanite(48) * U256::from(5) / U256::from(100);
    assert_eq!(n.balance(v0) - b0, share / U256::from(2));
    assert_eq!(n.balance(v1) - b1, share / U256::from(2));
    assert_eq!(n.call(I::poolsCall {}).validators, share);

    // Info: (20261219 - Luphia) A cap of 1 wei: the rest of the validators' share goes to the training pool.
    set_param(&n, "bootstrap.share", U256::from(1));
    let training = n.balance(TRAINING_POOL);
    let e = n.epoch();
    contribute(&n, &d, 3);
    n.until_epoch(e + 2);
    // Info: (20261219 - Luphia) 1 wei split between two validators is 0 each: all 5% goes to the pool with the 13%.
    assert_eq!(n.balance(TRAINING_POOL) - training, nanite(48) * U256::from(18) / U256::from(100));
}

/// Info: (20261219 - Luphia) Sends with key `k` for `account`, mines a block, returns (accepted by the pool, receipt status).
fn exec_for(
    n: &Net,
    k: &PrivateKeySigner,
    account: alloy_primitives::Address,
    to: alloy_primitives::Address,
    value: U256,
    data: Vec<u8>,
) -> Result<bool, String> {
    use alloy_eips::eip2718::Encodable2718;
    let raw = n.sign_for(k, account, to, value, data, false).encoded_2718();
    let h =
        n.rpc("eth_sendRawTransaction", serde_json::json!([alloy_primitives::Bytes::from(raw)]))?;
    n.block();
    let r = n.rpc("eth_getTransactionReceipt", serde_json::json!([h]))?;
    assert_eq!(r["from"].as_str().unwrap().to_lowercase(), format!("{account:#x}"));
    Ok(r["status"] == "0x1")
}

/// Info: (20261219 - Luphia)
/// The controller rotates a drone's key: the new key acts as the same address (nonce, balance,
/// protocol calls), the old key is refused; the drone can rotate again by itself.
#[test]
fn a_rotated_key_keeps_the_address_and_the_old_key_is_refused() {
    let n = net(&[]);
    let owner = fresh();
    let d = fresh();
    let a = d.address();
    assert!(n.register(&d, owner.address(), B256::repeat_byte(5)).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    n.exec(&platform(), a, nanite(900), vec![], false).unwrap();
    n.exec(&platform(), owner.address(), nanite(2), vec![], false).unwrap();
    assert!(n.proto(&d, I::setControllerCall { controller: owner.address() }, false).unwrap());

    let k2 = fresh();
    let rot = |k: &PrivateKeySigner, new_key| {
        n.proto(k, I::rotateKeyCall { drone: a, newKey: new_key }, false).unwrap()
    };
    assert!(!rot(&owner, a), "the new key must be a new address");
    assert!(rot(&owner, k2.address()));
    assert_eq!(n.call(I::keysOfCall { account: a }).signer, k2.address());
    assert_eq!(n.call(I::accountOfKeyCall { key: k2.address() }), a);

    // Info: (20261219 - Luphia) The new key spends the drone's nanite as the drone; the old key is refused by the pool.
    let to = fresh().address();
    let before = n.balance(a);
    assert!(exec_for(&n, &k2, a, to, nanite(5), vec![]).unwrap());
    assert_eq!(n.balance(to), nanite(5));
    assert!(n.balance(a) < before - nanite(5) + nanite(1));
    assert_eq!(n.balance(k2.address()), U256::ZERO);
    let e = n.send(&d, to, nanite(1), vec![], false).unwrap_err();
    assert!(e.contains("key was rotated"), "{e}");
    // Info: (20261219 - Luphia) Protocol calls run as the drone too.
    let anchor = I::anchorCall { head: B256::repeat_byte(1), events: 1 };
    assert!(
        exec_for(
            &n,
            &k2,
            a,
            borg_protocol::PROTOCOL,
            U256::ZERO,
            alloy_sol_types::SolCall::abi_encode(&anchor)
        )
        .unwrap()
    );
    assert_eq!(acct(&n, a).anchorEvents, 1);

    // Info: (20261219 - Luphia) The drone rotates again by itself; the previous key no longer acts for it.
    let k3 = fresh();
    let call = I::rotateKeyCall { drone: a, newKey: k3.address() };
    assert!(
        exec_for(
            &n,
            &k2,
            a,
            borg_protocol::PROTOCOL,
            U256::ZERO,
            alloy_sol_types::SolCall::abi_encode(&call)
        )
        .unwrap()
    );
    assert_eq!(n.call(I::accountOfKeyCall { key: k2.address() }), k2.address());
    assert!(exec_for(&n, &k3, a, to, nanite(1), vec![]).unwrap());
}

/// Info: (20261219 - Luphia)
/// Social recovery: 3 of 5 guardians approve one new key; the regen fee pauses; the current key
/// can cancel during the delay; after the delay anyone completes it. Without guardians the
/// platform recovers.
#[test]
fn guardians_recover_a_drone_after_the_delay() {
    let n = net(&["recovery.delay=6"]);
    let d = active_drone(&n);
    let a = d.address();
    n.exec(&platform(), a, nanite(900), vec![], false).unwrap();
    let gs: Vec<PrivateKeySigner> = (0..5).map(|_| fresh()).collect();
    for g in &gs {
        n.exec(&platform(), g.address(), nanite(1), vec![], false).unwrap();
    }
    let packed: Vec<u8> = gs.iter().flat_map(|g| g.address().0.0).collect();
    assert!(
        !n.proto(&d, I::setGuardiansCall { guardians: packed[..80].to_vec().into() }, false)
            .unwrap()
    );
    assert!(n.proto(&d, I::setGuardiansCall { guardians: packed.into() }, false).unwrap());

    let lost = fresh();
    let approve = |g: &PrivateKeySigner, k: alloy_primitives::Address| {
        n.proto(g, I::approveRecoveryCall { drone: a, newKey: k }, false).unwrap()
    };
    let stranger = fresh();
    n.exec(&platform(), stranger.address(), nanite(1), vec![], false).unwrap();
    assert!(!approve(&stranger, lost.address()), "only guardians approve");
    assert!(approve(&gs[0], lost.address()) && approve(&gs[1], lost.address()));
    assert_eq!(n.call(I::recoveryOfCall { drone: a }).newKey, alloy_primitives::Address::ZERO);
    assert!(approve(&gs[3], lost.address()));
    let r = n.call(I::recoveryOfCall { drone: a });
    assert_eq!((r.newKey, r.approvals), (lost.address(), 3));
    assert!(n.call(I::pauseOfCall { drone: a }).until > n.epoch(), "the fee pauses");
    // Info: (20261219 - Luphia) The current key cancels.
    assert!(n.proto(&d, I::cancelRecoveryCall { drone: a }, false).unwrap());
    assert_eq!(n.call(I::recoveryOfCall { drone: a }).newKey, alloy_primitives::Address::ZERO);
    assert!(n.call(I::pauseOfCall { drone: a }).until <= n.epoch(), "the pause ends with it");

    // Info: (20261219 - Luphia) Three approvals again; not before the delay; then anyone completes.
    let new_key = fresh();
    for i in [1, 2, 4] {
        assert!(approve(&gs[i], new_key.address()));
    }
    let complete = || n.proto(&stranger, I::completeRecoveryCall { drone: a }, false).unwrap();
    assert!(!complete(), "too early");
    let ready = n.call(I::recoveryOfCall { drone: a }).readyAt;
    while n.head() < ready {
        n.block();
    }
    assert!(complete());
    assert_eq!(n.call(I::keysOfCall { account: a }).signer, new_key.address());
    let e = n.send(&d, stranger.address(), nanite(1), vec![], false).unwrap_err();
    assert!(e.contains("key was rotated"), "{e}");
    assert!(exec_for(&n, &new_key, a, stranger.address(), nanite(1), vec![]).unwrap());

    // Info: (20261219 - Luphia) A drone without guardians: the platform's approval establishes the recovery.
    let d2 = active_drone(&n);
    let k = fresh();
    assert!(
        n.proto(
            &platform(),
            I::approveRecoveryCall { drone: d2.address(), newKey: k.address() },
            false
        )
        .unwrap()
    );
    assert_eq!(n.call(I::recoveryOfCall { drone: d2.address() }).newKey, k.address());
}

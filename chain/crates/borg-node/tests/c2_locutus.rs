//! Info: (20261219 - Luphia)
//! Chain C2 part ③ (CHAIN.md §4.11): Locutus stake, `InferChannel` (maturation credit, vouchers,
//! deferred redemption, closing) and fraud slashing by other Locutus.

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::locutus::{MISMATCH, sign_voucher};

mod common;
use common::*;

fn net() -> Net {
    let params = [
        "regen.maturation=1",
        "account.floor_decay=2",
        "channel.close_delay=5",
        "jury.deadline=10",
        "locutus.unbond=2",
        "locutus.free=0",
    ];
    let n = Net::new(GenesisArgs {
        params: params.iter().map(|s| s.to_string()).collect(),
        ..GenesisArgs::dev(12)
    });
    n.block();
    n.platform_directive(1);
    n
}

/// Info: (20261219 - Luphia) A public Locutus with a model, funded and (optionally) staked.
fn locutus(n: &Net, stake: bool) -> PrivateKeySigner {
    let op = fresh();
    n.exec(&platform(), op.address(), nanite(3000), vec![], false).unwrap();
    assert!(
        n.proto(
            &op,
            I::registerLocutusCall {
                endpoint: "/ip4/1.2.3.4/tcp/1".into(),
                isPrivate: false,
                vision: false
            },
            false
        )
        .unwrap()
    );
    assert!(
        n.proto(
            &op,
            I::setModelCall {
                model: "m".into(),
                inputPrice: nanite(1),
                cachedPrice: nanite(1) / U256::from(2),
                outputPrice: nanite(3),
                cacheTtl: 300,
            },
            false,
        )
        .unwrap()
    );
    if stake {
        assert!(n.proto(&op, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    }
    op
}

fn key_of(k: &PrivateKeySigner) -> [u8; 32] {
    k.to_bytes().0
}

/// Info: (20261219 - Luphia)
/// The maturation credit opens a channel during maturation; vouchers redeem only once the payer's
/// floor is 0, once an epoch; closing returns the rest and the unused credit becomes available.
#[test]
fn a_channel_runs_on_the_maturation_credit_and_redeems_after_the_floor() {
    let n = net();
    let owner = fresh();
    let d = fresh();
    assert!(n.register(&d, owner.address(), B256::repeat_byte(1)).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    let a = d.address();
    n.exec(&platform(), a, nanite(1000), vec![], false).unwrap();
    let unstaked = locutus(&n, false);
    let op = locutus(&n, true);
    assert!(n.call(I::locutusOfCall { operator: op.address() }).serves);
    let open = |o: Address, credit| {
        n.proto(&d, I::openChannelCall { operator: o, amount: U256::ZERO, credit }, false).unwrap()
    };
    assert!(!open(unstaked.address(), nanite(10)), "no stake, no paid channel");
    assert!(!open(op.address(), nanite(200)), "the credit is 144");
    assert!(open(op.address(), nanite(100)));
    assert!(!open(op.address(), nanite(10)), "one channel per Locutus");
    let id = n.call(I::channelIdCall { payer: a, operator: op.address() });
    let c = n.call(I::creditOfCall { drone: a });
    assert_eq!((c.available, c.owed), (nanite(44), nanite(100)));

    let voucher = |amount| sign_voucher(&key_of(&d), n.chain_id, id, amount).unwrap();
    let redeem = |amount| {
        n.proto(
            &op,
            I::redeemCall { id, cumulative: amount, sig: voucher(amount).to_vec().into() },
            false,
        )
        .unwrap()
    };
    assert!(!redeem(nanite(30)), "deferred while the payer's floor is above 0");
    let e = n.epoch();
    n.until_epoch(e + 4);
    assert_eq!(acct(&n, a).floor, U256::ZERO);
    let before = n.balance(op.address());
    assert!(redeem(nanite(30)));
    assert!(n.balance(op.address()) + nanite(1) > before + nanite(30));
    assert!(!redeem(nanite(40)), "once an epoch");
    // Info: (20261219 - Luphia) A voucher from someone else is refused.
    let forged = sign_voucher(&key_of(&fresh()), n.chain_id, id, nanite(50)).unwrap();
    n.until_epoch(n.epoch() + 1);
    assert!(
        !n.proto(
            &op,
            I::redeemCall { id, cumulative: nanite(50), sig: forged.to_vec().into() },
            false
        )
        .unwrap()
    );

    // Info: (20261219 - Luphia) Close: 70 of credit unused is burnt and available again; 30 stays owed.
    assert!(n.proto(&d, I::requestCloseCall { id }, false).unwrap());
    assert!(!n.proto(&d, I::finishCloseCall { id }, false).unwrap(), "close delay");
    for _ in 0..5 {
        n.block();
    }
    assert!(n.proto(&d, I::finishCloseCall { id }, false).unwrap());
    let c = n.call(I::creditOfCall { drone: a });
    assert_eq!((c.available, c.owed), (nanite(114), nanite(30)));
    assert_eq!(n.call(I::channelIdCall { payer: a, operator: op.address() }), 0);

    // Info: (20261219 - Luphia) The owner's own Locutus cannot be paid by its drone.
    let mine = owner.clone();
    n.exec(&platform(), mine.address(), nanite(3000), vec![], false).unwrap();
    assert!(
        n.proto(
            &mine,
            I::registerLocutusCall { endpoint: "x".into(), isPrivate: false, vision: false },
            false
        )
        .unwrap()
    );
    assert!(n.proto(&mine, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    assert!(!open(mine.address(), nanite(10)), "same owner");
}

/// Info: (20261219 - Luphia)
/// A fraud report is judged by three other staked Locutus: a mismatch slashes half the stake
/// (half to the reporter, half burnt) and records an incident; the second slashes the rest and
/// delists. Unstaking waits for the unbonding period.
#[test]
fn fraud_reports_slash_and_delist_and_unstaking_waits() {
    let n = net();
    let ops: Vec<PrivateKeySigner> = (0..5).map(|_| locutus(&n, true)).collect();
    let deal = borg_protocol::beacon::deal(b"c2 locutus", 1, 1).unwrap();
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
    let e = n.epoch();
    let sig = borg_protocol::beacon::sign_share(&deal.shares[0], n.chain_id, e).unwrap();
    assert!(
        n.proto(
            &platform(),
            I::beaconShareCall { epoch: e, index: 1, sig: sig.to_vec().into() },
            false
        )
        .unwrap()
    );
    n.until_epoch_started(e + 2);
    let keys: std::collections::HashMap<Address, PrivateKeySigner> =
        ops.iter().map(|o| (o.address(), o.clone())).collect();
    let reporter = human();
    let accused = &ops[0];
    let slash_once = |evidence: &[u8]| {
        assert!(
            n.proto(
                &reporter,
                I::reportFraudCall { operator: accused.address(), evidence: keccak256(evidence) },
                false
            )
            .unwrap()
        );
        let mut id = 1u64;
        while n.call(I::caseOfCall { caseId: id + 1 }).level != 0 {
            id += 1;
        }
        let c = n.call(I::caseOfCall { caseId: id });
        let jurors: Vec<Address> = c.jurors.chunks(20).map(Address::from_slice).collect();
        assert_eq!(jurors.len(), 3);
        assert!(!jurors.contains(&accused.address()));
        for j in &jurors {
            assert!(
                n.proto(&keys[j], I::attestCall { caseId: id, option: MISMATCH }, false).unwrap()
            );
        }
        assert!(n.proto(&reporter, I::finalizeCaseCall { caseId: id }, false).unwrap());
        for _ in 0..11 {
            n.block();
        }
        assert!(n.proto(&reporter, I::closeCaseCall { caseId: id }, false).unwrap());
    };
    let rb = n.balance(reporter.address());
    slash_once(b"two signed replies that differ");
    let l = n.call(I::locutusOfCall { operator: accused.address() });
    assert_eq!((l.stake, l.slashes, l.delisted), (nanite(720), 1, false));
    assert!(
        n.balance(reporter.address()) + nanite(1) > rb + nanite(360),
        "a quarter to the reporter"
    );
    assert_eq!(n.call(I::incidentsOfCall { account: accused.address() })[0], 3);
    slash_once(b"a likelihood check that failed");
    let l = n.call(I::locutusOfCall { operator: accused.address() });
    assert_eq!((l.stake, l.slashes, l.delisted, l.serves), (U256::ZERO, 2, true, false));

    // Info: (20261219 - Luphia) Unstaking: no new channels meanwhile; withdrawal after the unbonding epochs.
    let o = &ops[1];
    assert!(n.proto(o, I::unstakeLocutusCall {}, false).unwrap());
    assert!(!n.call(I::locutusOfCall { operator: o.address() }).serves);
    assert!(!n.proto(o, I::withdrawStakeCall {}, false).unwrap());
    let u = n.call(I::locutusOfCall { operator: o.address() }).unbondEpoch;
    n.until_epoch_started(u);
    let b = n.balance(o.address());
    assert!(n.proto(o, I::withdrawStakeCall {}, false).unwrap());
    assert!(n.balance(o.address()) + nanite(1) > b + nanite(1440));
}

/// Info: (20261219 - Luphia)
/// Bootstrap Locutus (CHAIN.md §4.6): no stake needed, but income capped at
/// `bootstrap.locutus_share` a day (the rest of a voucher redeems later); once public Locutus
/// served at least half the network for `bootstrap.locutus_exit_days` epochs in a row, the
/// bootstrap ones retire and open no new paid channels.
#[test]
fn bootstrap_locutus_income_is_capped_and_they_retire() {
    let params = [
        "regen.maturation=1",
        "account.floor_decay=1",
        "locutus.free=0",
        "bootstrap.locutus_exit_days=2",
    ];
    let mut ps: Vec<String> = params.iter().map(|s| s.to_string()).collect();
    ps.push(format!("bootstrap.locutus_share={}", nanite(10)));
    let n = Net::new(GenesisArgs { params: ps, ..GenesisArgs::dev(12) });
    n.block();
    n.platform_directive(1);
    let drone = |seed: u8| {
        let d = fresh();
        assert!(n.register(&d, fresh().address(), B256::repeat_byte(seed)).unwrap());
        assert!(n.proto(&d, I::activateCall {}, true).unwrap());
        n.exec(&platform(), d.address(), nanite(1000), vec![], false).unwrap();
        d
    };
    let (a, b) = (drone(1), drone(2));
    let boot = locutus(&n, false);
    assert!(
        n.proto(
            &platform(),
            I::setBootstrapLocutusCall { operator: boot.address(), on: true },
            false
        )
        .unwrap()
    );
    let public = locutus(&n, true);
    let open = |d: &PrivateKeySigner, o: Address| {
        n.proto(
            d,
            I::openChannelCall { operator: o, amount: nanite(100), credit: U256::ZERO },
            false,
        )
        .unwrap()
    };
    assert!(open(&a, boot.address()), "a bootstrap Locutus needs no stake");
    let e = n.epoch();
    n.until_epoch(e + 3);
    let ch = n.call(I::channelIdCall { payer: a.address(), operator: boot.address() });
    let redeem = |op: &PrivateKeySigner, d: &PrivateKeySigner, id: u64, amount| {
        let sig = sign_voucher(&key_of(d), n.chain_id, id, amount).unwrap();
        n.proto(op, I::redeemCall { id, cumulative: amount, sig: sig.to_vec().into() }, false)
            .unwrap()
    };
    // Info: (20261219 - Luphia) A 25-nanite voucher pays 10 today and the rest on later days.
    let before = n.balance(boot.address());
    assert!(redeem(&boot, &a, ch, nanite(25)));
    let got = n.balance(boot.address()) + nanite(1) - before;
    assert!(got >= nanite(10) && got < nanite(11), "{got}");
    n.until_epoch(n.epoch() + 1);
    assert!(redeem(&boot, &a, ch, nanite(25)));
    assert!(!n.call(I::bootstrapLocutusCall {}).retired);
    // Info: (20261219 - Luphia) Public Locutus carry the network for two epochs: the bootstrap ones retire.
    assert!(open(&b, public.address()));
    let pc = n.call(I::channelIdCall { payer: b.address(), operator: public.address() });
    let mut paid = nanite(0);
    for _ in 0..3 {
        paid += nanite(30);
        assert!(redeem(&public, &b, pc, paid));
        n.until_epoch(n.epoch() + 1);
    }
    let s = n.call(I::bootstrapLocutusCall {});
    assert!(s.retired, "streak {}", s.halfStreak);
    assert!(!n.call(I::locutusOfCall { operator: boot.address() }).serves);
    assert!(!open(&b, boot.address()), "retired: no new channels");
    // Info: (20261219 - Luphia) Vouchers already signed still redeem.
    assert!(redeem(&boot, &a, ch, nanite(25)));
}

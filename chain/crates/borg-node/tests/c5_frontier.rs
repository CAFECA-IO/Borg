//! Info: (20261219 - Luphia)
//! M5 step 2 (CHAIN.md §4.2, §4.6; PLAN §5.2): the Collective model, beacon-designated frontier
//! Locutus, `claimFrontier` with template limits and the query subsidy, and the training-fund
//! share of Collective-model fees (`redeemSplit`).

use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::economy::{SUBSIDY_POOL, TRAINING_POOL};
use borg_protocol::locutus::sign_split_voucher;
use borg_protocol::vinculum::{REPO_DATASET, commitment, pack_refs, repo_id};

mod common;
use common::*;

fn net() -> Net {
    let params = ["regen.maturation=1", "account.floor_decay=1", "locutus.free=0"];
    let n = Net::new(GenesisArgs {
        params: params.iter().map(|s| s.to_string()).collect(),
        ..GenesisArgs::dev(12)
    });
    n.block();
    n.platform_directive(1);
    n
}

fn locutus(n: &Net, model: &str) -> PrivateKeySigner {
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
                model: model.into(),
                inputPrice: nanite(1),
                cachedPrice: nanite(1) / U256::from(2),
                outputPrice: nanite(3),
                cacheTtl: 300,
            },
            false,
        )
        .unwrap()
    );
    assert!(n.proto(&op, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    op
}

/// Info: (20261219 - Luphia) Promises and pushes `unit`; returns (repo, commit).
fn prepare(n: &Net, d: &PrivateKeySigner, unit: B256) -> (B256, B256) {
    let repo = repo_id(d.address(), "units");
    assert!(
        n.proto(d, I::promiseCall { commitment: commitment(unit, d.address()) }, true).unwrap()
    );
    let head = n.call(I::repoRefCall { id: repo, name: "refs/heads/main".into() });
    let commit = keccak256(format!("commit {unit}").as_bytes());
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
    n.block();
    (repo, commit)
}

/// Info: (20261219 - Luphia)
/// Units need a frontier check by the designated Collective Locutus once the model is named; the
/// template is limited and the query cost is reimbursed within the subsidy cap.
#[test]
fn units_are_claimed_with_a_designated_frontier_check() {
    let n = net();
    let a = locutus(&n, "qwen");
    let b = locutus(&n, "qwen");
    let other = locutus(&n, "gemma");
    let d = fresh();
    assert!(n.register(&d, fresh().address(), keccak256(d.address())).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    n.exec(&platform(), d.address(), nanite(100), vec![], false).unwrap();
    assert!(
        n.proto(
            &d,
            I::createRepoCall {
                name: "units".into(),
                kind: REPO_DATASET,
                isPrivate: false,
                license: "CC-BY-4.0".into(),
                root: B256::ZERO,
                rootTree: B256::ZERO,
            },
            true,
        )
        .unwrap()
    );
    n.until_epoch(n.epoch() + 2); // Info: (20261219 - Luphia) past maturation
    // Info: (20261219 - Luphia) Without a Collective model, plain claims still work (dev chains)
    let u0 = keccak256(b"unit-0");
    let (repo, c0) = prepare(&n, &d, u0);
    assert!(
        !n.proto(&d, I::setCollectiveModelCall { model: "qwen".into() }, false).unwrap(),
        "only the platform"
    );
    assert!(
        n.proto(&platform(), I::setCollectiveModelCall { model: "qwen".into() }, false).unwrap()
    );
    assert_eq!(n.call(I::collectiveModelCall {}), "qwen");
    assert!(
        !n.proto(&d, I::claimCall { repo, unit: u0, commit: c0 }, true).unwrap(),
        "claimFrontier now"
    );

    let des = n.call(I::frontierLocutusCall { commitment: commitment(u0, d.address()) });
    let mut want = vec![a.address(), b.address()];
    want.sort();
    let mut got = des.clone();
    got.sort();
    assert_eq!(got, want, "the two Locutus serving qwen");
    // Info: (20261219 - Luphia) Reproducible: the same commitment designates the same Locutus
    assert_eq!(n.call(I::frontierLocutusCall { commitment: commitment(u0, d.address()) }), des);

    // Info: (20261219 - Luphia) Subsidy pool
    n.exec(&platform(), SUBSIDY_POOL, nanite(100), vec![], false).unwrap();
    let tpl = keccak256(b"template-1");
    let claim = |unit, commit, tpl, asked: Vec<Address>, cost| {
        n.proto(
            &d,
            I::claimFrontierCall {
                repo,
                unit,
                commit,
                template: tpl,
                record: keccak256(b"record"),
                asked,
                cost,
            },
            true,
        )
        .unwrap()
    };
    assert!(!claim(u0, c0, tpl, vec![a.address()], nanite(1)), "ask every designated Locutus");
    assert!(!claim(u0, c0, tpl, vec![a.address(), other.address()], nanite(1)), "not designated");
    let before = n.balance(d.address());
    let e = n.epoch();
    assert!(claim(u0, c0, tpl, des.clone(), nanite(5)));
    assert_eq!(n.call(I::scoreOfCall { account: d.address(), epoch: e }), 2);
    let f = n.call(I::unitFrontierCall { unit: u0 });
    assert_eq!((f.template, f.asked), (tpl, 2));
    // Info: (20261219 - Luphia) 2 nanite a day at most
    assert_eq!(f.subsidy, nanite(2));
    assert!(n.balance(d.address()) + nanite(1) > before + nanite(2));

    // Info: (20261219 - Luphia) Same template again the same epoch: refused; another template is fine but the subsidy is used up
    let u1 = keccak256(b"unit-1");
    let (_, c1) = prepare(&n, &d, u1);
    let des1 = n.call(I::frontierLocutusCall { commitment: commitment(u1, d.address()) });
    if n.epoch() == e {
        assert!(!claim(u1, c1, tpl, des1.clone(), nanite(1)), "one per template per epoch");
    }
    assert!(claim(u1, c1, keccak256(b"template-2"), des1, nanite(1)));
    if n.epoch() == e {
        assert_eq!(n.call(I::unitFrontierCall { unit: u1 }).subsidy, U256::ZERO);
    }
}

/// Info: (20261219 - Luphia) 10% of the Collective-model part of a voucher goes to the training fund.
#[test]
fn collective_fees_fund_training() {
    let n = net();
    let op = locutus(&n, "qwen");
    let d = fresh();
    assert!(n.register(&d, fresh().address(), keccak256(d.address())).unwrap());
    assert!(n.proto(&d, I::activateCall {}, true).unwrap());
    n.exec(&platform(), d.address(), nanite(500), vec![], false).unwrap();
    n.until_epoch(n.epoch() + 3); // Info: (20261219 - Luphia) floor back to 0
    assert!(
        n.proto(
            &d,
            I::openChannelCall { operator: op.address(), amount: nanite(100), credit: U256::ZERO },
            false
        )
        .unwrap()
    );
    let id = n.call(I::channelIdCall { payer: d.address(), operator: op.address() });
    let key = d.to_bytes().0;
    let pool = n.balance(TRAINING_POOL);
    let mine = n.balance(op.address());
    let sig = sign_split_voucher(&key, n.chain_id, id, nanite(50), nanite(20)).unwrap();
    assert!(
        !n.proto(
            &op,
            I::redeemSplitCall {
                id,
                cumulative: nanite(50),
                collective: nanite(60),
                sig: sig.to_vec().into()
            },
            false
        )
        .unwrap(),
        "the Collective part cannot exceed the total"
    );
    assert!(
        n.proto(
            &op,
            I::redeemSplitCall {
                id,
                cumulative: nanite(50),
                collective: nanite(20),
                sig: sig.to_vec().into()
            },
            false
        )
        .unwrap()
    );
    assert_eq!(n.balance(TRAINING_POOL), pool + nanite(2));
    assert!(n.balance(op.address()) + nanite(1) > mine + nanite(48));
}

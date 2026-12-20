//! Info: (20261220 - Luphia)
//! Re-execute paid storage, inference and data work on a second independent state database.
//! The test uses funded local identities and explicitly opts in to the new receipt schema.
mod common;
use alloy_primitives::{Address, Bytes, U256, keccak256};
use alloy_signer_local::PrivateKeySigner as Key;
use alloy_sol_types::SolCall;
use borg_node::{GenesisArgs, catalog::Catalog};
use borg_protocol::{abi::IBorgProtocol as I, locutus::sign_split_voucher};
use borgchain_chain::Chain;
use borgchain_system::{
    abi::{IComputeMarket as M, IModelRegistry as R, ISwarmStorage as S},
    addresses::{COMPUTE, MODELS, SWARM},
};
use common::{Net, fresh, human, nanite, platform};
use serde_json::{Value, json};

fn transact(n: &Net, k: &Key, to: Address, value: U256, call: impl SolCall) {
    let h = common::send_with_gas(n, k, to, value, call.abi_encode(), 2_000_000);
    n.block();
    let r = n.rpc("eth_getTransactionReceipt", json!([h])).unwrap();
    assert_eq!(r["status"], "0x1", "{} {r}", n.head());
}

fn settle_compute(n: &Net, client: &Key, op: &Key) {
    transact(
        n,
        client,
        MODELS,
        U256::ZERO,
        R::registerCall {
            name: "test".into(),
            weights: Bytes::from_static(b"weights-cid"),
            tokenizer: Bytes::new(),
            runtime: "local".into(),
            parameters: 8_000_000_000,
            vramMiB: 8192,
        },
    );
    transact(
        n,
        op,
        COMPUTE,
        U256::ZERO,
        M::registerCall { encKey: keccak256("pk"), peerId: Bytes::from_static(b"provider") },
    );
    let post = || M::postCall {
        provider_: Address::ZERO,
        model: 1,
        input: Bytes::from_static(b"hash"),
        priceIn: common::NANITE,
        priceOut: common::NANITE * 2,
        maxIn: 1000,
        maxOut: 1000,
        deadline: n.chain.head().unwrap().timestamp + 86_400,
        window: 3600,
        relayFee: 0,
    };
    for i in 0..2 {
        let id = U256::from(i);
        transact(n, client, COMPUTE, nanite(3), post());
        transact(n, op, COMPUTE, U256::ZERO, M::acceptCall { id });
        transact(
            n,
            op,
            COMPUTE,
            U256::ZERO,
            M::deliverCall {
                id,
                output: Bytes::from_static(b"result"),
                tokensIn: 200,
                tokensOut: 128,
            },
        );
        if i == 0 {
            transact(n, client, COMPUTE, U256::ZERO, M::settleCall { id });
        }
    }
}

fn storage(n: &Net, client: &Key, provider: &Key) -> U256 {
    transact(
        n,
        provider,
        SWARM,
        U256::ZERO,
        S::registerStorageCall { peerId: Bytes::from_static(b"peer-1") },
    );
    let id = n.call_on(SWARM, S::storageIdsOfCall { account: provider.address() })[0];
    transact(n, provider, SWARM, nanite(3), S::depositBondCall { id });
    transact(
        n,
        provider,
        SWARM,
        U256::ZERO,
        S::offerStorageCall { id, capacityMiB: 10_240, minPrice: 1 },
    );
    let deal = n.call_on(SWARM, S::dealCountCall {});
    transact(
        n,
        client,
        SWARM,
        nanite(2),
        S::createDealCall {
            root: Bytes::from_static(b"deal-root"),
            blocks: 1,
            size: 1 << 30,
            replicas: 1,
            epochs: 1,
            price: common::NANITE,
        },
    );
    assert_eq!(n.call_on(SWARM, S::dealCall { id: deal }).escrow, nanite(2));
    deal
}

fn inference(n: &Net, client: &Key, op: &Key) -> I::redeemSplitCall {
    assert!(
        n.proto(
            op,
            I::registerLocutusCall {
                endpoint: "/ip4/192.0.2.2/tcp/2000".into(),
                isPrivate: false,
                vision: false
            },
            false
        )
        .unwrap()
    );
    assert!(n.proto(op, I::stakeLocutusCall { amount: nanite(1440) }, false).unwrap());
    assert!(
        n.proto(
            client,
            I::openChannelCall { operator: op.address(), amount: nanite(5), credit: U256::ZERO },
            false
        )
        .unwrap()
    );
    let id = n.call(I::channelIdCall { payer: client.address(), operator: op.address() });
    let cumulative = nanite(7) / U256::from(2);
    let voucher = |chain| I::redeemSplitCall {
        id,
        cumulative,
        collective: cumulative,
        sig: sign_split_voucher(&client.to_bytes().0, chain, id, cumulative, cumulative)
            .unwrap()
            .to_vec()
            .into(),
    };
    assert!(!n.proto(op, voucher(n.chain_id + 1), false).unwrap());
    let before = n.balance(borg_protocol::economy::TRAINING_POOL);
    assert!(n.proto(op, voucher(n.chain_id), false).unwrap());
    assert_eq!(
        n.balance(borg_protocol::economy::TRAINING_POOL) - before,
        cumulative / U256::from(10)
    );
    assert!(!n.proto(op, voucher(n.chain_id), false).unwrap());
    voucher(n.chain_id)
}

fn data(n: &Net, client: &Key, provider: &Key) {
    let who = provider.address();
    let post = || I::postCommissionCall {
        spec: keccak256("evaluation criteria"),
        reward: nanite(100),
        deposit: U256::ZERO,
        assignee: Address::ZERO,
        deliverBlocks: 20,
        humans: true,
    };
    let terms =
        |id| I::dataTermsCall { id, source: keccak256("source"), license: keccak256("license") };
    let deliver = |id| I::deliverCommissionCall { id, result: keccak256("result") };
    for id in 1..=3 {
        assert!(n.proto(client, post(), false).unwrap());
        assert!(!n.proto(provider, terms(id), false).unwrap());
        assert!(n.proto(client, terms(id), false).unwrap());
        assert!(!n.proto(client, terms(id), false).unwrap());
        if id == 3 {
            assert!(n.proto(client, I::cancelCommissionCall { id }, false).unwrap());
            continue;
        }
        assert!(n.proto(provider, I::acceptCommissionCall { id }, false).unwrap());
        assert!(!n.proto(client, terms(id), false).unwrap());
        if id == 2 {
            assert!(!n.proto(provider, deliver(id), false).unwrap());
            assert!(
                n.proto(
                    provider,
                    I::deliverCommissionCall { id, result: keccak256("changed") },
                    false
                )
                .unwrap()
            );
            assert!(n.proto(client, I::rejectCommissionCall { id }, false).unwrap());
            for _ in 0..4 {
                n.block();
            }
            assert!(n.proto(provider, I::settleRejectedCall { id }, false).unwrap());
            continue;
        }
        assert!(n.proto(provider, deliver(id), false).unwrap());
        let balance = n.balance(who);
        assert!(n.proto(client, I::approveCommissionCall { id }, false).unwrap());
        assert_eq!(n.balance(who) - balance, nanite(98));
        assert!(!n.proto(client, I::approveCommissionCall { id }, false).unwrap());
    }
}

fn ledger(catalog: &Catalog, chain: &Chain, period: &str) -> Value {
    catalog.request(chain, "income", &[("epoch".into(), period.into())].into()).unwrap()
}

#[test]
fn receipts_replay_across_two_databases_and_a_catalog_restart() -> anyhow::Result<()> {
    let args = GenesisArgs {
        markets_v2: true,
        params: vec!["commission.review=3".into()],
        ..GenesisArgs::dev(68)
    };
    let genesis = borg_node::genesis_typed(&args)?;
    let n = Net::new(args);
    n.block();
    n.platform_directive(1);
    let client = human();
    let (store, op, author) = (fresh(), fresh(), fresh());
    for k in [&store, &op, &author, &client] {
        assert!(n.exec(&platform(), k.address(), nanite(5000), vec![], false).unwrap());
    }
    let drone = fresh();
    assert!(n.register(&drone, author.address(), keccak256("owner")).unwrap());
    let order = storage(&n, &client, &store);
    let voucher = inference(&n, &client, &op);
    data(&n, &client, &author);
    settle_compute(&n, &client, &op);
    assert_eq!(n.epoch(), 0);
    n.until_epoch_started(1);
    transact(&n, &client, SWARM, U256::ZERO, S::closeDealCall { id: order });
    assert!(!n.proto(&op, voucher, false).unwrap());
    let net = nanite(4) / U256::from(5);
    assert_eq!(n.call_on(SWARM, S::balanceOfCall { account: store.address() }), net);
    assert_eq!(n.call_on(SWARM, S::balanceOfCall { account: client.address() }), nanite(1));
    let before = n.balance(store.address());
    transact(&n, &client, SWARM, U256::ZERO, S::payoutCall { account: store.address() });
    assert_eq!(n.balance(store.address()) - before, net);
    n.until_epoch(2);
    let dir = tempfile::tempdir()?;
    let replica = Chain::open(dir.path().join("replica"), &genesis)?;
    let reader = n.chain.store().reader()?;
    for h in 1..=n.head() {
        let block = reader.block(h)?.unwrap();
        assert_eq!(
            replica.import_block(&block.header, block.transactions)?,
            block.header.hash_slow()
        );
    }
    assert_eq!(n.chain.head()?, replica.head()?);
    let path = dir.path().join("index");
    let a = Catalog::open(Some(path.clone()), n.chain.genesis_hash())?;
    let b = Catalog::open(None, replica.genesis_hash())?;
    while a.step(&n.chain)? {}
    while b.step(&replica)? {}
    let first = ledger(&a, &n.chain, "0");
    let second = ledger(&a, &n.chain, "1");
    assert_eq!(first, ledger(&b, &replica, "0"));
    assert_eq!(second, ledger(&b, &replica, "1"));
    assert_eq!(first["totals"]["data.net"], nanite(98).to_string(), "{first}");
    assert_eq!(first["totals"]["data.fee"], nanite(2).to_string());
    assert_eq!(first["totals"]["dataRefund.refund"], nanite(200).to_string());
    assert_eq!(first["totals"]["inference.gross"], (nanite(7) / U256::from(2)).to_string());
    assert_eq!(first["totals"]["inference.training"], (nanite(7) / U256::from(20)).to_string());
    assert_eq!(first["totals"]["inference.net"], (nanite(63) / U256::from(20)).to_string());
    assert_eq!(second["totals"]["storage.gross"], nanite(1).to_string(), "{second}");
    assert_eq!(second["totals"]["storage.net"], net.to_string());
    assert_eq!(second["totals"]["storage.bond"], (nanite(1) - net).to_string());
    assert_eq!(second["totals"]["storageRefund.refund"], nanite(1).to_string());
    let usage = a.request(&n.chain, "throughput", &Default::default()).unwrap();
    assert_eq!(usage["total"]["jobs"], 1, "{usage}");
    assert_eq!(usage["total"]["output"], "128");
    assert_eq!(usage["total"]["providers"], 1);
    assert_eq!(usage, b.request(&replica, "throughput", &Default::default()).unwrap());
    drop(a);
    let rebuilt = Catalog::open(Some(path), n.chain.genesis_hash())?;
    assert!(!rebuilt.step(&n.chain)?);
    assert_eq!(first, ledger(&rebuilt, &n.chain, "0"));

    // Info: (20261220 - Luphia) A new index must flag unavailable receipts and heal after history is restored.
    let w = replica.store().writer()?;
    let height = first["records"][0]["block"].as_u64().unwrap();
    assert!(w.prune_block(height)?);
    w.commit()?;
    let gap = Catalog::open(None, replica.genesis_hash())?;
    while gap.step(&replica)? {}
    let partial = ledger(&gap, &replica, "0");
    assert_eq!(partial["state"], "partial");
    assert_eq!(partial["coverage"]["from"], height + 1);
    let q = [("block".into(), height.to_string())].into();
    assert_eq!(gap.request(&replica, "transactions", &q).unwrap()["blockComplete"], false);
    while gap.step(&n.chain)? {}
    assert_eq!(first, ledger(&gap, &n.chain, "0"));

    // Info: (20261220 - Luphia) Swap the canonical view, invalidate the old cursor and delete orphaned receipts.
    let fork = Net::new(GenesisArgs {
        markets_v2: true,
        params: vec!["commission.review=3".into()],
        ..GenesisArgs::dev(68)
    });
    assert_eq!(fork.chain.genesis_hash(), n.chain.genesis_hash());
    fork.block_by(fresh().address());
    fork.until_epoch(2);
    let query = [
        ("at".into(), first["coverage"]["at"].to_string()),
        ("anchor".into(), first["coverage"]["anchor"].as_str().unwrap().to_owned()),
    ]
    .into();
    let stale = || rebuilt.request(&fork.chain, "transactions", &query).unwrap_err().0;
    assert_eq!(stale(), 409);
    while rebuilt.step(&fork.chain)? {}
    assert_eq!(stale(), 409);
    let empty = ledger(&rebuilt, &fork.chain, "0");
    assert_eq!(empty["count"], 0);
    assert_eq!(empty["totals"], json!({}));
    assert_eq!(
        rebuilt.request(&fork.chain, "transactions", &Default::default()).unwrap()["total"],
        0
    );
    while rebuilt.step(&n.chain)? {}
    assert_eq!(first, ledger(&rebuilt, &n.chain, "0"));
    Ok(())
}

#[test]
fn legacy_network_rejects_the_new_market_selectors() {
    let n = Net::new(GenesisArgs::dev(10));
    n.block();
    assert!(
        n.proto(
            &platform(),
            I::postCommissionCall {
                spec: keccak256("test"),
                reward: nanite(10),
                deposit: U256::ZERO,
                assignee: Address::ZERO,
                deliverBlocks: 10,
                humans: true,
            },
            false
        )
        .unwrap()
    );
    assert!(
        !n.proto(
            &platform(),
            I::dataTermsCall { id: 1, source: keccak256("source"), license: keccak256("license") },
            false
        )
        .unwrap()
    );
    assert!(
        !n.proto(&platform(), I::sponsorHistoryCall { epoch: 4, amount: U256::ONE }, false)
            .unwrap()
    );
}

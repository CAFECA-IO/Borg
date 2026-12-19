//! Info: (20261219 - Luphia)
//! C1.5 on a real multi-validator network: four HotStuff validators run in this process over libp2p
//! on localhost, each with the Borg sidecar. Inclusion receipts are exchanged without any manual
//! step (every validator ends up holding the others' receipts for a Vinculum submission), and the
//! beacon is produced from shares the validators send by themselves, epoch after epoch.

use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
use alloy_eips::eip2718::Encodable2718;
use alloy_network::TxSignerSync;
use alloy_primitives::{B256, Bytes, TxKind, U256, keccak256};
use alloy_signer_local::PrivateKeySigner;
use alloy_sol_types::SolCall;
use borg_node::sidecar::{Sidecar, view};
use borg_node::{DEV_PLATFORM_KEY, GenesisArgs};
use borg_protocol::abi::IBorgProtocol as I;
use borgchain::validator::{Validator, ValidatorConfig};
use borgchain_chain::Chain;
use borgchain_net::{NetConfig, NetEvent, NetHandle};
use borgchain_primitives::bls::dev_key;
use borgchain_rpc::HeadState;
use libp2p::{Multiaddr, identity};
use std::{sync::Arc, time::Duration};

async fn start_net(
    chain: Arc<Chain>,
    boot: Vec<Multiaddr>,
) -> (NetHandle, tokio::sync::mpsc::Receiver<NetEvent>) {
    borgchain_net::start(
        NetConfig {
            chain_id: chain.config().chain_id,
            keypair: identity::Keypair::generate_ed25519(),
            listen: vec!["/ip4/127.0.0.1/udp/0/quic-v1".parse().unwrap()],
            bootnodes: boot,
            producer: None,
            fork_id: chain.fork_id().unwrap().to_string(),
            fork_check: None,
            relay_server: false,
            agent: String::new(),
        },
        Arc::new(borgchain_sync::ChainBlocks(chain)),
    )
    .await
    .unwrap()
}

async fn addr_of(net: &NetHandle) -> Multiaddr {
    loop {
        if let Some(a) = net.listen_addrs().await.into_iter().next() {
            return a;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct Node {
    chain: Arc<Chain>,
    pool: Arc<borgchain_txpool::TxPool>,
    side: Arc<Sidecar>,
    _dir: tempfile::TempDir,
}

fn platform_tx(chain: &Chain, data: Vec<u8>) -> Vec<u8> {
    let k: PrivateKeySigner = DEV_PLATFORM_KEY.parse().unwrap();
    let r = chain.store().reader().unwrap();
    let nonce = r.account(&k.address()).unwrap().map(|a| a.nonce).unwrap_or(0);
    let mut t = TxEip1559 {
        chain_id: chain.config().chain_id,
        nonce,
        gas_limit: 1_000_000,
        max_fee_per_gas: 2_000_000_000,
        max_priority_fee_per_gas: 0,
        to: TxKind::Call(borg_protocol::PROTOCOL),
        value: U256::ZERO,
        input: Bytes::from(data),
        ..Default::default()
    };
    let sig = k.sign_transaction_sync(&mut t).unwrap();
    let env: TxEnvelope = t.into_signed(sig).into();
    env.encoded_2718()
}

async fn wait<F: Fn() -> bool>(what: &str, secs: u64, f: F) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(tokio::time::Instant::now() < deadline, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Info: (20261219 - Luphia)
/// Removes Vinculum submissions from its node's pool right after the sidecar signed their
/// receipt: a validator that receipts but never includes (CHAIN.md §4.5).
#[derive(Debug)]
struct Censor {
    inner: Arc<Sidecar>,
    pool: Arc<borgchain_txpool::TxPool>,
}

impl borgchain::validator::Extension for Censor {
    fn on_tx(&self, chain: &Chain, raw: &[u8]) -> Vec<Vec<u8>> {
        let out = self.inner.on_tx(chain, raw);
        if !out.is_empty() {
            let (pool, h) = (self.pool.clone(), keccak256(raw));
            tokio::spawn(async move { pool.remove(&[h]) });
        }
        out
    }
    fn on_message(&self, chain: &Chain, data: &[u8]) -> Vec<Vec<u8>> {
        self.inner.on_message(chain, data)
    }
    fn on_tick(&self, chain: &Chain) -> Vec<Vec<u8>> {
        self.inner.on_tick(chain)
    }
}

async fn network(censor: bool, params: &[&str]) -> (Vec<Node>, borg_protocol::beacon::Dealt) {
    borg_protocol::install();
    let mut ga = GenesisArgs::dev(8);
    ga.slot_seconds = 1;
    ga.validators = Some(4);
    ga.params = params.iter().map(|p| p.to_string()).collect();
    let g = borg_node::genesis_typed(&ga).unwrap();
    assert_eq!(g.dev_validators.len(), 4);
    let d = borg_protocol::beacon::deal(b"c15 validators", 4, 3).unwrap();

    let mut nodes: Vec<Node> = Vec::new();
    let mut boot: Vec<Multiaddr> = Vec::new();
    for i in 0..4usize {
        let dir = tempfile::tempdir().unwrap();
        let chain = Arc::new(Chain::open(dir.path(), &g).unwrap());
        let cfg = chain.config().clone();
        let (net, events) = start_net(chain.clone(), boot.clone()).await;
        if boot.len() < 2 {
            boot.push(addr_of(&net).await);
        }
        let pool = Arc::new(borgchain_txpool::TxPool::new(borgchain_txpool::PoolConfig::new(
            cfg.chain_id,
            cfg.gas_limit,
            cfg.min_base_fee_wei,
        )));
        let side = Arc::new(
            Sidecar::new(
                borg_node::dev_validator_key(i),
                cfg.chain_id,
                Some(((i + 1) as u8, d.shares[i])),
            )
            .unwrap(),
        );
        let v = Validator {
            chain: chain.clone(),
            pool: pool.clone(),
            net: net.clone(),
            keys: vec![dev_key(i as u32)],
            cfg: ValidatorConfig {
                slot_ms: 1000,
                base_timeout_ms: 2500,
                state_dir: dir.path().join("consensus"),
            },
            miner: None,
        };
        let ext: Arc<dyn borgchain::validator::Extension> = if censor {
            Arc::new(Censor { inner: side.clone(), pool: pool.clone() })
        } else {
            side.clone()
        };
        tokio::spawn(async move {
            if let Err(e) = v.run_with(events, Some(ext)).await {
                eprintln!("validator {i}: {e:#}");
            }
        });
        nodes.push(Node { chain, pool, side, _dir: dir });
    }
    wait("first blocks", 60, || nodes.iter().all(|n| n.chain.head().unwrap().number >= 2)).await;
    (nodes, d)
}

fn faults(c: &Chain, v: &[u8]) -> u64 {
    let f = view(
        c,
        &I::faultsCall { validator: alloy_primitives::Address::from_slice(v) }.abi_encode(),
    )
    .unwrap();
    I::faultsCall::abi_decode_returns(&f).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn four_validators_exchange_receipts_and_produce_the_beacon_by_themselves() {
    let (nodes, d) = network(false, &[]).await;
    let n0 = &nodes[0];

    // Info: (20261219 - Luphia) The inclusion validators come from the genesis (`--validators 4`).
    let vs = view(&n0.chain, &I::validatorSetCall {}.abi_encode()).unwrap();
    let vs = I::validatorSetCall::abi_decode_returns(&vs).unwrap();
    assert_eq!(vs.len(), 4 * 20);

    // Info: (20261219 - Luphia) The platform sets the beacon committee; the validators hold the shares.
    let raw = platform_tx(
        &n0.chain,
        I::setBeaconCommitteeCall {
            groupKey: d.group_key.to_vec().into(),
            shareKeys: d.share_keys.concat().into(),
            threshold: 3,
        }
        .abi_encode(),
    );
    n0.pool.add_raw(&raw, &HeadState(&n0.chain.store().reader().unwrap())).unwrap();

    // Info: (20261219 - Luphia) A Vinculum submission reaches one validator; the others learn it by gossip.
    let commitment = keccak256(b"a unit");
    wait("committee set", 60, || {
        n0.chain.store().reader().unwrap().tx_location(&keccak256(&raw)).ok().flatten().is_some()
    })
    .await;
    let sub = platform_tx(&n0.chain, I::promiseCall { commitment }.abi_encode());
    let h = keccak256(&sub);
    nodes[1].pool.add_raw(&sub, &HeadState(&nodes[1].chain.store().reader().unwrap())).unwrap();
    // Info: (20261219 - Luphia) Every validator ends up holding receipts from at least three validators for the same S.
    wait("receipts exchanged", 60, || nodes.iter().all(|n| n.side.receipts(&h) >= 3)).await;
    wait("submission included", 60, || {
        n0.chain.store().reader().unwrap().tx_location(&h).ok().flatten().is_some()
    })
    .await;

    // Info: (20261219 - Luphia) The beacon of an epoch after the committee was set is produced by the validators' own shares.
    let epoch = |c: &Chain| {
        I::epochCall::abi_decode_returns(&view(c, &I::epochCall {}.abi_encode()).unwrap())
            .unwrap()
            .current
    };
    let start = epoch(&n0.chain);
    let target = start + 1;
    wait("beacon produced", 120, || {
        let e = epoch(&n0.chain);
        e > target
            || (e == target && {
                let b = I::beaconCall::abi_decode_returns(
                    &view(&n0.chain, &I::beaconCall { epoch: target }.abi_encode()).unwrap(),
                )
                .unwrap();
                b.value != B256::ZERO
            })
    })
    .await;
    let b = I::beaconCall::abi_decode_returns(
        &view(&n0.chain, &I::beaconCall { epoch: target }.abi_encode()).unwrap(),
    )
    .unwrap();
    assert_ne!(b.value, B256::ZERO, "beacon of epoch {target}");
    assert!(b.shares >= 3);
    // Info: (20261219 - Luphia) No validator was faulted: the submission was included in time.
    for v in vs.chunks(20) {
        assert_eq!(faults(&n0.chain, v), 0);
    }
}

/// Info: (20261219 - Luphia)
/// Every validator signs receipts for a submission and then drops it from its pool (never includes
/// it). Past the window their sidecars report the omission by themselves, and the protocol records
/// a fault against the producers that receipted and had room.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn validators_that_receipt_but_omit_are_reported_by_their_peers_sidecars() {
    let (nodes, _) = network(true, &["vinculum.inclusion_blocks=4"]).await;
    let n0 = &nodes[0];
    let sub =
        platform_tx(&n0.chain, I::promiseCall { commitment: keccak256(b"omitted") }.abi_encode());
    let h = keccak256(&sub);
    nodes[1].pool.add_raw(&sub, &HeadState(&nodes[1].chain.store().reader().unwrap())).unwrap();
    wait("receipts exchanged", 60, || nodes.iter().all(|n| n.side.receipts(&h) >= 3)).await;
    let vs = I::validatorSetCall::abi_decode_returns(
        &view(&n0.chain, &I::validatorSetCall {}.abi_encode()).unwrap(),
    )
    .unwrap();
    wait("omission reported", 90, || vs.chunks(20).any(|v| faults(&n0.chain, v) > 0)).await;
    assert!(
        n0.chain.store().reader().unwrap().tx_location(&h).unwrap().is_none(),
        "the submission was never included"
    );
    let faulted = vs.chunks(20).filter(|v| faults(&n0.chain, v) > 0).count();
    eprintln!("faulted validators: {faulted}/4");
    // Info: (20261219 - Luphia) A fault is recorded once per omission and validator.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(vs.chunks(20).all(|v| faults(&n0.chain, v) <= 1));
}

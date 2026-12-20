//! Info: (20261220 - Luphia)
//! Public bootstrap fixtures. Secrets are ephemeral and never written.
use alloy_primitives::{Address, B256, Bytes, U256};
use borg_node::mainnet::{FirstDirective, Manifest};
use borgchain_primitives::{Genesis, bls, genesis::BorgSeat};
use libp2p::identity::Keypair;

const ID: u64 = 99_432_001;

fn example() -> Manifest {
    let deal = borg_protocol::beacon::deal(&rand::random::<[u8; 32]>(), 4, 3).unwrap();
    let validators = std::array::from_fn(|_| {
        let key = bls::BlsSecretKey::random();
        let (account, binding) = bls::sign_binding(&rand::random(), ID, &key.public_key()).unwrap();
        BorgSeat {
            account,
            binding,
            bls_pubkey: key.public_key(),
            proof_of_possession: key.proof_of_possession(),
            peer_id: Keypair::generate_ed25519().public().to_peer_id().to_string(),
        }
    });
    Manifest {
        chain_id: ID,
        timestamp: 1_956_528_000,
        platform: Address::new(rand::random()),
        issuer: Address::new(rand::random()),
        bootnodes: std::array::from_fn(|i| {
            format!("/ip4/192.0.2.{}/udp/4720/quic-v1/p2p/{}", i + 1, validators[i].peer_id)
                .parse()
                .unwrap()
        }),
        validators,
        beacon_group: deal.group_key.into(),
        beacon_shares: std::array::from_fn(|i| deal.share_keys[i].into()),
        beacon_threshold: 3,
        proposal_bps: 2000,
        first_directive: FirstDirective::QuotaV1,
    }
}

#[test]
fn public_release_rebuilds_and_starts_without_minting() -> anyhow::Result<()> {
    borg_protocol::install();
    let m = example();
    let release = m.clone().build(ID)?;
    let rebuilt: Manifest = serde_json::from_slice(&serde_json::to_vec(&m)?)?;
    let other = rebuilt.build(ID)?;
    release.verify(&other.bytes, &other.fingerprint)?;
    let genesis = Genesis::from_json(std::str::from_utf8(&release.bytes)?)?;
    assert!(!genesis.dev && !genesis.starts_with_pow() && genesis.dev_validators.is_empty());
    assert!(borgchain_system::genesis_alloc(&genesis)?.values().all(|a| a.balance.is_zero()));
    for _ in 0..2 {
        let data = tempfile::tempdir()?;
        let chain = borgchain_chain::Chain::open(data.path(), &genesis)?;
        assert!(data.path().join("mdbx.dat").is_file());
        assert_eq!(chain.genesis_hash(), release.fingerprint.genesis_hash);
        assert_eq!(chain.head()?.state_root, release.fingerprint.state_root);
        assert_eq!(chain.phase()?.pos_epoch, Some(0));
        let c = borgchain::validator::committee_of(&chain, 0)?.unwrap();
        assert_eq!(c.committee.weights, vec![1; 4]);
        assert_eq!(c.fee_recipients, m.validators.each_ref().map(|v| v.account));
    }
    Ok(())
}

#[test]
fn refuses_test_keys_bad_domains_funding_and_stale_fingerprints() {
    let m = example();
    let reject = |mutator: fn(&mut Manifest)| {
        let mut bad = m.clone();
        mutator(&mut bad);
        assert!(bad.build(ID).is_err());
    };
    reject(|m| m.platform = borg_node::dev_address(borg_node::DEV_PLATFORM_KEY));
    reject(|m| m.issuer = "0x17F9eFB6778abf0CE77aA733bF0AFb5216b72dc3".parse().unwrap());
    reject(|m| m.platform = m.issuer);
    reject(|m| m.validators[0].account = m.issuer);
    reject(|m| m.validators[0] = m.validators[1].clone());
    reject(|m| m.validators[0].bls_pubkey = bls::dev_key(0).public_key());
    reject(|m| m.validators[0].binding = m.validators[1].binding.clone());
    reject(|m| m.validators[0].proof_of_possession = m.validators[1].proof_of_possession);
    reject(|m| m.bootnodes.swap(0, 1));
    reject(|m| m.beacon_shares.swap(1, 2));
    reject(|m| m.beacon_threshold = 2);
    reject(|m| m.proposal_bps = 10_001);
    assert!(m.clone().build(28_222).is_err());
    for id in [0, 1, 8017, 8018, 1337, 28_221, 28_222, 31_337] {
        let mut bad = m.clone();
        bad.chain_id = id;
        assert!(bad.build(id).is_err());
    }
    let r = m.build(ID).unwrap();
    let mut dev = r.genesis.clone();
    dev.dev = true;
    assert!(dev.validate().is_err());
    let mut funded = r.genesis.clone();
    funded.alloc.values_mut().next().unwrap().balance = U256::ONE;
    assert!(funded.validate().is_err());
    assert!(r.verify(&serde_json::to_vec(&funded).unwrap(), &r.fingerprint).is_err());
    let mut tampered = r.genesis.clone();
    tampered.extra_data = Bytes::from(vec![0; 32]);
    assert!(r.verify(&serde_json::to_vec(&tampered).unwrap(), &r.fingerprint).is_err());
    for i in 0..4 {
        let mut wrong = r.fingerprint.clone();
        match i {
            0 => wrong.genesis_hash = B256::ZERO,
            1 => wrong.state_root = B256::ZERO,
            2 => wrong.sha256 = B256::ZERO,
            _ => wrong.chain_id += 1,
        }
        assert!(r.verify(&r.bytes, &wrong).is_err());
    }
}

#[test]
#[ignore = "emit disposable public inputs to stdout, for refreshing the documentation fixture"]
fn sample_public_manifest() {
    println!("{}", serde_json::to_string_pretty(&example()).unwrap());
}

#[test]
fn published_rehearsal_pin_is_reproducible() -> anyhow::Result<()> {
    let manifest: Manifest =
        serde_json::from_str(include_str!("../../../genesis/borg-rehearsal.manifest.json"))?;
    let release = manifest.build(ID)?;
    let pin = serde_json::from_str(include_str!("../../../genesis/borg-rehearsal.pin.json"))?;
    release.verify(&release.bytes, &pin)
}

fn replay(blocks: u64) -> anyhow::Result<()> {
    use alloy_consensus::{SignableTransaction, TxEip1559, TxEnvelope};
    use alloy_network::TxSignerSync;
    use alloy_signer_local::PrivateKeySigner;
    use alloy_sol_types::SolCall;
    use borg_protocol::{PROTOCOL, abi::IBorgProtocol as I};
    use borgchain_chain::Chain;
    use borgchain_consensus::randao_msg;
    borg_protocol::install();
    let s = PrivateKeySigner::random();
    let mut m = example();
    m.platform = s.address();
    use borgchain_consensus::{
        BlsScheme, Cert, CommitProof, Qc, Scheme, ValidatorSet, bitmap, encode_cert, nil_hash,
        vote_msg,
    };
    let keys: [bls::BlsSecretKey; 4] = std::array::from_fn(|_| bls::BlsSecretKey::random());
    for (v, key) in m.validators.iter_mut().zip(&keys) {
        (v.account, v.binding) = bls::sign_binding(&rand::random(), ID, &key.public_key()).unwrap();
        v.bls_pubkey = key.public_key();
        v.proof_of_possession = key.proof_of_possession();
    }
    let scheme = BlsScheme::new(m.validators.iter().map(|v| v.bls_pubkey).collect(), &keys);
    let set = ValidatorSet::equal(4);
    let qc = |epoch, round, height, block| {
        let msg = vote_msg(ID, epoch, round, &block);
        let signers = [0u16, 1, 2];
        let sigs: Vec<_> = signers.iter().map(|&i| scheme.sign(i, &msg)).collect();
        Qc::<BlsScheme> {
            epoch,
            round,
            height,
            block,
            signers: bitmap::encode(&signers, 4),
            sig: scheme.aggregate(&sigs),
        }
    };
    let r = m.build(ID)?;
    let data = tempfile::tempdir()?;
    let a = Chain::open(data.path().join("a"), &r.genesis)?;
    let b = Chain::open(data.path().join("b"), &r.genesis)?;
    let tx = |chain_id, nonce| {
        let mut t = TxEip1559 {
            chain_id,
            nonce,
            gas_limit: 1_000_000,
            to: alloy_primitives::TxKind::Call(PROTOCOL),
            input: I::publishDirectiveCall {
                kind: 0,
                drone: Address::ZERO,
                version: 1,
                text: "Bootstrap rehearsal".into(),
            }
            .abi_encode()
            .into(),
            ..Default::default()
        };
        let sig = s.sign_transaction_sync(&mut t).unwrap();
        TxEnvelope::from(t.into_signed(sig))
    };
    for n in 1..=blocks {
        let parent = a.head()?.hash_slow();
        let round = (n - 1) % 14_400 + 1;
        let leader = set.leader(round) as usize;
        let account = r.manifest.validators[leader].account;
        let sig = keys[leader].sign(&randao_msg(ID, n));
        let extra = Bytes::from([round.to_be_bytes().as_slice(), sig.as_slice()].concat());
        let epoch = (n - 1) / 14_400;
        let cert = if n == 1 {
            vec![]
        } else if round == 1 {
            let child = nil_hash(epoch - 1, &parent, 14_401);
            encode_cert(&Cert::Epoch(CommitProof {
                qc: qc(epoch - 1, 14_400, n - 1, parent),
                child_qc: qc(epoch - 1, 14_401, n, child),
                child_header: vec![],
                nil_rounds: vec![14_401],
                committed: parent,
                committed_height: n - 1,
            }))
        } else {
            encode_cert(&Cert::Qc(qc(epoch, round - 1, n - 1, parent)))
        };
        let time = r.genesis.timestamp + 6 * n;
        let mut candidates = Vec::new();
        if n == 1 {
            assert!(
                a.build_on(
                    &parent,
                    [],
                    time,
                    r.manifest.validators[0].account,
                    extra.clone(),
                    vec![]
                )
                .is_err()
            );
            candidates.push((tx(28_222, 0), s.address()));
            let sign = |key: &[u8; 32], text: String| {
                borg_node::ceremony::first_directive(&r, key, 0, text)
            };
            let secret = s.to_bytes().0;
            assert!(sign(&rand::random(), "wrong key".to_owned()).is_err());
            assert!(sign(&secret, " ".into()).is_err());
            assert!(sign(&secret, "a".repeat(4097)).is_err());
            candidates.push((sign(&secret, "a".repeat(4096))?, s.address()));
            candidates.push((tx(ID, 1), s.address()));
        }
        if n == 2 {
            for invalid in [
                vec![],
                encode_cert(&Cert::Qc(qc(0, 1, 1, B256::ZERO))),
                encode_cert(&Cert::Qc(qc(1, 1, 1, parent))),
            ] {
                assert!(a.build_on(&parent, [], time, account, extra.clone(), invalid).is_err());
            }
        }
        let built = a.build_on(&parent, candidates, time, account, extra, cert.clone())?;
        let p = a.pending(&built.hash).unwrap();
        if n == 1 {
            assert_eq!(built.included.len(), 1, "{:?}", built.rejected);
            assert_eq!(built.rejected.len(), 2);
            assert!(p.executed.receipts[0].status());
        }
        b.verify_block(&built.header, p.executed.transactions.clone(), cert)?;
        a.commit_pending(&built.hash)?;
        b.commit_pending(&built.hash)?;
    }
    assert_eq!(a.head()?, b.head()?);
    let view = a.store().reader()?;
    let read = |key: U256| view.storage(&PROTOCOL, &B256::from(key.to_be_bytes::<32>())).unwrap();
    assert_eq!(read(borg_protocol::rewards::total(0, "feeBurn")), U256::ZERO);
    assert_eq!(read(borg_protocol::store::slot("borg.supply", &[])), U256::ZERO);
    if blocks >= 14_501 {
        for seat in 0..4 {
            assert_eq!(
                read(borg_protocol::rewards::member(0, seat, "proposals")),
                U256::from(3_600)
            );
            assert_eq!(
                read(borg_protocol::rewards::member(0, seat, "votes")),
                U256::from(if seat < 3 { 14_400 } else { 0 })
            );
        }
        assert_eq!(read(borg_protocol::rewards::total(0, "settlementBlock")), U256::from(14_501));
        assert_eq!(read(borg_protocol::rewards::total(0, "paid")), U256::ZERO);
        let next = borgchain::validator::committee_of(&a, 1)?.unwrap();
        assert_eq!(next.pubkeys, r.manifest.validators.each_ref().map(|v| v.bls_pubkey));
    }
    Ok(())
}

#[test]
fn free_first_directive_is_single_use_and_reexecutes_on_a_second_node() -> anyhow::Result<()> {
    replay(2)
}

#[test]
#[ignore = "two databases, 14,501 blocks with all 14,400 production slots"]
fn two_nodes_reproduce_a_full_zero_issuance_epoch() -> anyhow::Result<()> {
    replay(14_501)
}

#[test]
fn only_the_bound_seat_can_open_its_pinned_share() -> anyhow::Result<()> {
    use borg_node::ceremony::{Envelopes, distribute};
    let mut m = example();
    let secrets: [[u8; 32]; 4] = rand::random();
    for (v, k) in m.validators.iter_mut().zip(&secrets) {
        (v.account, v.binding) = bls::sign_binding(k, ID, &v.bls_pubkey).unwrap();
    }
    assert!(distribute(ID + 1, &m.validators).is_err());
    let mut seats = m.validators.clone();
    seats[2] = seats[3].clone();
    assert!(distribute(ID, &seats).is_err());
    let deal = distribute(ID, &m.validators)?;
    m.beacon_group = deal.beacon_group;
    m.beacon_shares = deal.beacon_shares;
    let r = m.build(ID)?;
    let output = serde_json::to_string(&deal)?;
    let mut restored: Envelopes = serde_json::from_str(&output)?;
    for (i, key) in secrets.iter().enumerate() {
        let share = restored.recover(&r, i, key)?;
        assert!(!output.contains(&hex::encode(*share)));
        assert!(!output.contains(&hex::encode(key)));
        assert!(restored.recover(&r, (i + 1) % 4, key).is_err());
    }
    restored.chain_id += 1;
    assert!(restored.recover(&r, 0, &secrets[0]).is_err());
    restored.chain_id = ID;
    restored.sealed.swap(0, 1);
    assert!(restored.recover(&r, 0, &secrets[0]).is_err());
    Ok(())
}

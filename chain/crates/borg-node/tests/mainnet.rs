//! Info: (20261220 - Luphia)
//! Public bootstrap fixtures. Secrets are ephemeral and never written.
use alloy_primitives::{Address, B256, Bytes, U256};
use borg_node::mainnet::{FirstDirective, Manifest};
use borgchain_primitives::{Genesis, bls, genesis::BorgSeat};
use libp2p::identity::Keypair;

const ID: u64 = 99_432_001;

fn example() -> Manifest {
    example_for(ID)
}

fn example_for(chain_id: u64) -> Manifest {
    let deal = borg_protocol::beacon::deal(&rand::random::<[u8; 32]>(), 4, 3).unwrap();
    let validators = std::array::from_fn(|_| {
        let key = bls::BlsSecretKey::random();
        let (account, binding) =
            bls::sign_binding(&rand::random(), chain_id, &key.public_key()).unwrap();
        BorgSeat {
            account,
            binding,
            bls_pubkey: key.public_key(),
            proof_of_possession: key.proof_of_possession(),
            peer_id: Keypair::generate_ed25519().public().to_peer_id().to_string(),
        }
    });
    Manifest {
        chain_id,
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

// Info: (20261231 - Luphia) CM-07 The isolated rehearsal rejects local and remote transaction payloads.
#[test]
fn transaction_free_profile_only_allows_empty_rehearsal_blocks() -> anyhow::Result<()> {
    use alloy_consensus::{Signed, TxEip1559, TxEnvelope};
    use borgchain_chain::Chain;
    borg_protocol::install();
    let dir = tempfile::tempdir()?;
    let other = example().build(ID)?;
    assert!(
        Chain::open(dir.path().join("ordinary"), &other.genesis)?.require_empty_blocks().is_err()
    );
    let release = example_for(99_432_002).build(99_432_002)?;
    let mut chain = Chain::open(dir.path().join("isolated"), &release.genesis)?;
    chain.require_empty_blocks()?;
    let payload: TxEnvelope =
        Signed::new_unhashed(TxEip1559::default(), alloy_primitives::Signature::test_signature())
            .into();
    let err =
        chain.build_block([(payload.clone(), Address::ZERO)], 1, Address::ZERO).err().unwrap();
    assert!(err.to_string().contains("rehearsal forbids transactions"));
    let head = chain.head()?;
    let err = chain.verify_block(&head, vec![payload], vec![]).err().unwrap();
    assert!(err.to_string().contains("rehearsal forbids transactions"));
    assert_eq!(head.number, 0);
    Ok(())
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

fn replay(blocks: u64, rotate: bool) -> anyhow::Result<()> {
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
    if rotate {
        let dir = data.path().join("a/consensus");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("halt-after"), "14399")?;
        assert!(Chain::open(data.path().join("a"), &r.genesis).is_err());
        std::fs::write(dir.join("halt-after"), "14400")?;
    }
    let mut a = Chain::open(data.path().join("a"), &r.genesis)?;
    let mut b = Chain::open(data.path().join("b"), &r.genesis)?;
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
    let replacement = bls::BlsSecretKey::random();
    let mut successor = example();
    let seat = &mut successor.validators[0];
    seat.bls_pubkey = replacement.public_key();
    seat.proof_of_possession = replacement.proof_of_possession();
    (seat.account, seat.binding) =
        bls::sign_binding(&rand::random(), ID, &seat.bls_pubkey).unwrap();
    let mut after = keys.clone();
    after[0] = replacement;
    let new_scheme = BlsScheme::new(after.iter().map(|k| k.public_key()).collect(), &after);
    let qc_after = |round, height, block| {
        let msg = vote_msg(ID, 1, round, &block);
        let signers = [0u16, 1, 2];
        let sigs = signers.map(|i| new_scheme.sign(i, &msg));
        Qc::<BlsScheme> {
            epoch: 1,
            round,
            height,
            block,
            signers: bitmap::encode(&signers, 4),
            sig: new_scheme.aggregate(&sigs),
        }
    };
    for n in 1..=blocks {
        let parent = a.head()?.hash_slow();
        let round = (n - 1) % 14_400 + 1;
        let leader = set.leader(round) as usize;
        let changed = rotate && n > 14400;
        let account = if changed && leader == 0 {
            seat.account
        } else {
            r.manifest.validators[leader].account
        };
        let sig = (if changed { &after } else { &keys })[leader].sign(&randao_msg(ID, n));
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
            encode_cert(&Cert::Qc(if changed {
                qc_after(round - 1, n - 1, parent)
            } else {
                qc(epoch, round - 1, n - 1, parent)
            }))
        };
        let time = r.genesis.timestamp + 6 * n;
        if rotate && n == 14401 {
            use borg_node::ceremony::{Rotation, RotationCertificate};
            let retirement = B256::repeat_byte(7);
            let proposal = Rotation {
                height: n - 1,
                finalized: parent,
                retirement,
                seat: 1,
                replacement: seat.clone(),
                endpoint: successor.bootnodes[0].clone(),
                group: successor.beacon_group,
                shares: successor.beacon_shares,
            };
            let msg = proposal.challenge(&r)?;
            let proof = RotationCertificate {
                proposal,
                signatures: [1, 2, 3].map(|i| keys[i].sign(&msg)),
                epoch_proof: cert.clone().into(),
            };
            let plan = || proof.authorize(&r, (n - 1, parent, retirement)).map(|v| v.1);
            assert!(a.halted_before(n));
            assert!(!a.halted_before(n - 1));
            assert!(a.build_on(&parent, [], time, account, extra.clone(), cert.clone()).is_err());
            a = a.with_rotation(plan()?)?;
            assert!(!a.halted_before(n));
            b = b.with_rotation(plan()?)?;
            assert_eq!(
                borgchain::validator::committee_of(&a, 0)?.unwrap().pubkeys[0],
                keys[0].public_key()
            );
            assert_eq!(
                borgchain::validator::committee_of(&a, 1)?.unwrap().pubkeys[0],
                after[0].public_key()
            );
        }
        if changed && leader == 0 {
            let old_sig = keys[0].sign(&randao_msg(ID, n));
            let old_extra =
                Bytes::from([round.to_be_bytes().as_slice(), old_sig.as_slice()].concat());
            assert!(
                b.build_on(
                    &parent,
                    [],
                    time,
                    r.manifest.validators[0].account,
                    old_extra,
                    cert.clone()
                )
                .is_err()
            );
        }
        if changed && n > 14401 {
            let stale = encode_cert(&Cert::Qc(qc(epoch, round - 1, n - 1, parent)));
            assert!(a.build_on(&parent, [], time, account, extra.clone(), stale).is_err());
        }
        // Info: (20261231 - Luphia) CM-07 Leave room for a finalized checkpoint before the first submission.
        let submit = if rotate { 14_404 } else { 1 };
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
        }
        if n == submit {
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
        if n == submit {
            assert_eq!(built.included.len(), 1, "{:?}", built.rejected);
            assert_eq!(built.rejected.len(), 2);
            assert!(p.executed.receipts[0].status());
        }
        b.verify_block(&built.header, p.executed.transactions.clone(), cert)?;
        if n == submit {
            let checked = b.pending(&built.hash).unwrap();
            assert_eq!(checked.executed.receipts, p.executed.receipts);
        }
        a.commit_pending(&built.hash)?;
        b.commit_pending(&built.hash)?;
    }
    assert_eq!(a.head()?, b.head()?);
    let view = a.store().reader()?;
    let read = |key: U256| view.storage(&PROTOCOL, &B256::from(key.to_be_bytes::<32>())).unwrap();
    assert_eq!(read(borg_protocol::rewards::total(0, "feeBurn")), U256::ZERO);
    assert_eq!(read(borg_protocol::store::slot("borg.supply", &[])), U256::ZERO);
    if rotate {
        let slot = borg_protocol::store::slot;
        assert_eq!(
            read(slot("borg.seat", &[r.manifest.validators[0].account.as_slice()])),
            U256::ZERO
        );
        assert_eq!(
            read(slot("borg.retired", &[r.manifest.validators[0].account.as_slice()])),
            U256::from(1)
        );
        assert_eq!(read(slot("borg.seat", &[seat.account.as_slice()])), U256::from(1));
        assert_eq!(read(slot("bc.version", &[])), U256::from(2));
        assert_ne!(read(slot("borg.rotation", &[])), U256::ZERO);
    }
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
    replay(2, false)
}

#[test]
#[ignore = "two databases, 14,501 blocks with all 14,400 production slots"]
fn two_nodes_reproduce_a_full_zero_issuance_epoch() -> anyhow::Result<()> {
    replay(14_501, false)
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

// Info: (20261231 - Luphia) CM-07 Reject a lost seat voting itself back and stale authorizations.
#[test]
fn first_rotation_requires_all_surviving_seats() -> anyhow::Result<()> {
    let mut m = example();
    let keys: [_; 4] = std::array::from_fn(|_| bls::BlsSecretKey::random());
    for (v, k) in m.validators.iter_mut().zip(&keys) {
        v.bls_pubkey = k.public_key();
        v.proof_of_possession = k.proof_of_possession();
        (v.account, v.binding) = bls::sign_binding(&rand::random(), ID, &v.bls_pubkey).unwrap();
    }
    let release = m.build(ID)?;
    let new = example();
    let block = B256::repeat_byte(1);
    let evidence = B256::repeat_byte(2);
    let mut rotation = borg_node::ceremony::Rotation {
        height: 42,
        finalized: block,
        retirement: evidence,
        seat: 2,
        replacement: new.validators[1].clone(),
        endpoint: new.bootnodes[1].clone(),
        group: new.beacon_group,
        shares: new.beacon_shares,
    };
    let msg = rotation.challenge(&release)?;
    let approvals = [0, 2, 3].map(|i| keys[i].sign(&msg));
    rotation.verify_approvals(&release, 42, block, evidence, &approvals)?;
    for i in [0, 1] {
        let mut wrong = approvals;
        wrong[1] = keys[i].sign(&msg);
        assert!(rotation.verify_approvals(&release, 42, block, evidence, &wrong).is_err());
    }
    assert!(rotation.verify_approvals(&release, 43, block, evidence, &approvals).is_err());
    assert!(rotation.verify_approvals(&release, 42, block, block, &approvals).is_err());
    // Info: (20261231 - Luphia) CM-07 The outgoing seats must prove a final boundary before switching.
    use borgchain_consensus::{
        BlsScheme, Cert, CommitProof, Qc, Scheme, bitmap, encode_cert, nil_hash, vote_msg,
    };
    let height = release.genesis.config.epoch_slots;
    rotation.height = height;
    let msg = rotation.challenge(&release)?;
    let approvals = [0, 2, 3].map(|i| keys[i].sign(&msg));
    let scheme =
        BlsScheme::new(release.manifest.validators.iter().map(|v| v.bls_pubkey).collect(), &keys);
    let quorum = |round, h, hash| {
        let indices = [0u16, 2, 3];
        let msg = vote_msg(ID, 0, round, &hash);
        let votes = indices.map(|i| scheme.sign(i, &msg));
        Qc::<BlsScheme> {
            epoch: 0,
            round,
            height: h,
            block: hash,
            signers: bitmap::encode(&indices, 4),
            sig: scheme.aggregate(&votes),
        }
    };
    let end = height + 1;
    let mut proof = CommitProof {
        qc: quorum(height, height, block),
        child_qc: quorum(end, end, nil_hash(0, &block, end)),
        nil_rounds: vec![end],
        child_header: vec![],
        committed: block,
        committed_height: height,
    };
    let checkpoint = (height, block, evidence);
    let raw = encode_cert(&Cert::Epoch(proof.clone()));
    let next = rotation.certified_successor(&release, checkpoint, &approvals, &raw)?;
    // Info: (20261231 - Luphia) CM-07 Exercise the exact command used by the release preflight.
    let public = tempfile::tempdir()?;
    let write = |name: &str, data: &[u8]| std::fs::write(public.path().join(name), data);
    write("manifest.json", &serde_json::to_vec(&release.manifest)?)?;
    write("genesis.json", &release.bytes)?;
    write("pin.json", &serde_json::to_vec(&release.fingerprint)?)?;
    let mut certificate = borg_node::ceremony::RotationCertificate {
        proposal: rotation,
        signatures: approvals,
        epoch_proof: raw.clone().into(),
    };
    let inspect = |c: &borg_node::ceremony::RotationCertificate, correct_digest: bool| {
        use sha2::{Digest, Sha256};
        let bytes = serde_json::to_vec(c)?;
        write("rotation.json", &bytes)?;
        let digest = if correct_digest { B256::from_slice(&Sha256::digest(&bytes)) } else { block };
        std::process::Command::new(env!("CARGO_BIN_EXE_borg-chain"))
            .current_dir(public.path())
            .args([
                "bootstrap",
                "inspect-rotation",
                "--manifest",
                "manifest.json",
                "--genesis",
                "genesis.json",
                "--release-pin",
                "pin.json",
                "--rotation",
                "rotation.json",
                "--rotation-sha256",
                &digest.to_string(),
            ])
            .output()
    };
    let inspected = inspect(&certificate, true)?;
    assert!(inspected.status.success(), "{}", String::from_utf8_lossy(&inspected.stderr));
    let result: serde_json::Value = serde_json::from_slice(&inspected.stdout)?;
    assert_eq!(result["height"], height);
    assert_eq!(result["digest"], serde_json::json!(alloy_primitives::keccak256(&msg)));
    assert_eq!(result["bootnodes"], serde_json::json!(next.bootnodes));
    assert!(!inspect(&certificate, false)?.status.success());
    certificate.signatures[0] = keys[1].sign(&msg);
    assert!(!inspect(&certificate, true)?.status.success());
    let mut rotation = certificate.proposal;
    assert_eq!(next.validators[1].bls_pubkey, rotation.replacement.bls_pubkey);
    assert!(next.validators.iter().all(|s| s.bls_pubkey != keys[1].public_key()));
    assert_eq!(release.manifest.validators[1].bls_pubkey, keys[1].public_key());
    let after = BlsScheme::new(next.validators.iter().map(|v| v.bls_pubkey).collect(), &[]);
    let vote = vote_msg(ID, 1, 1, &block);
    assert!(!after.verify(1, &vote, &keys[1].sign(&vote)));
    assert!(after.verify(0, &vote, &keys[0].sign(&vote)));
    assert!(rotation.certified_successor(&release, checkpoint, &approvals, &[]).is_err());
    for corrupt in [0, 1, 2, 3] {
        let mut bad = proof.clone();
        match corrupt {
            0 => bad.child_qc.sig = None,
            1 => bad.qc.round = u64::MAX,
            2 => bad.qc.epoch = 1,
            _ => bad.qc.signers = bitmap::encode(&[0, 1, 3], 4),
        }
        assert!(
            rotation
                .certified_successor(
                    &release,
                    checkpoint,
                    &approvals,
                    &encode_cert(&Cert::Epoch(bad))
                )
                .is_err()
        );
    }
    proof.committed_height -= 1;
    assert!(
        rotation
            .certified_successor(
                &release,
                checkpoint,
                &approvals,
                &encode_cert(&Cert::Epoch(proof))
            )
            .is_err()
    );
    rotation.replacement = release.manifest.validators[1].clone();
    rotation.endpoint = release.manifest.bootnodes[1].clone();
    assert!(rotation.challenge(&release).is_err());
    Ok(())
}

// Info: (20261231 - Luphia) CM-07 Real epoch length and two independently executed databases.
#[test]
#[ignore = "14,408 blocks with an epoch handoff"]
fn certified_epoch_handoff_rejects_original_seat() -> anyhow::Result<()> {
    replay(14408, true)
}

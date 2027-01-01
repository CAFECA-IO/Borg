use super::*;
use borgchain_primitives::bls::dev_key;

fn bls_set(n: usize) -> (Vec<BlsSecretKey>, Vec<BlsPublicKey>) {
    let sks: Vec<_> = (0..n as u32).map(dev_key).collect();
    let pks = sks.iter().map(|k| k.public_key()).collect();
    (sks, pks)
}

fn qc_for(
    sks: &[BlsSecretKey],
    scheme: &BlsScheme,
    epoch: u64,
    round: u64,
    block: B256,
    height: u64,
    signers: &[u16],
) -> Qc<BlsScheme> {
    let msg = vote_msg(8017, epoch, round, &block);
    let sigs: Vec<_> = signers.iter().map(|i| sks[*i as usize].sign(&msg)).collect();
    Qc {
        epoch,
        round,
        block,
        height,
        signers: bitmap::encode(signers, sks.len()),
        sig: scheme.aggregate(&sigs),
    }
}

#[test]
fn bls_qc_and_tc_verify() {
    let (sks, pks) = bls_set(4);
    let set = ValidatorSet::equal(4);
    let g = B256::repeat_byte(9);
    let block = B256::repeat_byte(1);
    let scheme = BlsScheme::new(pks.clone(), &[]);
    let qc = qc_for(&sks, &scheme, 2, 3, block, 2, &[0, 1, 3]);
    assert!(qc.verify(&scheme, &set, 8017, 2, &g));
    // Info: (20261219 - Luphia) Other epoch: rounds restart each epoch, so signatures are epoch-bound.
    assert!(!qc.verify(&scheme, &set, 8017, 3, &g));
    let mut relabeled = qc.clone();
    relabeled.epoch = 3;
    assert!(!relabeled.verify(&scheme, &set, 8017, 3, &g));
    // Info: (20261219 - Luphia) Two signers are not a quorum of four.
    let mut weak = qc.clone();
    weak.signers = bitmap::encode(&[0, 1], 4);
    assert!(!weak.verify(&scheme, &set, 8017, 2, &g));
    // Info: (20261219 - Luphia) Wrong chain id.
    assert!(!qc.verify(&scheme, &set, 1, 2, &g));
    // Info: (20261219 - Luphia) Anchor certificates only for the anchor.
    assert!(Qc::<BlsScheme>::anchor(2, g, 10).verify(&scheme, &set, 8017, 2, &g));
    assert!(!Qc::<BlsScheme>::anchor(2, block, 10).verify(&scheme, &set, 8017, 2, &g));

    let entries: Vec<_> = [0u16, 2, 3]
        .iter()
        .map(|i| (*i, 3u64, sks[*i as usize].sign(&timeout_msg(8017, 2, 4, 3))))
        .collect();
    let tc = Tc { epoch: 2, round: 4, high_qc: qc.clone(), entries };
    assert!(tc.verify(&scheme, &set, 8017, 2, &g));
    let mut lying = tc.clone();
    lying.entries[0].1 = 2; // Info: (20261219 - Luphia) claims a lower QC than it signed
    assert!(!lying.verify(&scheme, &set, 8017, 2, &g));
}

#[test]
fn weighted_seats_set_quorum_and_leaders() {
    // Info: (20261219 - Luphia) member 0 holds 3 seats, members 1 and 2 one each
    let set = ValidatorSet::from_seats(3, vec![0, 1, 0, 2, 0]);
    assert_eq!(set.weights, vec![3, 1, 1]);
    assert!(set.is_quorum(set.weight_of(&[0, 1])), "4 of 5 seats");
    assert!(!set.is_quorum(set.weight_of(&[1, 2])));
    assert!(!set.is_quorum(set.weight_of(&[0])), "3 of 5 seats is not > 2/3");
    let leaders: Vec<_> = (0..5).map(|r| set.leader(r)).collect();
    assert_eq!(leaders, vec![0, 1, 0, 2, 0]);
}

#[test]
fn commit_proofs_real_and_nil_children() {
    let (sks, pks) = bls_set(4);
    let set = ValidatorSet::equal(4);
    let anchor = B256::repeat_byte(9);
    let scheme = BlsScheme::new(pks, &[]);
    // Info: (20261219 - Luphia) Real child: header binds it to the parent.
    let parent = B256::repeat_byte(5);
    let child = alloy_consensus::Header { parent_hash: parent, number: 8, ..Default::default() };
    let rlp = alloy_rlp::encode(&child);
    let child_hash = keccak256(&rlp);
    let proof = CommitProof {
        qc: qc_for(&sks, &scheme, 1, 6, parent, 7, &[0, 1, 2]),
        child_qc: qc_for(&sks, &scheme, 1, 7, child_hash, 8, &[1, 2, 3]),
        child_header: rlp.clone(),
        nil_rounds: vec![],
        committed: parent,
        committed_height: 7,
    };
    assert_eq!(proof.verify(&scheme, &set, 8017, &anchor), Some(parent));
    let mut gap = proof.clone();
    gap.child_qc = qc_for(&sks, &scheme, 1, 8, child_hash, 8, &[1, 2, 3]);
    assert_eq!(gap.verify(&scheme, &set, 8017, &anchor), None, "rounds must be consecutive");

    // Info: (20261219 - Luphia) Epoch end at height 10 (X): nil n1 (round 12) on X, nil n2 (round 13) on n1.
    let x = B256::repeat_byte(0x10);
    let n1 = nil_hash(1, &x, 12);
    let n2 = nil_hash(1, &n1, 13);
    let nil_proof = CommitProof {
        qc: qc_for(&sks, &scheme, 1, 12, n1, 11, &[0, 1, 2]),
        child_qc: qc_for(&sks, &scheme, 1, 13, n2, 12, &[0, 1, 3]),
        child_header: vec![],
        nil_rounds: vec![12, 13],
        committed: x,
        committed_height: 10,
    };
    assert_eq!(nil_proof.verify(&scheme, &set, 8017, &anchor), Some(x));
    let mut other = nil_proof.clone();
    other.committed = B256::repeat_byte(0x11);
    assert_eq!(
        other.verify(&scheme, &set, 8017, &anchor),
        None,
        "nil chain must hang off the committed block"
    );
    // Info: (20261219 - Luphia) X directly certified, nil child in the next round.
    let n = nil_hash(1, &x, 11);
    let direct = CommitProof {
        qc: qc_for(&sks, &scheme, 1, 10, x, 10, &[0, 1, 2]),
        child_qc: qc_for(&sks, &scheme, 1, 11, n, 11, &[0, 1, 2]),
        child_header: vec![],
        nil_rounds: vec![11],
        committed: x,
        committed_height: 10,
    };
    assert_eq!(direct.verify(&scheme, &set, 8017, &anchor), Some(x));

    // Info: (20261219 - Luphia) Certificates round-trip and expose their votes.
    let cert = Cert::Epoch(direct.clone());
    let bytes = encode_cert(&cert);
    assert_eq!(decode_cert::<BlsScheme>(&bytes).map(|c| encode_cert(&c)), Some(bytes.clone()));
    assert_eq!(cert_votes(&bytes), (1, 10, direct.qc.signers.clone()));
    assert!(encode_cert(&Cert::Qc(Qc::<BlsScheme>::genesis(anchor))).is_empty());
    assert_eq!(cert_votes(&[]), (0, 0, vec![]));
}

#[test]
fn messages_roundtrip_on_the_wire() {
    let (sks, pks) = bls_set(4);
    let scheme = BlsScheme::new(pks, &[sks[1].clone(), sks[3].clone()]);
    assert_eq!(scheme.signers(), vec![1, 3]);
    let v: Message<BlsScheme> = Message::Vote(Vote {
        epoch: 0,
        round: 5,
        block: B256::repeat_byte(3),
        height: 4,
        signer: 1,
        sig: scheme.sign(1, &vote_msg(8017, 0, 5, &B256::repeat_byte(3))),
    });
    let bytes = encode(&v);
    assert_eq!(decode::<BlsScheme>(&bytes).map(|m| encode(&m)), Some(bytes.clone()));
    assert!(decode::<BlsScheme>(&[0xff, 0x00]).is_none());
}

#[test]
fn bitmap_roundtrip() {
    let s = [0u16, 7, 8, 511];
    assert_eq!(bitmap::decode(&bitmap::encode(&s, 512)), s.to_vec());
    assert_eq!(bitmap::encode(&s, 512).len(), 64);
}

/// Info: (20261219 - Luphia)
/// The next leader checks a quorum of votes as one aggregate; a forged vote costs it the
/// fallback to per-vote checks but neither blocks the QC nor gets into it, even when the forgery
/// arrives before the genuine vote of the same signer.
#[test]
fn votes_are_checked_as_one_aggregate_and_forgeries_are_dropped() {
    let (sks, pks) = bls_set(4);
    let validators = ValidatorSet::equal(4);
    let genesis = B256::repeat_byte(1);
    let leader2 = validators.leader(2);
    let scheme = BlsScheme::new(pks.clone(), &sks[leader2 as usize..=leader2 as usize]);
    let cfg = Config::genesis(8017, validators, Some(leader2), genesis, 1000);
    let mut engine = Engine::new(cfg, scheme);
    let _ = engine.start();
    let block = B256::repeat_byte(9);
    let msg = vote_msg(8017, 0, 1, &block);
    let vote = |signer: u16, sig| {
        Message::Vote(Vote { epoch: 0, round: 1, block, height: 1, signer, sig })
    };
    let others: Vec<u16> = (0..4u16).filter(|i| *i != leader2).collect();
    // Info: (20261219 - Luphia) A forgery for the first signer arrives first (signed with the wrong key).
    let forged = sks[others[1] as usize].sign(&msg);
    let _ = engine.on_message(vote(others[0], forged));
    let _ = engine.on_message(vote(others[1], sks[others[1] as usize].sign(&msg)));
    let _ = engine.on_message(vote(others[2], sks[others[2] as usize].sign(&msg)));
    assert_eq!(engine.high_qc().round, 0, "the forged vote kept this from being a quorum");
    // Info: (20261219 - Luphia) The genuine vote of the same signer still counts.
    let _ = engine.on_message(vote(others[0], sks[others[0] as usize].sign(&msg)));
    let qc = engine.high_qc().clone();
    assert_eq!((qc.round, qc.block), (1, block));
    let signers = bitmap::decode(&qc.signers);
    assert_eq!(signers, others);
    let check = BlsScheme::new(pks, &[]);
    assert!(check.verify_aggregate(&signers, &msg, qc.sig.as_ref().unwrap()));
}

/// Info: (20261219 - Luphia)
/// Runs a single engine that holds every seat until `done` or `steps` actions; returns whether
/// it asked to fetch a block.
fn drive(
    engine: &mut Engine<BlsScheme>,
    mut queue: std::collections::VecDeque<Action<BlsScheme>>,
    done: impl Fn(&Engine<BlsScheme>) -> bool,
) -> bool {
    let mut fetched = false;
    for _ in 0..10_000 {
        if done(engine) {
            break;
        }
        let Some(a) = queue.pop_front() else { break };
        let out = match a {
            Action::Broadcast(m) | Action::SendTo(_, m) => engine.on_message(m),
            Action::Validate(p) => engine.on_validated(p.block.hash, true),
            Action::Propose { round, qc, tc } => {
                let hash =
                    alloy_primitives::keccak256([&round.to_be_bytes()[..], &qc.block[..]].concat());
                let block = BlockInfo { hash, parent: qc.block, round, height: qc.height + 1 };
                engine.on_proposed(block, qc, tc, Vec::new())
            }
            Action::FetchBlock(_) => {
                fetched = true;
                Vec::new()
            }
            _ => Vec::new(),
        };
        queue.extend(out);
    }
    fetched
}

/// Info: (20261219 - Luphia)
/// A restarted validator keeps committing: the blocks above its last committed one are part of
/// its persisted state, so a new certificate can be walked back to it. (Phase B checkpoint rounds
/// are not in mined headers, so a node that forgot them could not fetch them back.)
#[test]
fn resumed_engine_commits_without_refetching_uncommitted_blocks() {
    let (sks, pks) = bls_set(4);
    let genesis = B256::repeat_byte(1);
    let cfg = || {
        let mut c = Config::genesis(8017, ValidatorSet::equal(4), None, genesis, 1000);
        c.me = vec![0, 1, 2, 3];
        c
    };
    let mut e = Engine::new(cfg(), BlsScheme::new(pks.clone(), &sks));
    let start = e.start().into();
    drive(&mut e, start, |e| e.committed().height >= 5);
    let saved = e.persisted();
    assert!(!saved.blocks.is_empty(), "the certified block above the committed one is kept");
    let json = serde_json::to_vec(&saved).unwrap();
    let restored: Persisted<BlsScheme> = serde_json::from_slice(&json).unwrap();

    let committed = saved.committed.height;
    let mut resumed = Engine::resume(cfg(), BlsScheme::new(pks.clone(), &sks), restored);
    let start = resumed.start().into();
    let fetched = drive(&mut resumed, start, |e| e.committed().height > committed + 2);
    assert!(!fetched, "nothing had to be fetched");
    assert!(resumed.committed().height > committed + 2);

    // Info: (20261219 - Luphia) State written by the previous release (no `blocks`): the same walk needs a fetch.
    let mut old = saved.clone();
    old.blocks.clear();
    let mut forgetful = Engine::resume(cfg(), BlsScheme::new(pks, &sks), old);
    let start = forgetful.start().into();
    assert!(drive(&mut forgetful, start, |e| e.committed().height > committed + 2));
}

// Info: (20261231 - Luphia) CM-07 A refused signature must never reach local QC aggregation.
#[test]
fn a_refused_vote_does_not_count_even_when_the_proposer_is_the_next_leader() {
    #[derive(Debug)]
    struct Gate(bool, Arc<std::sync::Mutex<Vec<SignKind>>>);
    impl SignGuard for Gate {
        fn allow(&self, kind: SignKind, epoch: u64, round: u64, _: &[u8]) -> bool {
            assert_eq!((epoch, round), (0, 1));
            self.1.lock().unwrap().push(kind);
            self.0 && kind == SignKind::Proposal
        }
    }
    let genesis = B256::repeat_byte(1);
    let block = BlockInfo { hash: B256::repeat_byte(2), parent: genesis, round: 1, height: 1 };
    for proposal_allowed in [false, true] {
        let trace = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (sks, pks) = bls_set(1);
        let scheme = BlsScheme::new(pks, if proposal_allowed { &sks } else { &[] });
        let cfg = Config::genesis(8017, ValidatorSet::equal(1), Some(0), genesis, 1000);
        let mut engine =
            Engine::new(cfg, scheme).with_sign_guard(Gate(proposal_allowed, trace.clone()));
        engine.start();
        let actions = engine.on_proposed(block.clone(), Qc::genesis(genesis), None, vec![]);
        assert_eq!(
            actions.iter().any(|a| matches!(a, Action::Broadcast(Message::Proposal(_)))),
            proposal_allowed
        );
        assert_eq!(engine.high_qc().round, 0);
        assert!(
            !engine
                .on_timeout(1)
                .iter()
                .any(|a| matches!(a, Action::Broadcast(_) | Action::SendTo(..)))
        );
        let mut expected = vec![SignKind::Proposal];
        if proposal_allowed {
            expected.push(SignKind::Vote);
        }
        expected.push(SignKind::Timeout);
        assert_eq!(*trace.lock().unwrap(), expected);
    }
}

// Info: (20270101 - Luphia) Borg patch CM-03. Reproduce two restart groups at the same QC.
#[test]
fn pinned_restart_waits_on_unfinished_votes_without_reproposing() {
    let (sks, pks) = bls_set(4);
    let scheme = BlsScheme::new(pks.clone(), &[]);
    let anchor = B256::repeat_byte(1);
    let qc = qc_for(&sks, &scheme, 0, 21, B256::repeat_byte(2), 17, &[0, 1, 3]);
    let mut engines = Vec::new();
    let mut timeouts = Vec::new();
    for (member, last) in [21, 22, 22, 21].into_iter().enumerate() {
        let cfg = Config::genesis(8017, ValidatorSet::equal(4), Some(member as u16), anchor, 1000);
        let mut saved = Engine::new(cfg.clone(), scheme.clone()).persisted();
        saved.high_qc = qc.clone();
        saved.last_voted = last;
        let signer = BlsScheme::new(pks.clone(), &sks[member..=member]);
        let mut e = Engine::resume(cfg, signer, saved).with_pinned_recovery();
        let start = e.start();
        assert_eq!(e.round(), 22);
        if last == 22 {
            assert!(matches!(start.as_slice(), [Action::ScheduleTimeout { round: 22, .. }]));
            let block =
                BlockInfo { hash: B256::repeat_byte(3), parent: qc.block, round: 22, height: 18 };
            assert!(e.on_proposed(block, qc.clone(), None, vec![]).is_empty());
        }
        for a in e.on_timeout(22) {
            if let Action::Broadcast(t @ Message::Timeout(_)) = a {
                timeouts.push(t);
            }
        }
        engines.push(e);
    }
    assert_eq!(timeouts.len(), 4);
    for e in &mut engines {
        for t in &timeouts {
            e.on_message(t.clone());
        }
        assert_eq!(e.round(), 23);
        assert_eq!(e.persisted().last_voted, 22);
        assert_eq!(serde_json::to_vec(e.high_qc()).unwrap(), serde_json::to_vec(&qc).unwrap());
    }
}

// Info: (20270101 - Luphia) Borg patch CM-07. No vote, proposal or commit on two timeouts.
#[test]
fn late_seat_joins_only_verified_distinct_timeouts_and_still_requires_a_quorum() {
    let (sks, pks) = bls_set(4);
    let anchor = B256::repeat_byte(1);
    let cfg = Config::genesis(8017, ValidatorSet::equal(4), Some(0), anchor, 1000);
    let fresh = || Engine::new(cfg.clone(), BlsScheme::new(pks.clone(), &sks[..1]));
    let timeout = |i: u16, id| {
        Message::Timeout(Timeout {
            epoch: 0,
            round: 23,
            high_qc: Qc::anchor(0, anchor, 0),
            signer: i,
            sig: sks[i as usize].sign(&timeout_msg(id, 0, 23, 0)),
            last_tc: None,
        })
    };
    let mut ordinary = fresh();
    ordinary.start();
    let mut e = fresh().with_pinned_recovery();
    e.start();
    for message in [timeout(1, 8017), timeout(1, 8017), timeout(2, 8018)] {
        assert!(e.on_message(message).is_empty());
        assert_eq!(e.round(), 1);
    }
    for i in [1, 2] {
        ordinary.on_message(timeout(i, 8017));
    }
    assert_eq!(ordinary.round(), 1);
    let acts = e.on_message(timeout(2, 8017));
    assert!(
        acts.iter().any(|a| matches!(a, Action::Broadcast(Message::Timeout(t)) if t.round == 23))
    );
    assert!(acts.iter().all(|a| matches!(
        a,
        Action::ScheduleTimeout { .. }
            | Action::Broadcast(Message::Timeout(_))
            | Action::Propose { round: 24, tc: Some(_), .. }
    )));
    assert_eq!(e.round(), 24);
    assert_eq!(e.persisted().last_voted, 23);
    assert_eq!(e.high_qc().round, 0);
    assert_eq!(e.committed().height, 0);
    assert!(e.on_timeout(23).is_empty());
}

// Info: (20270102 - Luphia) Borg patch CM-03. Two lagging validators, one ahead, one offline.
#[test]
fn pinned_restart_retains_only_a_verified_certificate_for_the_last_vote() {
    let (sks, pks) = bls_set(4);
    let anchor = B256::repeat_byte(1);
    let cfg = |i| Config::genesis(8017, ValidatorSet::equal(4), Some(i), anchor, 1000);
    let signer = |i: usize| BlsScheme::new(pks.clone(), &sks[i..=i]);
    let mut ahead = Engine::new(cfg(2), signer(2)).with_pinned_recovery();
    ahead.start();
    for i in [0, 1, 2] {
        ahead.on_message(Message::Timeout(Timeout {
            epoch: 0,
            round: 1,
            high_qc: Qc::anchor(0, anchor, 0),
            signer: i,
            sig: sks[i as usize].sign(&timeout_msg(8017, 0, 1, 0)),
            last_tc: None,
        }));
    }
    ahead.on_timeout(2);
    let encoded = serde_json::to_vec(&ahead.persisted()).unwrap();
    let restore = |saved| Engine::resume(cfg(2), signer(2), saved).with_pinned_recovery();
    let mut recovered = restore(serde_json::from_slice(&encoded).unwrap());
    assert!(matches!(recovered.start().as_slice(), [Action::ScheduleTimeout { round: 2, .. }]));
    let message = recovered
        .on_timeout(2)
        .into_iter()
        .find_map(|a| match a {
            Action::Broadcast(Message::Timeout(t)) if t.last_tc.is_some() => Some(t),
            _ => None,
        })
        .expect("the two remaining validators must be able to follow");
    for i in [0, 1] {
        let mut peer = Engine::new(cfg(i), signer(i as usize)).with_pinned_recovery();
        peer.start();
        peer.on_timeout(1);
        peer.on_message(Message::Timeout(message.clone()));
        assert_eq!(peer.round(), 2);
        assert_eq!(peer.committed().height, 0);
    }
    for mode in 0..4 {
        let mut saved = ahead.persisted();
        let tc = saved.entry_tc.as_mut().unwrap();
        match mode {
            0 => tc.entries.truncate(2),
            1 => tc.entries[0].2 = sks[0].sign(&timeout_msg(8018, 0, 1, 0)),
            2 => saved.last_voted = 3,
            _ => saved.entry_tc = None,
        }
        let data = serde_json::to_vec(&saved).unwrap();
        if mode == 3 {
            assert!(!String::from_utf8_lossy(&data).contains("entry_tc"));
        }
        let mut resumed = restore(serde_json::from_slice(&data).unwrap());
        resumed.start();
        assert!(resumed.persisted().entry_tc.is_none());
        assert_eq!(resumed.round(), saved.last_voted);
    }
}

// Info: (20270102 - Luphia) Borg patch CM-03. Retries back off, only TCs for our current round count.
#[test]
fn weighted_timers_separate_same_round_retries_from_progress() {
    let (sks, pks) = bls_set(4);
    let anchor = B256::repeat_byte(1);
    let weighted = ValidatorSet::from_seats(4, vec![0, 1, 2, 3, 3]);
    let fresh = |set| {
        let cfg = Config::genesis(8017, set, Some(0), anchor, 1000);
        Engine::new(cfg, BlsScheme::new(pks.clone(), &sks[..1]))
    };
    let timeout = |i: u16, round| {
        Message::Timeout(Timeout {
            epoch: 0,
            round,
            high_qc: Qc::anchor(0, anchor, 0),
            signer: i,
            sig: sks[i as usize].sign(&timeout_msg(8017, 0, round, 0)),
            last_tc: None,
        })
    };
    let mut e = fresh(weighted.clone()).with_weighted_pacing();
    e.start();
    for wait in [2000, 4000, 8000, 8000] {
        e.on_timeout(1);
        assert_eq!(e.round_timeout_ms(), wait);
        e.on_message(timeout(1, 1));
        assert_eq!(e.round(), 1);
    }
    for round in 1..=10 {
        if round > 1 {
            e.on_timeout(round);
        }
        for signer in [1, 3] {
            e.on_message(timeout(signer, round));
        }
        assert_eq!(e.round(), round + 1);
        let after = e.round_timeout_ms();
        assert_eq!(after, 1000 << (round / 3).min(3));
        for signer in [1, 3] {
            e.on_message(timeout(signer, round));
        }
        assert_eq!(e.round_timeout_ms(), after);
    }
    for mut original in [
        fresh(weighted.clone()),
        fresh(weighted.clone()).with_weighted_pacing().with_pinned_recovery(),
        fresh(weighted).with_pinned_recovery().with_weighted_pacing(),
        fresh(ValidatorSet::equal(4)).with_weighted_pacing(),
    ] {
        original.start();
        original.on_timeout(1);
        for i in [1, 3] {
            original.on_message(timeout(i, 1));
        }
        assert_eq!(original.round(), 2);
        assert_eq!(original.round_timeout_ms(), 2000);
    }
}

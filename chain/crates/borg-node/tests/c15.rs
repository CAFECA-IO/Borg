//! Info: (20261219 - Luphia)
//! Chain C1.5 acceptance, protocol side (CHAIN.md §4.5, §6): Vinculum repositories, refs, commit
//! metadata, genome binding, two-phase commits and object blocks. The git side
//! (`git-remote-borg`, cloning and rebirth) is tested in the body's `borg-vinculum`.

use alloy_primitives::{Address, B256, Bytes, U256, keccak256};
use borg_node::GenesisArgs;
use borg_protocol::abi::IBorgProtocol as I;
use borg_protocol::vinculum::{REPO_CODE, REPO_GENOME, commitment, pack_refs, repo_id};
use serde_json::json;

mod common;
use common::*;

fn oid(n: u8) -> B256 {
    B256::repeat_byte(n)
}

fn create(
    n: &Net,
    k: &alloy_signer_local::PrivateKeySigner,
    name: &str,
    private: bool,
    free: bool,
) -> Result<bool, String> {
    n.proto(
        k,
        I::createRepoCall {
            name: name.into(),
            kind: REPO_CODE,
            isPrivate: private,
            license: "MIT".into(),
            root: B256::ZERO,
            rootTree: B256::ZERO,
        },
        free,
    )
}

#[allow(clippy::too_many_arguments)]
fn set_refs(
    n: &Net,
    k: &alloy_signer_local::PrivateKeySigner,
    repo: B256,
    expected: B256,
    manifest: B256,
    refs: &[(&str, B256)],
    commits: &[B256],
    free: bool,
) -> Result<bool, String> {
    n.proto(
        k,
        I::setRefsCall {
            repo,
            expected,
            manifest,
            refs: pack_refs(refs).into(),
            commits: commits.iter().flat_map(|c| c.0).collect::<Vec<u8>>().into(),
        },
        free,
    )
}

fn drone(n: &Net) -> alloy_signer_local::PrivateKeySigner {
    let d = fresh();
    assert!(n.register(&d, fresh().address(), keccak256(fresh().address())).unwrap());
    d
}

/// Info: (20261219 - Luphia)
/// Public repository: owner and maintainers move refs with compare-and-swap; commits get metadata;
/// a private repository registers only its manifest.
#[test]
fn repositories_refs_and_commit_metadata() {
    let n = Net::new(GenesisArgs::dev(100));
    n.block();
    let h = human();
    assert!(create(&n, &h, "borg-tools", false, false).unwrap());
    assert!(!create(&n, &h, "borg-tools", false, false).unwrap(), "same name twice");
    assert!(!create(&n, &h, "Bad Name", false, false).unwrap());
    let id = repo_id(h.address(), "borg-tools");
    let r = n.call(I::repoCall { id });
    assert_eq!(
        (r.owner, r.kind, r.isPrivate, r.name.as_str()),
        (h.address(), REPO_CODE, false, "borg-tools")
    );

    let m1 = oid(0x11);
    assert!(
        set_refs(&n, &h, id, B256::ZERO, m1, &[("refs/heads/main", oid(1))], &[oid(1)], false)
            .unwrap()
    );
    assert_eq!(n.call(I::repoRefCall { id, name: "refs/heads/main".into() }), oid(1));
    let meta = n.call(I::commitMetaCall { oid: oid(1) });
    assert_eq!((meta.repo, meta.author), (id, h.address()));
    assert!(meta.blockNumber > 0);
    assert_eq!(n.call(I::repoCall { id }).manifest, m1);

    // Info: (20261219 - Luphia) A stale `expected` (someone pushed in between) is refused.
    assert!(
        !set_refs(&n, &h, id, B256::ZERO, oid(0x12), &[("refs/heads/main", oid(2))], &[], false)
            .unwrap()
    );
    assert_eq!(n.call(I::repoRefCall { id, name: "refs/heads/main".into() }), oid(1));
    // Info: (20261219 - Luphia) Invalid ref names are refused.
    assert!(!set_refs(&n, &h, id, m1, oid(0x12), &[("HEAD", oid(2))], &[], false).unwrap());

    // Info: (20261219 - Luphia) Strangers cannot push; maintainers can.
    let other = fresh();
    let p = platform();
    assert!(n.exec(&p, other.address(), nanite(10), vec![], false).unwrap());
    assert!(
        !set_refs(&n, &other, id, m1, oid(0x13), &[("refs/heads/x", oid(3))], &[], false).unwrap()
    );
    assert!(
        n.proto(&h, I::setMaintainerCall { repo: id, who: other.address(), allowed: true }, false)
            .unwrap()
    );
    assert!(
        set_refs(
            &n,
            &other,
            id,
            m1,
            oid(0x13),
            &[("refs/heads/x", oid(3))],
            &[oid(3), oid(1)],
            false
        )
        .unwrap()
    );
    assert_eq!(n.call(I::commitMetaCall { oid: oid(3) }).author, other.address());
    assert_eq!(
        n.call(I::commitMetaCall { oid: oid(1) }).author,
        h.address(),
        "first push keeps the metadata"
    );

    // Info: (20261219 - Luphia) Private: only the manifest (the hash of the encrypted refs).
    assert!(create(&n, &h, "notes", true, false).unwrap());
    let pid = repo_id(h.address(), "notes");
    assert!(
        !set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[("refs/heads/main", oid(4))], &[], false)
            .unwrap()
    );
    assert!(!set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[], &[oid(4)], false).unwrap());
    assert!(set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[], &[], false).unwrap());
    assert_eq!(n.call(I::repoCall { id: pid }).manifest, oid(0x21));

    // Info: (20261219 - Luphia) Errata (M3): the owner or a maintainer withdraws a published commit, once, with a reason.
    let retract =
        |k: &alloy_signer_local::PrivateKeySigner, repo: B256, commit: B256, why: &str| {
            n.proto(k, I::retractCall { repo, commit, reason: why.into() }, false).unwrap()
        };
    let stranger = fresh();
    assert!(n.exec(&p, stranger.address(), nanite(10), vec![], false).unwrap());
    assert!(!retract(&stranger, id, oid(1), "x"), "a stranger");
    assert!(!retract(&h, id, oid(9), "unknown commit"));
    assert!(!retract(&h, id, oid(1), " "), "no reason");
    assert!(!retract(&h, pid, oid(1), "private"));
    assert!(!n.call(I::retractedCall { repo: id, commit: oid(1) }).withdrawn);
    assert!(retract(&other, id, oid(1), "computes VAT on the wrong base"));
    assert!(!retract(&h, id, oid(1), "again"));
    let r = n.call(I::retractedCall { repo: id, commit: oid(1) });
    assert!(r.withdrawn && r.blockNumber > 0);
    assert_eq!(r.reason, "computes VAT on the wrong base");
}

/// Info: (20261219 - Luphia)
/// A genome repository starts from a registered seed; its first commit is bound to one account, so
/// another account registering the same history is refused.
#[test]
fn genome_history_belongs_to_one_account() {
    let n = Net::new(GenesisArgs::dev(100));
    n.block();
    let seed_tree = oid(0x5e);
    let root = oid(0xa1);
    let genome = |k: &alloy_signer_local::PrivateKeySigner, root: B256, tree: B256| {
        n.proto(
            k,
            I::createRepoCall {
                name: "genome".into(),
                kind: REPO_GENOME,
                isPrivate: true,
                license: String::new(),
                root,
                rootTree: tree,
            },
            true,
        )
    };
    let a = drone(&n);
    // Info: (20261219 - Luphia) Only seeds the platform registered start a genome.
    assert!(!genome(&a, root, seed_tree).unwrap());
    assert!(!n.proto(&a, I::addSeedCall { tree: seed_tree }, true).unwrap_or(false));
    assert!(n.proto(&platform(), I::addSeedCall { tree: seed_tree }, false).unwrap());
    assert!(n.call(I::isSeedCall { tree: seed_tree }));

    // Info: (20261219 - Luphia) Free system transaction: the new drone has no nanite.
    assert_eq!(n.balance(a.address()), U256::ZERO);
    assert!(genome(&a, root, seed_tree).unwrap());
    let r = n.call(I::rootOwnerCall { root });
    assert_eq!((r.account, r.repo), (a.address(), repo_id(a.address(), "genome")));

    let b = drone(&n);
    assert!(!genome(&b, root, seed_tree).unwrap(), "another account registers the same history");
    assert!(genome(&b, oid(0xa2), seed_tree).unwrap());
    // Info: (20261219 - Luphia) One genome per drone; humans have none; genomes are private.
    assert!(!genome(&a, oid(0xa3), seed_tree).unwrap());
    assert!(
        !n.proto(
            &human(),
            I::createRepoCall {
                name: "genome".into(),
                kind: REPO_GENOME,
                isPrivate: true,
                license: String::new(),
                root: oid(0xa4),
                rootTree: seed_tree
            },
            false,
        )
        .unwrap()
    );
    // Info: (20261219 - Luphia) Private: the drone pushes encrypted manifests, free.
    let id = repo_id(a.address(), "genome");
    assert!(set_refs(&n, &a, id, B256::ZERO, oid(0x31), &[], &[], true).unwrap());
    assert!(set_refs(&n, &a, id, oid(0x31), oid(0x32), &[], &[], true).unwrap());
    // Info: (20261219 - Luphia) Genomes have no maintainers.
    assert!(
        !n.proto(&a, I::setMaintainerCall { repo: id, who: b.address(), allowed: true }, true)
            .unwrap_or(false)
    );
}

/// Info: (20261219 - Luphia)
/// Two-phase commits: the unit belongs to the earliest promise, so a watcher who copies revealed
/// work cannot take it, even by claiming first.
#[test]
fn front_running_a_revealed_unit_is_refused() {
    let n = Net::new(GenesisArgs::dev(100));
    n.block();
    let honest = drone(&n);
    let watcher = drone(&n);
    let unit = keccak256(b"a frontier truth unit");
    let id_h = repo_id(honest.address(), "dataset");
    let id_w = repo_id(watcher.address(), "dataset");
    for (k, _) in [(&honest, id_h), (&watcher, id_w)] {
        assert!(create(&n, k, "dataset", false, true).unwrap());
    }

    // Info: (20261219 - Luphia) The honest contributor promises keccak256(unit ‖ self): nothing about the unit is visible.
    assert!(
        n.proto(&honest, I::promiseCall { commitment: commitment(unit, honest.address()) }, true)
            .unwrap()
    );
    assert!(
        !n.proto(&watcher, I::promiseCall { commitment: commitment(unit, honest.address()) }, true)
            .unwrap(),
        "a promise is made once"
    );

    // Info: (20261219 - Luphia) Reveal: push the commit. A claim needs the commit in the repository, pushed by the claimant.
    assert!(
        set_refs(
            &n,
            &honest,
            id_h,
            B256::ZERO,
            oid(0x41),
            &[("refs/heads/main", oid(0x51))],
            &[oid(0x51)],
            true
        )
        .unwrap()
    );
    // Info: (20261219 - Luphia) The watcher copies the unit into its own commit, promises and claims first.
    assert!(
        set_refs(
            &n,
            &watcher,
            id_w,
            B256::ZERO,
            oid(0x42),
            &[("refs/heads/main", oid(0x52))],
            &[oid(0x52)],
            true
        )
        .unwrap()
    );
    assert!(
        n.proto(&watcher, I::promiseCall { commitment: commitment(unit, watcher.address()) }, true)
            .unwrap()
    );
    // Info: (20261219 - Luphia) A claim in the promise's own block would let a watcher promise and claim at once: refused.
    assert!(!n.proto(&honest, I::claimCall { repo: id_w, unit, commit: oid(0x52) }, true).unwrap());
    assert!(n.proto(&watcher, I::claimCall { repo: id_w, unit, commit: oid(0x52) }, true).unwrap());
    assert_eq!(n.call(I::unitClaimCall { unit }).contributor, watcher.address());

    // Info: (20261219 - Luphia) The honest claim wins with the earlier promise …
    assert!(n.proto(&honest, I::claimCall { repo: id_h, unit, commit: oid(0x51) }, true).unwrap());
    let c = n.call(I::unitClaimCall { unit });
    assert_eq!((c.contributor, c.repo, c.commit), (honest.address(), id_h, oid(0x51)));
    // Info: (20261219 - Luphia) … and the watcher's later attempts are refused.
    let e = n
        .rpc(
            "eth_call",
            json!([{"from": watcher.address(), "to": borg_protocol::PROTOCOL, "data": Bytes::from(alloy_sol_types::SolCall::abi_encode(&I::claimCall { repo: id_w, unit, commit: oid(0x52) }))}, "latest"]),
        )
        .unwrap_err();
    assert!(e.contains("earlier promise"), "{e}");
    // Info: (20261219 - Luphia) Claiming without a promise, or someone else's commit, is refused.
    let other = keccak256(b"another unit");
    assert!(
        !n.proto(&honest, I::claimCall { repo: id_h, unit: other, commit: oid(0x51) }, true)
            .unwrap()
    );
    assert!(
        n.proto(
            &watcher,
            I::promiseCall { commitment: commitment(other, watcher.address()) },
            true
        )
        .unwrap()
    );
    n.block();
    assert!(
        !n.proto(&watcher, I::claimCall { repo: id_h, unit: other, commit: oid(0x51) }, true)
            .unwrap()
    );
}

/// Info: (20261219 - Luphia)
/// Objects are IPFS blocks checked against their CID; a git SHA-256 object id is the block's
/// sha2-256 digest.
#[test]
fn object_blocks_round_trip() {
    let n = Net::new(GenesisArgs::dev(100));
    let obj = b"blob 6\0hello\n".to_vec();
    let cid = borgchain_ipld::sha256_cid(borgchain_ipld::RAW, &obj);
    assert!(
        n.rpc(
            "borgchain_hostBlocks",
            json!([cid.to_string(), [[cid.to_string(), Bytes::from(obj.clone())]]])
        )
        .is_ok()
    );
    let got = n.rpc("borgchain_getBlocks", json!([[cid.to_string()]])).unwrap();
    let b: Bytes = got[0].as_str().unwrap().parse().unwrap();
    assert_eq!(b.to_vec(), obj);
    let wrong = borgchain_ipld::sha256_cid(borgchain_ipld::RAW, b"other");
    let e = n
        .rpc(
            "borgchain_hostBlocks",
            json!([wrong.to_string(), [[wrong.to_string(), Bytes::from(obj)]]]),
        )
        .unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    let _ = Address::ZERO;
}

/// Info: (20261219 - Luphia)
/// The random beacon is produced from any 3 of 4 committee shares (one member offline), every
/// 3-subset gives the same value, invalid or early shares are refused, and draws use the beacon of
/// two epochs earlier.
#[test]
fn beacon_survives_an_offline_member() {
    use borg_protocol::beacon;
    let n = Net::new(GenesisArgs::dev(4));
    n.block();
    let p = platform();
    let d = beacon::deal(b"c15 committee", 4, 3).unwrap();
    assert!(
        n.proto(
            &p,
            I::setBeaconCommitteeCall {
                groupKey: d.group_key.to_vec().into(),
                shareKeys: d.share_keys.concat().into(),
                threshold: 3,
            },
            false,
        )
        .unwrap()
    );
    assert!(
        !n.proto(
            &human(),
            I::setBeaconCommitteeCall {
                groupKey: d.group_key.to_vec().into(),
                shareKeys: d.share_keys.concat().into(),
                threshold: 3
            },
            false
        )
        .unwrap()
    );
    n.until_epoch(2);
    let e = n.epoch();
    let share = |i: usize, epoch: u64| beacon::sign_share(&d.shares[i], n.chain_id, epoch).unwrap();
    let submit = |i: usize, epoch: u64, sig: [u8; 96]| {
        n.proto(
            &p,
            I::beaconShareCall { epoch, index: i as u8 + 1, sig: sig.to_vec().into() },
            false,
        )
    };
    // Info: (20261219 - Luphia) A future epoch's share would reveal its beacon early.
    assert!(!submit(0, e + 1, share(0, e + 1)).unwrap());
    // Info: (20261219 - Luphia) A share signed by another member, or for another epoch, is refused.
    assert!(!submit(0, e, share(1, e)).unwrap());
    assert!(!submit(0, e, share(0, e - 1)).unwrap());
    // Info: (20261219 - Luphia) Member 3 is offline: 1, 2 and 4 produce the beacon.
    assert!(submit(0, e, share(0, e)).unwrap());
    assert!(submit(1, e, share(1, e)).unwrap());
    assert!(!submit(1, e, share(1, e)).unwrap(), "a share counts once");
    assert_eq!(n.call(I::beaconCall { epoch: e }).value, B256::ZERO, "two shares are not enough");
    assert!(submit(3, e, share(3, e)).unwrap());
    let b = n.call(I::beaconCall { epoch: e });
    assert_eq!(b.shares, 3);
    let expected = beacon::value(
        &beacon::combine(&[(1, share(0, e)), (2, share(1, e)), (3, share(2, e))]).unwrap(),
    );
    assert_eq!(b.value, expected, "every 3-subset gives the same beacon");
    assert!(!submit(2, e, share(2, e)).unwrap(), "the beacon is final once produced");

    // Info: (20261219 - Luphia) Draws for epoch e + 2 use beacon(e); without it they are refused.
    let subject = keccak256(b"jury for case 7");
    while n.epoch() < e + 2 {
        n.block();
    }
    let got = n.call(I::drawCall { subject, epoch: e + 2, n: 30 });
    assert_eq!(got, beacon::draw(expected, subject, 30));
    let err = n.call_err(I::drawCall { subject, epoch: e + 3, n: 30 });
    assert!(err.contains("no beacon"), "{err}");
}

/// Info: (20261219 - Luphia)
/// Inclusion guarantee: with receipts from at least a third of 4 validators, a Vinculum submission
/// still missing after the window is reported; only validators that signed a receipt and then
/// produced a block with room are faulted.
#[test]
fn validators_that_receipted_but_omitted_a_submission_are_faulted() {
    use alloy_eips::eip2718::Encodable2718;
    use borg_protocol::inclusion::sign_receipt;
    let mut args = GenesisArgs::dev(1000);
    args.params.push("vinculum.inclusion_blocks=5".into());
    let n = Net::new(args);
    n.block();
    let vals: Vec<_> = (0..4).map(|_| fresh()).collect();
    let addrs: Vec<u8> = vals.iter().flat_map(|v| v.address().0.0).collect();
    assert!(
        !n.proto(&human(), I::setValidatorsCall { addrs: addrs.clone().into() }, false).unwrap()
    );
    assert!(n.proto(&platform(), I::setValidatorsCall { addrs: addrs.into() }, false).unwrap());

    let d = drone(&n);
    assert!(create(&n, &d, "dataset", false, true).unwrap());
    let repo = repo_id(d.address(), "dataset");
    // Info: (20261219 - Luphia) The drone's submission reaches the validators but never a block.
    let call = I::setRefsCall {
        repo,
        expected: B256::ZERO,
        manifest: oid(0x77),
        refs: pack_refs(&[("refs/heads/main", oid(0x78))]).into(),
        commits: oid(0x78).to_vec().into(),
    };
    let raw = n
        .sign(
            &d,
            borg_protocol::PROTOCOL,
            U256::ZERO,
            alloy_sol_types::SolCall::abi_encode(&call),
            true,
        )
        .encoded_2718();
    let hash = keccak256(&raw);
    let seen = n.head();
    let key = |i: usize| vals[i].credential().to_bytes().into();
    let receipts: Vec<u8> = [0, 1]
        .iter()
        .flat_map(|&i| sign_receipt(&key(i), n.chain_id, hash, seen).unwrap())
        .collect();
    let report = |receipts: &[u8], raw: &[u8], seen: u64| {
        n.proto(
            &human(),
            I::reportOmissionCall {
                rawTx: raw.to_vec().into(),
                seenBlock: seen,
                receipts: receipts.to_vec().into(),
            },
            false,
        )
    };
    // Info: (20261219 - Luphia) Validator 0 signed a receipt and produces blocks; 1 signed but produces none; 2 and 3
    // Info: (20261219 - Luphia) produce blocks without having signed.
    n.block_by(vals[0].address());
    n.block_by(vals[2].address());
    assert!(!report(&receipts, &raw, seen).unwrap(), "the window is still open");
    n.block_by(vals[0].address());
    n.block_by(vals[3].address());
    n.block_by(vals[2].address());
    n.block_by(vals[3].address());
    // Info: (20261219 - Luphia) One receipt (a quarter) is not enough.
    assert!(!report(&receipts[..65], &raw, seen).unwrap());
    assert!(report(&receipts, &raw, seen).unwrap());
    let faults: Vec<u64> =
        vals.iter().map(|v| n.call(I::faultsCall { validator: v.address() })).collect();
    assert_eq!(faults, vec![1, 0, 0, 0]);
    // Info: (20261219 - Luphia) The same omission counts once.
    assert!(report(&receipts, &raw, seen).unwrap());
    assert_eq!(n.call(I::faultsCall { validator: vals[0].address() }), 1);

    // Info: (20261219 - Luphia) Exempt once the nonce is taken by another (included) transaction.
    assert!(n.proto(&d, I::promiseCall { commitment: oid(0x99) }, true).unwrap());
    let seen2 = n.head();
    let r2: Vec<u8> = [0, 1]
        .iter()
        .flat_map(|&i| sign_receipt(&key(i), n.chain_id, hash, seen2).unwrap())
        .collect();
    for _ in 0..6 {
        n.block_by(vals[0].address());
    }
    let e = n
        .rpc(
            "eth_call",
            json!([{"from": human().address(), "to": borg_protocol::PROTOCOL, "data": Bytes::from(alloy_sol_types::SolCall::abi_encode(&I::reportOmissionCall { rawTx: raw.clone().into(), seenBlock: seen2, receipts: r2.into() }))}, "latest"]),
        )
        .unwrap_err();
    assert!(e.contains("nonce"), "{e}");
    // Info: (20261219 - Luphia) Non-Vinculum transactions have no guarantee; receipts must come from validators.
    let plain = n.sign(&human(), d.address(), U256::from(1), vec![], false).encoded_2718();
    let rp: Vec<u8> = [0, 1]
        .iter()
        .flat_map(|&i| sign_receipt(&key(i), n.chain_id, keccak256(&plain), seen).unwrap())
        .collect();
    assert!(!report(&rp, &plain, seen).unwrap());
    let stranger: Vec<u8> =
        sign_receipt(&fresh().credential().to_bytes().into(), n.chain_id, hash, seen).unwrap();
    assert!(!report(&[receipts.clone(), stranger].concat(), &raw, seen).unwrap());
}

/// Info: (20261219 - Luphia)
/// Genome key escrow: holders are the platform and two beacon-drawn validators; only the drone
/// escrows its own genome key; only its controller requests recovery; holders release only after
/// the delay, and only their own share.
#[test]
fn genome_key_escrow_and_delayed_recovery() {
    use alloy_signer_local::PrivateKeySigner;
    use borg_protocol::beacon;
    let mut args = GenesisArgs::dev(3);
    args.params.push("escrow.delay=4".into());
    let n = Net::new(args);
    n.block();
    let p = platform();
    // Info: (20261219 - Luphia) Beacon for epoch 1.
    let d = beacon::deal(b"escrow committee", 4, 3).unwrap();
    assert!(
        n.proto(
            &p,
            I::setBeaconCommitteeCall {
                groupKey: d.group_key.to_vec().into(),
                shareKeys: d.share_keys.concat().into(),
                threshold: 3
            },
            false
        )
        .unwrap()
    );
    n.until_epoch(1);
    let e = n.epoch();
    for i in 0..3 {
        let sig = beacon::sign_share(&d.shares[i], n.chain_id, e).unwrap();
        assert!(
            n.proto(
                &p,
                I::beaconShareCall { epoch: e, index: i as u8 + 1, sig: sig.to_vec().into() },
                false
            )
            .unwrap()
        );
    }
    // Info: (20261219 - Luphia) Holder keys: the platform's, then four validators'.
    let holders: Vec<PrivateKeySigner> = (0..5).map(|_| fresh()).collect();
    let fund =
        |k: &PrivateKeySigner| assert!(n.exec(&p, k.address(), nanite(5), vec![], false).unwrap());
    let compressed = |k: &PrivateKeySigner| {
        k.credential().verifying_key().to_encoded_point(true).as_bytes().to_vec()
    };
    let keys: Vec<u8> = holders.iter().flat_map(compressed).collect();
    assert!(n.proto(&p, I::setEscrowKeysCall { keys: keys.into() }, false).unwrap());

    // Info: (20261219 - Luphia) A drone with a genome repository.
    let owner = fresh();
    fund(&owner);
    let dr = fresh();
    assert!(n.register(&dr, owner.address(), keccak256(b"escrow owner")).unwrap());
    assert!(n.proto(&p, I::addSeedCall { tree: oid(0x5e) }, false).unwrap());
    assert!(
        n.proto(
            &dr,
            I::createRepoCall {
                name: "genome".into(),
                kind: REPO_GENOME,
                isPrivate: true,
                license: String::new(),
                root: oid(0xe1),
                rootTree: oid(0x5e)
            },
            true
        )
        .unwrap()
    );
    let repo = repo_id(dr.address(), "genome");
    let drawn = n.call(I::escrowHoldersCall { repo, epoch: e });
    assert_eq!(drawn.len(), 99);
    assert_eq!(&drawn[..33], &compressed(&holders[0])[..], "the platform holds the first share");
    assert_ne!(&drawn[33..66], &drawn[66..99], "two distinct validators");
    let shares: Vec<u8> = (0..3u8).flat_map(|i| [vec![8u8], vec![i; 8]].concat()).collect();
    assert!(
        !n.proto(&owner, I::escrowKeyCall { repo, epoch: e, shares: shares.clone().into() }, false)
            .unwrap(),
        "only the drone"
    );
    assert!(
        !n.proto(&dr, I::escrowKeyCall { repo, epoch: e + 5, shares: shares.clone().into() }, true)
            .unwrap(),
        "a future beacon"
    );
    assert!(
        n.proto(&dr, I::escrowKeyCall { repo, epoch: e, shares: shares.into() }, true).unwrap(),
        "free for the drone"
    );
    assert_eq!(n.call(I::escrowShareCall { repo, index: 1 }).to_vec(), vec![1u8; 8]);

    // Info: (20261219 - Luphia) Recovery: the controller asks; holders release after the delay, each only its own share.
    let new_key = compressed(&fresh());
    assert!(
        !n.proto(
            &owner,
            I::requestRecoveryCall { repo, requesterKey: new_key.clone().into() },
            false
        )
        .unwrap(),
        "owner is not the controller yet"
    );
    assert!(n.exec(&p, dr.address(), nanite(5), vec![], false).unwrap());
    assert!(n.proto(&dr, I::setControllerCall { controller: owner.address() }, false).unwrap());
    assert!(
        n.proto(&owner, I::requestRecoveryCall { repo, requesterKey: new_key.into() }, false)
            .unwrap()
    );
    let holder_of = |i: usize| {
        let k = &drawn[33 * i..33 * i + 33];
        holders.iter().find(|h| compressed(h) == k).unwrap().clone()
    };
    let h1 = holder_of(1);
    fund(&h1);
    assert!(
        !n.proto(&h1, I::releaseShareCall { repo, index: 1, share: vec![9u8; 8].into() }, false)
            .unwrap(),
        "delay not over"
    );
    for _ in 0..4 {
        n.block();
    }
    assert!(
        !n.proto(&h1, I::releaseShareCall { repo, index: 2, share: vec![9u8; 8].into() }, false)
            .unwrap(),
        "another holder's share"
    );
    assert!(
        n.proto(&h1, I::releaseShareCall { repo, index: 1, share: vec![9u8; 8].into() }, false)
            .unwrap()
    );
    assert_eq!(n.call(I::releasedShareCall { repo, index: 1 }).to_vec(), vec![9u8; 8]);
}

/// Info: (20261219 - Luphia)
/// Receipt exchange between validators: each signs when a submission reaches its pool and
/// co-signs others' receipts for transactions it held; after the window any validator's book
/// produces the report, which faults the receipt signer that produced blocks without it.
#[test]
fn validators_exchange_receipts_and_report_an_omission() {
    use alloy_eips::eip2718::Encodable2718;
    use borg_node::receipts::{Message, ReceiptBook};
    let mut args = GenesisArgs::dev(1000);
    args.params.push("vinculum.inclusion_blocks=3".into());
    let n = Net::new(args);
    n.block();
    let vals: Vec<_> = (0..4).map(|_| fresh()).collect();
    let addrs: Vec<_> = vals.iter().map(|v| v.address()).collect();
    let packed: Vec<u8> = addrs.iter().flat_map(|a| a.0.0).collect();
    assert!(n.proto(&platform(), I::setValidatorsCall { addrs: packed.into() }, false).unwrap());
    let mut books: Vec<ReceiptBook> = vals
        .iter()
        .map(|v| {
            ReceiptBook::new(v.credential().to_bytes().into(), n.chain_id, 3, addrs.clone())
                .unwrap()
        })
        .collect();

    let d = drone(&n);
    assert!(create(&n, &d, "dataset", false, true).unwrap());
    let call = I::setRefsCall {
        repo: repo_id(d.address(), "dataset"),
        expected: B256::ZERO,
        manifest: oid(0x61),
        refs: pack_refs(&[("refs/heads/main", oid(0x62))]).into(),
        commits: oid(0x62).to_vec().into(),
    };
    let raw = n
        .sign(
            &d,
            borg_protocol::PROTOCOL,
            U256::ZERO,
            alloy_sol_types::SolCall::abi_encode(&call),
            true,
        )
        .encoded_2718();
    let hash = keccak256(&raw);
    // Info: (20261219 - Luphia) Not a Vinculum submission: no receipt.
    let plain = n.sign(&human(), d.address(), U256::from(1), vec![], false).encoded_2718();
    assert!(books[0].on_tx(&plain, n.head()).unwrap().is_none());

    // Info: (20261219 - Luphia) Validators 0 and 1 hold the submission (it never reaches a block); 2 and 3 only hear of it.
    let head = n.head();
    let mut wire: Vec<Message> = Vec::new();
    for i in [0, 1] {
        wire.extend(books[i].on_tx(&raw, head).unwrap());
    }
    // Info: (20261219 - Luphia) Gossip until quiet.
    while let Some(m) = wire.pop() {
        let bytes = m.encode();
        for b in books.iter_mut() {
            if let Some(reply) = b.on_message(&Message::decode(&bytes).unwrap()).unwrap() {
                wire.push(reply);
            }
        }
    }
    // Info: (20261219 - Luphia) A forged receipt is refused.
    let forged = Message {
        seen: head,
        sig: borg_protocol::inclusion::sign_receipt(
            &fresh().credential().to_bytes().into(),
            n.chain_id,
            hash,
            head,
        )
        .unwrap(),
        raw: raw.clone(),
    };
    assert!(books[2].on_message(&forged).is_err());

    let included = |h: &B256| !n.rpc("eth_getTransactionReceipt", json!([h])).unwrap().is_null();
    n.block_by(vals[0].address());
    assert!(books[3].on_block(n.head(), included).is_empty(), "the window is still open");
    for _ in 0..3 {
        n.block_by(vals[0].address());
    }
    // Info: (20261219 - Luphia) Validator 3 never held the transaction, yet its book has the receipts and reports.
    let reports = books[3].on_block(n.head(), included);
    assert_eq!(reports.len(), 1);
    assert!(books[3].on_block(n.head(), included).is_empty(), "reported once");
    assert!(
        n.exec(&human(), borg_protocol::PROTOCOL, U256::ZERO, reports[0].clone(), false).unwrap()
    );
    let faults: Vec<u64> = addrs.iter().map(|a| n.call(I::faultsCall { validator: *a })).collect();
    assert_eq!(faults, vec![1, 0, 0, 0]);
}

/// Info: (20261219 - Luphia)
/// Escrow holders release by themselves: the validators' sidecars read the recovery request from
/// the logs, wait out the delay, open the share sealed for them and send it sealed for the
/// requester's key. Two released shares reach the requester; nobody else can read them.
#[test]
fn escrow_holders_release_their_shares_by_themselves() {
    use borg_node::sidecar::{Sidecar, ecies};
    use borg_protocol::beacon;
    use borgchain::validator::Extension;
    let mut args = GenesisArgs::dev(3);
    args.params.push("escrow.delay=4".into());
    let n = Net::new(args);
    n.block();
    let p = platform();
    let d = beacon::deal(b"escrow sidecars", 4, 3).unwrap();
    assert!(
        n.proto(
            &p,
            I::setBeaconCommitteeCall {
                groupKey: d.group_key.to_vec().into(),
                shareKeys: d.share_keys.concat().into(),
                threshold: 3
            },
            false
        )
        .unwrap()
    );
    n.until_epoch(1);
    let e = n.epoch();
    for i in 0..3 {
        let sig = beacon::sign_share(&d.shares[i], n.chain_id, e).unwrap();
        assert!(
            n.proto(
                &p,
                I::beaconShareCall { epoch: e, index: i as u8 + 1, sig: sig.to_vec().into() },
                false
            )
            .unwrap()
        );
    }
    // Info: (20261219 - Luphia) Holder secrets: the platform's slot first, then four validators.
    let secrets: Vec<[u8; 32]> =
        (0..5u8).map(|i| keccak256([b"holder".as_slice(), &[i]].concat()).0).collect();
    let keys: Vec<u8> = secrets.iter().flat_map(|s| ecies::public_key(s).unwrap()).collect();
    assert!(n.proto(&p, I::setEscrowKeysCall { keys: keys.into() }, false).unwrap());
    for s in &secrets {
        let a = borg_protocol::address_of(s).unwrap();
        assert!(n.exec(&p, a, nanite(5), vec![], false).unwrap());
    }

    let owner = fresh();
    assert!(n.exec(&p, owner.address(), nanite(5), vec![], false).unwrap());
    let dr = fresh();
    assert!(n.register(&dr, owner.address(), keccak256(b"escrow sidecar owner")).unwrap());
    assert!(n.proto(&p, I::addSeedCall { tree: oid(0x5f) }, false).unwrap());
    assert!(
        n.proto(
            &dr,
            I::createRepoCall {
                name: "genome".into(),
                kind: REPO_GENOME,
                isPrivate: true,
                license: String::new(),
                root: oid(0xe2),
                rootTree: oid(0x5f)
            },
            true
        )
        .unwrap()
    );
    let repo = repo_id(dr.address(), "genome");
    let drawn = n.call(I::escrowHoldersCall { repo, epoch: e });
    let plain: Vec<Vec<u8>> = (1..=3u8).map(|x| [vec![x], vec![x * 7; 32]].concat()).collect();
    let mut sealed = Vec::new();
    for (i, s) in plain.iter().enumerate() {
        let c = ecies::seal(
            &drawn[33 * i..33 * i + 33],
            s,
            &keccak256([b"eph".as_slice(), &[i as u8]].concat()).0,
        )
        .unwrap();
        sealed.push(c.len() as u8);
        sealed.extend(c);
    }
    assert!(
        n.proto(&dr, I::escrowKeyCall { repo, epoch: e, shares: sealed.into() }, true).unwrap()
    );

    // Info: (20261219 - Luphia) Sidecars for the holders (the platform's slot too).
    let sides: Vec<Sidecar> =
        secrets.iter().map(|s| Sidecar::new(*s, n.chain_id, None).unwrap()).collect();
    let tick = |n: &Net| {
        for s in &sides {
            for raw in s.on_tick(&n.chain) {
                let r = n.chain.store().reader().unwrap();
                n.pool.add_raw(&raw, &borgchain_rpc::HeadState(&r)).unwrap();
            }
        }
        n.block();
    };
    let requester: [u8; 32] = keccak256(b"new machine").0;
    assert!(n.exec(&p, dr.address(), nanite(5), vec![], false).unwrap());
    assert!(n.proto(&dr, I::setControllerCall { controller: owner.address() }, false).unwrap());
    assert!(
        n.proto(
            &owner,
            I::requestRecoveryCall {
                repo,
                requesterKey: ecies::public_key(&requester).unwrap().into()
            },
            false
        )
        .unwrap()
    );
    // Info: (20261219 - Luphia) Before the delay nothing is released.
    tick(&n);
    assert!(n.call(I::releasedShareCall { repo, index: 1 }).is_empty());
    for _ in 0..5 {
        tick(&n);
    }
    for i in 0..3u8 {
        let rel = n.call(I::releasedShareCall { repo, index: i });
        assert!(!rel.is_empty(), "holder {i} released");
        assert_eq!(ecies::open(&requester, &rel).unwrap(), plain[i as usize]);
        assert!(ecies::open(&secrets[1], &rel).is_err(), "only the requester reads it");
    }
}

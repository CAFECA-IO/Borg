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

    // A stale `expected` (someone pushed in between) is refused.
    assert!(
        !set_refs(&n, &h, id, B256::ZERO, oid(0x12), &[("refs/heads/main", oid(2))], &[], false)
            .unwrap()
    );
    assert_eq!(n.call(I::repoRefCall { id, name: "refs/heads/main".into() }), oid(1));
    // Invalid ref names are refused.
    assert!(!set_refs(&n, &h, id, m1, oid(0x12), &[("HEAD", oid(2))], &[], false).unwrap());

    // Strangers cannot push; maintainers can.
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

    // Private: only the manifest (the hash of the encrypted refs).
    assert!(create(&n, &h, "notes", true, false).unwrap());
    let pid = repo_id(h.address(), "notes");
    assert!(
        !set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[("refs/heads/main", oid(4))], &[], false)
            .unwrap()
    );
    assert!(!set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[], &[oid(4)], false).unwrap());
    assert!(set_refs(&n, &h, pid, B256::ZERO, oid(0x21), &[], &[], false).unwrap());
    assert_eq!(n.call(I::repoCall { id: pid }).manifest, oid(0x21));
}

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
    // Only seeds the platform registered start a genome.
    assert!(!genome(&a, root, seed_tree).unwrap());
    assert!(!n.proto(&a, I::addSeedCall { tree: seed_tree }, true).unwrap_or(false));
    assert!(n.proto(&platform(), I::addSeedCall { tree: seed_tree }, false).unwrap());
    assert!(n.call(I::isSeedCall { tree: seed_tree }));

    // Free system transaction: the new drone has no nanite.
    assert_eq!(n.balance(a.address()), U256::ZERO);
    assert!(genome(&a, root, seed_tree).unwrap());
    let r = n.call(I::rootOwnerCall { root });
    assert_eq!((r.account, r.repo), (a.address(), repo_id(a.address(), "genome")));

    let b = drone(&n);
    assert!(!genome(&b, root, seed_tree).unwrap(), "another account registers the same history");
    assert!(genome(&b, oid(0xa2), seed_tree).unwrap());
    // One genome per drone; humans have none; genomes are private.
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
    // Private: the drone pushes encrypted manifests, free.
    let id = repo_id(a.address(), "genome");
    assert!(set_refs(&n, &a, id, B256::ZERO, oid(0x31), &[], &[], true).unwrap());
    assert!(set_refs(&n, &a, id, oid(0x31), oid(0x32), &[], &[], true).unwrap());
    // Genomes have no maintainers.
    assert!(
        !n.proto(&a, I::setMaintainerCall { repo: id, who: b.address(), allowed: true }, true)
            .unwrap_or(false)
    );
}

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

    // The honest contributor promises keccak256(unit ‖ self): nothing about the unit is visible.
    assert!(
        n.proto(&honest, I::promiseCall { commitment: commitment(unit, honest.address()) }, true)
            .unwrap()
    );
    assert!(
        !n.proto(&watcher, I::promiseCall { commitment: commitment(unit, honest.address()) }, true)
            .unwrap(),
        "a promise is made once"
    );

    // Reveal: push the commit. A claim needs the commit in the repository, pushed by the claimant.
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
    // The watcher copies the unit into its own commit, promises and claims first.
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
    // A claim in the promise's own block would let a watcher promise and claim at once: refused.
    assert!(!n.proto(&honest, I::claimCall { repo: id_w, unit, commit: oid(0x52) }, true).unwrap());
    assert!(n.proto(&watcher, I::claimCall { repo: id_w, unit, commit: oid(0x52) }, true).unwrap());
    assert_eq!(n.call(I::unitClaimCall { unit }).contributor, watcher.address());

    // The honest claim wins with the earlier promise …
    assert!(n.proto(&honest, I::claimCall { repo: id_h, unit, commit: oid(0x51) }, true).unwrap());
    let c = n.call(I::unitClaimCall { unit });
    assert_eq!((c.contributor, c.repo, c.commit), (honest.address(), id_h, oid(0x51)));
    // … and the watcher's later attempts are refused.
    let e = n
        .rpc(
            "eth_call",
            json!([{"from": watcher.address(), "to": borg_protocol::PROTOCOL, "data": Bytes::from(alloy_sol_types::SolCall::abi_encode(&I::claimCall { repo: id_w, unit, commit: oid(0x52) }))}, "latest"]),
        )
        .unwrap_err();
    assert!(e.contains("earlier promise"), "{e}");
    // Claiming without a promise, or someone else's commit, is refused.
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

/// Objects are IPFS blocks checked against their CID; a git SHA-256 object id is the block's
/// sha2-256 digest.
#[test]
fn object_blocks_round_trip() {
    let n = Net::new(GenesisArgs::dev(100));
    let obj = b"blob 6\0hello\n".to_vec();
    let cid = bolt_ipld::sha256_cid(bolt_ipld::RAW, &obj);
    assert!(
        n.rpc(
            "bolt_hostBlocks",
            json!([cid.to_string(), [[cid.to_string(), Bytes::from(obj.clone())]]])
        )
        .is_ok()
    );
    let got = n.rpc("bolt_getBlocks", json!([[cid.to_string()]])).unwrap();
    let b: Bytes = got[0].as_str().unwrap().parse().unwrap();
    assert_eq!(b.to_vec(), obj);
    let wrong = bolt_ipld::sha256_cid(bolt_ipld::RAW, b"other");
    let e = n
        .rpc("bolt_hostBlocks", json!([wrong.to_string(), [[wrong.to_string(), Bytes::from(obj)]]]))
        .unwrap_err();
    assert!(e.contains("does not match"), "{e}");
    let _ = Address::ZERO;
}

//! Info: (20261219 - Luphia)
//! Vinculum, the chain's version control (CHAIN.md §4.5; C1.5).
//!
//! Objects live in IPFS (git SHA-256 objects, `git-remote-borg`); the protocol keeps what consensus
//! needs:
//!
//! - **repositories**: id `keccak256(owner ‖ name)`, kind, owner, maintainers, license, public or
//!   private;
//! - **refs**: the latest push manifest (a CID digest, compare-and-swap so concurrent pushes cannot
//!   overwrite each other), and for public repositories every ref → commit id;
//! - **commit metadata** of public repositories (repository, author, block) for settlement;
//! - **genome binding**: a genome repository's first commit is bound to one account, and its tree
//!   must be a seed the platform registered (Assimilation's merge commits arrive with C2);
//! - **two-phase commits**: `promise(keccak256(unit ‖ contributor))`, later `claim(repo, unit,
//!   commit)`; a unit belongs to the contributor with the earliest promise, so copying someone's
//!   revealed work loses.
//!
//! Private repositories register only the manifest digest (the hash of their encrypted refs) and
//! no commit metadata.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_PER_WORD, G_WRITE, KIND_DRONE, log, platform, words};
use alloy_primitives::{Address, B256, U256, keccak256};
use alloy_sol_types::SolCall;

/// Info: (20261219 - Luphia) Repository kinds.
pub const REPO_GENOME: u8 = 1;
/// Info: (20261219 - Luphia) Tools, knowledge packs, exercise sets, model error registers.
pub const REPO_PACKAGE: u8 = 2;
/// Info: (20261219 - Luphia) Training data.
pub const REPO_DATASET: u8 = 3;
/// Info: (20261219 - Luphia) Model weights.
pub const REPO_MODEL: u8 = 4;
/// Info: (20261219 - Luphia) Source code.
pub const REPO_CODE: u8 = 5;

/// Info: (20261219 - Luphia) Most refs in one `setRefs`.
pub const MAX_REFS: usize = 256;
/// Info: (20261219 - Luphia) Most new commits recorded by one `setRefs`.
pub const MAX_COMMITS: usize = 4096;

/// Info: (20261219 - Luphia) Repository id.
pub fn repo_id(owner: Address, name: &str) -> B256 {
    let mut b = Vec::with_capacity(20 + name.len());
    b.extend_from_slice(owner.as_slice());
    b.extend_from_slice(name.as_bytes());
    keccak256(&b)
}

/// Info: (20261219 - Luphia) The two-phase commitment of `unit` by `contributor`.
pub fn commitment(unit: B256, contributor: Address) -> B256 {
    let mut b = [0u8; 52];
    b[..32].copy_from_slice(unit.as_slice());
    b[32..].copy_from_slice(contributor.as_slice());
    keccak256(b)
}

/// Info: (20261219 - Luphia) Packs refs for `setRefs`.
pub fn pack_refs(refs: &[(&str, B256)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, oid) in refs {
        out.extend_from_slice(&(name.len() as u16).to_be_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(oid.as_slice());
    }
    out
}

fn unpack_refs(mut b: &[u8]) -> Result<Vec<(String, B256)>, String> {
    let mut out = Vec::new();
    while !b.is_empty() {
        if b.len() < 2 {
            return Err("malformed refs".into());
        }
        let n = u16::from_be_bytes([b[0], b[1]]) as usize;
        if b.len() < 2 + n + 32 {
            return Err("malformed refs".into());
        }
        let name = std::str::from_utf8(&b[2..2 + n]).map_err(|_| "ref name is not UTF-8")?;
        if !valid_ref(name) {
            return Err(format!("invalid ref name {name:?}"));
        }
        out.push((name.to_owned(), B256::from_slice(&b[2 + n..2 + n + 32])));
        b = &b[2 + n + 32..];
    }
    Ok(out)
}

fn valid_ref(name: &str) -> bool {
    (name.starts_with("refs/heads/") || name.starts_with("refs/tags/"))
        && name.len() <= 200
        && !name.contains("..")
        && !name.ends_with('/')
        && name.bytes().all(|c| c > b' ' && c != 0x7f && !b"~^:?*[\\".contains(&c))
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(&c))
}

fn k(id: &B256, f: &str) -> U256 {
    slot("vin.repo", &[id.as_slice(), f.as_bytes()])
}

fn block(st: &mut Store<'_>) -> Result<u64, String> {
    st.get_u64(slot("block", &[]))
}

fn can_write(st: &mut Store<'_>, id: &B256, who: Address) -> Result<bool, String> {
    Ok(st.get_addr(k(id, "owner"))? == who
        || !st.get(slot("vin.maint", &[id.as_slice(), who.as_slice()]))?.is_zero())
}

/// Info: (20261219 - Luphia) Views; `None` when the call is not a Vinculum view.
pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::repo(c) => {
            let id = c.id;
            I::repoCall::abi_encode_returns(&I::repoReturn {
                owner: st.get_addr(k(&id, "owner"))?,
                kind: st.get_u64(k(&id, "kind"))? as u8,
                isPrivate: !st.get(k(&id, "private"))?.is_zero(),
                name: String::from_utf8_lossy(&st.get_bytes(k(&id, "name"))?).into_owned(),
                license: String::from_utf8_lossy(&st.get_bytes(k(&id, "license"))?).into_owned(),
                manifest: st.get_b256(k(&id, "manifest"))?,
                updated: st.get_u64(k(&id, "updated"))?,
                root: st.get_b256(k(&id, "root"))?,
            })
        }
        Call::repoRef(c) => I::repoRefCall::abi_encode_returns(
            &st.get_b256(slot("vin.ref", &[c.id.as_slice(), c.name.as_bytes()]))?,
        ),
        Call::isMaintainer(c) => {
            I::isMaintainerCall::abi_encode_returns(&can_write(st, &c.id, c.who)?)
        }
        Call::rootOwner(c) => I::rootOwnerCall::abi_encode_returns(&I::rootOwnerReturn {
            account: st.get_addr(slot("vin.root", &[c.root.as_slice(), b"by"]))?,
            repo: st.get_b256(slot("vin.root", &[c.root.as_slice(), b"repo"]))?,
        }),
        Call::commitMeta(c) => {
            let s = |f: &[u8]| slot("vin.commit", &[c.oid.as_slice(), f]);
            I::commitMetaCall::abi_encode_returns(&I::commitMetaReturn {
                repo: st.get_b256(s(b"repo"))?,
                author: st.get_addr(s(b"author"))?,
                blockNumber: st.get_u64(s(b"block"))?,
            })
        }
        Call::unitClaim(c) => {
            let s = |f: &[u8]| slot("vin.unit", &[c.unit.as_slice(), f]);
            I::unitClaimCall::abi_encode_returns(&I::unitClaimReturn {
                contributor: st.get_addr(s(b"by"))?,
                repo: st.get_b256(s(b"repo"))?,
                commit: st.get_b256(s(b"commit"))?,
                promisedAt: st.get_u64(s(b"promised"))?,
            })
        }
        Call::promisedAt(c) => I::promisedAtCall::abi_encode_returns(&I::promisedAtReturn {
            blockNumber: st.get_u64(slot("vin.promise", &[c.commitment.as_slice(), b"at"]))?,
            by: st.get_addr(slot("vin.promise", &[c.commitment.as_slice(), b"by"]))?,
        }),
        Call::retracted(c) => {
            let s = |f: &[u8]| slot("vin.retract", &[c.repo.as_slice(), c.commit.as_slice(), f]);
            let at = st.get_u64(s(b"at"))?;
            I::retractedCall::abi_encode_returns(&I::retractedReturn {
                withdrawn: at != 0,
                reason: String::from_utf8_lossy(&st.get_bytes(s(b"why"))?).into_owned(),
                blockNumber: at,
            })
        }
        Call::isSeed(c) => I::isSeedCall::abi_encode_returns(
            &!st.get(slot("vin.seed", &[c.tree.as_slice()]))?.is_zero(),
        ),
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) State-changing calls; `None` when the call is not a Vinculum call. Returns the gas used.
pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    Ok(Some(match call {
        Call::createRepo(r) => {
            if !valid_name(&r.name) {
                return Err(
                    "repository names use a-z, 0-9, . _ - (1–64, not starting with .)".into()
                );
            }
            if r.license.len() > 64 {
                return Err("license id too long".into());
            }
            if !(REPO_GENOME..=REPO_CODE).contains(&r.kind) {
                return Err("unknown repository kind".into());
            }
            let id = repo_id(me, &r.name);
            if !st.get_addr(k(&id, "owner"))?.is_zero() {
                return Err("repository exists".into());
            }
            if r.kind == REPO_GENOME {
                if st.acct_u64(me, Field::Kind)? != KIND_DRONE as u64 {
                    return Err("only a drone has a genome repository".into());
                }
                if !r.isPrivate {
                    return Err("a genome repository is private".into());
                }
                if !st.get_b256(slot("vin.genome", &[me.as_slice()]))?.is_zero() {
                    return Err("this drone already has a genome repository".into());
                }
                if r.root.is_zero() {
                    return Err("a genome repository names its first commit".into());
                }
                if st.get(slot("vin.seed", &[r.rootTree.as_slice()]))?.is_zero() {
                    return Err(
                        "the first commit of a genome must be a registered seed (or an Assimilation merge, C2)"
                            .into(),
                    );
                }
                let by = slot("vin.root", &[r.root.as_slice(), b"by"]);
                let holder = st.get_addr(by)?;
                if !holder.is_zero() {
                    return Err(format!("this history is already registered by {holder}"));
                }
                st.set_addr(by, me)?;
                st.set_b256(slot("vin.root", &[r.root.as_slice(), b"repo"]), id)?;
                st.set_b256(slot("vin.genome", &[me.as_slice()]), id)?;
                st.set_b256(k(&id, "root"), r.root)?;
            } else if !r.root.is_zero() || !r.rootTree.is_zero() {
                return Err("only genome repositories bind a first commit".into());
            }
            st.set_addr(k(&id, "owner"), me)?;
            st.set_u64(k(&id, "kind"), r.kind as u64)?;
            st.set(k(&id, "private"), U256::from(r.isPrivate as u8))?;
            st.set_bytes(k(&id, "name"), r.name.as_bytes())?;
            st.set_bytes(k(&id, "license"), r.license.as_bytes())?;
            let b = block(st)?;
            st.set_u64(k(&id, "created"), b)?;
            log(st, &I::RepoCreated { repo: id, owner: me, kind: r.kind, isPrivate: r.isPrivate });
            G_WRITE * 4 + G_PER_WORD * words(r.name.len() + r.license.len())
        }
        Call::setMaintainer(r) => {
            if st.get_addr(k(&r.repo, "owner"))? != me {
                return Err("only the repository owner sets maintainers".into());
            }
            if st.get_u64(k(&r.repo, "kind"))? == REPO_GENOME as u64 {
                return Err("a genome repository has no maintainers".into());
            }
            st.set(
                slot("vin.maint", &[r.repo.as_slice(), r.who.as_slice()]),
                U256::from(r.allowed as u8),
            )?;
            G_WRITE
        }
        Call::setRefs(r) => {
            let id = r.repo;
            if st.get_addr(k(&id, "owner"))?.is_zero() {
                return Err("no such repository".into());
            }
            if !can_write(st, &id, me)? {
                return Err("only the owner or a maintainer updates refs".into());
            }
            if r.manifest.is_zero() {
                return Err("missing manifest".into());
            }
            let cur = st.get_b256(k(&id, "manifest"))?;
            if cur != r.expected {
                return Err(format!("refs changed (now {cur}); fetch and push again"));
            }
            let private = !st.get(k(&id, "private"))?.is_zero();
            let refs = unpack_refs(&r.refs)?;
            if r.commits.len() % 32 != 0 {
                return Err("malformed commits".into());
            }
            let commits = r.commits.len() / 32;
            if private && (!refs.is_empty() || commits > 0) {
                return Err("a private repository registers only its manifest".into());
            }
            if refs.len() > MAX_REFS || commits > MAX_COMMITS {
                return Err(format!(
                    "at most {MAX_REFS} refs and {MAX_COMMITS} commits per update"
                ));
            }
            let b = block(st)?;
            let mut gas = G_WRITE * 2;
            for (name, oid) in &refs {
                st.set_b256(slot("vin.ref", &[id.as_slice(), name.as_bytes()]), *oid)?;
                gas += G_WRITE / 5;
            }
            for c in r.commits.chunks(32) {
                let s = |f: &[u8]| slot("vin.commit", &[c, f]);
                if st.get_u64(s(b"block"))? != 0 {
                    continue;
                }
                st.set_b256(s(b"repo"), id)?;
                st.set_addr(s(b"author"), me)?;
                st.set_u64(s(b"block"), b.max(1))?;
                gas += G_WRITE / 5;
            }
            st.set_b256(k(&id, "manifest"), r.manifest)?;
            st.set_u64(k(&id, "updated"), b)?;
            log(st, &I::RefsUpdated { repo: id, manifest: r.manifest, commits: commits as u64 });
            gas
        }
        Call::retract(r) => {
            let id = r.repo;
            if st.get_addr(k(&id, "owner"))?.is_zero() {
                return Err("no such repository".into());
            }
            if !can_write(st, &id, me)? {
                return Err("only the owner or a maintainer retracts".into());
            }
            if !st.get(k(&id, "private"))?.is_zero() {
                return Err("only published (public) repositories have errata".into());
            }
            if st.get_b256(slot("vin.commit", &[r.commit.as_slice(), b"repo"]))? != id {
                return Err("the commit was not published in this repository".into());
            }
            if r.reason.trim().is_empty() || r.reason.len() > 1024 {
                return Err("a reason (1–1024 bytes) is needed".into());
            }
            let s = |f: &[u8]| slot("vin.retract", &[id.as_slice(), r.commit.as_slice(), f]);
            if st.get_u64(s(b"at"))? != 0 {
                return Err("already retracted".into());
            }
            let b = block(st)?;
            st.set_u64(s(b"at"), b.max(1))?;
            st.set_bytes(s(b"why"), r.reason.as_bytes())?;
            log(st, &I::Retracted { repo: id, commit: r.commit, reason: r.reason.clone() });
            G_WRITE * 3
        }
        Call::promise(r) => {
            let at = slot("vin.promise", &[r.commitment.as_slice(), b"at"]);
            if st.get_u64(at)? != 0 {
                return Err("already promised".into());
            }
            let b = block(st)?;
            st.set_u64(at, b.max(1))?;
            st.set_addr(slot("vin.promise", &[r.commitment.as_slice(), b"by"]), me)?;
            // Info: (20261219 - Luphia) the epoch picks the beacon that designates the frontier-check Locutus
            let e = crate::epoch(st)?;
            st.set_u64(slot("vin.promise", &[r.commitment.as_slice(), b"epoch"]), e)?;
            G_WRITE * 2
        }
        Call::claim(r) => {
            // Info: (20261219 - Luphia) With a Collective model named, scored units go through the frontier check
            // Info: (20261219 - Luphia) (`claimFrontier`); plain claims remain for maturing drones' starter units.
            if crate::frontier::required(st, me)? {
                return Err("units need a frontier check: use claimFrontier".into());
            }
            claim_unit(st, me, r.repo, r.unit, r.commit)?;
            G_WRITE * 2
        }
        Call::addSeed(r) => {
            if me != platform(st)? {
                return Err("only the platform registers seeds".into());
            }
            st.set(slot("vin.seed", &[r.tree.as_slice()]), U256::from(1))?;
            G_WRITE
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia)
/// Claims a unit for `me` (two-phase commit) and scores it in the current epoch. Returns the
/// block of the promise.
pub(crate) fn claim_unit(
    st: &mut Store<'_>,
    me: Address,
    repo: B256,
    unit: B256,
    commit: B256,
) -> Result<u64, String> {
    if st.get_addr(k(&repo, "owner"))?.is_zero() || !st.get(k(&repo, "private"))?.is_zero() {
        return Err("units are claimed in a public repository".into());
    }
    let cs = |f: &[u8]| slot("vin.commit", &[commit.as_slice(), f]);
    if st.get_b256(cs(b"repo"))? != repo || st.get_addr(cs(b"author"))? != me {
        return Err("push the commit to this repository first".into());
    }
    let c = commitment(unit, me);
    let promised = st.get_u64(slot("vin.promise", &[c.as_slice(), b"at"]))?;
    if promised == 0 {
        return Err("no promise for this unit: promise(keccak256(unit ‖ you)) first".into());
    }
    if promised >= block(st)? {
        return Err("the promise must be included in an earlier block".into());
    }
    let us = |f: &[u8]| slot("vin.unit", &[unit.as_slice(), f]);
    let prev = st.get_u64(us(b"promised"))?;
    if prev != 0 && prev <= promised {
        let by = st.get_addr(us(b"by"))?;
        return Err(format!("unit already claimed by {by} with an earlier promise"));
    }
    // Info: (20261219 - Luphia) Score (CHAIN.md §4.6): a unit is 1 point (2 half-points) in the epoch it is claimed;
    // Info: (20261219 - Luphia) a claim with an earlier promise takes the point from the one it displaces.
    let now = crate::epoch(st)?;
    if prev != 0 {
        let by = st.get_addr(us(b"by"))?;
        let at = st.get_u64(us(b"epoch"))?;
        crate::economy::remove_unit(st, by, at, unit)?;
    }
    crate::economy::add_unit(st, me, now, unit)?;
    st.set_u64(us(b"epoch"), now)?;
    st.set_addr(us(b"by"), me)?;
    st.set_b256(us(b"repo"), repo)?;
    st.set_b256(us(b"commit"), commit)?;
    st.set_u64(us(b"promised"), promised)?;
    log(st, &I::UnitClaimed { unit, contributor: me, repo, commit });
    Ok(promised)
}

/// Info: (20261219 - Luphia) Calls a drone may send within its daily free quota (CHAIN.md §4.3: contribution submissions).
pub fn free_for_drones(selector: [u8; 4]) -> bool {
    [
        I::createRepoCall::SELECTOR,
        I::setRefsCall::SELECTOR,
        I::promiseCall::SELECTOR,
        I::claimCall::SELECTOR,
        I::claimFrontierCall::SELECTOR,
        I::escrowKeyCall::SELECTOR,
        I::retractCall::SELECTOR,
    ]
    .contains(&selector)
}

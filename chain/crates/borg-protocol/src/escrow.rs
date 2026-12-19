//! Info: (20261219 - Luphia)
//! Genome key escrow (CHAIN.md §4.5, C1.5): a drone's genome encryption key is split 2-of-3
//! (Shamir) among the platform and two holders drawn with the beacon; each share is encrypted to
//! its holder. Recovery: the drone's controller asks (`requestRecovery`, naming a key to receive
//! the shares); after `escrow.delay` blocks the holders release their shares re-encrypted to it.
//! The protocol stores only ciphertext and enforces who may release what, and when.
//!
//! Holder keys (33-byte compressed secp256k1) are registered by the platform during bootstrap
//! (`setEscrowKeys`): the first is the platform's, the rest belong to validators.

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Field, Store, slot};
use crate::{G_WRITE, KIND_DRONE, beacon, epoch, log, platform, vinculum};
use alloy_primitives::{Address, B256, keccak256};
use alloy_sol_types::SolCall;

/// Info: (20261219 - Luphia) Largest encrypted share.
const MAX_SHARE: usize = 256;

fn keys(st: &mut Store<'_>) -> Result<Vec<Vec<u8>>, String> {
    Ok(st.get_bytes(slot("esc.keys", &[]))?.chunks(33).map(|c| c.to_vec()).collect())
}

/// Info: (20261219 - Luphia) Address of a compressed secp256k1 key.
pub fn key_address(k: &[u8]) -> Result<Address, String> {
    let vk = k256::ecdsa::VerifyingKey::from_sec1_bytes(k).map_err(|_| "invalid public key")?;
    let p = vk.to_encoded_point(false);
    Ok(Address::from_slice(&keccak256(&p.as_bytes()[1..])[12..]))
}

/// Info: (20261219 - Luphia)
/// The three holders of `repo`'s escrow drawn with the beacon of `e`: the platform's key, then two
/// distinct validator keys.
pub fn holders(st: &mut Store<'_>, repo: B256, e: u64) -> Result<Vec<Vec<u8>>, String> {
    let ks = keys(st)?;
    if ks.len() < 3 {
        return Err("escrow needs the platform's key and at least two validator keys".into());
    }
    let b = beacon::of(st, e)?.ok_or_else(|| format!("no beacon for epoch {e}"))?;
    let rest: Vec<&Vec<u8>> = ks[1..].iter().collect();
    let first =
        beacon::draw(b, keccak256([repo.as_slice(), b"escrow-1"].concat()), rest.len() as u64)
            as usize;
    let mut second =
        beacon::draw(b, keccak256([repo.as_slice(), b"escrow-2"].concat()), rest.len() as u64 - 1)
            as usize;
    if second >= first {
        second += 1;
    }
    Ok(vec![ks[0].clone(), rest[first].clone(), rest[second].clone()])
}

fn k(repo: &B256, f: &str) -> alloy_primitives::U256 {
    slot("esc", &[repo.as_slice(), f.as_bytes()])
}

pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::escrowHolders(c) => {
            I::escrowHoldersCall::abi_encode_returns(&holders(st, c.repo, c.epoch)?.concat().into())
        }
        Call::escrowOf(c) => {
            let r = c.repo;
            I::escrowOfCall::abi_encode_returns(&I::escrowOfReturn {
                holders: st.get_bytes(k(&r, "holders"))?.into(),
                epoch: st.get_u64(k(&r, "epoch"))?,
                requestedAt: st.get_u64(k(&r, "requested"))?,
                requesterKey: st.get_bytes(k(&r, "requester"))?.into(),
            })
        }
        Call::escrowShare(c) => I::escrowShareCall::abi_encode_returns(
            &st.get_bytes(k(&c.repo, &format!("share{}", c.index)))?.into(),
        ),
        Call::releasedShare(c) => I::releasedShareCall::abi_encode_returns(
            &st.get_bytes(k(&c.repo, &format!("released{}", c.index)))?.into(),
        ),
        _ => return Ok(None),
    }))
}

pub fn write(st: &mut Store<'_>, me: Address, call: &Call) -> Result<Option<u64>, String> {
    Ok(Some(match call {
        Call::setEscrowKeys(r) => {
            if me != platform(st)? {
                return Err("only the platform sets the escrow keys".into());
            }
            if r.keys.len() % 33 != 0 || r.keys.len() < 33 * 3 || r.keys.len() > 33 * 257 {
                return Err("escrow keys are 33-byte compressed keys: the platform's, then validators' (3–257)".into());
            }
            for c in r.keys.chunks(33) {
                key_address(c)?;
            }
            st.set_bytes(slot("esc.keys", &[]), &r.keys)?;
            G_WRITE * 2
        }
        Call::escrowKey(r) => {
            let repo = r.repo;
            if st.get_addr(slot("vin.repo", &[repo.as_slice(), b"owner"]))? != me
                || st.get_u64(slot("vin.repo", &[repo.as_slice(), b"kind"]))?
                    != vinculum::REPO_GENOME as u64
            {
                return Err("only a drone escrows the key of its own genome repository".into());
            }
            if st.acct_u64(me, Field::Kind)? != KIND_DRONE as u64 {
                return Err("only a drone escrows a genome key".into());
            }
            if r.epoch > epoch(st)? {
                return Err("draw holders with a produced beacon".into());
            }
            let h = holders(st, repo, r.epoch)?;
            let mut shares = Vec::new();
            let mut b: &[u8] = &r.shares;
            while !b.is_empty() {
                let n = *b.first().ok_or("malformed shares")? as usize;
                if n == 0 || b.len() < 1 + n {
                    return Err("shares are (1-byte length ‖ ciphertext) × 3".into());
                }
                shares.push(b[1..1 + n].to_vec());
                b = &b[1 + n..];
            }
            if shares.len() != 3 || shares.iter().any(|s| s.len() > MAX_SHARE) {
                return Err("exactly three encrypted shares, one per holder".into());
            }
            st.set_bytes(k(&repo, "holders"), &h.concat())?;
            st.set_u64(k(&repo, "epoch"), r.epoch)?;
            for (i, s) in shares.iter().enumerate() {
                st.set_bytes(k(&repo, &format!("share{i}")), s)?;
                st.set_bytes(k(&repo, &format!("released{i}")), &[])?;
            }
            st.set_u64(k(&repo, "requested"), 0)?;
            log(st, &I::KeyEscrowed { repo, epoch: r.epoch });
            G_WRITE * 8
        }
        Call::requestRecovery(r) => {
            let repo = r.repo;
            let drone = st.get_addr(slot("vin.repo", &[repo.as_slice(), b"owner"]))?;
            if st.get_bytes(k(&repo, "holders"))?.is_empty() {
                return Err("no escrowed key for this repository".into());
            }
            let c = crate::controller(st, drone)?;
            if c.is_zero() || c != me {
                return Err(
                    "only the drone's controller (its current owner) requests recovery".into()
                );
            }
            key_address(&r.requesterKey)?;
            let now = st.get_u64(slot("block", &[]))?;
            st.set_u64(k(&repo, "requested"), now.max(1))?;
            st.set_bytes(k(&repo, "requester"), &r.requesterKey)?;
            for i in 0..3 {
                st.set_bytes(k(&repo, &format!("released{i}")), &[])?;
            }
            log(st, &I::RecoveryRequested { repo, at: now });
            G_WRITE * 3
        }
        Call::releaseShare(r) => {
            let repo = r.repo;
            let i = r.index as usize;
            let hs = st.get_bytes(k(&repo, "holders"))?;
            let holder = hs.chunks(33).nth(i).ok_or("no such holder")?;
            if key_address(holder)? != me {
                return Err("only the holder releases its share".into());
            }
            let at = st.get_u64(k(&repo, "requested"))?;
            if at == 0 {
                return Err("no recovery requested".into());
            }
            let delay = crate::param_u64(st, "escrow.delay")?;
            let now = st.get_u64(slot("block", &[]))?;
            if now < at + delay {
                return Err(format!("the recovery delay ends at block {}", at + delay));
            }
            if r.share.is_empty() || r.share.len() > MAX_SHARE {
                return Err("bad share".into());
            }
            st.set_bytes(k(&repo, &format!("released{i}")), &r.share)?;
            G_WRITE * 2
        }
        _ => return Ok(None),
    }))
}

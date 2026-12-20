//! Info: (20261219 - Luphia)
//! Random beacon (CHAIN.md §4.7, C1.5): threshold BLS.
//!
//! The committee holds Shamir shares `s_i = f(i)` of a group key `f(0)`. For epoch `e` each member
//! signs `msg(chain, e)` with its share; the protocol checks every share against the member's
//! share public key and, once `t` shares are in, combines any `t` of them with Lagrange
//! coefficients into the one group signature (BLS is deterministic, so every `t`-subset gives the
//! same signature). The beacon is `keccak256(signature)`:
//!
//! - no single member (the block producer included) can predict or choose it;
//! - it is produced while any `t` members are online (`n = 4, t = 3` survives one offline);
//! - draws use `beacon(e − 2) ‖ subject`, never the current block hash.
//!
//! Shares are submitted as transactions (`beaconShare`), so no extra gossip channel is needed and
//! anyone can relay a valid share. During bootstrap the platform deals the shares (`dev_deal`,
//! `setBeaconCommittee`); a distributed key generation among validators replaces it later.

use alloy_primitives::{B256, U256, keccak256, uint};
use blst::min_pk::{PublicKey, SecretKey, Signature};
use blst::{BLST_ERROR, MultiPoint};

/// Info: (20261219 - Luphia) Domain separation of beacon signatures.
pub const DST: &[u8] = b"BORG_BEACON_BLS_SIG_BLS12381G2_XMD:SHA-256_SSWU_RO_";

/// Info: (20261219 - Luphia) Order of the BLS12-381 scalar field.
pub const R: U256 = uint!(0x73eda753299d7d483339d80809a1d80553bda402fffe5bfeffffffff00000001_U256);

/// Info: (20261219 - Luphia) Largest committee.
pub const MAX_MEMBERS: usize = 64;

/// Info: (20261219 - Luphia) The message members sign for `epoch`.
pub fn message(chain_id: u64, epoch: u64) -> Vec<u8> {
    let mut m = b"borg-beacon".to_vec();
    m.extend_from_slice(&chain_id.to_be_bytes());
    m.extend_from_slice(&epoch.to_be_bytes());
    m
}

/// Info: (20261219 - Luphia) Signs `epoch` with a share (32-byte big-endian secret).
pub fn sign_share(share: &[u8; 32], chain_id: u64, epoch: u64) -> Result<[u8; 96], String> {
    let sk = SecretKey::from_bytes(share).map_err(|e| format!("share key: {e:?}"))?;
    Ok(sk.sign(&message(chain_id, epoch), DST, &[]).compress())
}

/// Info: (20261219 - Luphia) Checks a (share or group) signature on `epoch` against a compressed public key.
pub fn verify(pk: &[u8], sig: &[u8], chain_id: u64, epoch: u64) -> bool {
    let (Ok(pk), Ok(sig)) = (PublicKey::uncompress(pk), Signature::uncompress(sig)) else {
        return false;
    };
    sig.verify(true, &message(chain_id, epoch), DST, &[], &pk, true) == BLST_ERROR::BLST_SUCCESS
}

fn inv(a: U256) -> U256 {
    a.pow_mod(R - U256::from(2), R)
}

/// Info: (20261219 - Luphia) Lagrange coefficients at 0 for member indices `xs` (1-based, distinct).
pub fn lagrange(xs: &[u64]) -> Vec<U256> {
    xs.iter()
        .map(|&j| {
            let (mut num, mut den) = (U256::from(1), U256::from(1));
            for &m in xs {
                if m == j {
                    continue;
                }
                let (m, j) = (U256::from(m), U256::from(j));
                num = num.mul_mod(m, R);
                den = den.mul_mod(m.add_mod(R - j, R), R);
            }
            num.mul_mod(inv(den), R)
        })
        .collect()
}

/// Info: (20261219 - Luphia) Combines `t` shares `(index, signature)` into the group signature.
pub fn combine(shares: &[(u64, [u8; 96])]) -> Result<[u8; 96], String> {
    let xs: Vec<u64> = shares.iter().map(|(i, _)| *i).collect();
    let sigs = shares
        .iter()
        .map(|(_, s)| Signature::uncompress(s).map_err(|e| format!("share: {e:?}")))
        .collect::<Result<Vec<_>, _>>()?;
    let mut scalars = Vec::with_capacity(32 * xs.len());
    for l in lagrange(&xs) {
        scalars.extend_from_slice(&l.to_le_bytes::<32>());
    }
    Ok(sigs.as_slice().mult(&scalars, 255).to_signature().compress())
}

/// Info: (20261220 - Luphia) Every triple must recover the same 3-of-4 key, no pair may recover it.
pub fn validate_bootstrap(group: &[u8], shares: &[u8]) -> Result<(), String> {
    if group.len() != 48 || shares.len() != 4 * 48 {
        return Err("expected one beacon key and four share keys".into());
    }
    let group = PublicKey::key_validate(group).map_err(|_| "invalid beacon group")?;
    let keys = shares
        .chunks_exact(48)
        .map(|k| PublicKey::key_validate(k).map_err(|_| "invalid beacon share key"))
        .collect::<Result<Vec<_>, _>>()?;
    for mask in 1u8..16 {
        let xs: Vec<_> = (1..=4u64).filter(|i| mask & (1 << (i - 1)) != 0).collect();
        if xs.len() == 4 {
            continue;
        }
        let subset: Vec<_> = xs.iter().map(|i| keys[*i as usize - 1]).collect();
        let scalars: Vec<_> = lagrange(&xs).iter().flat_map(|s| s.to_le_bytes::<32>()).collect();
        let recovered = subset.as_slice().mult(&scalars, 255).to_public_key();
        if (recovered == group) != (xs.len() == 3) {
            return Err("inconsistent beacon public shares or wrong threshold".into());
        }
    }
    Ok(())
}

/// Info: (20261219 - Luphia) The beacon value of a group signature.
pub fn value(group_sig: &[u8; 96]) -> B256 {
    keccak256(group_sig)
}

/// Info: (20261219 - Luphia) A draw in `0..n` from a beacon and a subject (`keccak256(beacon ‖ subject) mod n`).
pub fn draw(beacon: B256, subject: B256, n: u64) -> u64 {
    let mut b = [0u8; 64];
    b[..32].copy_from_slice(beacon.as_slice());
    b[32..].copy_from_slice(subject.as_slice());
    (U256::from_be_bytes(keccak256(b).0) % U256::from(n.max(1))).to::<u64>()
}

/// Info: (20261219 - Luphia) A dealt committee: the group public key, each member's share public key and secret share.
#[derive(Debug, Clone)]
pub struct Dealt {
    pub group_key: [u8; 48],
    pub share_keys: Vec<[u8; 48]>,
    pub shares: Vec<[u8; 32]>,
    pub threshold: u8,
}

fn scalar(seed: &[u8], i: u64) -> U256 {
    // Info: (20261219 - Luphia) Two hashes give a value near-uniform modulo R.
    let mut a = seed.to_vec();
    a.extend_from_slice(&i.to_be_bytes());
    let h1 = keccak256(&a);
    a.push(1);
    let h2 = keccak256(&a);
    let hi = U256::from_be_bytes(h1.0) % R;
    let lo = U256::from_be_bytes(h2.0) % R;
    // Info: (20261219 - Luphia) hi · 2^256 + lo (mod R), with 2^256 mod R precomputed by squaring.
    let two128: U256 = (U256::from(1u8) << 128) % R;
    let two256 = two128.mul_mod(two128, R);
    let v = hi.mul_mod(two256, R).add_mod(lo, R);
    if v.is_zero() { U256::from(1) } else { v }
}

fn pk_of(s: U256) -> Result<[u8; 48], String> {
    let sk = SecretKey::from_bytes(&s.to_be_bytes::<32>()).map_err(|e| format!("{e:?}"))?;
    Ok(sk.sk_to_pk().compress())
}

/// Info: (20261219 - Luphia)
/// Deals shares of a fresh group key from `seed` (bootstrap: the platform is the dealer; on
/// development chains the seed is public).
pub fn deal(seed: &[u8], n: usize, t: usize) -> Result<Dealt, String> {
    if !(1..=n).contains(&t) || n > MAX_MEMBERS {
        return Err("need 1 ≤ t ≤ n ≤ 64".into());
    }
    let coeffs: Vec<U256> = (0..t as u64).map(|k| scalar(seed, k)).collect();
    let f = |x: u64| {
        let x = U256::from(x);
        coeffs.iter().rev().fold(U256::ZERO, |acc, c| acc.mul_mod(x, R).add_mod(*c, R))
    };
    let mut shares = Vec::with_capacity(n);
    let mut share_keys = Vec::with_capacity(n);
    for i in 1..=n as u64 {
        let s = f(i);
        if s.is_zero() {
            return Err("degenerate share; use another seed".into());
        }
        shares.push(s.to_be_bytes::<32>());
        share_keys.push(pk_of(s)?);
    }
    Ok(Dealt { group_key: pk_of(coeffs[0])?, share_keys, shares, threshold: t as u8 })
}

// Info: (20261219 - Luphia) ---------- protocol state ----------

use crate::abi::IBorgProtocol::{self as I, IBorgProtocolCalls as Call};
use crate::store::{Store, slot};
use crate::{G_WRITE, epoch, log, platform};
use alloy_primitives::Address;
use alloy_sol_types::SolCall;

fn version(st: &mut Store<'_>) -> Result<u64, String> {
    st.get_u64(slot("bc.version", &[]))
}

fn ek(st: &mut Store<'_>, e: u64, f: &str) -> Result<U256, String> {
    let v = version(st)?;
    Ok(slot("bc.epoch", &[&v.to_be_bytes(), &e.to_be_bytes(), f.as_bytes()]))
}

/// Info: (20261219 - Luphia) The beacon of `e`, if produced.
pub fn of(st: &mut Store<'_>, e: u64) -> Result<Option<B256>, String> {
    let v = st.get_b256(slot("bc.value", &[&e.to_be_bytes()]))?;
    Ok((!v.is_zero()).then_some(v))
}

/// Info: (20261219 - Luphia) Beacon views; `None` when the call is not one.
pub fn view(st: &mut Store<'_>, call: &Call) -> Result<Option<Vec<u8>>, String> {
    Ok(Some(match call {
        Call::beacon(c) => {
            let ck = ek(st, c.epoch, "count")?;
            let shares = st.get_u64(ck)?;
            I::beaconCall::abi_encode_returns(&I::beaconReturn {
                value: of(st, c.epoch)?.unwrap_or_default(),
                shares: shares as u8,
            })
        }
        Call::beaconCommittee(_) => {
            I::beaconCommitteeCall::abi_encode_returns(&I::beaconCommitteeReturn {
                groupKey: st.get_bytes(slot("bc.group", &[]))?.into(),
                members: st.get_u64(slot("bc.n", &[]))? as u8,
                threshold: st.get_u64(slot("bc.t", &[]))? as u8,
            })
        }
        Call::draw(c) => {
            if c.n == 0 {
                return Err("draw from nothing".into());
            }
            let e = c.epoch.checked_sub(2).ok_or("draws use the beacon of two epochs earlier")?;
            let b = of(st, e)?.ok_or_else(|| format!("no beacon for epoch {e} yet"))?;
            I::drawCall::abi_encode_returns(&draw(b, c.subject, c.n))
        }
        _ => return Ok(None),
    }))
}

/// Info: (20261219 - Luphia) Beacon writes; `None` when the call is not one.
pub fn write(
    st: &mut Store<'_>,
    me: Address,
    chain_id: u64,
    call: &Call,
) -> Result<Option<u64>, String> {
    Ok(Some(match call {
        Call::setBeaconCommittee(r) => {
            if st.get_u64(slot("borg.bootstrap", &[]))? != 0 && version(st)? > 0 {
                return Err("bootstrap beacon is pinned by the release".into());
            }
            if me != platform(st)? {
                return Err("only the platform sets the bootstrap beacon committee".into());
            }
            let n = r.shareKeys.len() / 48;
            if r.groupKey.len() != 48 || r.shareKeys.len() % 48 != 0 || n == 0 || n > MAX_MEMBERS {
                return Err("group key is 48 bytes; share keys are 48 bytes each (1–64)".into());
            }
            if r.threshold == 0 || r.threshold as usize > n {
                return Err("threshold must be 1..=members".into());
            }
            for k in std::iter::once(&r.groupKey[..]).chain(r.shareKeys.chunks(48)) {
                if PublicKey::key_validate(k).is_err() {
                    return Err("invalid BLS public key".into());
                }
            }
            let v = version(st)? + 1;
            st.set_u64(slot("bc.version", &[]), v)?;
            st.set_bytes(slot("bc.group", &[]), &r.groupKey)?;
            for (i, k) in r.shareKeys.chunks(48).enumerate() {
                st.set_bytes(
                    slot("bc.key", &[&v.to_be_bytes(), &(i as u64 + 1).to_be_bytes()]),
                    k,
                )?;
            }
            st.set_u64(slot("bc.n", &[]), n as u64)?;
            st.set_u64(slot("bc.t", &[]), r.threshold as u64)?;
            G_WRITE * (2 + n as u64)
        }
        Call::beaconShare(r) => {
            let (n, t) = (st.get_u64(slot("bc.n", &[]))?, st.get_u64(slot("bc.t", &[]))?);
            if n == 0 {
                return Err("no beacon committee".into());
            }
            let e = r.epoch;
            if e > epoch(st)? {
                return Err("shares for a future epoch would reveal its beacon early".into());
            }
            if of(st, e)?.is_some() {
                return Err(format!("the beacon of epoch {e} is already produced"));
            }
            let i = r.index as u64;
            if i == 0 || i > n {
                return Err("no such committee member".into());
            }
            let v = version(st)?;
            let pk = st.get_bytes(slot("bc.key", &[&v.to_be_bytes(), &i.to_be_bytes()]))?;
            if !verify(&pk, &r.sig, chain_id, e) {
                return Err("invalid beacon share".into());
            }
            let have = ek(st, e, &format!("share{i}"))?;
            if !st.get_bytes(have)?.is_empty() {
                return Err("share already submitted".into());
            }
            st.set_bytes(have, &r.sig)?;
            let count_k = ek(st, e, "count")?;
            let count = st.get_u64(count_k)? + 1;
            st.set_u64(count_k, count)?;
            let ak = ek(st, e, &format!("at{count}"))?;
            st.set_u64(ak, i)?;
            let mut gas = G_WRITE * 4;
            if count >= t {
                let mut shares = Vec::with_capacity(t as usize);
                for k in 1..=t {
                    let ak = ek(st, e, &format!("at{k}"))?;
                    let idx = st.get_u64(ak)?;
                    let sk = ek(st, e, &format!("share{idx}"))?;
                    let s = st.get_bytes(sk)?;
                    shares
                        .push((idx, <[u8; 96]>::try_from(s.as_slice()).map_err(|_| "bad share")?));
                }
                let sig = combine(&shares)?;
                let group = st.get_bytes(slot("bc.group", &[]))?;
                if !verify(&group, &sig, chain_id, e) {
                    return Err("shares do not combine to the group signature".into());
                }
                let b = value(&sig);
                st.set_b256(slot("bc.value", &[&e.to_be_bytes()]), b)?;
                log(st, &I::BeaconProduced { epoch: e, value: b });
                gas += G_WRITE * 4;
            }
            gas
        }
        _ => return Ok(None),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_threshold_subset_gives_the_same_group_signature() {
        let d = deal(b"test committee", 4, 3).unwrap();
        let sig = |i: usize| (i as u64 + 1, sign_share(&d.shares[i], 28221, 7).unwrap());
        for (i, k) in d.share_keys.iter().enumerate() {
            assert!(verify(k, &sig(i).1, 28221, 7));
        }
        let a = combine(&[sig(0), sig(1), sig(2)]).unwrap();
        let b = combine(&[sig(3), sig(1), sig(0)]).unwrap();
        let c = combine(&[sig(1), sig(2), sig(3)]).unwrap();
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert!(verify(&d.group_key, &a, 28221, 7));
        // Info: (20261219 - Luphia) Two shares are not enough, and another epoch gives another beacon.
        let two = combine(&[sig(0), sig(1)]).unwrap();
        assert!(!verify(&d.group_key, &two, 28221, 7));
        let other: Vec<_> =
            (0..3).map(|i| (i as u64 + 1, sign_share(&d.shares[i], 28221, 8).unwrap())).collect();
        assert_ne!(value(&combine(&other).unwrap()), value(&a));
    }
}

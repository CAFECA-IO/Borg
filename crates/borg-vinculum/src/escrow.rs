//! Info: (20261219 - Luphia)
//! Genome key escrow, the body side (CHAIN.md §4.5): split the genome key 2-of-3 (Shamir over
//! GF(256), byte by byte), encrypt each share to its holder (ECIES: an ephemeral secp256k1 key,
//! ECDH, SHA-256, ChaCha20-Poly1305), and put two released shares back together.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::ChaCha20Poly1305;
use k256::ecdsa::SigningKey;
use k256::elliptic_curve::sec1::ToEncodedPoint;
use k256::{PublicKey, SecretKey};

fn mul(mut a: u8, mut b: u8) -> u8 {
    let mut p = 0u8;
    while b != 0 {
        if b & 1 != 0 {
            p ^= a;
        }
        let hi = a & 0x80;
        a <<= 1;
        if hi != 0 {
            a ^= 0x1b;
        }
        b >>= 1;
    }
    p
}

fn inv(a: u8) -> u8 {
    // Info: (20261219 - Luphia) a^254 = a^-1 in GF(256)
    let mut r = 1u8;
    for _ in 0..254 {
        r = mul(r, a);
    }
    r
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    use std::io::Read;
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| e.to_string())?;
    Ok(b)
}

/// Info: (20261219 - Luphia) Three shares `(x, bytes)` with x = 1, 2, 3; any two recover the secret.
pub fn split(secret: &[u8; 32]) -> Result<Vec<(u8, [u8; 32])>, String> {
    let slope: [u8; 32] = random()?;
    Ok((1..=3u8)
        .map(|x| {
            let mut s = [0u8; 32];
            for (o, (k, m)) in s.iter_mut().zip(secret.iter().zip(&slope)) {
                *o = k ^ mul(*m, x);
            }
            (x, s)
        })
        .collect())
}

/// Info: (20261219 - Luphia) The secret from two shares.
pub fn combine(a: (u8, [u8; 32]), b: (u8, [u8; 32])) -> Result<[u8; 32], String> {
    if a.0 == b.0 || a.0 == 0 || b.0 == 0 {
        return Err("two distinct shares are needed".into());
    }
    // Info: (20261219 - Luphia) f(0) = y_a·x_b/(x_a⊕x_b) ⊕ y_b·x_a/(x_a⊕x_b)
    let d = inv(a.0 ^ b.0);
    let (la, lb) = (mul(b.0, d), mul(a.0, d));
    let mut out = [0u8; 32];
    for (o, (ya, yb)) in out.iter_mut().zip(a.1.iter().zip(&b.1)) {
        *o = mul(*ya, la) ^ mul(*yb, lb);
    }
    Ok(out)
}

fn kdf(shared: &[u8]) -> [u8; 32] {
    crate::chain::digest(&[b"borg-escrow".as_slice(), shared].concat())
}

/// Info: (20261219 - Luphia) Encrypts to a compressed secp256k1 key: `ephemeral public key (33) ‖ ciphertext`.
pub fn seal_to(public: &[u8], plain: &[u8]) -> Result<Vec<u8>, String> {
    let pk = PublicKey::from_sec1_bytes(public).map_err(|_| "invalid public key")?;
    let eph = SecretKey::from_slice(&random::<32>()?).map_err(|e| e.to_string())?;
    let shared = k256::ecdh::diffie_hellman(eph.to_nonzero_scalar(), pk.as_affine());
    let c = ChaCha20Poly1305::new((&kdf(&shared.raw_secret_bytes()[..])).into());
    let ct = c
        .encrypt((&[0u8; 12]).into(), plain)
        .map_err(|_| "encryption failed")?;
    let mut out = eph.public_key().to_encoded_point(true).as_bytes().to_vec();
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Info: (20261219 - Luphia) Decrypts what [`seal_to`] made for `key`.
pub fn open_with(key: &SigningKey, sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < 33 + 16 {
        return Err("sealed share too short".into());
    }
    let eph = PublicKey::from_sec1_bytes(&sealed[..33]).map_err(|_| "bad ephemeral key")?;
    let sk = SecretKey::from_slice(&key.to_bytes()).map_err(|e| e.to_string())?;
    let shared = k256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), eph.as_affine());
    let c = ChaCha20Poly1305::new((&kdf(&shared.raw_secret_bytes()[..])).into());
    c.decrypt((&[0u8; 12]).into(), &sealed[33..])
        .map_err(|_| "cannot decrypt: not for this key".into())
}

/// Info: (20261219 - Luphia) Compressed public key of a signing key.
pub fn public_key(key: &SigningKey) -> Vec<u8> {
    key.verifying_key()
        .to_encoded_point(true)
        .as_bytes()
        .to_vec()
}

/// Info: (20261219 - Luphia) A share as sealed for a holder: `x ‖ 32 bytes`.
pub fn share_bytes(s: &(u8, [u8; 32])) -> Vec<u8> {
    [vec![s.0], s.1.to_vec()].concat()
}

pub fn share_from(b: &[u8]) -> Result<(u8, [u8; 32]), String> {
    if b.len() != 33 {
        return Err("a share is 33 bytes".into());
    }
    Ok((b[0], b[1..].try_into().expect("32 bytes")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn any_two_of_three_shares_recover_the_key_and_shares_reach_only_their_holder() {
        let secret: [u8; 32] = random().unwrap();
        let s = split(&secret).unwrap();
        for (a, b) in [(0, 1), (0, 2), (1, 2), (2, 0)] {
            assert_eq!(combine(s[a], s[b]).unwrap(), secret);
        }
        assert_ne!(s[0].1, secret, "one share alone is not the key");
        let holder = SigningKey::from_slice(&random::<32>().unwrap()).unwrap();
        let other = SigningKey::from_slice(&random::<32>().unwrap()).unwrap();
        let sealed = seal_to(&public_key(&holder), &share_bytes(&s[1])).unwrap();
        assert_eq!(
            share_from(&open_with(&holder, &sealed).unwrap()).unwrap(),
            s[1]
        );
        assert!(open_with(&other, &sealed).is_err());
    }
}

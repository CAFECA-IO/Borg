//! Info: (20261219 - Luphia)
//! Commission deliveries (CHAIN.md §4.1, v0.44): the delivered files are bundled, encrypted with a
//! fresh key (ChaCha20-Poly1305) and stored as content-addressed blocks; an envelope lists the
//! blocks and the bundle key sealed to each reader's public key (the client; on a dispute the
//! provider seals it again to each juror). The envelope's digest is the commission's `result`.

use crate::chain::{digest, Vinculum, MAX_BLOCK};
use crate::escrow::{open_with, seal_to};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::ChaCha20Poly1305;
use k256::ecdsa::SigningKey;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Info: (20261219 - Luphia) At most this many bytes of files in one delivery.
pub const MAX_DELIVERY: usize = 32 << 20;

/// Info: (20261219 - Luphia) The envelope stored next to the encrypted blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u32,
    /// Info: (20261219 - Luphia) Digests (hex) of the encrypted bundle's blocks, in order.
    pub blocks: Vec<String>,
    /// Info: (20261219 - Luphia) Lower-case `0x…` address → bundle key sealed to that account's public key (hex).
    pub keys: BTreeMap<String, String>,
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    use std::io::Read;
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| e.to_string())?;
    Ok(b)
}

/// Info: (20261219 - Luphia) Bundles `files` (relative path, content): `u32 path length ‖ path ‖ u64 length ‖ data` each.
pub fn bundle(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    for (p, d) in files {
        if p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") {
            return Err(format!("{p}: not a relative path"));
        }
        out.extend_from_slice(&(p.len() as u32).to_be_bytes());
        out.extend_from_slice(p.as_bytes());
        out.extend_from_slice(&(d.len() as u64).to_be_bytes());
        out.extend_from_slice(d);
        if out.len() > MAX_DELIVERY {
            return Err(format!("the delivery exceeds {MAX_DELIVERY} bytes"));
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) The files of a bundle; refuses absolute or escaping paths.
pub fn unbundle(mut b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let take = |b: &mut &[u8], n: usize| -> Result<Vec<u8>, String> {
        if b.len() < n {
            return Err("truncated bundle".into());
        }
        let (h, t) = b.split_at(n);
        *b = t;
        Ok(h.to_vec())
    };
    while !b.is_empty() {
        let n = u32::from_be_bytes(take(&mut b, 4)?.try_into().expect("4 bytes")) as usize;
        let p = String::from_utf8(take(&mut b, n)?).map_err(|_| "path is not UTF-8")?;
        if p.is_empty() || p.starts_with('/') || p.split('/').any(|c| c == "..") {
            return Err(format!("{p}: not a relative path"));
        }
        let m = u64::from_be_bytes(take(&mut b, 8)?.try_into().expect("8 bytes")) as usize;
        if m > MAX_DELIVERY {
            return Err("file too large".into());
        }
        out.push((p, take(&mut b, m)?));
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) Encrypts with `key`: `nonce (12) ‖ ciphertext`.
pub fn encrypt(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    let nonce = random::<12>()?;
    let c = ChaCha20Poly1305::new(key.into());
    let ct = c
        .encrypt((&nonce).into(), plain)
        .map_err(|_| "encryption failed")?;
    Ok([nonce.as_slice(), &ct].concat())
}

pub fn decrypt(key: &[u8; 32], sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < 12 + 16 {
        return Err("ciphertext too short".into());
    }
    let c = ChaCha20Poly1305::new(key.into());
    c.decrypt(sealed[..12].into(), &sealed[12..])
        .map_err(|_| "cannot decrypt: wrong key".into())
}

/// Info: (20261219 - Luphia) Seals the bundle key to each reader `(address, compressed public key)`.
pub fn seal_keys(
    key: &[u8; 32],
    readers: &[(String, Vec<u8>)],
) -> Result<BTreeMap<String, String>, String> {
    readers
        .iter()
        .map(|(a, pk)| Ok((a.to_lowercase(), hex::encode(seal_to(pk, key)?))))
        .collect()
}

/// Info: (20261219 - Luphia) Opens the bundle key sealed to `me`.
pub fn open_key(
    keys: &BTreeMap<String, String>,
    me: &str,
    sk: &SigningKey,
) -> Result<[u8; 32], String> {
    let sealed = keys
        .get(&me.to_lowercase())
        .ok_or("the delivery is not sealed to this account")?;
    let k = open_with(sk, &hex::decode(sealed).map_err(|e| e.to_string())?)?;
    k.try_into().map_err(|_| "bad key length".into())
}

impl Vinculum {
    /// Info: (20261219 - Luphia) Stores a delivery for `readers`; returns (envelope digest, bundle key).
    pub fn put_delivery(
        &self,
        files: &[(String, Vec<u8>)],
        readers: &[(String, Vec<u8>)],
    ) -> Result<([u8; 32], [u8; 32]), String> {
        let key = random::<32>()?;
        let ct = encrypt(&key, &bundle(files)?)?;
        let chunks: Vec<Vec<u8>> = ct.chunks(MAX_BLOCK).map(|c| c.to_vec()).collect();
        let ds = self.put(&chunks)?;
        let env = Envelope {
            v: 1,
            blocks: ds.iter().map(hex::encode).collect(),
            keys: seal_keys(&key, readers)?,
        };
        let raw = serde_json::to_vec(&env).map_err(|e| e.to_string())?;
        let d = self.put(&[raw])?;
        Ok((d[0], key))
    }

    pub fn envelope(&self, d: &[u8; 32]) -> Result<Envelope, String> {
        let raw = self.get_one(d)?;
        if digest(&raw) != *d {
            return Err("the envelope does not match its digest".into());
        }
        serde_json::from_slice(&raw).map_err(|e| e.to_string())
    }

    /// Info: (20261219 - Luphia) The delivered files, decrypted with `key`.
    pub fn delivery_files(
        &self,
        env: &Envelope,
        key: &[u8; 32],
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        let mut ct = Vec::new();
        for h in &env.blocks {
            let d: [u8; 32] = hex::decode(h)
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or("bad block digest")?;
            let b = self.get_one(&d)?;
            if digest(&b) != d {
                return Err("a block does not match its digest".into());
            }
            ct.extend_from_slice(&b);
        }
        unbundle(&decrypt(key, &ct)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_and_keys_round_trip() {
        let files = vec![
            ("a.txt".to_owned(), b"hello".to_vec()),
            ("d/b.bin".to_owned(), vec![0, 1, 2]),
        ];
        let b = bundle(&files).unwrap();
        assert_eq!(unbundle(&b).unwrap(), files);
        assert!(bundle(&[("../x".into(), vec![])]).is_err());
        let key = [7u8; 32];
        let ct = encrypt(&key, &b).unwrap();
        assert_eq!(decrypt(&key, &ct).unwrap(), b);
        assert!(decrypt(&[8u8; 32], &ct).is_err());
        let sk = SigningKey::from_slice(&[3u8; 32]).unwrap();
        let other = SigningKey::from_slice(&[4u8; 32]).unwrap();
        let ks = seal_keys(&key, &[("0xAB".into(), crate::escrow::public_key(&sk))]).unwrap();
        assert_eq!(open_key(&ks, "0xab", &sk).unwrap(), key);
        assert!(open_key(&ks, "0xab", &other).is_err());
        assert!(open_key(&ks, "0xcd", &sk).is_err());
    }
}

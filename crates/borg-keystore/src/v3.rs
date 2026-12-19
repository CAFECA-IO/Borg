//! Info: (20261219 - Luphia)
//! Web3 Secret Storage v3 keystores (scrypt, AES-128-CTR, Keccak-256 MAC): the format geth and
//! MetaMask use, and the one Borg uses for secp256k1 keys and other 32-byte secrets.

use serde_json::{json, Value};
use sha3::{Digest, Keccak256};
use zeroize::Zeroizing;

/// Info: (20261219 - Luphia) scrypt cost of new files: n = 2^18, r = 8, p = 1 (about 256 MiB and a second to open).
pub const LOG_N: u8 = 18;

type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;

fn scrypt_key(
    pw: &[u8],
    salt: &[u8],
    log_n: u8,
    r: u32,
    p: u32,
) -> Result<Zeroizing<[u8; 32]>, String> {
    if !(10..=20).contains(&log_n) {
        return Err(format!("unsupported scrypt n = 2^{log_n}"));
    }
    let params = scrypt::Params::new(log_n, r, p, 32).map_err(|e| format!("scrypt: {e}"))?;
    let mut dk = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(pw, salt, &params, &mut dk[..]).map_err(|e| format!("scrypt: {e}"))?;
    Ok(dk)
}

fn ctr(key: &[u8], iv: &[u8], data: &mut [u8]) {
    use ctr::cipher::{KeyIvInit, StreamCipher};
    Aes128Ctr::new(key.into(), iv.into()).apply_keystream(data);
}

fn mac(dk: &[u8; 32], ct: &[u8]) -> [u8; 32] {
    let mut h = Keccak256::new();
    h.update(&dk[16..]);
    h.update(ct);
    h.finalize().into()
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut b = [0u8; N];
    getrandom::getrandom(&mut b).map_err(|e| format!("randomness: {e}"))?;
    Ok(b)
}

/// Info: (20261219 - Luphia)
/// Encrypts `secret`. `address` is informational (empty for secrets that are not account keys);
/// `extra` fields are added at the top level (e.g. a beacon share's index).
pub fn encrypt(
    secret: &[u8],
    address: &[u8],
    password: &str,
    log_n: u8,
    extra: Value,
) -> Result<Value, String> {
    let (salt, iv) = (random::<32>()?, random::<16>()?);
    let dk = scrypt_key(password.as_bytes(), &salt, log_n, 8, 1)?;
    let mut ct = secret.to_vec();
    ctr(&dk[..16], &iv, &mut ct);
    let id = random::<16>()?;
    let mut v = json!({
        "address": hex::encode(address),
        "crypto": {
            "cipher": "aes-128-ctr",
            "cipherparams": { "iv": hex::encode(iv) },
            "ciphertext": hex::encode(&ct),
            "kdf": "scrypt",
            "kdfparams": { "dklen": 32, "n": 1u64 << log_n, "r": 8, "p": 1, "salt": hex::encode(salt) },
            "mac": hex::encode(mac(&dk, &ct)),
        },
        "id": hex::encode(id),
        "version": 3,
    });
    if let (Some(o), Value::Object(e)) = (v.as_object_mut(), extra) {
        o.extend(e);
    }
    Ok(v)
}

/// Info: (20261219 - Luphia) Decrypts a v3 keystore (scrypt).
pub fn decrypt(v: &Value, password: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    if v.get("version").and_then(Value::as_u64) != Some(3) {
        return Err("not a v3 keystore".into());
    }
    let c = v
        .get("crypto")
        .or_else(|| v.get("Crypto"))
        .ok_or("missing crypto")?;
    let s = |k: &str| {
        c.get(k)
            .and_then(Value::as_str)
            .ok_or(format!("missing {k}"))
    };
    if s("cipher")? != "aes-128-ctr" || s("kdf")? != "scrypt" {
        return Err("unsupported keystore (aes-128-ctr with scrypt only)".into());
    }
    let kp = c.get("kdfparams").ok_or("missing kdfparams")?;
    let n = |k: &str| {
        kp.get(k)
            .and_then(Value::as_u64)
            .ok_or(format!("missing {k}"))
    };
    let h = |x: &str| hex::decode(x).map_err(|e| e.to_string());
    let nn = n("n")?;
    if !nn.is_power_of_two() || n("dklen")? != 32 {
        return Err("unsupported scrypt parameters".into());
    }
    let salt = h(kp
        .get("salt")
        .and_then(Value::as_str)
        .ok_or("missing salt")?)?;
    let dk = scrypt_key(
        password.as_bytes(),
        &salt,
        nn.trailing_zeros() as u8,
        n("r")? as u32,
        n("p")? as u32,
    )?;
    let mut ct = Zeroizing::new(h(s("ciphertext")?)?);
    if h(s("mac")?)? != mac(&dk, &ct) {
        return Err("wrong password".into());
    }
    let iv = h(c
        .get("cipherparams")
        .and_then(|p| p.get("iv"))
        .and_then(Value::as_str)
        .ok_or("missing iv")?)?;
    if iv.len() != 16 {
        return Err("bad iv".into());
    }
    ctr(&dk[..16], &iv, &mut ct);
    Ok(ct)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_wrong_password() {
        let v = encrypt(&[7u8; 32], &[1u8; 20], "pw", 10, json!({"beaconIndex": 2})).unwrap();
        assert_eq!(v["beaconIndex"], 2);
        assert_eq!(&**decrypt(&v, "pw").unwrap(), &[7u8; 32]);
        assert!(decrypt(&v, "other").unwrap_err().contains("wrong password"));
        assert!(!v.to_string().contains(&hex::encode([7u8; 32])));
    }

    /// Info: (20261219 - Luphia) A keystore written by `eth-keyfile` (the Python implementation geth's format follows).
    #[test]
    fn decrypts_a_keystore_from_another_implementation() {
        let v: Value = serde_json::from_str(r#"{"address": "008AeEda4D805471dF9b2A5B0f38A0C3bCBA786b", "crypto": {"cipher": "aes-128-ctr", "cipherparams": {"iv": "a0c744072dde379740d263a4e073b041"}, "ciphertext": "f32355401baa70e38796f6143d1d0bf7cb4167accceaa8223ce6a2334595e098", "kdf": "scrypt", "kdfparams": {"dklen": 32, "n": 1024, "r": 8, "p": 1, "salt": "2655c79880d164676b153b374f2b6c2f"}, "mac": "f0fefdfebdb082f148997689773a92cc00e3283708fde112f3c647c660629292"}, "id": "5f24cdb9-4331-4e11-a45e-cc405b40ea79", "version": 3}"#).unwrap();
        assert_eq!(
            hex::encode(&**decrypt(&v, "testpassword").unwrap()),
            "7a28b5ba57c53603b0b07b56bba752f7784bf506fa95edc395f5cf6c7514fe9d"
        );
    }
}

//! Info: (20261219 - Luphia)
//! 指令的簽章（PLAN §10.5）：`secp256k1-eip712`。
//!
//! - **簽署的內容**：指令全文中 `[signature]` 那一行之前的文字（`[signature]` 必須是最後一段），
//!   以 keccak256 雜湊後放進 EIP-712 結構
//!   `Directive(uint8 kind,address drone,uint32 version,bytes32 body)`；
//!   domain 為 `EIP712Domain(string name,string version,uint256 chainId)`，name = "Borg Directive"、version = "1"。
//!   平台指令的 `drone` 是零地址，主人指令是這個 drone 的地址；`version` 必須等於 `DirectiveRegistry` 上的版本，
//!   所以舊版本的全文不能被當成新版本重放，也不能搬到別的 drone。
//! - **平台指令**：以編譯進 Kernel 的平台根地址驗證；或由根金鑰簽發的輪替金鑰簽署，
//!   輪替證書是根金鑰對 `KeyRotation(address key,uint32 serial)` 的簽章。序號只能增加：
//!   Kernel 接受過序號 n 的輪替金鑰後，序號小於 n 的金鑰不再被接受（舊金鑰外洩後的替換）。
//! - **主人指令**：簽署者必須是帳戶登錄上這個 drone 目前的主人地址。

use crate::{Directive, Issuer};
use k256::ecdsa::{RecoveryId, Signature as EcdsaSig, SigningKey, VerifyingKey};
use sha3::{Digest, Keccak256};

pub const ALG: &str = "secp256k1-eip712";

/// Info: (20261228 - Luphia) 僅供開發鏈使用的 Hardhat #0（`dev::PLATFORM_KEY`）。正式鏈另行登記。
pub const PLATFORM_ROOT: &str = "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266";

/// Info: (20261219 - Luphia) Borg 測試網（.146／.147／.149，`docs/TESTNET.md`）的鏈 id 與平台根地址（.147 的 `keys/platform.json`）。
pub const TESTNET_CHAIN_ID: u64 = 28222;
pub const TESTNET_PLATFORM_ROOT: &str = "0x333ac7c4cf17f67ad6fd1be6f8cacc15f9abc62b";

/// Info: (20261228 - Luphia) 平台根地址隨程式發布（PLAN §10.5）。未核准的鏈一律拒絕。
pub fn platform_root(chain_id: u64) -> Result<&'static str, SigError> {
    match chain_id {
        DEV_CHAIN_ID => Ok(PLATFORM_ROOT),
        TESTNET_CHAIN_ID => Ok(TESTNET_PLATFORM_ROOT),
        _ => Err(SigError::UnknownChain(chain_id)),
    }
}

/// Info: (20261219 - Luphia) 開發鏈的鏈 id（`CHAIN-C0.md`）。
pub const DEV_CHAIN_ID: u64 = 28221;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SigError {
    #[error("no approved platform root for chain {0}")]
    UnknownChain(u64),
    #[error("directive is not signed")]
    Unsigned,
    #[error("unsupported signature algorithm {0}")]
    Alg(String),
    #[error("malformed signature: {0}")]
    Malformed(String),
    #[error("signed by {got}, expected {expected}")]
    WrongSigner { got: String, expected: String },
    #[error("rotation key {key} has no valid certificate from the platform root")]
    BadCertificate { key: String },
    #[error("rotation key serial {serial} is older than the accepted serial {min}")]
    StaleRotation { serial: u32, min: u32 },
    #[error("directive says version {meta} but the registry holds version {registry}")]
    VersionMismatch { meta: u32, registry: u32 },
    #[error("[signature] must be the last section")]
    NotLast,
}

/// Info: (20261219 - Luphia) 驗證通過的簽署者。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signer {
    pub address: String,
    /// Info: (20261219 - Luphia) 由輪替金鑰簽署時的序號；根金鑰直接簽署時為 0。
    pub serial: u32,
}

fn keccak(b: &[u8]) -> [u8; 32] {
    Keccak256::digest(b).into()
}

fn word_u(v: u64) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[24..].copy_from_slice(&v.to_be_bytes());
    w
}

fn word_addr(a: &[u8; 20]) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

pub fn parse_addr(s: &str) -> Result<[u8; 20], SigError> {
    let h = s.trim().trim_start_matches("0x");
    let b = hex::decode(h).map_err(|_| SigError::Malformed(format!("address {s}")))?;
    b.try_into()
        .map_err(|_| SigError::Malformed(format!("address {s}")))
}

pub fn addr_hex(a: &[u8; 20]) -> String {
    format!("0x{}", hex::encode(a))
}

fn address_of(vk: &VerifyingKey) -> [u8; 20] {
    let p = vk.to_encoded_point(false);
    let h = keccak(&p.as_bytes()[1..]);
    h[12..].try_into().expect("20 bytes")
}

fn domain(chain_id: u64) -> [u8; 32] {
    let mut b = Vec::with_capacity(128);
    b.extend(keccak(
        b"EIP712Domain(string name,string version,uint256 chainId)",
    ));
    b.extend(keccak(b"Borg Directive"));
    b.extend(keccak(b"1"));
    b.extend(word_u(chain_id));
    keccak(&b)
}

fn typed(chain_id: u64, struct_hash: [u8; 32]) -> [u8; 32] {
    let mut b = vec![0x19, 0x01];
    b.extend(domain(chain_id));
    b.extend(struct_hash);
    keccak(&b)
}

/// Info: (20261219 - Luphia) 指令的 EIP-712 摘要。
pub fn directive_digest(
    chain_id: u64,
    kind: Issuer,
    drone: &[u8; 20],
    version: u32,
    body: &str,
) -> [u8; 32] {
    let mut b = Vec::with_capacity(160);
    b.extend(keccak(
        b"Directive(uint8 kind,address drone,uint32 version,bytes32 body)",
    ));
    b.extend(word_u(match kind {
        Issuer::Platform => 0,
        Issuer::Owner => 1,
    }));
    b.extend(word_addr(drone));
    b.extend(word_u(u64::from(version)));
    b.extend(keccak(body.as_bytes()));
    typed(chain_id, keccak(&b))
}

/// Info: (20261219 - Luphia) 輪替證書的 EIP-712 摘要。
pub fn rotation_digest(chain_id: u64, key: &[u8; 20], serial: u32) -> [u8; 32] {
    let mut b = Vec::with_capacity(96);
    b.extend(keccak(b"KeyRotation(address key,uint32 serial)"));
    b.extend(word_addr(key));
    b.extend(word_u(u64::from(serial)));
    typed(chain_id, keccak(&b))
}

fn sign_digest(key: &SigningKey, d: &[u8; 32]) -> String {
    let (sig, rec) = key
        .sign_prehash_recoverable(d)
        .expect("signing a 32-byte digest");
    let mut out = sig.to_bytes().to_vec();
    out.push(rec.to_byte());
    format!("0x{}", hex::encode(out))
}

fn recover(d: &[u8; 32], sig_hex: &str) -> Result<[u8; 20], SigError> {
    let b = hex::decode(sig_hex.trim().trim_start_matches("0x"))
        .map_err(|_| SigError::Malformed("signature is not hex".into()))?;
    if b.len() != 65 {
        return Err(SigError::Malformed("signature must be 65 bytes".into()));
    }
    let sig = EcdsaSig::from_slice(&b[..64]).map_err(|e| SigError::Malformed(e.to_string()))?;
    // Info: (20261219 - Luphia) 接受 27/28 形式的 v
    let v = if b[64] >= 27 { b[64] - 27 } else { b[64] };
    let rec = RecoveryId::from_byte(v).ok_or(SigError::Malformed("bad recovery id".into()))?;
    let vk = VerifyingKey::recover_from_prehash(d, &sig, rec)
        .map_err(|e| SigError::Malformed(e.to_string()))?;
    Ok(address_of(&vk))
}

/// Info: (20261219 - Luphia) 簽署的內容：`[signature]` 那一行之前的全文。沒有簽章段時回傳整份全文與 false。
pub fn signed_body(text: &str) -> Result<(&str, bool), SigError> {
    let mut offset = 0;
    let mut found = None;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if found.is_some() && t.starts_with('[') {
            return Err(SigError::NotLast);
        }
        if t == "[signature]" && found.is_none() {
            found = Some(offset);
        }
        offset += line.len();
    }
    Ok(match found {
        Some(i) => (&text[..i], true),
        None => (text, false),
    })
}

fn check_version(d: &Directive, registry_version: u32) -> Result<(), SigError> {
    if d.meta.version != registry_version {
        return Err(SigError::VersionMismatch {
            meta: d.meta.version,
            registry: registry_version,
        });
    }
    Ok(())
}

fn signature(d: &Directive) -> Result<&crate::Signature, SigError> {
    let s = d.signature.as_ref().ok_or(SigError::Unsigned)?;
    if s.alg != ALG {
        return Err(SigError::Alg(s.alg.clone()));
    }
    Ok(s)
}

/// Info: (20261219 - Luphia) 驗證平台指令。`min_serial` 是已接受過的最大輪替序號。
pub fn verify_platform(
    text: &str,
    d: &Directive,
    registry_version: u32,
    chain_id: u64,
    root: &str,
    min_serial: u32,
) -> Result<Signer, SigError> {
    check_version(d, registry_version)?;
    let (body, signed) = signed_body(text)?;
    if !signed {
        return Err(SigError::Unsigned);
    }
    let s = signature(d)?;
    let root = parse_addr(root)?;
    let got = recover(
        &directive_digest(chain_id, Issuer::Platform, &[0; 20], d.meta.version, body),
        &s.value,
    )?;
    if got == root {
        return Ok(Signer {
            address: addr_hex(&root),
            serial: 0,
        });
    }
    // Info: (20261219 - Luphia) 輪替金鑰：證書要由根金鑰簽發，且序號不能倒退
    let (Some(cert), Some(serial)) = (s.cert.as_deref(), s.serial) else {
        return Err(SigError::WrongSigner {
            got: addr_hex(&got),
            expected: addr_hex(&root),
        });
    };
    if recover(&rotation_digest(chain_id, &got, serial), cert)? != root {
        return Err(SigError::BadCertificate {
            key: addr_hex(&got),
        });
    }
    if serial < min_serial {
        return Err(SigError::StaleRotation {
            serial,
            min: min_serial,
        });
    }
    Ok(Signer {
        address: addr_hex(&got),
        serial,
    })
}

/// Info: (20261219 - Luphia) 驗證主人指令：簽署者必須是帳戶登錄上這個 drone 目前的主人。
pub fn verify_owner(
    text: &str,
    d: &Directive,
    registry_version: u32,
    chain_id: u64,
    drone: &str,
    owner: &str,
) -> Result<Signer, SigError> {
    check_version(d, registry_version)?;
    let (body, signed) = signed_body(text)?;
    if !signed {
        return Err(SigError::Unsigned);
    }
    let s = signature(d)?;
    let got = recover(
        &directive_digest(
            chain_id,
            Issuer::Owner,
            &parse_addr(drone)?,
            d.meta.version,
            body,
        ),
        &s.value,
    )?;
    let owner = parse_addr(owner)?;
    if got != owner {
        return Err(SigError::WrongSigner {
            got: addr_hex(&got),
            expected: addr_hex(&owner),
        });
    }
    Ok(Signer {
        address: addr_hex(&got),
        serial: 0,
    })
}

/// Info: (20261219 - Luphia)
/// 簽署一份指令：在全文後面加上 `[signature]` 段（原文不能已有簽章段）。
/// `drone` 對平台指令為 None。`rotation` 是（根金鑰簽發的證書, 序號），以輪替金鑰簽署時提供。
pub fn sign(
    text: &str,
    kind: Issuer,
    drone: Option<&str>,
    version: u32,
    chain_id: u64,
    key: &SigningKey,
    rotation: Option<(&str, u32)>,
) -> Result<String, SigError> {
    let (_, signed) = signed_body(text)?;
    if signed {
        return Err(SigError::Malformed("already signed".into()));
    }
    // Info: (20261219 - Luphia) 簽署的內容 = 原文（補上結尾換行）加一個空行，也就是 `signed_body` 會切出的部分
    let mut body = text.to_owned();
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body.push('\n');
    let drone = match drone {
        Some(d) => parse_addr(d)?,
        None => [0; 20],
    };
    let value = sign_digest(
        key,
        &directive_digest(chain_id, kind, &drone, version, &body),
    );
    let mut out = format!("{body}[signature]\nalg   = \"{ALG}\"\nvalue = \"{value}\"\n");
    if let Some((cert, serial)) = rotation {
        out.push_str(&format!("cert  = \"{cert}\"\nserial = {serial}\n"));
    }
    debug_assert_eq!(signed_body(&out).map(|(b, _)| b.len()), Ok(body.len()));
    Ok(out)
}

/// Info: (20261219 - Luphia) 根金鑰為輪替金鑰簽發證書。
pub fn certify_rotation(
    root: &SigningKey,
    key: &str,
    serial: u32,
    chain_id: u64,
) -> Result<String, SigError> {
    Ok(sign_digest(
        root,
        &rotation_digest(chain_id, &parse_addr(key)?, serial),
    ))
}

pub fn key_from_hex(s: &str) -> Result<SigningKey, SigError> {
    let b = hex::decode(s.trim().trim_start_matches("0x"))
        .map_err(|_| SigError::Malformed("key is not hex".into()))?;
    SigningKey::from_slice(&b).map_err(|e| SigError::Malformed(e.to_string()))
}

pub fn key_address(k: &SigningKey) -> String {
    addr_hex(&address_of(k.verifying_key()))
}

/// Info: (20261219 - Luphia) 開發鏈用的金鑰（公開的 Hardhat 測試金鑰，**只能用於開發鏈與測試**）。
pub mod dev {
    use super::*;

    /// Info: (20261219 - Luphia) Hardhat #0：開發鏈的平台金鑰，對應 [`PLATFORM_ROOT`]。
    pub const PLATFORM_KEY: &str =
        "ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80";

    /// Info: (20261219 - Luphia) 以開發用的平台金鑰簽署平台指令。
    pub fn sign_platform(text: &str, version: u32) -> String {
        let k = key_from_hex(PLATFORM_KEY).expect("dev key");
        sign(
            text,
            Issuer::Platform,
            None,
            version,
            DEV_CHAIN_ID,
            &k,
            None,
        )
        .expect("dev platform directive is signable")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: &str = "[meta]\nkind = \"platform\"\nversion = 3\n\n[[article]]\nid = \"P-1\"\neffect = \"forbid\"\napplies_to = [\"ext.*\"]\n";

    fn parse(t: &str) -> Directive {
        Directive::from_toml(t).unwrap()
    }

    #[test]
    fn only_approved_chains_have_platform_roots() {
        assert_eq!(platform_root(DEV_CHAIN_ID), Ok(PLATFORM_ROOT));
        assert_eq!(platform_root(TESTNET_CHAIN_ID), Ok(TESTNET_PLATFORM_ROOT));
        for id in [0, 1, 8017, 99_432_001, 99_432_002, u64::MAX] {
            assert_eq!(platform_root(id), Err(SigError::UnknownChain(id)));
        }
    }

    #[test]
    fn root_signed_platform_directive_verifies() {
        assert_eq!(
            key_address(&key_from_hex(dev::PLATFORM_KEY).unwrap()),
            PLATFORM_ROOT
        );
        let t = dev::sign_platform(BODY, 3);
        let s = verify_platform(&t, &parse(&t), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0).unwrap();
        assert_eq!(
            s,
            Signer {
                address: PLATFORM_ROOT.into(),
                serial: 0
            }
        );
    }

    #[test]
    fn tampering_replay_and_wrong_keys_are_rejected() {
        let t = dev::sign_platform(BODY, 3);
        let d = parse(&t);
        // Info: (20261219 - Luphia) 改一個字（例如把 forbid 改成 allow）
        let bad = t.replace("\"forbid\"", "\"allow\"");
        assert!(matches!(
            verify_platform(&bad, &parse(&bad), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0),
            Err(SigError::WrongSigner { .. })
        ));
        // Info: (20261219 - Luphia) 登記成別的版本（重放舊全文）
        assert_eq!(
            verify_platform(&t, &d, 4, DEV_CHAIN_ID, PLATFORM_ROOT, 0),
            Err(SigError::VersionMismatch {
                meta: 3,
                registry: 4
            })
        );
        // Info: (20261219 - Luphia) 別條鏈
        assert!(verify_platform(&t, &d, 3, 1, PLATFORM_ROOT, 0).is_err());
        // Info: (20261219 - Luphia) 沒有簽章
        assert_eq!(
            verify_platform(BODY, &parse(BODY), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0),
            Err(SigError::Unsigned)
        );
        // Info: (20261219 - Luphia) 其他金鑰簽的
        let other = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let t2 = sign(BODY, Issuer::Platform, None, 3, DEV_CHAIN_ID, &other, None).unwrap();
        assert!(matches!(
            verify_platform(&t2, &parse(&t2), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0),
            Err(SigError::WrongSigner { .. })
        ));
        // Info: (20261219 - Luphia) 簽章段之後又加了條文
        let tail = format!("{t}\n[[article]]\nid = \"X\"\n");
        assert!(signed_body(&tail).is_err());
    }

    #[test]
    fn rotation_keys_need_a_root_certificate_and_cannot_go_back() {
        let root = key_from_hex(dev::PLATFORM_KEY).unwrap();
        let k1 = SigningKey::from_slice(&[1u8; 32]).unwrap();
        let k2 = SigningKey::from_slice(&[2u8; 32]).unwrap();
        let c1 = certify_rotation(&root, &key_address(&k1), 1, DEV_CHAIN_ID).unwrap();
        let c2 = certify_rotation(&root, &key_address(&k2), 2, DEV_CHAIN_ID).unwrap();
        let t1 = sign(
            BODY,
            Issuer::Platform,
            None,
            3,
            DEV_CHAIN_ID,
            &k1,
            Some((&c1, 1)),
        )
        .unwrap();
        let t2 = sign(
            BODY,
            Issuer::Platform,
            None,
            3,
            DEV_CHAIN_ID,
            &k2,
            Some((&c2, 2)),
        )
        .unwrap();
        let s1 = verify_platform(&t1, &parse(&t1), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0).unwrap();
        assert_eq!(s1.serial, 1);
        assert_eq!(
            verify_platform(&t2, &parse(&t2), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 1)
                .unwrap()
                .serial,
            2
        );
        // Info: (20261219 - Luphia) 換成 k2 之後，k1 不再被接受
        assert_eq!(
            verify_platform(&t1, &parse(&t1), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 2),
            Err(SigError::StaleRotation { serial: 1, min: 2 })
        );
        // Info: (20261219 - Luphia) 自己簽的證書不算
        let fake = certify_rotation(&k1, &key_address(&k1), 9, DEV_CHAIN_ID).unwrap();
        let t3 = sign(
            BODY,
            Issuer::Platform,
            None,
            3,
            DEV_CHAIN_ID,
            &k1,
            Some((&fake, 9)),
        )
        .unwrap();
        assert!(matches!(
            verify_platform(&t3, &parse(&t3), 3, DEV_CHAIN_ID, PLATFORM_ROOT, 0),
            Err(SigError::BadCertificate { .. })
        ));
    }

    #[test]
    fn owner_directive_binds_owner_and_drone() {
        let owner = SigningKey::from_slice(&[5u8; 32]).unwrap();
        let drone = "0x70997970c51812dc3a010c7d01b50e0d17dc79c8";
        let body = "[meta]\nkind = \"owner\"\nversion = 1\n";
        let t = sign(
            body,
            Issuer::Owner,
            Some(drone),
            1,
            DEV_CHAIN_ID,
            &owner,
            None,
        )
        .unwrap();
        let d = parse(&t);
        assert!(verify_owner(&t, &d, 1, DEV_CHAIN_ID, drone, &key_address(&owner)).is_ok());
        // Info: (20261219 - Luphia) 改派後的新主人不是簽署者
        let new_owner = key_address(&SigningKey::from_slice(&[6u8; 32]).unwrap());
        assert!(verify_owner(&t, &d, 1, DEV_CHAIN_ID, drone, &new_owner).is_err());
        // Info: (20261219 - Luphia) 搬到別的 drone
        let other = "0x3c44cdddb6a900fa2b585dd299e03d12fa4293bc";
        assert!(verify_owner(&t, &d, 1, DEV_CHAIN_ID, other, &key_address(&owner)).is_err());
    }
}

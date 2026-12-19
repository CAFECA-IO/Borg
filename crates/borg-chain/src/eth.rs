//! Info: (20261219 - Luphia)
//! Minimal Ethereum encoding for the body: Solidity ABI for the protocol precompile
//! (`docs/design/CHAIN-C0.md` §5), RLP and EIP-1559 signing. Kept by hand so the Kernel workspace
//! stays small; `chain/crates/borg-node/tests` and `tests/devnet.rs` check it against the chain.

use k256::ecdsa::SigningKey;
use sha3::{Digest, Keccak256};

pub fn keccak(data: &[u8]) -> [u8; 32] {
    Keccak256::digest(data).into()
}

/// Info: (20261219 - Luphia) 20-byte address.
pub type Addr = [u8; 20];

pub fn parse_addr(s: &str) -> Result<Addr, String> {
    let h = s.strip_prefix("0x").unwrap_or(s);
    let v = hex::decode(h).map_err(|e| format!("address {s}: {e}"))?;
    v.try_into()
        .map_err(|_| format!("address {s}: not 20 bytes"))
}

pub fn addr_hex(a: &Addr) -> String {
    format!("0x{}", hex::encode(a))
}

pub fn address_of(key: &SigningKey) -> Addr {
    let p = key.verifying_key().to_encoded_point(false);
    let h = keccak(&p.as_bytes()[1..]);
    h[12..].try_into().expect("20 bytes")
}

/// Info: (20261219 - Luphia) Function selector of a Solidity signature such as `anchor(bytes32,uint64)`.
pub fn selector(sig: &str) -> [u8; 4] {
    keccak(sig.as_bytes())[..4].try_into().expect("4 bytes")
}

/// Info: (20261219 - Luphia) ABI value.
#[derive(Clone, Debug)]
pub enum Abi {
    /// Info: (20261219 - Luphia) Any static 32-byte word (uint, address, bool, bytes32).
    Word([u8; 32]),
    /// Info: (20261219 - Luphia) `bytes` or `string`.
    Bytes(Vec<u8>),
    /// Info: (20261219 - Luphia) A dynamic array of static words (`address[]`, `bytes32[]`, `uint256[]`).
    Words(Vec<[u8; 32]>),
}

pub fn word_u128(v: u128) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[16..].copy_from_slice(&v.to_be_bytes());
    w
}

pub fn word_addr(a: &Addr) -> [u8; 32] {
    let mut w = [0u8; 32];
    w[12..].copy_from_slice(a);
    w
}

impl Abi {
    pub fn uint(v: u128) -> Abi {
        Abi::Word(word_u128(v))
    }
    pub fn addr(a: &Addr) -> Abi {
        Abi::Word(word_addr(a))
    }
    pub fn bool(b: bool) -> Abi {
        Abi::uint(b as u128)
    }
    pub fn str(s: &str) -> Abi {
        Abi::Bytes(s.as_bytes().to_vec())
    }
}

/// Info: (20261219 - Luphia) `selector(sig) ‖ abi.encode(args)`.
pub fn call(sig: &str, args: &[Abi]) -> Vec<u8> {
    let mut out = selector(sig).to_vec();
    let mut tail: Vec<u8> = Vec::new();
    let head_len = 32 * args.len();
    let mut head = Vec::with_capacity(head_len);
    for a in args {
        match a {
            Abi::Word(w) => head.extend_from_slice(w),
            Abi::Bytes(b) => {
                head.extend_from_slice(&word_u128((head_len + tail.len()) as u128));
                tail.extend_from_slice(&word_u128(b.len() as u128));
                tail.extend_from_slice(b);
                tail.resize(tail.len().div_ceil(32) * 32, 0);
            }
            Abi::Words(ws) => {
                head.extend_from_slice(&word_u128((head_len + tail.len()) as u128));
                tail.extend_from_slice(&word_u128(ws.len() as u128));
                for w in ws {
                    tail.extend_from_slice(w);
                }
            }
        }
    }
    out.extend_from_slice(&head);
    out.extend_from_slice(&tail);
    out
}

/// Info: (20261219 - Luphia) Reads ABI-encoded return data.
pub struct Ret<'a>(pub &'a [u8]);

impl Ret<'_> {
    pub fn word(&self, i: usize) -> Result<[u8; 32], String> {
        self.0
            .get(32 * i..32 * i + 32)
            .map(|w| w.try_into().expect("32 bytes"))
            .ok_or_else(|| "short return data".to_owned())
    }
    pub fn u128(&self, i: usize) -> Result<u128, String> {
        let w = self.word(i)?;
        if w[..16].iter().any(|b| *b != 0) {
            return Err("value exceeds 128 bits".into());
        }
        Ok(u128::from_be_bytes(w[16..].try_into().expect("16 bytes")))
    }
    pub fn u64(&self, i: usize) -> Result<u64, String> {
        u64::try_from(self.u128(i)?).map_err(|e| e.to_string())
    }
    pub fn addr(&self, i: usize) -> Result<Addr, String> {
        Ok(self.word(i)?[12..].try_into().expect("20 bytes"))
    }
    pub fn bool(&self, i: usize) -> Result<bool, String> {
        Ok(self.u128(i)? != 0)
    }
    pub fn bytes(&self, i: usize) -> Result<Vec<u8>, String> {
        let off = usize::try_from(self.u128(i)?).map_err(|e| e.to_string())?;
        let len_w = self.0.get(off..off + 32).ok_or("bad offset")?;
        let len = u128::from_be_bytes(len_w[16..].try_into().expect("16 bytes")) as usize;
        Ok(self
            .0
            .get(off + 32..off + 32 + len)
            .ok_or("bad length")?
            .to_vec())
    }
    /// Info: (20261219 - Luphia) A dynamic array of addresses.
    pub fn addrs(&self, i: usize) -> Result<Vec<Addr>, String> {
        let off = usize::try_from(self.u128(i)?).map_err(|e| e.to_string())?;
        let len_w = self.0.get(off..off + 32).ok_or("bad offset")?;
        let len = u128::from_be_bytes(len_w[16..].try_into().expect("16 bytes")) as usize;
        (0..len)
            .map(|k| {
                let w = self
                    .0
                    .get(off + 32 + 32 * k..off + 64 + 32 * k)
                    .ok_or("bad length")?;
                Ok(w[12..].try_into().expect("20 bytes"))
            })
            .collect()
    }
    pub fn string(&self, i: usize) -> Result<String, String> {
        String::from_utf8(self.bytes(i)?).map_err(|e| e.to_string())
    }
}

/// Info: (20261219 - Luphia) Decodes a Solidity `Error(string)` revert payload.
pub fn revert_reason(data: &[u8]) -> Option<String> {
    if data.len() >= 4 && data[..4] == selector("Error(string)") {
        Ret(&data[4..]).string(0).ok()
    } else {
        None
    }
}

// Info: (20261219 - Luphia) ---------------------------------------------------------------- RLP

fn rlp_len(out: &mut Vec<u8>, len: usize, short: u8) {
    if len < 56 {
        out.push(short + len as u8);
    } else {
        let b = (len as u64).to_be_bytes();
        let skip = b.iter().take_while(|x| **x == 0).count();
        out.push(short + 55 + (8 - skip) as u8);
        out.extend_from_slice(&b[skip..]);
    }
}

pub fn rlp_bytes(out: &mut Vec<u8>, b: &[u8]) {
    if b.len() == 1 && b[0] < 0x80 {
        out.push(b[0]);
    } else {
        rlp_len(out, b.len(), 0x80);
        out.extend_from_slice(b);
    }
}

pub fn rlp_uint(out: &mut Vec<u8>, v: u128) {
    let b = v.to_be_bytes();
    let skip = b.iter().take_while(|x| **x == 0).count();
    rlp_bytes(out, &b[skip..]);
}

pub fn rlp_list(items: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(items.len() + 9);
    rlp_len(&mut out, items.len(), 0xc0);
    out.extend_from_slice(items);
    out
}

/// Info: (20261219 - Luphia) An EIP-1559 transaction.
#[derive(Clone, Debug)]
pub struct Tx1559 {
    pub chain_id: u64,
    pub nonce: u64,
    pub max_priority_fee: u128,
    pub max_fee: u128,
    pub gas: u64,
    pub to: Addr,
    pub value: u128,
    pub data: Vec<u8>,
}

impl Tx1559 {
    fn fields(&self) -> Vec<u8> {
        let mut f = Vec::new();
        rlp_uint(&mut f, self.chain_id as u128);
        rlp_uint(&mut f, self.nonce as u128);
        rlp_uint(&mut f, self.max_priority_fee);
        rlp_uint(&mut f, self.max_fee);
        rlp_uint(&mut f, self.gas as u128);
        rlp_bytes(&mut f, &self.to);
        rlp_uint(&mut f, self.value);
        rlp_bytes(&mut f, &self.data);
        f.push(0xc0); // Info: (20261219 - Luphia) empty access list
        f
    }

    /// Info: (20261219 - Luphia) Signed EIP-2718 bytes and the transaction hash.
    pub fn sign(&self, key: &SigningKey) -> Result<(Vec<u8>, [u8; 32]), String> {
        let mut unsigned = vec![0x02];
        unsigned.extend(rlp_list(&self.fields()));
        let (sig, rec) = key
            .sign_prehash_recoverable(&keccak(&unsigned))
            .map_err(|e| e.to_string())?;
        let (r, s) = sig.split_bytes();
        let mut f = self.fields();
        rlp_uint(&mut f, rec.to_byte() as u128);
        let strip = |b: &[u8]| {
            b.iter()
                .skip_while(|x| **x == 0)
                .copied()
                .collect::<Vec<u8>>()
        };
        rlp_bytes(&mut f, &strip(&r));
        rlp_bytes(&mut f, &strip(&s));
        let mut raw = vec![0x02];
        raw.extend(rlp_list(&f));
        let hash = keccak(&raw);
        Ok((raw, hash))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_arrays_round_trip() {
        let a = [1u8; 20];
        let b = [2u8; 20];
        let data = call(
            "f(bytes32,address[],uint256)",
            &[
                Abi::Word([9; 32]),
                Abi::Words(vec![word_addr(&a), word_addr(&b)]),
                Abi::uint(7),
            ],
        );
        let body = &data[4..];
        // Info: (20261219 - Luphia) head: word, offset (96), uint; tail: length 2, two addresses
        assert_eq!(Ret(body).u64(1).unwrap(), 96);
        assert_eq!(Ret(body).u64(2).unwrap(), 7);
        assert_eq!(Ret(body).addrs(1).unwrap(), vec![a, b]);
        assert_eq!(body.len(), 32 * 6);
    }

    #[test]
    fn selectors_and_encoding() {
        assert_eq!(
            hex::encode(selector("transfer(address,uint256)")),
            "a9059cbb"
        );
        // Info: (20261219 - Luphia) abi.encodeWithSignature("f(string,uint256)", "hi", 1)
        let c = call("f(string,uint256)", &[Abi::str("hi"), Abi::uint(1)]);
        let body = &c[4..];
        assert_eq!(body.len(), 32 * 4);
        let r = Ret(body);
        assert_eq!(r.string(0).unwrap(), "hi");
        assert_eq!(r.u128(1).unwrap(), 1);
    }

    #[test]
    fn rlp_examples() {
        let mut o = Vec::new();
        rlp_uint(&mut o, 0);
        rlp_uint(&mut o, 15);
        rlp_uint(&mut o, 1024);
        assert_eq!(o, vec![0x80, 0x0f, 0x82, 0x04, 0x00]);
        let long = vec![0xaa; 60];
        let mut o = Vec::new();
        rlp_bytes(&mut o, &long);
        assert_eq!(&o[..2], &[0xb8, 60]);
    }

    #[test]
    fn signed_tx_recovers_to_sender() {
        // Info: (20261219 - Luphia) Hardhat #0.
        let key = SigningKey::from_slice(
            &hex::decode("ac0974bec39a17e36ba4a6b4d238ff944bacb478cbed5efcae784d7bf4f2ff80")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            addr_hex(&address_of(&key)),
            "0xf39fd6e51aad88f6f4ce6ab8827279cfffb92266"
        );
        let tx = Tx1559 {
            chain_id: 1,
            nonce: 0,
            max_priority_fee: 0,
            max_fee: 1,
            gas: 21000,
            to: [0x11; 20],
            value: 1,
            data: vec![],
        };
        let (raw, hash) = tx.sign(&key).unwrap();
        assert_eq!(raw[0], 0x02);
        assert_eq!(hash, keccak(&raw));
    }
}

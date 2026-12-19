//! Info: (20261219 - Luphia)
//! Vinculum on the chain: repository calls to the protocol precompile and object blocks through
//! `borgchain_hostBlocks` / `borgchain_getBlocks`.

use borg_chain::eth::{self, Abi, Addr, Ret};
use borg_chain::rpc::PROTOCOL;
use borg_chain::RpcChain;
use serde_json::json;

/// Info: (20261219 - Luphia) Largest block a node accepts.
pub const MAX_BLOCK: usize = 1 << 20;
/// Info: (20261219 - Luphia) Most blocks per `borgchain_getBlocks`.
const GET_BATCH: usize = 256;
/// Info: (20261219 - Luphia) Raw bytes per `borgchain_hostBlocks`.
const PUT_BATCH: usize = 4 << 20;

/// Info: (20261219 - Luphia) Repository kinds (`borg_protocol::vinculum`).
pub const REPO_GENOME: u8 = 1;
pub const REPO_PACKAGE: u8 = 2;
pub const REPO_DATASET: u8 = 3;
pub const REPO_MODEL: u8 = 4;
pub const REPO_CODE: u8 = 5;

pub fn kind_of(name: &str) -> Option<u8> {
    Some(match name {
        "genome" => REPO_GENOME,
        "package" => REPO_PACKAGE,
        "dataset" => REPO_DATASET,
        "model" => REPO_MODEL,
        "code" => REPO_CODE,
        _ => return None,
    })
}

/// Info: (20261219 - Luphia) CIDv1 (raw, sha2-256) of a digest, multibase base32.
pub fn cid(digest: &[u8; 32]) -> String {
    let mut b = vec![0x01, 0x55, 0x12, 0x20];
    b.extend_from_slice(digest);
    const A: &[u8] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::from("b");
    let (mut acc, mut bits) = (0u32, 0u32);
    for x in b {
        acc = (acc << 8) | x as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(A[((acc >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(A[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Info: (20261219 - Luphia) Plain SHA-256 (git object ids and IPFS digests; not `borg_types::sha256`, which separates parts).
pub fn digest(data: &[u8]) -> [u8; 32] {
    use sha2::Digest as _;
    sha2::Sha256::digest(data).into()
}

/// Info: (20261219 - Luphia) Repository id: `keccak256(owner ‖ name)`.
pub fn repo_id(owner: &Addr, name: &str) -> [u8; 32] {
    let mut b = owner.to_vec();
    b.extend_from_slice(name.as_bytes());
    eth::keccak(&b)
}

/// Info: (20261219 - Luphia) A repository as the protocol records it.
#[derive(Debug, Clone)]
pub struct Repo {
    pub owner: Addr,
    pub kind: u8,
    pub private: bool,
    pub name: String,
    pub manifest: [u8; 32],
    pub root: [u8; 32],
}

/// Info: (20261219 - Luphia) Packs refs for `setRefs`.
pub fn pack_refs(refs: &[(String, [u8; 32])]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, oid) in refs {
        out.extend_from_slice(&(name.len() as u16).to_be_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(oid);
    }
    out
}

/// Info: (20261219 - Luphia) Chain access for Vinculum.
pub struct Vinculum {
    pub chain: RpcChain,
}

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

impl Vinculum {
    pub fn new(chain: RpcChain) -> Vinculum {
        Vinculum { chain }
    }

    pub fn repo(&self, id: &[u8; 32]) -> Result<Option<Repo>, String> {
        let out = self
            .chain
            .view(eth::call("repo(bytes32)", &[Abi::Word(*id)]))
            .map_err(e)?;
        let r = Ret(&out);
        let owner = r.addr(0)?;
        if owner == [0u8; 20] {
            return Ok(None);
        }
        Ok(Some(Repo {
            owner,
            kind: r.u64(1)? as u8,
            private: r.bool(2)?,
            name: r.string(3)?,
            manifest: r.word(5)?,
            root: r.word(7)?,
        }))
    }

    pub fn root_owner(&self, root: &[u8; 32]) -> Result<Addr, String> {
        let out = self
            .chain
            .view(eth::call("rootOwner(bytes32)", &[Abi::Word(*root)]))
            .map_err(e)?;
        Ret(&out).addr(0)
    }

    fn send(&self, data: Vec<u8>, idem: &[&[u8]]) -> Result<(), String> {
        let r = self
            .chain
            .send(PROTOCOL, 0, data, borg_types::sha256_parts(idem), true)
            .map_err(e)?;
        if r.ok {
            Ok(())
        } else {
            Err(r.detail)
        }
    }

    pub fn create_repo(
        &self,
        name: &str,
        kind: u8,
        private: bool,
        license: &str,
        root: [u8; 32],
        root_tree: [u8; 32],
    ) -> Result<(), String> {
        self.send(
            eth::call(
                "createRepo(string,uint8,bool,string,bytes32,bytes32)",
                &[
                    Abi::str(name),
                    Abi::uint(kind as u128),
                    Abi::bool(private),
                    Abi::str(license),
                    Abi::Word(root),
                    Abi::Word(root_tree),
                ],
            ),
            &[b"vin.create", &self.chain.address(), name.as_bytes()],
        )
    }

    pub fn set_refs(
        &self,
        repo: &[u8; 32],
        expected: &[u8; 32],
        manifest: &[u8; 32],
        refs: &[(String, [u8; 32])],
        commits: &[[u8; 32]],
    ) -> Result<(), String> {
        self.send(
            eth::call(
                "setRefs(bytes32,bytes32,bytes32,bytes,bytes)",
                &[
                    Abi::Word(*repo),
                    Abi::Word(*expected),
                    Abi::Word(*manifest),
                    Abi::Bytes(pack_refs(refs)),
                    Abi::Bytes(commits.concat()),
                ],
            ),
            &[b"vin.refs", repo, manifest],
        )
    }

    /// Info: (20261219 - Luphia) Two-phase commit, first half: `promise(keccak256(unit ‖ contributor))`.
    pub fn promise(&self, commitment: &[u8; 32]) -> Result<(), String> {
        self.send(
            eth::call("promise(bytes32)", &[Abi::Word(*commitment)]),
            &[b"vin.promise", commitment],
        )
    }

    /// Info: (20261219 - Luphia) The Collective model the platform named (empty when none; CHAIN.md §4.2).
    pub fn collective_model(&self) -> Result<String, String> {
        let out = self
            .chain
            .view(eth::call("collectiveModel()", &[]))
            .map_err(e)?;
        Ret(&out).string(0)
    }

    /// Info: (20261219 - Luphia) The Locutus the beacon designates for a promised unit's frontier check.
    pub fn frontier_locutus(&self, commitment: &[u8; 32]) -> Result<Vec<Addr>, String> {
        let out = self
            .chain
            .view(eth::call(
                "frontierLocutus(bytes32)",
                &[Abi::Word(*commitment)],
            ))
            .map_err(e)?;
        Ret(&out).addrs(0)
    }

    /// Info: (20261219 - Luphia) Claims a unit with its frontier check (template, record hash, Locutus asked, query cost).
    #[allow(clippy::too_many_arguments)]
    pub fn claim_frontier(
        &self,
        repo: &[u8; 32],
        unit: &[u8; 32],
        commit: &[u8; 32],
        template: &[u8; 32],
        record: &[u8; 32],
        asked: &[Addr],
        cost: u128,
    ) -> Result<(), String> {
        self.send(
            eth::call(
                "claimFrontier(bytes32,bytes32,bytes32,bytes32,bytes32,address[],uint256)",
                &[
                    Abi::Word(*repo),
                    Abi::Word(*unit),
                    Abi::Word(*commit),
                    Abi::Word(*template),
                    Abi::Word(*record),
                    Abi::Words(asked.iter().map(eth::word_addr).collect()),
                    Abi::uint(cost),
                ],
            ),
            &[b"vin.claimFrontier", unit],
        )
    }

    /// Info: (20261219 - Luphia) Claims a unit without a frontier check (maturing drones' starter units; CHAIN.md §4.6).
    pub fn claim(&self, repo: &[u8; 32], unit: &[u8; 32], commit: &[u8; 32]) -> Result<(), String> {
        self.send(
            eth::call(
                "claim(bytes32,bytes32,bytes32)",
                &[Abi::Word(*repo), Abi::Word(*unit), Abi::Word(*commit)],
            ),
            &[b"vin.claim", unit],
        )
    }

    /// Info: (20261219 - Luphia) Withdraws a published commit (errata, PLAN §9.7.6); owner or maintainer only.
    pub fn retract(&self, repo: &[u8; 32], commit: &[u8; 32], reason: &str) -> Result<(), String> {
        self.send(
            eth::call(
                "retract(bytes32,bytes32,string)",
                &[Abi::Word(*repo), Abi::Word(*commit), Abi::str(reason)],
            ),
            &[b"vin.retract", repo, commit],
        )
    }

    /// Info: (20261219 - Luphia) `Some(reason)` when the commit was withdrawn.
    pub fn retracted(&self, repo: &[u8; 32], commit: &[u8; 32]) -> Result<Option<String>, String> {
        let out = self
            .chain
            .view(eth::call(
                "retracted(bytes32,bytes32)",
                &[Abi::Word(*repo), Abi::Word(*commit)],
            ))
            .map_err(e)?;
        let r = Ret(&out);
        Ok(r.bool(0)?.then(|| r.string(1).unwrap_or_default()))
    }

    /// Info: (20261219 - Luphia) The three escrow holders' keys (33 bytes each) for `repo`, drawn with the beacon of `epoch`.
    pub fn escrow_holders(&self, repo: &[u8; 32], epoch: u64) -> Result<Vec<Vec<u8>>, String> {
        let out = self
            .chain
            .view(eth::call(
                "escrowHolders(bytes32,uint64)",
                &[Abi::Word(*repo), Abi::uint(epoch as u128)],
            ))
            .map_err(e)?;
        Ok(Ret(&out).bytes(0)?.chunks(33).map(|c| c.to_vec()).collect())
    }

    /// Info: (20261219 - Luphia) Escrows sealed shares (one per holder, in holder order).
    pub fn escrow_key(
        &self,
        repo: &[u8; 32],
        epoch: u64,
        sealed: &[Vec<u8>],
    ) -> Result<(), String> {
        let mut b = Vec::new();
        for s in sealed {
            b.push(u8::try_from(s.len()).map_err(|_| "share too long")?);
            b.extend_from_slice(s);
        }
        self.send(
            eth::call(
                "escrowKey(bytes32,uint64,bytes)",
                &[Abi::Word(*repo), Abi::uint(epoch as u128), Abi::Bytes(b)],
            ),
            &[b"vin.escrow", repo, &epoch.to_be_bytes()],
        )
    }

    /// Info: (20261219 - Luphia) The current epoch.
    pub fn epoch(&self) -> Result<u64, String> {
        let out = self.chain.view(eth::call("epoch()", &[])).map_err(e)?;
        Ret(&out).u64(0)
    }

    /// Info: (20261219 - Luphia) Stores blocks (each ≤ [`MAX_BLOCK`]); returns their digests.
    pub fn put(&self, blocks: &[Vec<u8>]) -> Result<Vec<[u8; 32]>, String> {
        let mut digests = Vec::with_capacity(blocks.len());
        let mut batch: Vec<serde_json::Value> = Vec::new();
        let mut size = 0;
        let flush = |batch: &mut Vec<serde_json::Value>| -> Result<(), String> {
            if batch.is_empty() {
                return Ok(());
            }
            let root = batch[0][0].clone();
            self.chain
                .rpc("borgchain_hostBlocks", json!([root, batch]))
                .map_err(e)?;
            batch.clear();
            Ok(())
        };
        for b in blocks {
            if b.len() > MAX_BLOCK {
                return Err(format!("block of {} bytes exceeds {MAX_BLOCK}", b.len()));
            }
            let d = digest(b);
            digests.push(d);
            if size + b.len() > PUT_BATCH {
                flush(&mut batch)?;
                size = 0;
            }
            size += b.len();
            batch.push(json!([cid(&d), format!("0x{}", hex::encode(b))]));
        }
        flush(&mut batch)?;
        Ok(digests)
    }

    /// Info: (20261219 - Luphia) Reads blocks by digest, checking each.
    pub fn get(&self, digests: &[[u8; 32]]) -> Result<Vec<Vec<u8>>, String> {
        let mut out = Vec::with_capacity(digests.len());
        for chunk in digests.chunks(GET_BATCH) {
            let cids: Vec<String> = chunk.iter().map(cid).collect();
            let v = self
                .chain
                .rpc("borgchain_getBlocks", json!([cids]))
                .map_err(e)?;
            let arr = v.as_array().ok_or("borgchain_getBlocks: not a list")?;
            for (d, x) in chunk.iter().zip(arr) {
                let b = hex::decode(x.as_str().unwrap_or_default().trim_start_matches("0x"))
                    .map_err(e)?;
                if digest(&b) != *d {
                    return Err(format!("block {} does not match its id", cid(d)));
                }
                out.push(b);
            }
        }
        Ok(out)
    }

    pub fn get_one(&self, d: &[u8; 32]) -> Result<Vec<u8>, String> {
        Ok(self.get(std::slice::from_ref(d))?.remove(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cid_is_v1_raw_sha256() {
        // Info: (20261219 - Luphia) The node checks every block against its CID, so the end-to-end tests cover the digest.
        let c = cid(&digest(b"hello\n"));
        assert_eq!(
            c,
            "bafkreicysg23kiwv34eg2d7qweipxwosdo2py4ldv42nbauguluen5v6am"
        );
    }
}

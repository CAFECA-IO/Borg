//! Info: (20261219 - Luphia)
//! Vinculum object storage of a development node (C1.5): `borgchain_hostBlocks` / `borgchain_getBlocks`
//! keep raw IPFS blocks in `<datadir>/objects/`, each checked against its CID.
//!
//! A git SHA-256 object id is the sha2-256 digest of the object's bytes, so an object's CID is
//! `CIDv1(raw, sha2-256(object))` and anyone can check a block against the commit that names it.
//! Public networks keep these blocks in the storage service (SwarmStorage deals and Bitswap).

use borgchain_ipld::{Cid, sha256_cid};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) Largest block.
pub const MAX_BLOCK: usize = 1 << 20;

/// Info: (20261219 - Luphia) Blocks stored as files named by CID.
#[derive(Debug)]
pub struct ObjectStore {
    dir: PathBuf,
}

impl ObjectStore {
    /// Info: (20261219 - Luphia) Opens (creates) `dir`.
    pub fn open(dir: &Path) -> std::io::Result<ObjectStore> {
        std::fs::create_dir_all(dir)?;
        Ok(ObjectStore { dir: dir.to_owned() })
    }

    fn path(&self, c: &Cid) -> PathBuf {
        self.dir.join(c.to_string())
    }

    /// Info: (20261219 - Luphia) Stores blocks after checking each against its CID.
    pub fn put(&self, blocks: &[(Cid, Vec<u8>)]) -> Result<(), String> {
        for (c, b) in blocks {
            if b.len() > MAX_BLOCK {
                return Err(format!("{c}: blocks are at most {MAX_BLOCK} bytes"));
            }
            if sha256_cid(c.codec(), b) != *c {
                return Err(format!("block does not match {c}"));
            }
        }
        for (c, b) in blocks {
            let p = self.path(c);
            if p.exists() {
                continue;
            }
            let tmp = p.with_extension("tmp");
            std::fs::write(&tmp, b)
                .and_then(|_| std::fs::rename(&tmp, &p))
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) Reads one block.
    pub fn get(&self, c: &Cid) -> Option<Vec<u8>> {
        std::fs::read(self.path(c)).ok()
    }
}

impl borgchain_rpc::BlockHost for ObjectStore {
    fn host(&self, _root: String, blocks: Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let blocks = blocks
            .into_iter()
            .map(|(c, b)| c.parse::<Cid>().map(|c| (c, b)).map_err(|e| format!("cid {c}: {e}")))
            .collect::<Result<Vec<_>, _>>()?;
        self.put(&blocks)
    }

    fn fetch(
        &self,
        cids: Vec<String>,
        _deal: Option<u64>,
        _root: Option<String>,
    ) -> Result<Vec<Vec<u8>>, String> {
        cids.iter()
            .map(|s| {
                let c: Cid = s.parse().map_err(|e| format!("cid {s}: {e}"))?;
                self.get(&c).ok_or_else(|| format!("{s} not found"))
            })
            .collect()
    }

    fn verifier_keys(&self, ids: Vec<u32>) -> Vec<Option<String>> {
        vec![None; ids.len()]
    }

    fn share_dispute(&self, _: u64, _: [String; 3], _: Vec<u8>) -> Result<(), String> {
        Err("a development node has no storage disputes".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_checked_against_their_cid() {
        let d = tempfile::tempdir().unwrap();
        let s = ObjectStore::open(d.path()).unwrap();
        let b = b"blob 5\0hello".to_vec();
        let c = sha256_cid(borgchain_ipld::RAW, &b);
        s.put(&[(c, b.clone())]).unwrap();
        assert_eq!(s.get(&c).unwrap(), b);
        let other = sha256_cid(borgchain_ipld::RAW, b"x");
        assert!(s.put(&[(other, b)]).unwrap_err().contains("does not match"));
    }
}

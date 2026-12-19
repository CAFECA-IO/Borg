//! Info: (20261219 - Luphia)
//! Git objects and their two hash formats.
//!
//! Vinculum stores SHA-256 git objects (`CHAIN.md` §4.5); everyday repositories are SHA-1. An
//! object is the same in both formats except for the object ids it names (a tree's entries, a
//! commit's `tree` and `parent`, a tag's `object`), so translating means swapping those ids through
//! a map. Everything else is kept byte for byte, so the translation is reversible and a SHA-1
//! repository gets back exactly the commits it pushed.

use sha1::Digest as _;
use std::collections::HashMap;

/// Info: (20261219 - Luphia) Object id formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Sha1,
    Sha256,
}

impl Format {
    /// Info: (20261219 - Luphia) Raw id length.
    pub fn id_len(self) -> usize {
        match self {
            Format::Sha1 => 20,
            Format::Sha256 => 32,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Sha1 => "sha1",
            Format::Sha256 => "sha256",
        }
    }

    pub fn parse(s: &str) -> Option<Format> {
        match s.trim() {
            "sha1" => Some(Format::Sha1),
            "sha256" => Some(Format::Sha256),
            _ => None,
        }
    }

    pub fn other(self) -> Format {
        match self {
            Format::Sha1 => Format::Sha256,
            Format::Sha256 => Format::Sha1,
        }
    }

    /// Info: (20261219 - Luphia) Id of a full object (`type len\0body`).
    pub fn id(self, full: &[u8]) -> Vec<u8> {
        match self {
            Format::Sha1 => sha1::Sha1::digest(full).to_vec(),
            Format::Sha256 => crate::chain::digest(full).to_vec(),
        }
    }
}

/// Info: (20261219 - Luphia) Object kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Blob,
    Tree,
    Commit,
    Tag,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Blob => "blob",
            Kind::Tree => "tree",
            Kind::Commit => "commit",
            Kind::Tag => "tag",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "blob" => Kind::Blob,
            "tree" => Kind::Tree,
            "commit" => Kind::Commit,
            "tag" => Kind::Tag,
            _ => return None,
        })
    }
}

/// Info: (20261219 - Luphia) `type len\0body`.
pub fn full(kind: Kind, body: &[u8]) -> Vec<u8> {
    let mut out = format!("{} {}\0", kind.name(), body.len()).into_bytes();
    out.extend_from_slice(body);
    out
}

/// Info: (20261219 - Luphia) Splits a full object.
pub fn split(full: &[u8]) -> Result<(Kind, &[u8]), String> {
    let nul = full
        .iter()
        .position(|b| *b == 0)
        .ok_or("not a git object")?;
    let head = std::str::from_utf8(&full[..nul]).map_err(|_| "not a git object")?;
    let (k, n) = head.split_once(' ').ok_or("not a git object")?;
    let kind = Kind::parse(k).ok_or_else(|| format!("unknown object type {k}"))?;
    let body = &full[nul + 1..];
    if n.parse::<usize>().ok() != Some(body.len()) {
        return Err("object length does not match".into());
    }
    Ok((kind, body))
}

/// Info: (20261219 - Luphia) The ids an object names directly (children first for translation).
pub fn children(kind: Kind, body: &[u8], f: Format) -> Result<Vec<Vec<u8>>, String> {
    let mut out = Vec::new();
    match kind {
        Kind::Blob => {}
        Kind::Tree => {
            let mut b = body;
            while !b.is_empty() {
                let nul = b.iter().position(|c| *c == 0).ok_or("malformed tree")?;
                let mode = &b[..b.iter().position(|c| *c == b' ').ok_or("malformed tree")?];
                let end = nul + 1 + f.id_len();
                let id = b.get(nul + 1..end).ok_or("malformed tree")?;
                if mode == b"160000" {
                    return Err("submodules are not supported in Vinculum".into());
                }
                out.push(id.to_vec());
                b = &b[end..];
            }
        }
        Kind::Commit | Kind::Tag => {
            for line in header(body) {
                if let Some(h) = line
                    .strip_prefix(b"tree ")
                    .or_else(|| line.strip_prefix(b"parent "))
                    .or_else(|| {
                        if kind == Kind::Tag {
                            line.strip_prefix(b"object ")
                        } else {
                            None
                        }
                    })
                {
                    out.push(hex::decode(h).map_err(|_| "malformed object id")?);
                }
            }
        }
    }
    Ok(out)
}

fn header(body: &[u8]) -> impl Iterator<Item = &[u8]> {
    let end = body
        .windows(2)
        .position(|w| w == b"\n\n")
        .map(|i| i + 1)
        .unwrap_or(body.len());
    body[..end].split(|c| *c == b'\n').filter(|l| !l.is_empty())
}

/// Info: (20261219 - Luphia) Maps an object id to the other format.
pub type IdFn<'a> = dyn Fn(&[u8]) -> Result<Vec<u8>, String> + 'a;

/// Info: (20261219 - Luphia) Rewrites the ids an object names from format `from` with `map`.
pub fn translate(kind: Kind, body: &[u8], from: Format, map: &IdFn<'_>) -> Result<Vec<u8>, String> {
    match kind {
        Kind::Blob => Ok(body.to_vec()),
        Kind::Tree => {
            let mut out = Vec::with_capacity(body.len() + body.len() / 2);
            let mut b = body;
            while !b.is_empty() {
                let nul = b.iter().position(|c| *c == 0).ok_or("malformed tree")?;
                let end = nul + 1 + from.id_len();
                let id = b.get(nul + 1..end).ok_or("malformed tree")?;
                out.extend_from_slice(&b[..=nul]);
                out.extend_from_slice(&map(id)?);
                b = &b[end..];
            }
            Ok(out)
        }
        Kind::Commit | Kind::Tag => {
            let end = body
                .windows(2)
                .position(|w| w == b"\n\n")
                .map(|i| i + 1)
                .unwrap_or(body.len());
            let mut out = Vec::with_capacity(body.len() + 64);
            let mut in_header = true;
            for (i, line) in body
                .split_inclusive(|c| *c == b'\n')
                .scan(0usize, |pos, l| {
                    let at = *pos;
                    *pos += l.len();
                    Some((at, l))
                })
            {
                if i >= end {
                    in_header = false;
                }
                let key = [&b"tree "[..], b"parent ", b"object "];
                let k = key.iter().find(|k| {
                    in_header && line.starts_with(k) && (kind == Kind::Tag) == (**k == b"object ")
                });
                match k {
                    Some(k) => {
                        let rest = &line[k.len()..];
                        let nl = rest.ends_with(b"\n");
                        let h = if nl { &rest[..rest.len() - 1] } else { rest };
                        let raw = hex::decode(h).map_err(|_| "malformed object id")?;
                        out.extend_from_slice(k);
                        out.extend_from_slice(hex::encode(map(&raw)?).as_bytes());
                        if nl {
                            out.push(b'\n');
                        }
                    }
                    None => out.extend_from_slice(line),
                }
            }
            Ok(out)
        }
    }
}

/// Info: (20261219 - Luphia) Pairs of ids, SHA-256 ↔ SHA-1.
#[derive(Debug, Default, Clone)]
pub struct IdMap {
    to1: HashMap<Vec<u8>, Vec<u8>>,
    to256: HashMap<Vec<u8>, Vec<u8>>,
}

impl IdMap {
    pub fn insert(&mut self, s256: Vec<u8>, s1: Vec<u8>) {
        self.to1.insert(s256.clone(), s1.clone());
        self.to256.insert(s1, s256);
    }

    /// Info: (20261219 - Luphia) The id of the same object in format `to`, given an id in the other format.
    pub fn get(&self, id: &[u8], to: Format) -> Option<&Vec<u8>> {
        match to {
            Format::Sha1 => self.to1.get(id),
            Format::Sha256 => self.to256.get(id),
        }
    }

    pub fn len(&self) -> usize {
        self.to1.len()
    }

    pub fn is_empty(&self) -> bool {
        self.to1.is_empty()
    }

    pub fn pairs(&self) -> impl Iterator<Item = (&Vec<u8>, &Vec<u8>)> {
        self.to1.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(kind: Kind, body: &[u8], from: Format, map: &IdMap) {
        let other = translate(kind, body, from, &|id| {
            map.get(id, from.other())
                .cloned()
                .ok_or_else(|| format!("unmapped {}", hex::encode(id)))
        })
        .unwrap();
        let back = translate(kind, &other, from.other(), &|id| {
            map.get(id, from)
                .cloned()
                .ok_or_else(|| format!("unmapped {}", hex::encode(id)))
        })
        .unwrap();
        assert_eq!(back, body);
    }

    #[test]
    fn translation_is_reversible() {
        let blob = b"hello\n";
        let b1 = Format::Sha1.id(&full(Kind::Blob, blob));
        let b256 = Format::Sha256.id(&full(Kind::Blob, blob));
        let mut map = IdMap::default();
        map.insert(b256.clone(), b1.clone());
        let mut tree = b"100644 a.txt\0".to_vec();
        tree.extend_from_slice(&b1);
        tree.extend_from_slice(b"40000 sub\0");
        tree.extend_from_slice(&b1);
        assert_eq!(
            children(Kind::Tree, &tree, Format::Sha1).unwrap(),
            vec![b1.clone(), b1.clone()]
        );
        roundtrip(Kind::Tree, &tree, Format::Sha1, &map);
        let t1 = Format::Sha1.id(&full(Kind::Tree, &tree));
        let t256 = Format::Sha256.id(&full(
            Kind::Tree,
            &translate(Kind::Tree, &tree, Format::Sha1, &|_| Ok(b256.clone())).unwrap(),
        ));
        map.insert(t256, t1.clone());
        let commit = format!(
            "tree {}\nparent {}\nauthor A <a@b> 1 +0000\ncommitter A <a@b> 1 +0000\n\nmsg with tree {} inside\n",
            hex::encode(&t1),
            hex::encode(&t1),
            hex::encode(&t1)
        );
        roundtrip(Kind::Commit, commit.as_bytes(), Format::Sha1, &map);
        let c256 = translate(Kind::Commit, commit.as_bytes(), Format::Sha1, &|id| {
            Ok(map.get(id, Format::Sha256).unwrap().clone())
        })
        .unwrap();
        // Info: (20261219 - Luphia) The message is not touched.
        assert!(String::from_utf8(c256)
            .unwrap()
            .ends_with(&format!("msg with tree {} inside\n", hex::encode(&t1))));
        let mut sub = b"160000 m\0".to_vec();
        sub.extend_from_slice(&b1);
        assert!(children(Kind::Tree, &sub, Format::Sha1)
            .unwrap_err()
            .contains("submodule"));
    }
}

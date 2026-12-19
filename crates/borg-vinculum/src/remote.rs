//! Info: (20261219 - Luphia)
//! A Vinculum repository as a git remote: push and fetch, public and private.
//!
//! **Public** repositories keep every object as an IPFS block whose CID is the object's SHA-256 id.
//! Each push writes a manifest block: the full refs (both id formats), the objects it added as
//! `[sha256, sha1]` pairs (so SHA-1 repositories map ids without recomputing history), large
//! objects split into chunks, and the previous manifest. The protocol records the manifest digest
//! (compare-and-swap), the changed refs and the new commits.
//!
//! **Private** repositories (genomes) are encrypted as a whole (CHAIN.md §4.5): each push is one
//! git bundle, encrypted with the repository key and split into blocks; the manifest is encrypted
//! too, and the protocol records only its digest. Block ids are digests of ciphertext with random
//! nonces, so outsiders cannot match known files.

use crate::chain::{digest, Repo, Vinculum, MAX_BLOCK, REPO_GENOME};
use crate::local::Local;
use crate::object::{children, full, split, translate, Format, IdMap, Kind};
use borg_chain::eth::Addr;
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng};
use chacha20poly1305::ChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Info: (20261219 - Luphia) Translated full objects by local id.
type Translated = HashMap<Vec<u8>, (Kind, Vec<u8>)>;

const ENC_MAGIC: &[u8; 8] = b"BORGENC1";
/// Info: (20261219 - Luphia) Objects listed inline in a manifest before they move to their own blocks.
const INLINE_OBJECTS: usize = 4000;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RefIds {
    pub sha256: String,
    pub sha1: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PublicManifest {
    v: u32,
    prev: Option<String>,
    refs: BTreeMap<String, RefIds>,
    /// Info: (20261219 - Luphia) `[sha256, sha1]` of the objects this push added.
    #[serde(default)]
    objects: Vec<[String; 2]>,
    /// Info: (20261219 - Luphia) Blocks holding more `objects` (JSON lists), for big pushes.
    #[serde(default)]
    object_blocks: Vec<String>,
    /// Info: (20261219 - Luphia) Objects larger than a block: sha256 → chunk digests.
    #[serde(default)]
    large: BTreeMap<String, Vec<String>>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct PrivateManifest {
    v: u32,
    format: String,
    prev: Option<String>,
    refs: BTreeMap<String, String>,
    /// Info: (20261219 - Luphia) This push's encrypted bundle, as chunk digests (empty when only refs moved).
    bundle: Vec<String>,
}

/// Info: (20261219 - Luphia) One ref update of a push.
#[derive(Debug, Clone)]
pub struct Update {
    /// Info: (20261219 - Luphia) Local revision; `None` deletes `dst`.
    pub src: Option<String>,
    pub dst: String,
    pub force: bool,
}

/// Info: (20261219 - Luphia) Settings for creating the repository on its first push.
#[derive(Debug, Clone)]
pub struct CreateAs {
    pub kind: u8,
    pub private: bool,
    pub license: String,
}

/// Info: (20261219 - Luphia) A repository on Vinculum.
pub struct Remote {
    pub vin: Vinculum,
    pub owner: Addr,
    pub name: String,
    pub id: [u8; 32],
    /// Info: (20261219 - Luphia) Repository key of a private repository.
    pub key: Option<[u8; 32]>,
}

fn h32(s: &str) -> Result<[u8; 32], String> {
    hex::decode(s)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("bad digest {s}"))
}

fn w32(v: &[u8]) -> Result<[u8; 32], String> {
    v.try_into().map_err(|_| "not a SHA-256 id".to_owned())
}

fn seal(key: &[u8; 32], plain: &[u8]) -> Result<Vec<u8>, String> {
    let c = ChaCha20Poly1305::new(key.into());
    let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
    let ct = c.encrypt(&nonce, plain).map_err(|_| "encryption failed")?;
    let mut out = ENC_MAGIC.to_vec();
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn open(key: &[u8; 32], sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < 20 || &sealed[..8] != ENC_MAGIC {
        return Err("not an encrypted Vinculum block".into());
    }
    let c = ChaCha20Poly1305::new(key.into());
    c.decrypt(sealed[8..20].into(), &sealed[20..])
        .map_err(|_| "cannot decrypt: wrong repository key".into())
}

fn chunks(data: &[u8]) -> Vec<Vec<u8>> {
    if data.is_empty() {
        return vec![Vec::new()];
    }
    data.chunks(MAX_BLOCK).map(|c| c.to_vec()).collect()
}

impl Remote {
    pub fn new(vin: Vinculum, owner: Addr, name: &str, key: Option<[u8; 32]>) -> Remote {
        let id = crate::chain::repo_id(&owner, name);
        Remote {
            vin,
            owner,
            name: name.to_owned(),
            id,
            key,
        }
    }

    pub fn repo(&self) -> Result<Option<Repo>, String> {
        self.vin.repo(&self.id)
    }

    fn need_key(&self) -> Result<&[u8; 32], String> {
        self.key.as_ref().ok_or_else(|| {
            "private repository: set its key (git config borg.repoKey <64 hex>, or BORG_REPO_KEY)".into()
        })
    }

    fn put_json(&self, v: &impl Serialize, enc: bool) -> Result<[u8; 32], String> {
        let mut b = serde_json::to_vec(v).map_err(|e| e.to_string())?;
        if enc {
            b = seal(self.need_key()?, &b)?;
        }
        if b.len() > MAX_BLOCK {
            return Err("manifest too large".into());
        }
        Ok(self.vin.put(&[b])?[0])
    }

    fn get_json<T: for<'a> Deserialize<'a>>(&self, d: &[u8; 32], enc: bool) -> Result<T, String> {
        let mut b = self.vin.get_one(d)?;
        if enc {
            b = open(self.need_key()?, &b)?;
        }
        serde_json::from_slice(&b).map_err(|e| format!("manifest: {e}"))
    }

    /// Info: (20261219 - Luphia) The refs, in the local format.
    pub fn list(&self, local: Format) -> Result<Vec<(String, Vec<u8>)>, String> {
        let Some(r) = self.repo()? else {
            return Ok(Vec::new());
        };
        if r.manifest == [0u8; 32] {
            return Ok(Vec::new());
        }
        if r.private {
            let m: PrivateManifest = self.get_json(&r.manifest, true)?;
            if Format::parse(&m.format) != Some(local) {
                return Err(format!(
                    "this private repository holds {} objects; use a {} repository (git init --object-format={})",
                    m.format, m.format, m.format
                ));
            }
            m.refs
                .into_iter()
                .map(|(n, h)| Ok((n, hex::decode(h).map_err(|e| e.to_string())?)))
                .collect()
        } else {
            let m: PublicManifest = self.get_json(&r.manifest, false)?;
            m.refs
                .into_iter()
                .map(|(n, ids)| {
                    let h = if local == Format::Sha1 {
                        ids.sha1
                    } else {
                        ids.sha256
                    };
                    Ok((n, hex::decode(h).map_err(|e| e.to_string())?))
                })
                .collect()
        }
    }

    // Info: (20261219 - Luphia) ---------- public ----------

    /// Info: (20261219 - Luphia) Manifests from newest to oldest.
    fn public_chain(&self, head: &[u8; 32]) -> Result<Vec<PublicManifest>, String> {
        let mut out = Vec::new();
        let mut cur = Some(*head);
        while let Some(d) = cur {
            let m: PublicManifest = self.get_json(&d, false)?;
            cur = m.prev.as_deref().map(h32).transpose()?;
            out.push(m);
        }
        Ok(out)
    }

    fn manifest_objects(&self, m: &PublicManifest) -> Result<Vec<[String; 2]>, String> {
        let mut all = m.objects.clone();
        for d in &m.object_blocks {
            let more: Vec<[String; 2]> = self.get_json(&h32(d)?, false)?;
            all.extend(more);
        }
        Ok(all)
    }

    fn fetch_public(&self, local: &mut Local, head: &[u8; 32]) -> Result<usize, String> {
        let chain = self.public_chain(head)?;
        let mut map = local.load_map();
        let mut want: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut large: HashMap<Vec<u8>, Vec<[u8; 32]>> = HashMap::new();
        let mut new_pairs = Vec::new();
        for m in &chain {
            for (k, v) in &m.large {
                let ds = v.iter().map(|d| h32(d)).collect::<Result<Vec<_>, _>>()?;
                large.insert(hex::decode(k).map_err(|e| e.to_string())?, ds);
            }
            for [a, b] in self.manifest_objects(m)? {
                let (s256, s1) = (
                    hex::decode(&a).map_err(|e| e.to_string())?,
                    hex::decode(&b).map_err(|e| e.to_string())?,
                );
                if map.get(&s256, Format::Sha1).is_none() {
                    map.insert(s256.clone(), s1.clone());
                    new_pairs.push((s256.clone(), s1.clone()));
                }
                let local_id = if local.format == Format::Sha1 {
                    &s1
                } else {
                    &s256
                };
                if !local.has(local_id)? {
                    want.push((s256, s1));
                }
            }
        }
        let small: Vec<[u8; 32]> = want
            .iter()
            .filter(|(s, _)| !large.contains_key(s))
            .map(|(s, _)| w32(s))
            .collect::<Result<_, _>>()?;
        let mut blocks: HashMap<Vec<u8>, Vec<u8>> = HashMap::new();
        for (d, b) in small.iter().zip(self.vin.get(&small)?) {
            blocks.insert(d.to_vec(), b);
        }
        for (s, _) in &want {
            if let Some(ds) = large.get(s) {
                let b = self.vin.get(ds)?.concat();
                if digest(&b).to_vec() != *s {
                    return Err(format!(
                        "large object {} does not match its id",
                        hex::encode(s)
                    ));
                }
                blocks.insert(s.clone(), b);
            }
        }
        let mut objects = Vec::with_capacity(want.len());
        for (s256, s1) in &want {
            let f = blocks.remove(s256).ok_or("missing block")?;
            let (kind, body) = split(&f)?;
            let body = if local.format == Format::Sha1 {
                let t = translate(kind, body, Format::Sha256, &|id| {
                    map.get(id, Format::Sha1)
                        .cloned()
                        .ok_or_else(|| format!("no SHA-1 id for {}", hex::encode(id)))
                })?;
                if Format::Sha1.id(&full(kind, &t)) != *s1 {
                    return Err(format!(
                        "object {} does not match its SHA-1 id",
                        hex::encode(s256)
                    ));
                }
                t
            } else {
                body.to_vec()
            };
            objects.push((kind, body));
        }
        local.write(&objects)?;
        local.save_pairs(&new_pairs)?;
        Ok(objects.len())
    }

    /// Info: (20261219 - Luphia)
    /// Translates `ids` (and whatever they name that is not mapped yet) to the other format;
    /// returns the translated full objects of `ids`' closure, keyed by local id.
    fn translate_closure(
        local: &mut Local,
        map: &mut IdMap,
        ids: &[Vec<u8>],
    ) -> Result<Translated, String> {
        let from = local.format;
        let to = from.other();
        let mut done: HashMap<Vec<u8>, (Kind, Vec<u8>)> = HashMap::new();
        let mut stack: Vec<(Vec<u8>, bool)> =
            ids.iter().rev().map(|i| (i.clone(), false)).collect();
        let mut seen: HashSet<Vec<u8>> = HashSet::new();
        let wanted: HashSet<&Vec<u8>> = ids.iter().collect();
        while let Some((id, expanded)) = stack.pop() {
            if map.get(&id, to).is_some() && !wanted.contains(&id) {
                continue;
            }
            if done.contains_key(&id) {
                continue;
            }
            let (kind, body) = local
                .read(&id)?
                .ok_or_else(|| format!("missing object {}", hex::encode(&id)))?;
            if !expanded {
                if !seen.insert(id.clone()) {
                    continue;
                }
                stack.push((id.clone(), true));
                for c in children(kind, &body, from)? {
                    if map.get(&c, to).is_none() && !done.contains_key(&c) {
                        stack.push((c, false));
                    }
                }
                continue;
            }
            let t = translate(kind, &body, from, &|c| {
                map.get(c, to)
                    .cloned()
                    .ok_or_else(|| format!("unmapped {}", hex::encode(c)))
            })?;
            let tf = full(kind, &t);
            let other = to.id(&tf);
            match from {
                Format::Sha1 => map.insert(other, id.clone()),
                Format::Sha256 => map.insert(id.clone(), other),
            }
            done.insert(id, (kind, tf));
        }
        Ok(done)
    }

    fn ids_of(local: Format, map: &IdMap, id: &[u8]) -> Result<RefIds, String> {
        let other = map.get(id, local.other()).ok_or("unmapped ref")?;
        Ok(match local {
            Format::Sha1 => RefIds {
                sha256: hex::encode(other),
                sha1: hex::encode(id),
            },
            Format::Sha256 => RefIds {
                sha256: hex::encode(id),
                sha1: hex::encode(other),
            },
        })
    }

    fn push_public(
        &self,
        local: &mut Local,
        repo: &Repo,
        updates: &[Update],
    ) -> Result<(), String> {
        let head = repo.manifest;
        let chain = if head == [0u8; 32] {
            Vec::new()
        } else {
            vec![self.get_json::<PublicManifest>(&head, false)?]
        };
        let mut refs = chain.first().map(|m| m.refs.clone()).unwrap_or_default();
        let mut map = local.load_map();
        let fmt = local.format;
        let local_id = |ids: &RefIds| -> Result<Vec<u8>, String> {
            hex::decode(if fmt == Format::Sha1 {
                &ids.sha1
            } else {
                &ids.sha256
            })
            .map_err(|e| e.to_string())
        };
        // Info: (20261219 - Luphia) Fast-forward checks.
        let mut tips = Vec::new();
        for u in updates {
            let new = u.src.as_deref().map(|s| local.rev(s)).transpose()?;
            if let (Some(old), Some(new)) = (refs.get(&u.dst), &new) {
                let old = local_id(old)?;
                if !u.force && old != *new && !(local.has(&old)? && local.is_ancestor(&old, new)) {
                    return Err(if local.has(&old)? {
                        "non-fast-forward".into()
                    } else {
                        "fetch first".into()
                    });
                }
            }
            if let Some(n) = new {
                tips.push(n);
            }
        }
        let mut not = Vec::new();
        for ids in refs.values() {
            let id = local_id(ids)?;
            if local.has(&id)? {
                not.push(id);
            }
        }
        let objs = local.objects(&tips, &not)?;
        // Info: (20261219 - Luphia) Objects the remote already has are mapped from earlier fetches and pushes; load the
        // Info: (20261219 - Luphia) manifests' pairs if this repository has not seen them.
        if !not.is_empty() && not.iter().any(|n| map.get(n, fmt.other()).is_none()) {
            let mut pairs = Vec::new();
            for m in self.public_chain(&head)? {
                for [a, b] in self.manifest_objects(&m)? {
                    let (a, b) = (
                        hex::decode(a).map_err(|e| e.to_string())?,
                        hex::decode(b).map_err(|e| e.to_string())?,
                    );
                    if map.get(&a, Format::Sha1).is_none() {
                        map.insert(a.clone(), b.clone());
                        pairs.push((a, b));
                    }
                }
            }
            local.save_pairs(&pairs)?;
        }
        let translated = Self::translate_closure(local, &mut map, &objs)?;
        let mut blocks = Vec::new();
        let mut large = BTreeMap::new();
        let mut pairs = Vec::new();
        let mut commits = Vec::new();
        for id in &objs {
            let (kind, s256_full) = match fmt {
                Format::Sha1 => translated.get(id).cloned().ok_or("untranslated object")?,
                Format::Sha256 => local.full(id)?,
            };
            let s256 = Format::Sha256.id(&s256_full);
            let s1 = match fmt {
                Format::Sha1 => id.clone(),
                Format::Sha256 => map
                    .get(id, Format::Sha1)
                    .cloned()
                    .ok_or("unmapped object")?,
            };
            if kind == Kind::Commit {
                commits.push(w32(&s256)?);
            }
            pairs.push([hex::encode(&s256), hex::encode(&s1)]);
            if s256_full.len() > MAX_BLOCK {
                let ds = self.vin.put(&chunks(&s256_full))?;
                large.insert(hex::encode(&s256), ds.iter().map(hex::encode).collect());
            } else {
                blocks.push(s256_full);
            }
        }
        self.vin.put(&blocks)?;
        let mut changed = Vec::new();
        for u in updates {
            match &u.src {
                Some(s) => {
                    let id = local.rev(s)?;
                    let ids = Self::ids_of(fmt, &map, &id)?;
                    changed.push((u.dst.clone(), h32(&ids.sha256)?));
                    refs.insert(u.dst.clone(), ids);
                }
                None => {
                    refs.remove(&u.dst);
                    changed.push((u.dst.clone(), [0u8; 32]));
                }
            }
        }
        let mut object_blocks = Vec::new();
        let mut inline = pairs;
        if inline.len() > INLINE_OBJECTS {
            let rest = inline.split_off(INLINE_OBJECTS);
            for part in rest.chunks(INLINE_OBJECTS) {
                object_blocks.push(hex::encode(self.put_json(&part.to_vec(), false)?));
            }
        }
        let m = PublicManifest {
            v: 1,
            prev: (head != [0u8; 32]).then(|| hex::encode(head)),
            refs,
            objects: inline,
            object_blocks,
            large,
        };
        let d = self.put_json(&m, false)?;
        self.vin.set_refs(&self.id, &head, &d, &changed, &commits)?;
        let mut all: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        for (a, b) in map.pairs() {
            all.push((a.clone(), b.clone()));
        }
        // Info: (20261219 - Luphia) Remember every pair (cheap, and the next push from this repository needs them).
        let known = local.load_map();
        all.retain(|(a, _)| known.get(a, Format::Sha1).is_none());
        local.save_pairs(&all)?;
        Ok(())
    }

    // Info: (20261219 - Luphia) ---------- private ----------

    fn private_chain(&self, head: &[u8; 32]) -> Result<Vec<PrivateManifest>, String> {
        let mut out = Vec::new();
        let mut cur = Some(*head);
        while let Some(d) = cur {
            let m: PrivateManifest = self.get_json(&d, true)?;
            cur = m.prev.as_deref().map(h32).transpose()?;
            out.push(m);
        }
        Ok(out)
    }

    fn fetch_private(&self, local: &mut Local, head: &[u8; 32]) -> Result<usize, String> {
        let key = *self.need_key()?;
        let applied_file = local
            .dir()
            .join("borg")
            .join(format!("applied-{}", hex::encode(self.id)));
        let applied: HashSet<String> = std::fs::read_to_string(&applied_file)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect();
        let mut n = 0;
        let mut chain = self.private_chain(head)?;
        chain.reverse();
        std::fs::create_dir_all(local.dir().join("borg")).map_err(|e| e.to_string())?;
        for m in chain {
            if m.bundle.is_empty() {
                continue;
            }
            let tag = m.bundle.join(",");
            if applied.contains(&tag) {
                continue;
            }
            let ds = m
                .bundle
                .iter()
                .map(|d| h32(d))
                .collect::<Result<Vec<_>, _>>()?;
            let plain = open(&key, &self.vin.get(&ds)?.concat())?;
            let f = local.dir().join("borg").join("incoming.bundle");
            std::fs::write(&f, plain).map_err(|e| e.to_string())?;
            local.git(&["bundle", "unbundle", &f.display().to_string()])?;
            let _ = std::fs::remove_file(&f);
            use std::io::Write;
            let mut a = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&applied_file)
                .map_err(|e| e.to_string())?;
            writeln!(a, "{tag}").map_err(|e| e.to_string())?;
            n += 1;
        }
        Ok(n)
    }

    fn push_private(
        &self,
        local: &mut Local,
        repo: &Repo,
        updates: &[Update],
    ) -> Result<(), String> {
        let head = repo.manifest;
        let mut refs: BTreeMap<String, String> = BTreeMap::new();
        if head != [0u8; 32] {
            let m: PrivateManifest = self.get_json(&head, true)?;
            if Format::parse(&m.format) != Some(local.format) {
                return Err(format!(
                    "this private repository holds {} objects",
                    m.format
                ));
            }
            refs = m.refs;
        }
        let mut tips = Vec::new();
        for u in updates {
            let new = u.src.as_deref().map(|s| local.rev(s)).transpose()?;
            if let (Some(old), Some(new)) = (refs.get(&u.dst), &new) {
                let old = hex::decode(old).map_err(|e| e.to_string())?;
                if !u.force && old != *new && !(local.has(&old)? && local.is_ancestor(&old, new)) {
                    return Err(if local.has(&old)? {
                        "non-fast-forward".into()
                    } else {
                        "fetch first".into()
                    });
                }
            }
            if let Some(n) = new {
                tips.push(n);
            }
        }
        let mut not = Vec::new();
        for h in refs.values() {
            let id = hex::decode(h).map_err(|e| e.to_string())?;
            if local.has(&id)? {
                not.push(id);
            }
        }
        let mut bundle = Vec::new();
        if !local.commits(&tips, &not)?.is_empty() {
            let mut args = vec!["bundle".to_owned(), "create".to_owned()];
            let f = local.dir().join("borg").join("outgoing.bundle");
            std::fs::create_dir_all(local.dir().join("borg")).map_err(|e| e.to_string())?;
            args.push(f.display().to_string());
            let mut temp = Vec::new();
            for (i, t) in tips.iter().enumerate() {
                let r = format!("refs/borg-push/{i}");
                local.git(&["update-ref", &r, &hex::encode(t)])?;
                args.push(r.clone());
                temp.push(r);
            }
            for n in &not {
                args.push(format!("^{}", hex::encode(n)));
            }
            let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
            let res = local.git(&a);
            for r in &temp {
                let _ = local.git(&["update-ref", "-d", r]);
            }
            res?;
            let plain = std::fs::read(&f).map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&f);
            let sealed = seal(self.need_key()?, &plain)?;
            bundle = self
                .vin
                .put(&chunks(&sealed))?
                .iter()
                .map(hex::encode)
                .collect();
        }
        for u in updates {
            match &u.src {
                Some(s) => {
                    refs.insert(u.dst.clone(), hex::encode(local.rev(s)?));
                }
                None => {
                    refs.remove(&u.dst);
                }
            }
        }
        let m = PrivateManifest {
            v: 1,
            format: local.format.name().into(),
            prev: (head != [0u8; 32]).then(|| hex::encode(head)),
            refs,
            bundle,
        };
        let d = self.put_json(&m, true)?;
        self.vin.set_refs(&self.id, &head, &d, &[], &[])
    }

    // Info: (20261219 - Luphia) ---------- both ----------

    /// Info: (20261219 - Luphia)
    /// Fetches everything the remote has; returns how many objects (public) or bundles (private)
    /// arrived.
    pub fn fetch(&self, local: &mut Local) -> Result<usize, String> {
        let Some(r) = self.repo()? else {
            return Err("no such repository".into());
        };
        if r.manifest == [0u8; 32] {
            return Ok(0);
        }
        if r.private {
            self.fetch_private(local, &r.manifest)
        } else {
            self.fetch_public(local, &r.manifest)
        }
    }

    /// Info: (20261219 - Luphia)
    /// Pushes ref updates (all or none). Creates the repository first when it does not exist and
    /// `create` is given (only the owner can).
    pub fn push(
        &self,
        local: &mut Local,
        updates: &[Update],
        create: Option<&CreateAs>,
    ) -> Result<(), String> {
        let repo = match self.repo()? {
            Some(r) => r,
            None => {
                let c = create.ok_or("no such repository")?;
                if self.vin.chain.address() != self.owner {
                    return Err("only the owner creates a repository".into());
                }
                let (mut root, mut root_tree) = ([0u8; 32], [0u8; 32]);
                if c.kind == REPO_GENOME {
                    let src = updates
                        .iter()
                        .find_map(|u| u.src.clone())
                        .ok_or("nothing to push")?;
                    let tip = local.rev(&src)?;
                    let first = local.git(&["rev-list", "--max-parents=0", &hex::encode(&tip)])?;
                    let first: Vec<&str> = first.lines().collect();
                    let [first] = first[..] else {
                        return Err("a genome has exactly one first commit".into());
                    };
                    let first = hex::decode(first).map_err(|e| e.to_string())?;
                    let (r, t) = self.sha256_of_commit(local, &first)?;
                    root = r;
                    root_tree = t;
                }
                self.vin
                    .create_repo(&self.name, c.kind, c.private, &c.license, root, root_tree)?;
                self.repo()?.ok_or("repository was not created")?
            }
        };
        if repo.private {
            self.push_private(local, &repo, updates)
        } else {
            self.push_public(local, &repo, updates)
        }
    }

    /// Info: (20261219 - Luphia) SHA-256 ids of a commit and its tree.
    pub fn sha256_of_commit(
        &self,
        local: &mut Local,
        commit: &[u8],
    ) -> Result<([u8; 32], [u8; 32]), String> {
        let (_, body) = local.read(commit)?.ok_or("missing commit")?;
        let tree = children(Kind::Commit, &body, local.format)?
            .into_iter()
            .next()
            .ok_or("commit without tree")?;
        if local.format == Format::Sha256 {
            return Ok((w32(commit)?, w32(&tree)?));
        }
        let mut map = local.load_map();
        Self::translate_closure(local, &mut map, &[commit.to_vec()])?;
        Ok((
            w32(map.get(commit, Format::Sha256).ok_or("unmapped")?)?,
            w32(map.get(&tree, Format::Sha256).ok_or("unmapped")?)?,
        ))
    }
}

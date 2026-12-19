//! Info: (20261219 - Luphia)
//! The local git repository, through the `git` command (the helper runs inside git, with
//! `GIT_DIR` set).

use crate::object::{full, Format, IdMap, Kind};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

/// Info: (20261219 - Luphia) A local repository.
pub struct Local {
    dir: PathBuf,
    pub format: Format,
    cat: Option<(Child, ChildStdin, BufReader<ChildStdout>)>,
}

impl Drop for Local {
    fn drop(&mut self) {
        if let Some((mut c, stdin, _)) = self.cat.take() {
            drop(stdin);
            let _ = c.wait();
        }
    }
}

fn run(dir: &Path, args: &[&str]) -> Result<String, String> {
    let o = Command::new("git")
        .arg("--git-dir")
        .arg(dir)
        .args(args)
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("git: {e}"))?;
    if !o.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&o.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

impl Local {
    /// Info: (20261219 - Luphia) Opens the repository at `GIT_DIR` (or `dir`).
    pub fn open(dir: &Path) -> Result<Local, String> {
        let format = Format::parse(&run(dir, &["rev-parse", "--show-object-format"])?)
            .ok_or("unknown object format")?;
        Ok(Local {
            dir: dir.to_owned(),
            format,
            cat: None,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn git(&self, args: &[&str]) -> Result<String, String> {
        run(&self.dir, args)
    }

    /// Info: (20261219 - Luphia) `git config --get`.
    pub fn config(&self, key: &str) -> Option<String> {
        run(&self.dir, &["config", "--get", key])
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    /// Info: (20261219 - Luphia) Resolves a revision to an id.
    pub fn rev(&self, r: &str) -> Result<Vec<u8>, String> {
        let s = self.git(&[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{r}^{{object}}"),
        ])?;
        hex::decode(s.trim()).map_err(|e| e.to_string())
    }

    fn cat(&mut self) -> Result<&mut (Child, ChildStdin, BufReader<ChildStdout>), String> {
        if self.cat.is_none() {
            let mut c = Command::new("git")
                .arg("--git-dir")
                .arg(&self.dir)
                .args(["cat-file", "--batch"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("git cat-file: {e}"))?;
            let stdin = c.stdin.take().ok_or("no stdin")?;
            let stdout = BufReader::new(c.stdout.take().ok_or("no stdout")?);
            self.cat = Some((c, stdin, stdout));
        }
        Ok(self.cat.as_mut().expect("just set"))
    }

    /// Info: (20261219 - Luphia) Reads an object; `None` when missing.
    pub fn read(&mut self, id: &[u8]) -> Result<Option<(Kind, Vec<u8>)>, String> {
        let (_, stdin, out) = self.cat()?;
        writeln!(stdin, "{}", hex::encode(id)).map_err(|e| e.to_string())?;
        stdin.flush().map_err(|e| e.to_string())?;
        let mut line = String::new();
        out.read_line(&mut line).map_err(|e| e.to_string())?;
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.get(1) == Some(&"missing") {
            return Ok(None);
        }
        let [_, t, n] = parts[..] else {
            return Err(format!("git cat-file: {line}"));
        };
        let kind = Kind::parse(t).ok_or_else(|| format!("unknown type {t}"))?;
        let n: usize = n.parse().map_err(|_| "bad size")?;
        let mut body = vec![0u8; n + 1];
        out.read_exact(&mut body).map_err(|e| e.to_string())?;
        body.pop();
        Ok(Some((kind, body)))
    }

    pub fn has(&mut self, id: &[u8]) -> Result<bool, String> {
        Ok(self.read(id)?.is_some())
    }

    /// Info: (20261219 - Luphia) Writes objects (any order); returns their ids in the local format.
    pub fn write(&mut self, objects: &[(Kind, Vec<u8>)]) -> Result<Vec<Vec<u8>>, String> {
        let tmp = self.dir.join("borg").join("tmp");
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        let mut by_kind: HashMap<&'static str, Vec<(usize, PathBuf)>> = HashMap::new();
        for (i, (k, body)) in objects.iter().enumerate() {
            let p = tmp.join(format!("o{i}"));
            std::fs::write(&p, body).map_err(|e| e.to_string())?;
            by_kind.entry(k.name()).or_default().push((i, p));
        }
        let mut ids = vec![Vec::new(); objects.len()];
        for (k, files) in by_kind {
            let mut c = Command::new("git")
                .arg("--git-dir")
                .arg(&self.dir)
                .args(["hash-object", "-w", "--literally", "-t", k, "--stdin-paths"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(|e| format!("git hash-object: {e}"))?;
            {
                let mut stdin = c.stdin.take().ok_or("no stdin")?;
                let list: String = files
                    .iter()
                    .map(|(_, p)| format!("{}\n", p.display()))
                    .collect();
                stdin
                    .write_all(list.as_bytes())
                    .map_err(|e| e.to_string())?;
            }
            let o = c.wait_with_output().map_err(|e| e.to_string())?;
            if !o.status.success() {
                return Err("git hash-object failed".into());
            }
            for ((i, p), line) in files.iter().zip(String::from_utf8_lossy(&o.stdout).lines()) {
                ids[*i] = hex::decode(line.trim()).map_err(|e| e.to_string())?;
                let _ = std::fs::remove_file(p);
            }
        }
        Ok(ids)
    }

    /// Info: (20261219 - Luphia) Objects reachable from `tips` but not from `not` (`git rev-list --objects`).
    pub fn objects(&self, tips: &[Vec<u8>], not: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, String> {
        let mut args = vec!["rev-list".to_owned(), "--objects".to_owned()];
        args.extend(tips.iter().map(hex::encode));
        if !not.is_empty() {
            args.push("--not".into());
            args.extend(not.iter().map(hex::encode));
        }
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        self.git(&a)?
            .lines()
            .map(|l| {
                hex::decode(l.split(' ').next().unwrap_or_default()).map_err(|e| e.to_string())
            })
            .collect()
    }

    /// Info: (20261219 - Luphia) Commits reachable from `tips` but not `not`.
    pub fn commits(&self, tips: &[Vec<u8>], not: &[Vec<u8>]) -> Result<Vec<Vec<u8>>, String> {
        let mut args = vec!["rev-list".to_owned()];
        args.extend(tips.iter().map(hex::encode));
        if !not.is_empty() {
            args.push("--not".into());
            args.extend(not.iter().map(hex::encode));
        }
        let a: Vec<&str> = args.iter().map(|s| s.as_str()).collect();
        self.git(&a)?
            .lines()
            .map(|l| hex::decode(l.trim()).map_err(|e| e.to_string()))
            .collect()
    }

    pub fn is_ancestor(&self, old: &[u8], new: &[u8]) -> bool {
        self.git(&[
            "merge-base",
            "--is-ancestor",
            &hex::encode(old),
            &hex::encode(new),
        ])
        .is_ok()
    }

    fn map_file(&self) -> PathBuf {
        self.dir.join("borg").join("map")
    }

    /// Info: (20261219 - Luphia) The SHA-256 ↔ SHA-1 pairs this repository has seen.
    pub fn load_map(&self) -> IdMap {
        let mut m = IdMap::default();
        if let Ok(s) = std::fs::read_to_string(self.map_file()) {
            for l in s.lines() {
                if let Some((a, b)) = l.split_once(' ') {
                    if let (Ok(a), Ok(b)) = (hex::decode(a), hex::decode(b)) {
                        m.insert(a, b);
                    }
                }
            }
        }
        m
    }

    pub fn save_pairs(&self, pairs: &[(Vec<u8>, Vec<u8>)]) -> Result<(), String> {
        if pairs.is_empty() {
            return Ok(());
        }
        std::fs::create_dir_all(self.dir.join("borg")).map_err(|e| e.to_string())?;
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.map_file())
            .map_err(|e| e.to_string())?;
        let text: String = pairs
            .iter()
            .map(|(a, b)| format!("{} {}\n", hex::encode(a), hex::encode(b)))
            .collect();
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())
    }

    /// Info: (20261219 - Luphia) Full bytes of an object in the local format.
    pub fn full(&mut self, id: &[u8]) -> Result<(Kind, Vec<u8>), String> {
        let (k, b) = self
            .read(id)?
            .ok_or_else(|| format!("missing object {}", hex::encode(id)))?;
        let f = full(k, &b);
        Ok((k, f))
    }
}

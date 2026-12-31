//! Info: (20261219 - Luphia)
//! Key storage without plaintext on disk (PLAN §11.5).
//!
//! Private keys are kept in encrypted keystores (EIP-2335 / Web3 v3; the formats live with the
//! code that uses them). This crate provides what keeps the keystore *password* off the disk:
//!
//! - [`tpm`]: seal a small secret to this machine's TPM 2.0; the sealed file opens on no other
//!   machine.
//! - [`SealedPassword`]: a random password sealed to the TPM (`*.seal` file), made once per
//!   machine and used to encrypt that machine's keystores.
//! - [`harden_process`]: no core dumps, not debuggable by other processes of the same user.
//!
//! Development chains may still use plaintext key files; [`allow_plaintext`] decides, and the
//! callers refuse them otherwise (fail closed).

mod caloud;
pub mod tpm;
pub mod v3;

use serde::{Deserialize, Serialize};
use std::path::Path;
use zeroize::Zeroizing;

/// Info: (20261219 - Luphia)
/// Chain ids where plaintext key files are tolerated (with a warning): the single-machine devnet
/// (`borg-chain devnet`) and the three-machine testnet (`docs/TESTNET.md`).
pub const DEV_CHAIN_IDS: &[u64] = &[28_221, 28_222];

/// Info: (20261219 - Luphia) Whether plaintext key files may be used on `chain_id`.
pub fn allow_plaintext(chain_id: u64) -> bool {
    DEV_CHAIN_IDS.contains(&chain_id)
}

/// Info: (20261219 - Luphia) A secret sealed to this machine's TPM (`kind: "tpm2"`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Sealed {
    pub version: u32,
    pub kind: String,
    /// Info: (20261219 - Luphia) TPM2B_PRIVATE body (encrypted by the TPM), hex.
    pub private: String,
    /// Info: (20261219 - Luphia) TPM2B_PUBLIC body, hex.
    pub public: String,
}

impl Sealed {
    /// Info: (20261219 - Luphia) Seals `secret` to this machine's TPM.
    pub fn seal(secret: &[u8]) -> Result<Sealed, String> {
        if std::env::var_os("BORG_CALOUD_SEAL").is_some() {
            let blob = caloud::request(b'S', secret)?;
            return Ok(Self {
                version: 1,
                kind: caloud::KIND.into(),
                private: hex::encode(&*blob),
                public: String::new(),
            });
        }
        let (private, public) = tpm::Tpm::open()?.seal(secret)?;
        Ok(Sealed {
            version: 1,
            kind: "tpm2".into(),
            private: hex::encode(private),
            public: hex::encode(public),
        })
    }

    /// Info: (20261219 - Luphia) Unseals (only on the TPM that sealed it).
    pub fn unseal(&self) -> Result<Zeroizing<Vec<u8>>, String> {
        if self.version == 1
            && self.kind == caloud::KIND
            && self.public.is_empty()
            && self.private.len() <= 16384
        {
            if std::env::var_os("BORG_CALOUD_SEAL").is_none() {
                return Err("Caloud safety mode required".into());
            }
            let blob = hex::decode(&self.private).map_err(|_| "invalid Caloud credential")?;
            return caloud::request(b'U', &blob);
        }
        if std::env::var_os("BORG_CALOUD_SEAL").is_some() {
            return Err("Caloud seal required".into());
        }
        if self.version != 1 || self.kind != "tpm2" {
            return Err(format!(
                "unsupported sealed secret ({} v{})",
                self.kind, self.version
            ));
        }
        let d = |s: &str| hex::decode(s).map_err(|e| format!("sealed secret: {e}"));
        tpm::Tpm::open()?.unseal(&d(&self.private)?, &d(&self.public)?)
    }

    pub fn load(path: &Path) -> Result<Sealed, String> {
        let t = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&t).map_err(|e| format!("{}: {e}", path.display()))
    }

    /// Info: (20261219 - Luphia) Writes the file (0600; refuses to overwrite).
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        write_new_private(path, format!("{json}\n").as_bytes())
    }
}

/// Info: (20261219 - Luphia) A random keystore password sealed to the TPM: one per machine, encrypting its keystores.
pub struct SealedPassword;

impl SealedPassword {
    /// Info: (20261219 - Luphia)
    /// Makes a new random password (256 bits, as 64 hex characters), seals it and writes `path`.
    /// The password itself is never written anywhere.
    pub fn create(path: &Path) -> Result<(), String> {
        let mut raw = Zeroizing::new([0u8; 32]);
        getrandom::getrandom(&mut raw[..]).map_err(|e| format!("randomness: {e}"))?;
        let pw = Zeroizing::new(hex::encode(&raw[..]));
        Sealed::seal(pw.as_bytes())?.save(path)?;
        // Info: (20261219 - Luphia) Make sure it opens again before anything gets encrypted with it.
        if *SealedPassword::open(path)? != *pw {
            return Err("the sealed password does not unseal to itself".into());
        }
        Ok(())
    }

    /// Info: (20261219 - Luphia) Unseals the password in `path`.
    pub fn open(path: &Path) -> Result<Zeroizing<String>, String> {
        let bytes = Sealed::load(path)?.unseal()?;
        String::from_utf8(bytes.to_vec())
            .map(Zeroizing::new)
            .map_err(|_| format!("{}: not a sealed password", path.display()))
    }
}

/// Info: (20261219 - Luphia) Where a keystore's password comes from.
pub enum Password<'a> {
    /// Info: (20261219 - Luphia) A password sealed to this machine's TPM ([`SealedPassword`]).
    Sealed(&'a Path),
    /// Info: (20261219 - Luphia) Asked on the terminal.
    Prompt,
    /// Info: (20261219 - Luphia)
    /// From the named environment variable: only for containers with no TPM and no terminal, and
    /// only for keys that hold nothing on a chain (PLAN §11.5, the platform-only Locutus node).
    /// The caller decides whether that applies.
    Env(&'a str),
}

/// Info: (20261219 - Luphia) Shortest password accepted from an environment variable.
pub const ENV_PASSWORD_MIN: usize = 16;

impl Password<'_> {
    /// Info: (20261219 - Luphia) From an optional `--seal` file: the sealed password, or else the terminal.
    pub fn from_seal(seal: Option<&Path>) -> Password<'_> {
        seal.map_or(Password::Prompt, Password::Sealed)
    }

    pub fn get(&self, what: &str) -> Result<Zeroizing<String>, String> {
        match self {
            Password::Sealed(p) => SealedPassword::open(p),
            Password::Env(name) => {
                let v = Zeroizing::new(std::env::var(name).unwrap_or_default());
                if v.len() < ENV_PASSWORD_MIN {
                    return Err(format!(
                        "{what} is encrypted: set {name} to its password (at least {ENV_PASSWORD_MIN} characters)"
                    ));
                }
                Ok(v)
            }
            Password::Prompt => {
                use std::io::IsTerminal;
                if !std::io::stdin().is_terminal() {
                    return Err(format!("{what} is encrypted: give the sealed password (--seal) or run in a terminal"));
                }
                rpassword::prompt_password(format!("Password for {what}: "))
                    .map(Zeroizing::new)
                    .map_err(|e| e.to_string())
            }
        }
    }
}

/// Info: (20261219 - Luphia)
/// Loads a 32-byte secret from `path`: a v3 keystore (opened with `password`), or — only when
/// `plaintext_ok` (a development chain) — a plain hex file, with a warning on stderr.
pub fn load_secret(
    path: &Path,
    password: &Password,
    plaintext_ok: bool,
) -> Result<Zeroizing<[u8; 32]>, String> {
    let text = Zeroizing::new(
        std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?,
    );
    let bytes = if is_keystore(&text) {
        let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        v3::decrypt(&v, &password.get(&path.display().to_string())?)
            .map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        if !plaintext_ok {
            return Err(format!(
                "{}: a plaintext key file; this chain accepts encrypted keystores only (PLAN §11.5)",
                path.display()
            ));
        }
        eprintln!(
            "warning: {} is a plaintext key (development chains only)",
            path.display()
        );
        Zeroizing::new(
            hex::decode(text.trim().trim_start_matches("0x"))
                .map_err(|e| format!("{}: {e}", path.display()))?,
        )
    };
    let mut out = Zeroizing::new([0u8; 32]);
    if bytes.len() != 32 {
        return Err(format!("{}: expected a 32-byte key", path.display()));
    }
    out.copy_from_slice(&bytes);
    Ok(out)
}

/// Info: (20261219 - Luphia) Creates `path` with mode 0600 (and its directory); refuses to overwrite an existing file.
pub fn write_new_private(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(d) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    f.write_all(data)
        .map_err(|e| format!("{}: {e}", path.display()))
}

/// Info: (20261219 - Luphia)
/// Keeps secrets in this process out of core dumps and away from same-user debuggers
/// (`PR_SET_DUMPABLE = 0`, core size 0). Call before loading any key.
#[allow(unsafe_code)]
pub fn harden_process() {
    // Info: (20261219 - Luphia) SAFETY: plain system calls with constant arguments and a valid pointer to a local struct;
    // Info: (20261219 - Luphia) they only change this process's own attributes.
    unsafe {
        let no_core = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        libc::setrlimit(libc::RLIMIT_CORE, &no_core);
        #[cfg(target_os = "linux")]
        libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0);
    }
}

/// Info: (20261219 - Luphia) Whether a key file's text is an encrypted keystore (EIP-2335 `crypto` or v3 `crypto`/`Crypto`).
pub fn is_keystore(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .is_some_and(|v| v.get("crypto").or_else(|| v.get("Crypto")).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_from_the_environment_must_be_set_and_long_enough() {
        let name = "BORG_KS_TEST_PASSWORD_ENV";
        std::env::remove_var(name);
        assert!(Password::Env(name).get("k").unwrap_err().contains(name));
        std::env::set_var(name, "short");
        assert!(Password::Env(name).get("k").is_err());
        std::env::set_var(name, "0123456789abcdef0123");
        assert_eq!(
            &**Password::Env(name).get("k").unwrap(),
            "0123456789abcdef0123"
        );
        std::env::remove_var(name);
    }

    #[test]
    fn plaintext_is_for_dev_chains_only() {
        assert!(allow_plaintext(28_222));
        assert!(!allow_plaintext(1));
        assert!(allow_plaintext(28_221));
        assert!(!allow_plaintext(28_223));
    }

    #[test]
    fn private_files_are_0600_and_never_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let d = std::env::temp_dir().join(format!("borg-ks-{}", std::process::id()));
        let p = d.join("a/x.seal");
        let _ = std::fs::remove_dir_all(&d);
        write_new_private(&p, b"x").unwrap();
        assert_eq!(
            std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert!(write_new_private(&p, b"y").is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"x");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn keystores_are_recognized() {
        assert!(is_keystore(r#"{"crypto":{},"version":4}"#));
        assert!(is_keystore(r#"{"Crypto":{},"version":3}"#));
        assert!(!is_keystore("0xabc"));
        assert!(!is_keystore(r#"{"blsSecretKey":"0x1"}"#));
    }

    /// Info: (20261219 - Luphia)
    /// Needs a TPM: `BORG_TPM=unix:<swtpm socket>` (see `tests/swtpm.sh`) or a real one with
    /// `BORG_TPM_TEST=1`.
    #[test]
    fn seals_and_unseals_on_this_tpm() {
        if std::env::var("BORG_TPM").is_err() && std::env::var("BORG_TPM_TEST").is_err() {
            eprintln!("skipped: no TPM configured");
            return;
        }
        let s = Sealed::seal(b"a keystore password").unwrap();
        assert_eq!(&**s.unseal().unwrap(), b"a keystore password");
        let mut bad = s.clone();
        bad.private.replace_range(10..12, "00");
        assert!(bad.unseal().is_err(), "a tampered blob must not load");
        let d = std::env::temp_dir().join(format!("borg-pw-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("password.seal");
        SealedPassword::create(&p).unwrap();
        let pw = SealedPassword::open(&p).unwrap();
        assert_eq!(pw.len(), 64);
        assert!(!std::fs::read_to_string(&p).unwrap().contains(pw.as_str()));
        assert!(SealedPassword::create(&p).is_err(), "never overwritten");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn caloud_seal_requires_host_fencing() {
        if std::env::var_os("BORG_CALOUD_SEAL").is_none() {
            let sealed = Sealed {
                version: 1,
                kind: caloud::KIND.into(),
                private: "00".into(),
                public: String::new(),
            };
            assert_eq!(sealed.unseal().unwrap_err(), "Caloud safety mode required");
        }
    }

    #[test]
    fn plaintext_key_files_are_refused_outside_dev_chains() {
        let d = std::env::temp_dir().join(format!("borg-ld-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("k.hex");
        write_new_private(&p, format!("0x{}", hex::encode([9u8; 32])).as_bytes()).unwrap();
        let e = load_secret(&p, &Password::Prompt, false).unwrap_err();
        assert!(e.contains("encrypted keystores only"), "{e}");
        assert_eq!(
            *load_secret(&p, &Password::Prompt, true).unwrap(),
            [9u8; 32]
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}

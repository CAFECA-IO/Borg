//! Info: (20261219 - Luphia)
//! A minimal TPM 2.0 client: seal a small secret to this machine's TPM and unseal it again.
//!
//! The sealed object lives under a primary storage key that the TPM re-derives from its owner seed
//! every time (the usual ECC P-256 storage template), so nothing but the sealed blob is kept on
//! disk, and the blob only opens on the TPM that made it. Commands use the password session with
//! empty authorization (owner hierarchy without a password, the default).
//!
//! Transport: `/dev/tpmrm0` (the kernel resource manager), or `BORG_TPM=<device>` /
//! `BORG_TPM=unix:<socket>` (a `swtpm` socket, for tests).

use std::io::{Read, Write};

const ST_NO_SESSIONS: u16 = 0x8001;
const ST_SESSIONS: u16 = 0x8002;
const CC_CREATE_PRIMARY: u32 = 0x0000_0131;
const CC_CREATE: u32 = 0x0000_0153;
const CC_LOAD: u32 = 0x0000_0157;
const CC_UNSEAL: u32 = 0x0000_015E;
const CC_FLUSH_CONTEXT: u32 = 0x0000_0165;
const RH_OWNER: u32 = 0x4000_0001;
const RS_PW: u32 = 0x4000_0009;
const ALG_ECC: u16 = 0x0023;
const ALG_KEYEDHASH: u16 = 0x0008;
const ALG_SHA256: u16 = 0x000B;
const ALG_AES: u16 = 0x0006;
const ALG_CFB: u16 = 0x0043;
const ALG_NULL: u16 = 0x0010;
const ECC_NIST_P256: u16 = 0x0003;

// Info: (20261219 - Luphia) Object attributes (TPMA_OBJECT).
const FIXED_TPM: u32 = 1 << 1;
const FIXED_PARENT: u32 = 1 << 4;
const SENSITIVE_DATA_ORIGIN: u32 = 1 << 5;
const USER_WITH_AUTH: u32 = 1 << 6;
const NO_DA: u32 = 1 << 10;
const RESTRICTED: u32 = 1 << 16;
const DECRYPT: u32 = 1 << 17;

/// Info: (20261219 - Luphia) Largest secret a sealed data object holds.
pub const MAX_SECRET: usize = 128;

enum Io {
    Dev(std::fs::File),
    Sock(std::os::unix::net::UnixStream),
}

/// Info: (20261219 - Luphia) An open TPM.
pub struct Tpm(Io);

fn device() -> String {
    std::env::var("BORG_TPM").unwrap_or_else(|_| "/dev/tpmrm0".into())
}

/// Info: (20261219 - Luphia) Whether a TPM can be opened here (exists and this user may use it).
pub fn available() -> bool {
    Tpm::open().is_ok()
}

struct Cmd(Vec<u8>);

impl Cmd {
    fn new(tag: u16, cc: u32) -> Cmd {
        let mut b = Vec::with_capacity(256);
        b.extend_from_slice(&tag.to_be_bytes());
        b.extend_from_slice(&0u32.to_be_bytes()); // Info: (20261219 - Luphia) size, filled in by `done`
        b.extend_from_slice(&cc.to_be_bytes());
        Cmd(b)
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_be_bytes());
        self
    }
    fn b2b(&mut self, v: &[u8]) -> &mut Self {
        self.u16(v.len() as u16);
        self.0.extend_from_slice(v);
        self
    }
    fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend_from_slice(v);
        self
    }
    /// Info: (20261219 - Luphia) The password session with empty authorization, as the whole authorization area.
    fn pw_session(&mut self) -> &mut Self {
        self.u32(9).u32(RS_PW).u16(0).raw(&[0]).u16(0)
    }
    fn done(mut self) -> Vec<u8> {
        let n = self.0.len() as u32;
        self.0[2..6].copy_from_slice(&n.to_be_bytes());
        self.0
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8], String> {
        if self.0.len() < n {
            return Err("TPM response is too short".into());
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().expect("2 bytes"),
        ))
    }
    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_be_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }
    /// Info: (20261219 - Luphia) A TPM2B: size and bytes.
    fn b2b(&mut self) -> Result<Vec<u8>, String> {
        let n = self.u16()? as usize;
        Ok(self.take(n)?.to_vec())
    }
}

/// Info: (20261219 - Luphia) The storage key template (TPMT_PUBLIC of the usual ECC P-256 SRK), as a TPM2B_PUBLIC body.
fn srk_template() -> Vec<u8> {
    let mut c = Cmd(Vec::new());
    c.u16(ALG_ECC)
        .u16(ALG_SHA256)
        .u32(
            FIXED_TPM
                | FIXED_PARENT
                | SENSITIVE_DATA_ORIGIN
                | USER_WITH_AUTH
                | NO_DA
                | RESTRICTED
                | DECRYPT,
        )
        .u16(0) // Info: (20261219 - Luphia) authPolicy
        .u16(ALG_AES)
        .u16(128)
        .u16(ALG_CFB) // Info: (20261219 - Luphia) symmetric
        .u16(ALG_NULL) // Info: (20261219 - Luphia) scheme
        .u16(ECC_NIST_P256)
        .u16(ALG_NULL) // Info: (20261219 - Luphia) kdf
        .u16(0)
        .u16(0); // Info: (20261219 - Luphia) unique (x, y)
    c.0
}

/// Info: (20261219 - Luphia) A sealed data object holding user-provided data.
fn sealed_template() -> Vec<u8> {
    let mut c = Cmd(Vec::new());
    c.u16(ALG_KEYEDHASH)
        .u16(ALG_SHA256)
        .u32(FIXED_TPM | FIXED_PARENT | USER_WITH_AUTH | NO_DA)
        .u16(0) // Info: (20261219 - Luphia) authPolicy
        .u16(ALG_NULL) // Info: (20261219 - Luphia) keyed-hash scheme
        .u16(0); // Info: (20261219 - Luphia) unique
    c.0
}

impl Tpm {
    /// Info: (20261219 - Luphia) Opens the TPM.
    pub fn open() -> Result<Tpm, String> {
        let d = device();
        let io = if let Some(p) = d.strip_prefix("unix:") {
            Io::Sock(std::os::unix::net::UnixStream::connect(p).map_err(|e| format!("{p}: {e}"))?)
        } else {
            Io::Dev(
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&d)
                    .map_err(|e| format!("{d}: {e}"))?,
            )
        };
        Ok(Tpm(io))
    }

    fn transact(&mut self, cmd: &[u8], what: &str) -> Result<Vec<u8>, String> {
        let io_err = |e: std::io::Error| format!("TPM {what}: {e}");
        let resp = zeroize::Zeroizing::new(match &mut self.0 {
            Io::Dev(f) => {
                f.write_all(cmd).map_err(io_err)?;
                let mut buf = vec![0u8; 4096];
                let n = f.read(&mut buf).map_err(io_err)?;
                let out = buf[..n].to_vec();
                zeroize::Zeroize::zeroize(&mut buf);
                out
            }
            Io::Sock(s) => {
                s.write_all(cmd).map_err(io_err)?;
                let mut head = [0u8; 10];
                s.read_exact(&mut head).map_err(io_err)?;
                let n = u32::from_be_bytes(head[2..6].try_into().expect("4 bytes")) as usize;
                let mut rest = vec![0u8; n.saturating_sub(10)];
                s.read_exact(&mut rest).map_err(io_err)?;
                let all = [&head[..], &rest[..]].concat();
                zeroize::Zeroize::zeroize(&mut rest);
                all
            }
        });
        let mut r = Reader(&resp);
        let _tag = r.u16()?;
        let _size = r.u32()?;
        let rc = r.u32()?;
        if rc != 0 {
            return Err(format!("TPM {what} failed: 0x{rc:03x}"));
        }
        Ok(resp[10..].to_vec())
    }

    fn create_primary(&mut self) -> Result<u32, String> {
        let mut c = Cmd::new(ST_SESSIONS, CC_CREATE_PRIMARY);
        c.u32(RH_OWNER)
            .pw_session()
            .u16(4)
            .u16(0)
            .u16(0) // Info: (20261219 - Luphia) inSensitive: empty auth and data
            .b2b(&srk_template())
            .u16(0) // Info: (20261219 - Luphia) outsideInfo
            .u32(0); // Info: (20261219 - Luphia) creationPCR
        let body = self.transact(&c.done(), "CreatePrimary")?;
        Reader(&body).u32()
    }

    fn flush(&mut self, handle: u32) {
        let mut c = Cmd::new(ST_NO_SESSIONS, CC_FLUSH_CONTEXT);
        c.u32(handle);
        let _ = self.transact(&c.done(), "FlushContext");
    }

    /// Info: (20261219 - Luphia)
    /// Seals `secret` (at most [`MAX_SECRET`] bytes): returns the sealed object's (private,
    /// public) parts, which only this TPM can load.
    pub fn seal(&mut self, secret: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
        if secret.is_empty() || secret.len() > MAX_SECRET {
            return Err(format!("a sealed secret is 1–{MAX_SECRET} bytes"));
        }
        let parent = self.create_primary()?;
        let out = (|| {
            let mut sens = Cmd(Vec::new());
            sens.u16(0).b2b(secret);
            let mut c = Cmd::new(ST_SESSIONS, CC_CREATE);
            c.u32(parent)
                .pw_session()
                .b2b(&sens.0)
                .b2b(&sealed_template())
                .u16(0)
                .u32(0);
            let mut cmd = c.done();
            let body = self.transact(&cmd, "Create");
            zeroize::Zeroize::zeroize(&mut cmd);
            let body = body?;
            let mut r = Reader(&body);
            let _param_size = r.u32()?;
            let private = r.b2b()?;
            let public = r.b2b()?;
            Ok((private, public))
        })();
        self.flush(parent);
        out
    }

    /// Info: (20261219 - Luphia) Unseals what [`Tpm::seal`] returned.
    pub fn unseal(
        &mut self,
        private: &[u8],
        public: &[u8],
    ) -> Result<zeroize::Zeroizing<Vec<u8>>, String> {
        let parent = self.create_primary()?;
        let out = (|| {
            let mut c = Cmd::new(ST_SESSIONS, CC_LOAD);
            c.u32(parent).pw_session().b2b(private).b2b(public);
            let body = self.transact(&c.done(), "Load (sealed by another TPM?)")?;
            let item = Reader(&body).u32()?;
            let mut c = Cmd::new(ST_SESSIONS, CC_UNSEAL);
            c.u32(item).pw_session();
            let res = self.transact(&c.done(), "Unseal");
            self.flush(item);
            let mut body = zeroize::Zeroizing::new(res?);
            let mut r = Reader(&body);
            let _param_size = r.u32()?;
            let data = zeroize::Zeroizing::new(r.b2b()?);
            zeroize::Zeroize::zeroize(&mut *body);
            Ok(data)
        })();
        self.flush(parent);
        out
    }
}

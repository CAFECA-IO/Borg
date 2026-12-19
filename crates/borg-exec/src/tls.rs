//! Info: (20261219 - Luphia)
//! 出口代理的 HTTPS 憑證替換（PLAN §10.6「憑證遮蔽」）。
//!
//! 子程序只拿到憑證的假值；代理只在 **送往宣告網域、而且這個網域有登記憑證** 的 `CONNECT` 上終止 TLS：
//! - 對子程序：以 drone 自己的本機 CA 即時簽發該網域的憑證（沙箱內的子程序信任這個 CA）；
//! - 對上游：以正常的 TLS 連線並驗證真正的伺服器憑證（預設 webpki 根憑證），驗證失敗就中斷；
//! - 在請求標頭中把假值換成真值，強制 `Connection: close`（一個連線一個請求），其他內容原樣轉送。
//!
//! 其他 `CONNECT` 一律只轉送加密的位元組，代理看不到內容。CA 私鑰存在 `state/`（沙箱看不到）。

use crate::proxy::Credential;
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection, StreamOwned,
};
use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};

fn err(e: impl std::fmt::Display) -> io::Error {
    io::Error::other(e.to_string())
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn ca_params(name: &str) -> Result<CertificateParams, rcgen::Error> {
    let mut p = CertificateParams::new(Vec::<String>::new())?;
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    p.distinguished_name.push(DnType::CommonName, name);
    p.distinguished_name
        .push(DnType::OrganizationName, "Borg drone local CA");
    Ok(p)
}

/// Info: (20261219 - Luphia) drone 自己的本機 CA。
pub struct LocalCa {
    pub cert_pem: String,
    cert_der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
    cache: Mutex<HashMap<String, Arc<CertifiedKey>>>,
}

impl std::fmt::Debug for LocalCa {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LocalCa")
    }
}

impl LocalCa {
    pub fn generate(name: &str) -> io::Result<LocalCa> {
        let key = KeyPair::generate().map_err(err)?;
        Self::from_key(name, key, None)
    }

    fn from_key(name: &str, key: KeyPair, cert_pem: Option<String>) -> io::Result<LocalCa> {
        let params = ca_params(name).map_err(err)?;
        let (cert_pem, cert_der) = match cert_pem {
            Some(pem) => {
                let der = rustls_pemfile_cert(&pem)?;
                (pem, der)
            }
            None => {
                let c = params.self_signed(&key).map_err(err)?;
                (c.pem(), c.der().clone())
            }
        };
        Ok(LocalCa {
            cert_pem,
            cert_der,
            issuer: Issuer::new(params, key),
            cache: Mutex::new(HashMap::new()),
        })
    }

    /// Info: (20261219 - Luphia) 從 `dir` 讀取（不存在就建立）：`ca.key`（0600）與 `ca.pem`。
    pub fn load_or_create(dir: &Path, name: &str) -> io::Result<LocalCa> {
        let (kp, cp) = (dir.join("ca.key"), dir.join("ca.pem"));
        if kp.exists() && cp.exists() {
            let key = KeyPair::from_pem(&std::fs::read_to_string(&kp)?).map_err(err)?;
            return Self::from_key(name, key, Some(std::fs::read_to_string(&cp)?));
        }
        std::fs::create_dir_all(dir)?;
        let ca = Self::generate(name)?;
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&kp)?;
            f.write_all(ca.issuer.key().serialize_pem().as_bytes())?;
        }
        std::fs::write(&cp, &ca.cert_pem)?;
        Ok(ca)
    }

    pub fn cert_der(&self) -> &CertificateDer<'static> {
        &self.cert_der
    }

    /// Info: (20261219 - Luphia) 某個網域的伺服器憑證（快取）。
    pub fn leaf(&self, host: &str) -> io::Result<Arc<CertifiedKey>> {
        let host = host.to_ascii_lowercase();
        if let Some(k) = self.cache.lock().map_err(err)?.get(&host) {
            return Ok(k.clone());
        }
        let key = KeyPair::generate().map_err(err)?;
        let mut p = CertificateParams::new(vec![host.clone()]).map_err(err)?;
        p.distinguished_name.push(DnType::CommonName, host.clone());
        let cert = p.signed_by(&key, &self.issuer).map_err(err)?;
        let pk = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
        let signer = provider().key_provider.load_private_key(pk).map_err(err)?;
        let ck = Arc::new(CertifiedKey::new(
            vec![cert.der().clone(), self.cert_der.clone()],
            signer,
        ));
        self.cache.lock().map_err(err)?.insert(host, ck.clone());
        Ok(ck)
    }

    /// Info: (20261219 - Luphia) 寫出給子程序用的 CA 清單：系統的根憑證（若有）加上本機 CA。
    pub fn write_bundle(&self, out: &Path) -> io::Result<()> {
        let mut text = String::new();
        for sys in [
            "/etc/ssl/certs/ca-certificates.crt",
            "/etc/pki/tls/certs/ca-bundle.crt",
            "/etc/ssl/cert.pem",
        ] {
            if let Ok(t) = std::fs::read_to_string(sys) {
                text.push_str(&t);
                if !text.ends_with('\n') {
                    text.push('\n');
                }
                break;
            }
        }
        text.push_str(&self.cert_pem);
        std::fs::write(out, text)
    }
}

fn rustls_pemfile_cert(pem: &str) -> io::Result<CertificateDer<'static>> {
    let body: String = pem
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect::<Vec<_>>()
        .join("");
    let der = base64_decode(&body).ok_or_else(|| err("bad CA pem"))?;
    Ok(CertificateDer::from(der))
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes().filter(|c| !c.is_ascii_whitespace()) {
        if c == b'=' {
            break;
        }
        let v = T.iter().position(|&x| x == c)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

#[derive(Debug)]
struct Resolver(Arc<LocalCa>);

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        hello.server_name().and_then(|n| self.0.leaf(n).ok())
    }
}

/// Info: (20261219 - Luphia) 終止 TLS 並替換憑證。
pub struct TlsMitm {
    pub ca: Arc<LocalCa>,
    server: Arc<ServerConfig>,
    client: Arc<ClientConfig>,
}

impl TlsMitm {
    /// Info: (20261219 - Luphia) `roots` 是驗證上游伺服器用的根憑證。
    pub fn new(ca: Arc<LocalCa>, roots: RootCertStore) -> io::Result<TlsMitm> {
        let mut server = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(err)?
            .with_no_client_auth()
            .with_cert_resolver(Arc::new(Resolver(ca.clone())));
        server.alpn_protocols = vec![b"http/1.1".to_vec()];
        let mut client = ClientConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .map_err(err)?
            .with_root_certificates(roots)
            .with_no_client_auth();
        client.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(TlsMitm {
            ca,
            server: Arc::new(server),
            client: Arc::new(client),
        })
    }

    /// Info: (20261219 - Luphia) 以 webpki 的根憑證驗證上游。
    pub fn with_webpki_roots(ca: Arc<LocalCa>) -> io::Result<TlsMitm> {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Self::new(ca, roots)
    }

    /// Info: (20261219 - Luphia) 處理一個已回覆 200 的 `CONNECT`：一個請求、替換標頭中的假值、回應原樣轉回。
    pub fn intercept(
        &self,
        client: UnixStream,
        upstream: TcpStream,
        host: &str,
        creds: &[&Credential],
    ) -> io::Result<()> {
        let sconn = ServerConnection::new(self.server.clone()).map_err(err)?;
        let mut cs = StreamOwned::new(sconn, client);
        let name = ServerName::try_from(host.to_owned()).map_err(err)?;
        let cconn = ClientConnection::new(self.client.clone(), name).map_err(err)?;
        let mut us = StreamOwned::new(cconn, upstream);

        let (head, rest) = read_head(&mut cs)?;
        let head = rewrite_head(&String::from_utf8_lossy(&head), creds);
        us.write_all(head.as_bytes())?; // Info: (20261219 - Luphia) 上游憑證驗證失敗時在這裡出錯，連線中斷
        let mut body = BufReader::new(Pre {
            buf: rest,
            pos: 0,
            inner: &mut cs,
        });
        forward_body(&head, &mut body, &mut us)?;
        us.flush()?;
        drop(body);
        // Info: (20261219 - Luphia) 回應：讀到上游關閉為止（已強制 Connection: close）
        let mut buf = [0u8; 16 * 1024];
        loop {
            match us.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => cs.write_all(&buf[..n])?,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e),
            }
        }
        cs.conn.send_close_notify();
        cs.flush()?;
        Ok(())
    }
}

const MAX_HEAD: usize = 32 * 1024;

fn read_head(r: &mut impl Read) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = r.read(&mut tmp)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "eof before request head",
            ));
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(i + 4);
            return Ok((buf, rest));
        }
        if buf.len() > MAX_HEAD {
            return Err(err("request head too large"));
        }
    }
}

/// Info: (20261219 - Luphia) 替換假值、強制 `Connection: close`、移除 `Expect`（避免等待 100-continue）。
pub fn rewrite_head(head: &str, creds: &[&Credential]) -> String {
    let mut out = String::with_capacity(head.len() + 32);
    for (i, line) in head.split("\r\n").enumerate() {
        if line.is_empty() {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if i > 0
            && (lower.starts_with("connection:")
                || lower.starts_with("proxy-connection:")
                || lower.starts_with("expect:"))
        {
            continue;
        }
        let mut l = line.to_owned();
        if i > 0 {
            for c in creds {
                l = l.replace(&c.placeholder, &c.value);
            }
        }
        out.push_str(&l);
        out.push_str("\r\n");
    }
    out.push_str("Connection: close\r\n\r\n");
    out
}

fn header<'a>(head: &'a str, name: &str) -> Option<&'a str> {
    head.split("\r\n").skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim())
    })
}

/// Info: (20261219 - Luphia) 轉送請求本文：`Content-Length` 或 chunked。
fn forward_body(head: &str, r: &mut impl BufRead, w: &mut impl Write) -> io::Result<()> {
    if header(head, "transfer-encoding").is_some_and(|v| v.to_ascii_lowercase().contains("chunked"))
    {
        loop {
            let mut line = String::new();
            r.read_line(&mut line)?;
            w.write_all(line.as_bytes())?;
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16)
                .map_err(err)?;
            if size == 0 {
                // Info: (20261219 - Luphia) trailer，直到空行
                loop {
                    let mut t = String::new();
                    if r.read_line(&mut t)? == 0 {
                        return Ok(());
                    }
                    w.write_all(t.as_bytes())?;
                    if t == "\r\n" {
                        return Ok(());
                    }
                }
            }
            io::copy(&mut r.take(size as u64 + 2), w)?;
        }
    } else if let Some(n) = header(head, "content-length").and_then(|v| v.parse::<u64>().ok()) {
        io::copy(&mut r.take(n), w)?;
    }
    Ok(())
}

/// Info: (20261219 - Luphia) 先讀已經收到的位元組，再讀底層串流。
struct Pre<'a, R> {
    buf: Vec<u8>,
    pos: usize,
    inner: &'a mut R,
}

impl<R: Read> Read for Pre<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.buf.len() {
            let n = (self.buf.len() - self.pos).min(out.len());
            out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            self.pos += n;
            return Ok(n);
        }
        self.inner.read(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cred(p: &str, v: &str, d: &str) -> Credential {
        Credential {
            placeholder: p.into(),
            value: v.into(),
            domain: d.into(),
        }
    }

    #[test]
    fn head_rewriting() {
        let c = cred("FAKE_1", "real", "api.test");
        let h = rewrite_head(
            "POST /v1 HTTP/1.1\r\nHost: api.test\r\nAuthorization: Bearer FAKE_1\r\nConnection: keep-alive\r\nExpect: 100-continue\r\n\r\n",
            &[&c],
        );
        assert!(h.contains("Bearer real"));
        assert!(!h.contains("keep-alive") && !h.contains("Expect"));
        assert!(h.ends_with("Connection: close\r\n\r\n"));
        // Info: (20261219 - Luphia) 請求行不替換（避免把假值以外的路徑改壞）
        let h = rewrite_head("GET /FAKE_1 HTTP/1.1\r\n\r\n", &[&c]);
        assert!(h.starts_with("GET /FAKE_1 "));
    }

    #[test]
    fn chunked_bodies_are_forwarded_exactly() {
        let body = b"4\r\nWiki\r\n5;ext=1\r\npedia\r\n0\r\nX-Trailer: a\r\n\r\nNEXT".to_vec();
        let mut r = BufReader::new(&body[..]);
        let mut out = Vec::new();
        forward_body(
            "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
            &mut r,
            &mut out,
        )
        .unwrap();
        assert_eq!(
            out,
            b"4\r\nWiki\r\n5;ext=1\r\npedia\r\n0\r\nX-Trailer: a\r\n\r\n"
        );
        let mut r = BufReader::new(&b"hello world"[..]);
        let mut out = Vec::new();
        forward_body(
            "POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n",
            &mut r,
            &mut out,
        )
        .unwrap();
        assert_eq!(out, b"hello");
    }

    #[test]
    fn ca_persists_and_signs_leaves() {
        let dir = std::env::temp_dir().join(format!("borg-ca-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let a = LocalCa::load_or_create(&dir, "drone-1").unwrap();
        let b = LocalCa::load_or_create(&dir, "drone-1").unwrap();
        assert_eq!(a.cert_pem, b.cert_pem);
        assert_eq!(a.cert_der(), b.cert_der());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.join("ca.key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let l1 = b.leaf("api.test").unwrap();
        let l2 = b.leaf("API.test").unwrap();
        assert!(Arc::ptr_eq(&l1, &l2));
        b.write_bundle(&dir.join("bundle.pem")).unwrap();
        assert!(std::fs::read_to_string(dir.join("bundle.pem"))
            .unwrap()
            .contains(&b.cert_pem));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

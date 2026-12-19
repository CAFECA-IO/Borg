//! Info: (20261219 - Luphia)
//! The drone opens its own AIHub key (`docs/spec/aihub.md`): a stand-in AIHub hands out the
//! sign-in message, checks the signature the way AIHub does (EIP-191, the signer is the drone's
//! address) and issues keys; `ensure_key` keeps the key on disk and opens a new one only when
//! AIHub no longer accepts it.

use borg_bin::aihub;
use borg_rpc::auth::Key;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Hub {
    /// Info: (20261219 - Luphia) Keys issued so far; the last one is the valid one unless `revoked`.
    issued: Vec<String>,
    revoked: bool,
    names: Vec<String>,
    limits: Vec<Value>,
}

/// Info: (20261219 - Luphia) Serves `/v1/auth/nonce`, `/v1/auth/keys` and `/v1/key` for `address`. Returns the base URL.
fn stand_in(address: String, hub: Arc<Mutex<Hub>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = l.local_addr().unwrap().to_string();
    let base = format!("http://{host}/v1");
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            let mut r = BufReader::new(c.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut len = 0usize;
            let mut bearer = String::new();
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if lower.starts_with("authorization:") {
                    bearer = line["authorization:".len()..]
                        .trim()
                        .trim_start_matches("Bearer ")
                        .to_owned();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let message = format!(
                "{host} wants you to sign in with your Ethereum account:\n{address}\n\nSign in to AIHub\n\nNonce: 8f3a"
            );
            let mut h = hub.lock().unwrap();
            let (status, out) = if first.starts_with("GET /v1/auth/nonce?address=") {
                (200, json!({"data": {"message": message}}))
            } else if first.starts_with("POST /v1/auth/keys") {
                let req: Value = serde_json::from_slice(&body).unwrap();
                let signer = borg_locutus::proto::personal_recover(
                    req["message"].as_str().unwrap(),
                    req["signature"].as_str().unwrap(),
                )
                .unwrap_or_default();
                if req["message"] != message || signer != address.to_ascii_lowercase() {
                    (
                        401,
                        json!({"error": {"message": "bad signature", "code": "invalid_signature"}}),
                    )
                } else {
                    let key = format!("sk-aihub-test-{}", h.issued.len() + 1);
                    h.issued.push(key.clone());
                    h.revoked = false;
                    h.names
                        .push(req["name"].as_str().unwrap_or_default().to_owned());
                    h.limits.push(req["limit_usd"].clone());
                    (
                        201,
                        json!({"data": {"key": key, "id": "k1", "name": req["name"], "prefix": "sk-aihub-test", "account": address, "limit_usd": req["limit_usd"], "created_account": true}}),
                    )
                }
            } else if first.starts_with("GET /v1/key") {
                if !h.revoked && h.issued.last() == Some(&bearer) {
                    (
                        200,
                        json!({"data": {"name": "borg", "prefix": "sk-aihub-test", "account": address, "limit_usd": 5, "balance_usd": 95.0}}),
                    )
                } else {
                    (
                        401,
                        json!({"error": {"message": "invalid key", "code": "invalid_api_key"}}),
                    )
                }
            } else {
                (
                    404,
                    json!({"error": {"message": "not found", "code": "not_found"}}),
                )
            };
            drop(h);
            let out = out.to_string();
            let mut c = c;
            let _ = write!(c, "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{out}", out.len());
        }
    });
    base
}

#[test]
fn a_drone_opens_keeps_and_reopens_its_aihub_key() {
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("aihub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let path = dir.join("state").join("aihub.key");
    let key = Key::generate().unwrap();
    let hub = Arc::new(Mutex::new(Hub::default()));
    let base = stand_in(key.address(), hub.clone());

    // Info: (20261219 - Luphia) first start: signs in and keeps the key (0600)
    let (k1, new) = aihub::ensure_key(&base, &key, &path, Some(5)).unwrap();
    assert!(new);
    assert_eq!(k1, "sk-aihub-test-1");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), k1);
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    {
        let h = hub.lock().unwrap();
        let short: String = key
            .address()
            .trim_start_matches("0x")
            .chars()
            .take(8)
            .collect();
        assert_eq!(h.names, vec![format!("borg-{short}")]);
        assert_eq!(h.limits, vec![json!(5)]);
    }

    // Info: (20261219 - Luphia) next start: the key on disk still works, no new sign-in
    let (k2, new) = aihub::ensure_key(&base, &key, &path, Some(5)).unwrap();
    assert!(!new);
    assert_eq!(k2, k1);
    assert_eq!(hub.lock().unwrap().issued.len(), 1);

    // Info: (20261219 - Luphia) the key and its balance
    let info = aihub::Client::new(&base).key_info(&k1).unwrap();
    assert_eq!(info.account, key.address());
    assert_eq!(info.balance_usd, Some(95.0));
    assert_eq!(info.limit_usd, Some(5.0));

    // Info: (20261219 - Luphia) AIHub no longer accepts the key: a new one replaces it
    hub.lock().unwrap().revoked = true;
    let (k3, new) = aihub::ensure_key(&base, &key, &path, None).unwrap();
    assert!(new);
    assert_eq!(k3, "sk-aihub-test-2");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), k3);

    // Info: (20261219 - Luphia) a sign-in message for another address is not signed (the stand-in always answers for the first drone)
    let other = Key::generate().unwrap();
    let e = aihub::provision(&aihub::Client::new(&base), &other, None).unwrap_err();
    assert!(matches!(e, aihub::AihubError::Message(_)), "{e}");
}

#[test]
fn a_key_on_disk_is_used_when_aihub_cannot_be_reached() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("aihub-off-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("aihub.key");
    std::fs::write(&path, "sk-aihub-kept\n").unwrap();
    let key = Key::generate().unwrap();
    // Info: (20261219 - Luphia) nothing listens on this port
    let (k, new) = aihub::ensure_key("http://127.0.0.1:9/v1", &key, &path, None).unwrap();
    assert!(!new);
    assert_eq!(k, "sk-aihub-kept");
}

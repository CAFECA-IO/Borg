//! Info: (20261219 - Luphia)
//! AIHub (<https://aihub.caloud.tw/docs>; `docs/spec/aihub.md`): the drone opens its own API key.
//!
//! AIHub is an OpenAI-compatible gateway, so inference goes through `HttpLocutus` unchanged. This
//! module is the sign-in: the drone signs AIHub's EIP-4361 message with its account key
//! (`drone.key`, EIP-191 `personal_sign`), exchanges it for an API key and keeps the key in
//! `<state>/aihub.key` (0600). The key is a bearer secret, not a private key: it goes into the
//! pool's vault (never into a prompt) and never into the event log.
//!
//! Credits are a separate matter: AIHub credits an account by a BOLT deposit to its contract
//! (`deposit(account, …)`), which anyone can make for the drone's address (2026-12-15: the owner).

use borg_rpc::auth::Key;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;

/// Info: (20261219 - Luphia) What follows the domain on the first line of the sign-in message.
const SIGN_IN_LINE: &str = " wants you to sign in with your Ethereum account:";

#[derive(Debug, thiserror::Error)]
pub enum AihubError {
    /// Info: (20261219 - Luphia) AIHub answered with an error (`code` is its error code, e.g. `too_many_keys`).
    #[error("AIHub {status} {code}: {message}")]
    Api {
        status: u16,
        code: String,
        message: String,
    },
    #[error("AIHub: {0}")]
    Transport(String),
    /// Info: (20261219 - Luphia) The message to sign is not AIHub's sign-in for this drone: nothing was signed.
    #[error("AIHub sign-in message refused: {0}")]
    Message(String),
    #[error("{0}")]
    File(String),
}

/// Info: (20261219 - Luphia) A key AIHub just issued. `key` is shown this once.
#[derive(Clone, Debug, PartialEq)]
pub struct NewKey {
    pub key: String,
    pub prefix: String,
    pub account: String,
}

/// Info: (20261219 - Luphia) `GET /v1/key`.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyInfo {
    pub name: String,
    pub prefix: String,
    pub account: String,
    /// Info: (20261219 - Luphia) `None`: no cap.
    pub limit_usd: Option<f64>,
    pub balance_usd: Option<f64>,
}

pub struct Client {
    /// Info: (20261219 - Luphia) The OpenAI-compatible base, e.g. `https://aihub.caloud.tw/v1` (no trailing slash).
    base: String,
    agent: ureq::Agent,
}

/// Info: (20261219 - Luphia) `host[:port]` of a URL: the domain AIHub's sign-in message must name.
pub fn domain_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split('/').next().unwrap_or_default().to_owned()
}

/// Info: (20261219 - Luphia)
/// Accepts only AIHub's sign-in for this address: the first line names `domain`, the second line
/// is `address`. The drone signs nothing else with its account key here.
pub fn check_message(message: &str, domain: &str, address: &str) -> Result<(), AihubError> {
    let mut lines = message.lines();
    let first = lines.next().unwrap_or_default();
    if first != format!("{domain}{SIGN_IN_LINE}") {
        return Err(AihubError::Message(format!(
            "the first line is not a sign-in to {domain}"
        )));
    }
    let second = lines.next().unwrap_or_default().trim();
    if !second.eq_ignore_ascii_case(address) {
        return Err(AihubError::Message(format!(
            "it is for {second}, not for {address}"
        )));
    }
    Ok(())
}

/// Info: (20261219 - Luphia) EIP-191 signature of `message` by the drone's account key (`0x` r ‖ s ‖ v, v = 27/28).
pub fn sign(key: &Key, message: &str) -> Result<String, AihubError> {
    let sk = k256::ecdsa::SigningKey::from_slice(&key.secret_bytes())
        .map_err(|e| AihubError::Transport(e.to_string()))?;
    Ok(borg_locutus::proto::personal_sign(&sk, message))
}

fn text_of(v: &Value, name: &str) -> String {
    v[name].as_str().unwrap_or_default().to_owned()
}

impl Client {
    pub fn new(base_url: &str) -> Client {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .http_status_as_error(false)
            .build()
            .into();
        Client {
            base: base_url.trim_end_matches('/').to_owned(),
            agent,
        }
    }

    pub fn domain(&self) -> String {
        domain_of(&self.base)
    }

    /// Info: (20261219 - Luphia) The JSON body of a 2xx answer; otherwise AIHub's error.
    fn answer(status: u16, text: &str) -> Result<Value, AihubError> {
        let v: Value = serde_json::from_str(text).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(v);
        }
        let e = &v["error"];
        Err(AihubError::Api {
            status,
            code: e["code"]
                .as_str()
                .or_else(|| e["type"].as_str())
                .unwrap_or_default()
                .to_owned(),
            message: e["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| text.chars().take(200).collect()),
        })
    }

    fn get(&self, path: &str, bearer: Option<&str>) -> Result<Value, AihubError> {
        let url = format!("{}{path}", self.base);
        let mut r = self.agent.get(&url);
        if let Some(k) = bearer {
            r = r.header("Authorization", &format!("Bearer {k}"));
        }
        let mut resp = r
            .call()
            .map_err(|e| AihubError::Transport(format!("{url}: {e}")))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| AihubError::Transport(e.to_string()))?;
        Self::answer(status, &text)
    }

    /// Info: (20261219 - Luphia) `GET /auth/nonce`: the message to sign (valid for five minutes, usable once).
    pub fn nonce_message(&self, address: &str) -> Result<String, AihubError> {
        let v = self.get(&format!("/auth/nonce?address={address}"), None)?;
        v["data"]["message"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| AihubError::Transport("no message in the nonce answer".into()))
    }

    /// Info: (20261219 - Luphia) `POST /auth/keys`: exchanges a signed message for a key.
    pub fn create_key(
        &self,
        message: &str,
        signature: &str,
        name: &str,
        limit_usd: Option<u32>,
    ) -> Result<NewKey, AihubError> {
        let url = format!("{}/auth/keys", self.base);
        let mut body = json!({"message": message, "signature": signature, "name": name});
        if let Some(l) = limit_usd {
            body["limit_usd"] = json!(l);
        }
        let mut resp = self
            .agent
            .post(&url)
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(|e| AihubError::Transport(format!("{url}: {e}")))?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| AihubError::Transport(e.to_string()))?;
        let v = Self::answer(status, &text)?;
        let d = &v["data"];
        let key = text_of(d, "key");
        if key.is_empty() {
            return Err(AihubError::Transport("no key in the answer".into()));
        }
        Ok(NewKey {
            key,
            prefix: text_of(d, "prefix"),
            account: text_of(d, "account"),
        })
    }

    /// Info: (20261219 - Luphia) `GET /key`: the key's account, cap and balance. A 401 means the key no longer works.
    pub fn key_info(&self, key: &str) -> Result<KeyInfo, AihubError> {
        let v = self.get("/key", Some(key))?;
        // Info: (20261219 - Luphia) AIHub wraps answers in `data`; accept the bare object too.
        let d = if v["data"].is_object() {
            &v["data"]
        } else {
            &v
        };
        Ok(KeyInfo {
            name: text_of(d, "name"),
            prefix: text_of(d, "prefix"),
            account: text_of(d, "account"),
            limit_usd: d["limit_usd"].as_f64(),
            balance_usd: d["balance_usd"].as_f64(),
        })
    }
}

/// Info: (20261219 - Luphia) Signs in as the drone and gets a new key named `borg-<first 8 hex digits of its address>`.
pub fn provision(client: &Client, key: &Key, limit_usd: Option<u32>) -> Result<NewKey, AihubError> {
    let address = key.address();
    let message = client.nonce_message(&address)?;
    check_message(&message, &client.domain(), &address)?;
    let signature = sign(key, &message)?;
    let short: String = address.trim_start_matches("0x").chars().take(8).collect();
    client.create_key(&message, &signature, &format!("borg-{short}"), limit_usd)
}

fn save(path: &Path, key: &str) -> Result<(), AihubError> {
    let _ = std::fs::remove_file(path);
    borg_keystore::write_new_private(path, key.as_bytes()).map_err(AihubError::File)
}

/// Info: (20261219 - Luphia)
/// The drone's AIHub key: the one in `path` while AIHub still accepts it, otherwise a new one
/// (kept in `path`, 0600). When AIHub cannot be reached, a key already on disk is used as it is.
/// Returns the key and whether it was just issued.
pub fn ensure_key(
    base_url: &str,
    key: &Key,
    path: &Path,
    limit_usd: Option<u32>,
) -> Result<(String, bool), AihubError> {
    let client = Client::new(base_url);
    if let Ok(text) = std::fs::read_to_string(path) {
        let have = text.trim().to_owned();
        if !have.is_empty() {
            match client.key_info(&have) {
                Err(AihubError::Api { status: 401, .. }) => {}
                _ => return Ok((have, false)),
            }
        }
    }
    let new = provision(&client, key, limit_usd)?;
    save(path, &new.key)?;
    Ok((new.key, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDR: &str = "0x00000000000000000000000000000000000000a1";

    fn message(domain: &str, addr: &str) -> String {
        format!("{domain}{SIGN_IN_LINE}\n{addr}\n\nSign in to AIHub\n\nNonce: 8f3a")
    }

    #[test]
    fn only_a_sign_in_to_this_host_for_this_address_is_signed() {
        let d = "aihub.caloud.tw";
        assert!(check_message(&message(d, ADDR), d, ADDR).is_ok());
        // Info: (20261219 - Luphia) the checksummed form of the address is the same address
        assert!(check_message(
            &message(d, &ADDR.to_uppercase().replace("0X", "0x")),
            d,
            ADDR
        )
        .is_ok());
        assert!(matches!(
            check_message(&message("evil.example", ADDR), d, ADDR),
            Err(AihubError::Message(_))
        ));
        assert!(matches!(
            check_message(
                &message(d, "0x00000000000000000000000000000000000000b2"),
                d,
                ADDR
            ),
            Err(AihubError::Message(_))
        ));
        assert!(matches!(
            check_message("transfer 100 BOLT to 0xabc", d, ADDR),
            Err(AihubError::Message(_))
        ));
    }

    #[test]
    fn the_domain_is_the_host_and_port_of_the_base_url() {
        assert_eq!(domain_of("https://aihub.caloud.tw/v1"), "aihub.caloud.tw");
        assert_eq!(domain_of("http://127.0.0.1:8123/v1/"), "127.0.0.1:8123");
    }

    #[test]
    fn the_signature_recovers_to_the_drone_address() {
        let key = Key::generate().unwrap();
        let m = message("aihub.caloud.tw", &key.address());
        let sig = sign(&key, &m).unwrap();
        assert_eq!(
            borg_locutus::proto::personal_recover(&m, &sig).unwrap(),
            key.address().to_ascii_lowercase()
        );
    }

    #[test]
    fn errors_carry_aihubs_code() {
        let e = Client::answer(
            409,
            r#"{"error":{"message":"20 active keys","code":"too_many_keys"}}"#,
        )
        .unwrap_err();
        assert!(
            matches!(e, AihubError::Api { status: 409, ref code, .. } if code == "too_many_keys")
        );
        assert!(Client::answer(201, r#"{"data":{"key":"sk-aihub-x"}}"#).is_ok());
    }
}

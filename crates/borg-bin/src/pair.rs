//! Info: (20261219 - Luphia)
//! Pairing a new drone with its owner (`docs/spec/pairing.md`, `docs/PAIRING-PLAN.md`).
//!
//! The issuer (CAFECA) relays the pairing: the drone asks it with its own signature (the same
//! `cafeca-drone-v1` requests as the inbox), the owner approves in the issuer's app with a Passkey,
//! and the issuer signs the owner credential. Two ways to start:
//!
//! - **owner address**: `cafeca_pair_open {owner}`; the issuer notifies that owner;
//! - **QR code**: `cafeca_pair_open {code_hash}`; the console shows a QR code of
//!   `<page>#p=<pair>&c=<code>`, the owner scans it and the page hands the code to the issuer.
//!
//! The drone does not take the issuer's word: the credential must be signed for this chain, this
//! drone and (owner address) the owner it asked, by an issuer the chain lists. The pairing is kept in
//! `<root>/state/pair.json`, so a restart resumes it instead of asking the owner again.

use crate::cafeca::{CafecaError, Client, ERR_QUOTA};
use borg_chain::eth::{self, Addr};
use borg_kernel::daemon::now_s;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Info: (20261219 - Luphia) Where pairing goes when nothing else is configured.
pub const DEFAULT_URL: &str = "https://cafeca.io/api/borg/drone";
/// Info: (20261219 - Luphia) The owner address is not an owner at this issuer.
pub const ERR_NOT_OWNER: i64 = -32010;
/// Info: (20261219 - Luphia) The pairing expired or was cancelled.
pub const ERR_EXPIRED: i64 = -32011;
/// Info: (20261219 - Luphia) The issuer serves another chain.
pub const ERR_CHAIN: i64 = -32012;
/// Info: (20261219 - Luphia) Longest label the issuer takes (characters).
pub const MAX_LABEL: usize = 64;

/// Info: (20261219 - Luphia) How the pairing starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Info: (20261219 - Luphia) The owner's address (lowercase hex with 0x).
    Owner(String),
    Qr,
}

/// Info: (20261219 - Luphia) The open pairing, kept across restarts (the code is a secret: the file is 0600).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PairState {
    pub pair: String,
    /// Info: (20261219 - Luphia) The owner asked (owner-address pairing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Info: (20261219 - Luphia) The one-time code (QR pairing; base32).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// Info: (20261219 - Luphia) The issuer's pairing page (QR pairing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    pub expires_at: u64,
    pub chain_id: u64,
    pub url: String,
}

impl PairState {
    pub fn path(root: &Path) -> PathBuf {
        root.join("state").join("pair.json")
    }

    fn load(path: &Path) -> Option<PairState> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        o.open(path)
            .and_then(|mut f| f.write_all(&text))
            .map_err(|e| format!("{}: {e}", path.display()))
    }

    fn mode(&self) -> Mode {
        match &self.owner {
            Some(o) => Mode::Owner(o.clone()),
            None => Mode::Qr,
        }
    }

    /// Info: (20261219 - Luphia) The link in the QR code: the code stays after `#`, so it never reaches the issuer's logs.
    pub fn link(&self) -> Option<String> {
        Some(format!(
            "{}#p={}&c={}",
            self.page.as_deref()?,
            self.pair,
            self.code.as_deref()?
        ))
    }
}

/// Info: (20261219 - Luphia) What the owner approved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approved {
    pub owner: String,
    pub nullifier: String,
    pub credential: String,
    /// Info: (20261219 - Luphia) The pairing started with a QR code (the owner was not named by the drone).
    pub by_qr: bool,
}

/// Info: (20261219 - Luphia) `cafeca_pair_wait`'s answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Pending,
    Approved {
        owner: String,
        nullifier: String,
        credential: String,
        chain_id: Option<u64>,
    },
    Declined,
    Expired,
}

/// Info: (20261219 - Luphia) The chain's view the drone checks the credential against.
pub trait Issuers {
    fn chain_id(&self) -> u64;
    fn is_issuer(&self, a: &Addr) -> Result<bool, String>;
    /// Info: (20261219 - Luphia) The chain's height (version-2 credentials expire after a block); 0 when unknown.
    fn head(&self) -> u64 {
        0
    }
}

impl Issuers for borg_chain::RpcChain {
    fn chain_id(&self) -> u64 {
        borg_chain::RpcChain::chain_id(self)
    }
    fn is_issuer(&self, a: &Addr) -> Result<bool, String> {
        borg_chain::RpcChain::is_issuer(self, a).map_err(|e| e.to_string())
    }
    fn head(&self) -> u64 {
        borg_chain::Chain::height(self)
    }
}

/// Info: (20261219 - Luphia) The person at the console (a trait, so tests answer for them).
pub trait Console {
    fn say(&mut self, text: &str);
    /// Info: (20261219 - Luphia) `None` when nobody can answer (no terminal) and `force` is off.
    fn ask(&mut self, question: &str, force: bool) -> Option<String>;
}

/// Info: (20261219 - Luphia) The real console: stdout, and stdin when it is a terminal.
pub struct Tty;

impl Console for Tty {
    fn say(&mut self, text: &str) {
        println!("{text}");
    }
    fn ask(&mut self, question: &str, force: bool) -> Option<String> {
        if !force && !std::io::stdin().is_terminal() {
            return None;
        }
        print!("{question}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(0) | Err(_) => None,
            Ok(_) => Some(line.trim().to_owned()),
        }
    }
}

pub struct Options {
    pub root: PathBuf,
    /// Info: (20261219 - Luphia) The issuer's endpoint.
    pub url: String,
    pub drone: Addr,
    /// Info: (20261219 - Luphia) `None`: ask at the console (Enter for a QR code), or resume the saved pairing.
    pub mode: Option<Mode>,
    pub label: String,
    /// Info: (20261219 - Luphia) Draw the QR code (otherwise only the link).
    pub qr: bool,
    /// Info: (20261219 - Luphia) Ask before joining an owner who came through a QR code even without a terminal.
    pub confirm: bool,
    /// Info: (20261219 - Luphia) Long-poll wait (seconds, ≤ 25).
    pub wait_s: u64,
    /// Info: (20261219 - Luphia) First retry delay after a transport error (doubles up to 5 minutes).
    pub retry: Duration,
}

impl Options {
    pub fn new(root: &Path, url: &str, drone: Addr) -> Options {
        Options {
            root: root.to_owned(),
            url: url.to_owned(),
            drone,
            mode: None,
            label: default_label(),
            qr: true,
            confirm: false,
            wait_s: crate::cafeca::WAIT_S,
            retry: Duration::from_secs(5),
        }
    }
}

/// Info: (20261219 - Luphia) The machine's name, as the label the owner sees (the issuer marks it as given by the drone).
pub fn default_label() -> String {
    let h = std::env::var("PAIR_LABEL")
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    let l = clean_label(&h);
    if l.is_empty() {
        "drone".into()
    } else {
        l
    }
}

/// Info: (20261219 - Luphia) No control characters, at most `MAX_LABEL` characters.
pub fn clean_label(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_LABEL)
        .collect()
}

/// Info: (20261219 - Luphia) RFC 4648 base32, lowercase, without padding.
pub fn base32(b: &[u8]) -> String {
    const A: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let mut out = String::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for &x in b {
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

/// Info: (20261219 - Luphia) `keccak256(code)` as the issuer stores it.
pub fn code_hash(code: &[u8]) -> String {
    format!("0x{}", hex::encode(eth::keccak(code)))
}

fn new_code() -> Result<[u8; 16], String> {
    let mut b = [0u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut b))
        .map_err(|e| format!("random code: {e}"))?;
    Ok(b)
}

/// Info: (20261219 - Luphia) The QR code as text (two rows per line, quiet zone included).
pub fn qr_text(link: &str) -> Result<String, String> {
    let q = qrcode::QrCode::new(link.as_bytes()).map_err(|e| e.to_string())?;
    Ok(q.render::<qrcode::render::unicode::Dense1x2>()
        .dark_color(qrcode::render::unicode::Dense1x2::Light)
        .light_color(qrcode::render::unicode::Dense1x2::Dark)
        .build())
}

/// Info: (20261219 - Luphia) `0x58f1…95af`
pub fn short(addr: &str) -> String {
    let a = addr.trim();
    if a.len() < 12 {
        return a.to_owned();
    }
    format!("{}…{}", &a[..6], &a[a.len() - 4..])
}

fn when(t: u64) -> String {
    let left = t.saturating_sub(now_s());
    if left >= 2 * 86_400 {
        format!("{} 天", left / 86_400)
    } else if left >= 3_600 {
        format!("{} 小時", left / 3_600)
    } else {
        format!("{} 分鐘", left.div_ceil(60).max(1))
    }
}

pub fn open(
    c: &Client,
    mode: &Mode,
    label: &str,
    chain_id: u64,
    url: &str,
) -> Result<PairState, CafecaError> {
    let mut p = json!({ "label": clean_label(label), "chain_id": chain_id });
    let code = match mode {
        Mode::Owner(o) => {
            p["owner"] = json!(o);
            None
        }
        Mode::Qr => {
            let code = new_code().map_err(CafecaError::Transport)?;
            p["code_hash"] = json!(code_hash(&code));
            Some(base32(&code))
        }
    };
    let r = c.call("cafeca_pair_open", p)?;
    let pair = r["pair"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(|| CafecaError::Transport(format!("cafeca_pair_open: no pair in {r}")))?;
    let page = r["url"].as_str().map(str::to_owned);
    if code.is_some() && page.as_deref().is_none_or(|u| !u.starts_with("https://")) {
        // Info: (20261219 - Luphia) 只接受 HTTPS 的配對頁（測試用的本機位址除外）
        if !page
            .as_deref()
            .is_some_and(|u| u.starts_with("http://127.0.0.1"))
        {
            return Err(CafecaError::Transport(format!(
                "cafeca_pair_open: the pairing page must be https: {r}"
            )));
        }
    }
    Ok(PairState {
        pair: pair.to_owned(),
        owner: match mode {
            Mode::Owner(o) => Some(o.clone()),
            Mode::Qr => None,
        },
        code,
        page,
        expires_at: r["expires_at"].as_u64().unwrap_or(now_s() + 600),
        chain_id,
        url: url.to_owned(),
    })
}

pub fn wait(c: &Client, pair: &str, wait_s: u64) -> Result<Status, CafecaError> {
    let r = c.call(
        "cafeca_pair_wait",
        json!({ "pair": pair, "wait": wait_s.min(crate::cafeca::WAIT_S) }),
    )?;
    let s = |k: &str| r[k].as_str().unwrap_or_default().to_owned();
    Ok(match r["status"].as_str() {
        Some("approved") => Status::Approved {
            owner: s("owner"),
            nullifier: s("nullifier"),
            credential: s("credential"),
            chain_id: r["chain_id"].as_u64(),
        },
        Some("declined") => Status::Declined,
        Some("expired") => Status::Expired,
        _ => Status::Pending,
    })
}

pub fn cancel(c: &Client, pair: &str) -> Result<(), CafecaError> {
    c.call("cafeca_pair_cancel", json!({ "pair": pair }))
        .map(|_| ())
}

fn h32(s: &str, what: &str) -> Result<[u8; 32], String> {
    hex::decode(s.trim().trim_start_matches("0x"))
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("{what}: not 32 bytes of hex"))
}

/// Info: (20261219 - Luphia) Checks an approval before the drone registers with it; returns the owner's address.
pub fn verify(
    drone: &Addr,
    asked: Option<&str>,
    owner: &str,
    nullifier: &str,
    credential: &str,
    chain_id: Option<u64>,
    issuers: &dyn Issuers,
) -> Result<Addr, String> {
    let chain = issuers.chain_id();
    if chain_id.is_some_and(|c| c != chain) {
        return Err(format!(
            "the approval is for chain {}, this drone is on chain {chain}",
            chain_id.unwrap_or_default()
        ));
    }
    let o = eth::parse_addr(owner.trim())?;
    if o == [0u8; 20] {
        return Err("the approval names no owner".into());
    }
    if let Some(a) = asked {
        if eth::parse_addr(a)? != o {
            return Err(format!(
                "the approval names owner {owner}, but this drone asked {a}"
            ));
        }
    }
    let n = h32(nullifier, "nullifier")?;
    let sig = hex::decode(credential.trim().trim_start_matches("0x"))
        .map_err(|e| format!("credential: {e}"))?;
    if let Some(exp) = borg_chain::rpc::credential_expiry(&sig) {
        if issuers.head() > exp {
            return Err(format!("the credential expired at block {exp}"));
        }
    }
    let signer = borg_chain::rpc::credential_signer(chain, drone, &o, &n, &sig)?;
    if !issuers.is_issuer(&signer)? {
        return Err(format!(
            "the credential is signed by {}, which is not an issuer on this chain",
            eth::addr_hex(&signer)
        ));
    }
    Ok(o)
}

fn show(st: &PairState, o: &Options, con: &mut dyn Console) {
    let me = eth::addr_hex(&o.drone);
    match (&st.owner, st.link()) {
        (Some(owner), _) => con.say(&format!(
            "drone {}（{}）已請主人 {} 同意加入，{}內有效；主人會在 CAFECA 的通知看到這個請求。",
            short(&me),
            o.label,
            short(owner),
            when(st.expires_at)
        )),
        (None, Some(link)) => {
            if o.qr {
                match qr_text(&link) {
                    Ok(q) => con.say(&q),
                    Err(e) => con.say(&format!("（QR code：{e}）")),
                }
            }
            con.say("用手機掃描，把這隻 drone 加入你的帳號");
            con.say(&format!("或開啟 {link}"));
            con.say(&format!(
                "drone {me}（{}），{}內有效",
                o.label,
                when(st.expires_at)
            ));
        }
        (None, None) => {}
    }
}

/// Info: (20261219 - Luphia) Asks the console for an owner address; `None` for a QR code.
fn ask_mode(con: &mut dyn Console) -> Mode {
    for _ in 0..3 {
        match con.ask("主人地址（直接 Enter 顯示 QR code）：", false) {
            None => return Mode::Qr,
            Some(a) if a.is_empty() => return Mode::Qr,
            Some(a) => match eth::parse_addr(&a) {
                Ok(x) => return Mode::Owner(eth::addr_hex(&x)),
                Err(e) => con.say(&format!("{e}（主人合約地址，0x 開頭的 40 個十六進位字元）")),
            },
        }
    }
    Mode::Qr
}

/// Info: (20261219 - Luphia) Runs the pairing to an approval this drone accepts.
pub fn run(
    o: &Options,
    c: &Client,
    issuers: &dyn Issuers,
    con: &mut dyn Console,
) -> Result<Approved, String> {
    let path = PairState::path(&o.root);
    let chain = issuers.chain_id();
    let saved = PairState::load(&path).filter(|s| {
        s.expires_at > now_s()
            && s.chain_id == chain
            && s.url == o.url
            && o.mode.as_ref().is_none_or(|m| *m == s.mode())
    });
    let mut mode = match (&o.mode, &saved) {
        (Some(m), _) => m.clone(),
        (None, Some(s)) => s.mode(),
        (None, None) => ask_mode(con),
    };
    if let Mode::Owner(a) = &mode {
        mode = Mode::Owner(eth::addr_hex(&eth::parse_addr(a)?));
    }
    let mut state = saved;
    let mut backoff = o.retry;
    let pause = |d: &mut Duration| {
        std::thread::sleep(*d);
        *d = (*d * 2).min(Duration::from_secs(300));
    };
    loop {
        let st = match state.take() {
            Some(s) => s,
            None => match open(c, &mode, &o.label, chain, &o.url) {
                Ok(s) => {
                    s.save(&path)?;
                    s
                }
                Err(CafecaError::Rpc { code, message }) if code == ERR_NOT_OWNER => {
                    return Err(format!(
                        "{} is not an owner at {} ({message}): pair with a QR code (droned pair without --owner), \
                         or get a credential from an issuer (droned init --credential)",
                        match &mode {
                            Mode::Owner(a) => a.as_str(),
                            Mode::Qr => "the owner",
                        },
                        o.url
                    ))
                }
                Err(CafecaError::Rpc { code, message }) if code == ERR_CHAIN => {
                    return Err(format!(
                        "{} pairs drones of another chain ({message}); this drone is on chain {chain}",
                        o.url
                    ))
                }
                Err(e) => {
                    let quota = matches!(&e, CafecaError::Rpc { code, .. } if *code == ERR_QUOTA);
                    con.say(&format!("配對暫時無法開始：{e}；稍後重試"));
                    if quota {
                        backoff = backoff.max(Duration::from_secs(60));
                    }
                    pause(&mut backoff);
                    continue;
                }
            },
        };
        show(&st, o, con);
        loop {
            if now_s() > st.expires_at + 60 {
                con.say("配對已過期，重新開始");
                let _ = std::fs::remove_file(&path);
                break;
            }
            match wait(c, &st.pair, o.wait_s) {
                Ok(Status::Pending) => backoff = o.retry,
                Ok(Status::Approved {
                    owner,
                    nullifier,
                    credential,
                    chain_id,
                }) => {
                    let asked = st.owner.as_deref();
                    let owner_addr = verify(
                        &o.drone,
                        asked,
                        &owner,
                        &nullifier,
                        &credential,
                        chain_id,
                        issuers,
                    )
                    .map_err(|e| format!("the approval from {} was not accepted: {e}", o.url))?;
                    let owner = eth::addr_hex(&owner_addr);
                    if asked.is_none() {
                        let q = format!("主人 {} 已同意，加入？[Y/n] ", short(&owner));
                        if let Some(a) = con.ask(&q, o.confirm) {
                            if a.to_lowercase().starts_with('n') {
                                let _ = cancel(c, &st.pair);
                                let _ = std::fs::remove_file(&path);
                                return Err("refused at the console".into());
                            }
                        } else if o.confirm {
                            return Err("--confirm: nobody answered at the console".into());
                        }
                    }
                    let _ = std::fs::remove_file(&path);
                    return Ok(Approved {
                        owner,
                        nullifier,
                        credential,
                        by_qr: asked.is_none(),
                    });
                }
                Ok(Status::Declined) => {
                    let _ = std::fs::remove_file(&path);
                    if let Some(owner) = &st.owner {
                        return Err(format!("owner {owner} declined"));
                    }
                    con.say("主人拒絕了，重新產生 QR code");
                    break;
                }
                Ok(Status::Expired) => {
                    con.say("配對已過期，重新開始");
                    let _ = std::fs::remove_file(&path);
                    break;
                }
                Err(CafecaError::Rpc { code, .. }) if code == ERR_EXPIRED => {
                    con.say("配對已過期，重新開始");
                    let _ = std::fs::remove_file(&path);
                    break;
                }
                Err(e) => {
                    con.say(&format!("等待主人時連線失敗：{e}；稍後重試"));
                    pause(&mut backoff);
                }
            }
        }
    }
}

/// Info: (20261219 - Luphia) The notice printed once the drone has joined (loud when the owner came through a QR code).
pub fn joined_notice(a: &Approved) -> String {
    if a.by_qr {
        format!(
            "==== 已加入主人 {}（以 QR 配對）。如果不是你，請到主人的 CAFECA 停止對話，或請平台改派 ====",
            a.owner
        )
    } else {
        format!("已加入主人 {}", a.owner)
    }
}

/// Info: (20261219 - Luphia) The first message to the owner (best effort).
pub fn greet(c: &Client, label: &str) -> Result<(), CafecaError> {
    c.reply(&format!("已加入：{label}"), false, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_matches_rfc4648() {
        assert_eq!(base32(b""), "");
        assert_eq!(base32(b"f"), "my");
        assert_eq!(base32(b"fo"), "mzxq");
        assert_eq!(base32(b"foobar"), "mzxw6ytboi");
        assert_eq!(base32(&[0u8; 16]).len(), 26);
    }

    #[test]
    fn labels_are_short_plain_text() {
        assert_eq!(clean_label("  living\nroom\t pc \u{7}"), "living room pc");
        assert_eq!(clean_label(&"長".repeat(100)).chars().count(), MAX_LABEL);
    }

    #[test]
    fn the_qr_code_draws() {
        let q = qr_text("https://cafeca.io/borg/pair#p=abc&c=mzxw6ytboi").unwrap();
        assert!(q.lines().count() > 10);
        assert!(q.contains('█') || q.contains('▀') || q.contains('▄'));
    }

    #[test]
    fn short_addresses() {
        assert_eq!(
            short("0x58f1f31b2aced3c6934fafcb68980cf7563895af"),
            "0x58f1…95af"
        );
    }
}

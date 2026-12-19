//! Info: (20261219 - Luphia)
//! `borg_*` JSON-RPC（PLAN §11）。
//!
//! - 傳輸：本機 Unix socket（權限 0600），一行一個 JSON-RPC 2.0 請求、一行一個回應；只接受與 `droned`
//!   同一個使用者（或 root）的連線（`SO_PEERCRED`）。鏈節點的 JSON-RPC 轉接與 libp2p 的 `/borg/rpc/1.0`
//!   使用同一組方法，在鏈節點與 libp2p 接上後加入。
//! - 每個請求都要有簽章（[`auth`]）；依呼叫者地址判斷角色，角色不符回 -32002。
//!
//! 錯誤碼見 `docs/spec/rpc.md`。

pub mod auth;
pub mod p2p;

use auth::{Auth, AuthError, ContractSignatures, Key, NonceGuard};
use borg_kernel::daemon::{now_s, read_events, Handle};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const ERR_PARSE: i64 = -32700;
pub const ERR_METHOD: i64 = -32601;
pub const ERR_PARAMS: i64 = -32602;
pub const ERR_AUTH: i64 = -32001;
pub const ERR_ROLE: i64 = -32002;
pub const ERR_DIRECTIVE: i64 = -32003;
pub const ERR_NOT_FOUND: i64 = -32004;
pub const ERR_FUNDS: i64 = -32005;
pub const ERR_INTERNAL: i64 = -32000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Platform,
    Owner,
    Employer,
    Host,
    User,
}

/// Info: (20261219 - Luphia) 角色對照：平台地址（編譯進 Kernel 的平台公鑰；開發時由設定提供）、帳戶登錄上的主人、有效雇用的雇主、宿主。
#[derive(Clone, Debug, Default)]
pub struct Roles {
    pub platform: Vec<String>,
    pub owner: Option<String>,
    pub employers: Vec<String>,
    pub host: Option<String>,
}

impl Roles {
    pub fn of(&self, addr: &str) -> Role {
        let eq = |a: &String| a.eq_ignore_ascii_case(addr);
        if self.platform.iter().any(eq) {
            Role::Platform
        } else if self.owner.as_ref().is_some_and(eq) {
            Role::Owner
        } else if self.employers.iter().any(eq) {
            Role::Employer
        } else if self.host.as_ref().is_some_and(eq) {
            Role::Host
        } else {
            Role::User
        }
    }
}

#[derive(Debug, Deserialize)]
struct Request {
    #[serde(default)]
    id: Value,
    method: String,
    #[serde(default)]
    params: Value,
    auth: Option<Auth>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize)]
#[error("{code}: {message}")]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

fn err(code: i64, m: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: m.into(),
    }
}

pub struct Server {
    handle: Arc<Handle>,
    roles: RwLock<Roles>,
    nonces: Mutex<NonceGuard>,
    /// Info: (20261219 - Luphia) ERC-1271 查詢（droned 有鏈時設定）：主人等角色是合約帳戶時以合約驗簽。
    contracts: RwLock<Option<Arc<dyn ContractSignatures>>>,
}

fn allow(role: Role, ok: &[Role]) -> Result<(), RpcError> {
    if ok.contains(&role) {
        Ok(())
    } else {
        Err(err(
            ERR_ROLE,
            format!("role {role:?} may not call this method"),
        ))
    }
}

fn s<'a>(p: &'a Value, k: &str) -> Result<&'a str, RpcError> {
    p[k].as_str()
        .ok_or_else(|| err(ERR_PARAMS, format!("missing string parameter '{k}'")))
}

impl Server {
    pub fn new(handle: Arc<Handle>, roles: Roles) -> Server {
        Server {
            handle,
            roles: RwLock::new(roles),
            nonces: Mutex::new(NonceGuard::default()),
            contracts: RwLock::new(None),
        }
    }

    /// Info: (20261219 - Luphia) 讓合約帳戶（ERC-1271）的角色持有者也能簽章呼叫。
    pub fn set_contract_signatures(&self, c: Arc<dyn ContractSignatures>) {
        if let Ok(mut g) = self.contracts.write() {
            *g = Some(c);
        }
    }

    pub fn set_roles(&self, r: Roles) {
        if let Ok(mut g) = self.roles.write() {
            *g = r;
        }
    }

    /// Info: (20261219 - Luphia) 處理一行請求，回傳一行回應。
    pub fn handle_line(&self, line: &str) -> String {
        let req: Request = match serde_json::from_str(line) {
            Ok(r) => r,
            Err(e) => return respond(Value::Null, Err(err(ERR_PARSE, e.to_string()))),
        };
        let id = req.id.clone();
        respond(id, self.dispatch(req))
    }

    fn dispatch(&self, req: Request) -> Result<Value, RpcError> {
        self.dispatch_only(req, None)
    }

    /// Info: (20261219 - Luphia) 驗證簽章與 nonce；`only` 有值時，呼叫者的角色必須在其中（對外的 HTTP 入口只收主人）。
    fn dispatch_only(&self, req: Request, only: Option<&[Role]>) -> Result<Value, RpcError> {
        let auth = req
            .auth
            .as_ref()
            .ok_or_else(|| err(ERR_AUTH, "unsigned request"))?;
        let contracts = self.contracts.read().ok().and_then(|g| g.clone());
        let addr = auth::verify_with(&req.method, &req.params, auth, contracts.as_deref(), |a| {
            self.role_of(a) != Role::User
        })
        .map_err(|e| err(ERR_AUTH, e.to_string()))?;
        self.nonces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .check(auth, now_s())
            .map_err(|e: AuthError| err(ERR_AUTH, e.to_string()))?;
        if let Some(ok) = only {
            allow(self.role_of(&addr), ok)?;
        }
        self.dispatch_as(&addr, &req.method, &req.params)
    }

    /// Info: (20261219 - Luphia) 處理一個 HTTP 入口的請求（本文是一個簽章的 JSON-RPC 請求），只接受 `only` 裡的角色。
    pub fn handle_http(&self, body: &str, only: &[Role]) -> String {
        let req: Request = match serde_json::from_str(body) {
            Ok(r) => r,
            Err(e) => return respond(Value::Null, Err(err(ERR_PARSE, e.to_string()))),
        };
        let id = req.id.clone();
        respond(id, self.dispatch_only(req, Some(only)))
    }

    /// Info: (20261219 - Luphia)
    /// 對外的 HTTP 入口（PLAN §11；2026-12-08 主人決定）：`POST /` 的本文是一個簽章的 JSON-RPC 請求，
    /// 回應是 JSON-RPC 回應。簽章與 nonce 的檢查和 Unix socket 相同，另外只接受 `only` 裡的角色
    /// （預設只有主人），其他人連任務是否存在都看不到。給 drone 跑在容器或雲端、主人的服務要從外面交辦
    /// 任務的情況；前面要有 TLS（例如平台的反向代理）。
    pub fn serve_http(
        self: Arc<Self>,
        addr: &str,
        only: Vec<Role>,
    ) -> io::Result<(std::net::SocketAddr, JoinHandle<()>)> {
        let l = std::net::TcpListener::bind(addr)?;
        let local = l.local_addr()?;
        let busy = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let only = Arc::new(only);
        let join = thread::spawn(move || {
            for c in l.incoming().flatten() {
                // Info: (20261219 - Luphia) 同時最多 32 個連線，超過直接關掉
                if busy.load(std::sync::atomic::Ordering::SeqCst) >= HTTP_MAX_CONNS {
                    continue;
                }
                busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let (me, only, busy) = (self.clone(), only.clone(), busy.clone());
                thread::spawn(move || {
                    let _ = me.http_conn(c, &only);
                    busy.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                });
            }
        });
        Ok((local, join))
    }

    fn http_conn(&self, mut c: std::net::TcpStream, only: &[Role]) -> io::Result<()> {
        c.set_read_timeout(Some(Duration::from_secs(30)))?;
        c.set_write_timeout(Some(Duration::from_secs(30)))?;
        let mut r = BufReader::new(c.try_clone()?);
        let mut first = String::new();
        r.read_line(&mut first)?;
        let mut parts = first.split_whitespace();
        let (method, path) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let mut len = 0usize;
        let mut head = first.len();
        loop {
            let mut line = String::new();
            if r.read_line(&mut line)? == 0 {
                break;
            }
            head += line.len();
            if head > HTTP_MAX_HEAD {
                return http_reply(&mut c, 431, "{\"error\":\"headers too large\"}");
            }
            let t = line.trim_end();
            if t.is_empty() {
                break;
            }
            if let Some((k, v)) = t.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    len = v.trim().parse().unwrap_or(usize::MAX);
                }
            }
        }
        if path != "/" && !path.starts_with("/?") {
            return http_reply(&mut c, 404, "{\"error\":\"not found\"}");
        }
        match method {
            "GET" => http_reply(
                &mut c,
                200,
                &json!({"rpc": "POST a signed JSON-RPC request (docs/spec/rpc.md)", "roles": only})
                    .to_string(),
            ),
            "POST" => {
                if len == 0 || len > HTTP_MAX_BODY {
                    return http_reply(&mut c, 413, "{\"error\":\"body missing or too large\"}");
                }
                let mut body = vec![0u8; len];
                std::io::Read::read_exact(&mut r, &mut body)?;
                let body = String::from_utf8_lossy(&body);
                let resp = self.handle_http(&body, only);
                http_reply(&mut c, 200, &resp)
            }
            _ => http_reply(&mut c, 405, "{\"error\":\"use POST\"}"),
        }
    }

    /// Info: (20261219 - Luphia) 呼叫者的角色。主人角色以帳戶登錄上的現任主人為準：改派後舊主人的請求立即被拒（PLAN §10.5）。
    pub fn role_of(&self, addr: &str) -> Role {
        let chain_owner = self.handle.status().and_then(|s| s.owner);
        self.roles
            .read()
            .map(|r| {
                let mut r = r.clone();
                if chain_owner.is_some() {
                    r.owner = chain_owner.clone();
                }
                r.of(addr)
            })
            .unwrap_or(Role::User)
    }

    /// Info: (20261219 - Luphia) 以已驗證的呼叫者地址執行一個方法（Unix socket 以簽章驗證；libp2p 由 Noise 驗證節點 ID）。
    pub fn dispatch_as(&self, addr: &str, method: &str, p: &Value) -> Result<Value, RpcError> {
        let h = &self.handle;
        let role = self.role_of(addr);
        use Role::*;
        // Info: (20261219 - Luphia) 雇主只看得到、只能操作自己交辦的任務（PLAN §7.6「指定與雇用」）
        let mine = |task: &str| -> Result<(), RpcError> {
            if role != Employer {
                return Ok(());
            }
            let from = h.task(task).map(|t| t.from).unwrap_or_default();
            if from.eq_ignore_ascii_case(&format!("employer:{addr}")) {
                Ok(())
            } else {
                Err(err(ERR_NOT_FOUND, format!("task {task} not found")))
            }
        };
        match method {
            "borg_status" => {
                let st = h
                    .status()
                    .ok_or_else(|| err(ERR_INTERNAL, "kernel not ready"))?;
                if matches!(role, Platform | Owner) {
                    Ok(json!({"role": role, "status": st}))
                } else {
                    Ok(json!({"role": role, "status": {
                        "drone_id": st.drone_id, "state": st.state,
                        "standstill_reason": st.standstill_reason,
                        "platform_directive": st.platform_directive, "heartbeats": st.heartbeats,
                    }}))
                }
            }
            "borg_createTask" => {
                allow(role, &[Owner, Employer])?;
                let from = if role == Employer {
                    format!("employer:{}", addr.to_lowercase())
                } else {
                    "owner".to_owned()
                };
                let request = s(p, "request")?;
                let priority = match p["priority"].as_str() {
                    None => borg_events::Priority::Normal,
                    Some(x) => borg_events::Priority::parse(x)
                        .ok_or_else(|| err(ERR_PARAMS, "priority: low, normal or high"))?,
                };
                let id = h
                    .create_task_with_priority(
                        request,
                        &from,
                        p["max_steps"].as_u64().map(|v| v as u32),
                        p["budget"].as_u64(),
                        priority,
                    )
                    .map_err(|e| {
                        if e.contains("platform directive") {
                            err(ERR_DIRECTIVE, e)
                        } else {
                            err(ERR_INTERNAL, e)
                        }
                    })?;
                Ok(json!({"task": id}))
            }
            "borg_getTask" => {
                allow(role, &[Owner, Platform, Employer])?;
                let id = s(p, "task")?;
                mine(id)?;
                h.task(id)
                    .map(|v| json!(v))
                    .ok_or_else(|| err(ERR_NOT_FOUND, format!("task {id} not found")))
            }
            "borg_steerTask" => {
                allow(role, &[Owner, Employer])?;
                mine(s(p, "task")?)?;
                h.steer(s(p, "task")?, s(p, "text")?).map_err(|e| {
                    if e.contains("directive") {
                        err(ERR_DIRECTIVE, e)
                    } else if e.contains("not found") {
                        err(ERR_NOT_FOUND, e)
                    } else {
                        err(ERR_INTERNAL, e)
                    }
                })?;
                Ok(json!({"ok": true}))
            }
            "borg_cancelTask" => {
                allow(role, &[Owner, Employer])?;
                mine(s(p, "task")?)?;
                h.cancel(s(p, "task")?).map_err(|e| err(ERR_NOT_FOUND, e))?;
                Ok(json!({"ok": true}))
            }
            "borg_events" => {
                allow(role, &[Owner, Platform, Employer])?;
                let since = p["since"].as_u64().unwrap_or(0);
                let types: Vec<String> = p["types"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                let task = p["task"].as_str();
                if let Some(t) = task {
                    mine(t)?;
                }
                let limit = p["limit"].as_u64().unwrap_or(200).min(1000) as usize;
                let wait = Duration::from_secs(p["wait"].as_u64().unwrap_or(0).min(60));
                let start = Instant::now();
                loop {
                    let mut evs = read_events(&h.shared.events_path, since, &types, task, limit);
                    let raw_next = evs.last().map(|e| e.seq + 1).unwrap_or(since);
                    if role == Employer {
                        // Info: (20261219 - Luphia) 只留自己交辦的任務的事件
                        let me = format!("employer:{}", addr.to_lowercase());
                        let all = read_events(
                            &h.shared.events_path,
                            0,
                            &["task_start".into()],
                            None,
                            usize::MAX,
                        );
                        let own: Vec<String> = all
                            .iter()
                            .filter(|e| matches!(&e.body, borg_events::EventBody::TaskStart { from, .. } if from.eq_ignore_ascii_case(&me)))
                            .filter_map(|e| e.task.clone())
                            .collect();
                        evs.retain(|e| e.task.as_ref().is_some_and(|t| own.contains(t)));
                    }
                    if !evs.is_empty() || start.elapsed() >= wait {
                        let next = evs.last().map(|e| e.seq + 1).unwrap_or(raw_next);
                        return Ok(json!({"events": evs, "next": next}));
                    }
                    thread::sleep(Duration::from_millis(200));
                }
            }
            "borg_directives" => {
                allow(role, &[Owner, Platform])?;
                let st = h
                    .status()
                    .ok_or_else(|| err(ERR_INTERNAL, "kernel not ready"))?;
                Ok(json!({
                    "platform": st.platform_directive, "owner": st.owner_directive,
                    "height": st.chain_height, "standstill_reason": st.standstill_reason,
                }))
            }
            "borg_pause" | "borg_resume" => {
                allow(role, &[Owner, Platform])?;
                h.pause(method == "borg_pause")
                    .map_err(|e| err(ERR_INTERNAL, e))?;
                Ok(json!({"ok": true}))
            }
            "borg_replay" => {
                allow(role, &[Owner, Platform])?;
                let task = s(p, "task")?;
                let from = p["from_step"].as_u64().unwrap_or(1) as u32;
                h.replay(task, from)
                    .map(|r| json!(r))
                    .map_err(|e| err(ERR_NOT_FOUND, e))
            }
            other => Err(err(ERR_METHOD, format!("unknown method {other}"))),
        }
    }

    /// Info: (20261219 - Luphia) 在 `path` 建立 Unix socket（0600）並開始服務。
    pub fn serve_unix(self: Arc<Self>, path: &Path) -> io::Result<JoinHandle<()>> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let _ = std::fs::remove_file(path);
        let l = UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(thread::spawn(move || {
            for c in l.incoming().flatten() {
                if !same_user(&c) {
                    continue;
                }
                let me = self.clone();
                thread::spawn(move || {
                    let mut w = match c.try_clone() {
                        Ok(w) => w,
                        Err(_) => return,
                    };
                    for line in BufReader::new(c).lines().map_while(Result::ok) {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let resp = me.handle_line(&line);
                        if w.write_all(resp.as_bytes())
                            .and_then(|_| w.write_all(b"\n"))
                            .is_err()
                        {
                            break;
                        }
                    }
                });
            }
        }))
    }
}

const HTTP_MAX_CONNS: usize = 32;
const HTTP_MAX_HEAD: usize = 16 * 1024;
const HTTP_MAX_BODY: usize = 1024 * 1024;

fn http_reply(c: &mut std::net::TcpStream, status: u16, body: &str) -> io::Result<()> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Request Header Fields Too Large",
    };
    write!(
        c,
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )?;
    c.flush()
}

impl Role {
    /// Info: (20261219 - Luphia) 設定檔裡的名稱（`owner`、`employer`、`platform`、`host`、`user`）。
    pub fn parse(s: &str) -> Option<Role> {
        Some(match s {
            "platform" => Role::Platform,
            "owner" => Role::Owner,
            "employer" => Role::Employer,
            "host" => Role::Host,
            "user" => Role::User,
            _ => return None,
        })
    }
}

fn respond(id: Value, r: Result<Value, RpcError>) -> String {
    let v = match r {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(e) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": e.code, "message": e.message}})
        }
    };
    v.to_string()
}

/// Info: (20261219 - Luphia) 連線者是否與本程序同一個使用者（或 root）。
#[allow(unsafe_code)]
fn same_user(c: &UnixStream) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        // Info: (20261219 - Luphia) SAFETY: getsockopt 寫入本地的 ucred 結構，len 是它的大小。
        let r = unsafe {
            libc::getsockopt(
                c.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        };
        let me = unsafe { libc::geteuid() };
        r == 0 && (cred.uid == me || cred.uid == 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = c;
        true // Info: (20261219 - Luphia) 其他平台依靠 socket 檔案的 0600 權限
    }
}

/// Info: (20261219 - Luphia) 用戶端（`borg` CLI）。
pub struct Client {
    path: PathBuf,
    key: Key,
    next_id: u64,
    /// Info: (20261219 - Luphia) 宣稱的地址：主人是合約帳戶（ERC-1271）時填合約地址，金鑰是合約接受的工作階段金鑰。
    account: Option<String>,
}

impl Client {
    pub fn new(path: impl Into<PathBuf>, key: Key) -> Client {
        Client {
            path: path.into(),
            key,
            next_id: 1,
            account: None,
        }
    }

    /// Info: (20261219 - Luphia) 以合約帳戶（ERC-1271）的身分呼叫。
    pub fn acting_as(mut self, account: Option<String>) -> Client {
        self.account = account;
        self
    }

    pub fn address(&self) -> String {
        self.account.clone().unwrap_or_else(|| self.key.address())
    }

    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, RpcError> {
        let auth = match &self.account {
            Some(a) => self.key.sign_as(a, method, &params, now_s()),
            None => self.key.sign(method, &params, now_s()),
        }
        .map_err(|e| err(ERR_AUTH, e.to_string()))?;
        let id = self.next_id;
        self.next_id += 1;
        let req =
            json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params, "auth": auth});
        let mut c = UnixStream::connect(&self.path).map_err(|e| {
            err(
                ERR_INTERNAL,
                format!("cannot connect to {}: {e}", self.path.display()),
            )
        })?;
        c.write_all(format!("{req}\n").as_bytes())
            .map_err(|e| err(ERR_INTERNAL, e.to_string()))?;
        let mut line = String::new();
        BufReader::new(c)
            .read_line(&mut line)
            .map_err(|e| err(ERR_INTERNAL, e.to_string()))?;
        let v: Value = serde_json::from_str(&line).map_err(|e| err(ERR_PARSE, e.to_string()))?;
        if let Some(e) = v.get("error") {
            return Err(err(
                e["code"].as_i64().unwrap_or(ERR_INTERNAL),
                e["message"].as_str().unwrap_or(""),
            ));
        }
        Ok(v["result"].clone())
    }
}

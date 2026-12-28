//! Info: (20261219 - Luphia)
//! droned 的委託同步（PLAN §7.6；CHAIN.md §4.1；M6 第 3 段）：鏈、Vinculum 與 Kernel 之間的交接。判斷在 Kernel
//! （`borg-kernel::commission`），這裡只搬運與上鏈。每次同步（`droned run` 每 `chain.commission_poll_s` 秒，
//! 或 `droned commission`）：
//!
//! 1. 節點 id：鏈上沒有自己的壓縮公鑰時 `setNodeId`（交付以它加密）。
//! 2. **發布**：Kernel 寫的 `post/*.toml` → 說明放進 Vinculum → `postCommission` → `posted/<編號>.toml`。
//! 3. **發現**：讀新的 `CommissionPosted` 事件，公開（或指定給自己）的委託連同說明、委託方的公開紀錄與自己
//!    可動用的餘額寫成 `offers/<編號>.toml`。
//! 4. **承接**：`accept/<編號>` → `acceptCommission` → `accepted/<編號>.toml`（加上交付期限）；指定給自己而
//!    不接的 `decline/<編號>` → `declineCommission`。
//! 5. **交付**：`deliver/<編號>/` 的檔案以新的金鑰加密、金鑰封給委託方的公鑰，放進 Vinculum → `deliverCommission`；
//!    金鑰留在 `keys/<編號>`。
//! 6. **委託方收貨**：被交付的委託解密到 `received/<編號>/`；Kernel 驗收後寫 `approve/` 或 `reject/` → 上鏈。
//! 7. **退件與仲裁**：承接方被退件時寫 `rejected/<編號>.toml`；Kernel 決定仲裁就 `dispute/<編號>` →
//!    `disputeCommission`，之後把交付的金鑰封給每一層抽中的陪審，公開在自己的 `commissions` 倉庫
//!    `disputes/<編號>.json`。
//! 8. **期限**：交付後驗收期過了就 `completeCommission`、逾期沒交付就 `reopenCommission`（保證金給委託方）、
//!    退件後沒有爭議就 `settleRejected`（先試算，會成功才送）。
//! 9. **結案**：完成、仲裁結束、退款、取消或重新開放時寫 `closed/<編號>.toml` 給 Kernel。

use crate::units::publish_to;
use borg_chain::eth::{self, Addr};
use borg_chain::rpc::{
    key_from_hex, CommissionInfo, RpcChain, CM_ASSIGNED, CM_CANCELLED, CM_COMPLETED, CM_DELIVERED,
    CM_DISPUTED, CM_OPEN, CM_REJECTED, CM_RESOLVED, WEI_PER_MICRO,
};
use borg_chain::Chain;
use borg_mind::commission::{Note, Offer, PostRequest};
use borg_vinculum::chain::{Vinculum, REPO_CODE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 承接方公開陪審金鑰的倉庫。
pub const COMMISSION_REPO: &str = "commissions";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Watch {
    /// Info: (20261219 - Luphia) `client` 或 `provider`。
    role: String,
    /// Info: (20261219 - Luphia) 委託方發布它的任務。
    #[serde(default)]
    task: String,
    /// Info: (20261219 - Luphia) 上一次看到的狀態與承接方。
    #[serde(default)]
    status: u8,
    #[serde(default)]
    provider: String,
    /// Info: (20261219 - Luphia) 已交給 Kernel 的：`received`（委託方）、`rejected`（承接方）。
    #[serde(default)]
    noted: Vec<String>,
    /// Info: (20261219 - Luphia) 已經把金鑰封給的陪審。
    #[serde(default)]
    jurors: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    from_block: u64,
    node_id_set: bool,
    seen: Vec<u64>,
    watch: BTreeMap<u64, Watch>,
}

fn dir(root: &Path) -> PathBuf {
    root.join("state").join("commission")
}

fn load(root: &Path) -> State {
    std::fs::read_to_string(dir(root).join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(root: &Path, s: &State) -> Result<(), String> {
    let d = dir(root);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let tmp = d.join("state.json.tmp");
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, d.join("state.json")).map_err(|e| e.to_string())
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new("."))).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn move_to(path: &Path, sub: &str) -> Result<(), String> {
    let d = path.parent().unwrap_or(Path::new(".")).join(sub);
    std::fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(d.join(path.file_name().unwrap_or_default()));
    std::fs::rename(path, d.join(path.file_name().unwrap_or_default())).map_err(|e| e.to_string())
}

/// Info: (20261219 - Luphia) 目錄裡以委託編號命名的項目（`ext`：副檔名，空字串是沒有副檔名的檔案）。
fn numbered(d: &Path, ext: &str) -> Vec<(u64, PathBuf)> {
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_file())
        .filter_map(|p| {
            let name = p.file_name()?.to_str()?.to_owned();
            let stem = if ext.is_empty() {
                name
            } else {
                name.strip_suffix(&format!(".{ext}"))?.to_owned()
            };
            Some((stem.parse().ok()?, p))
        })
        .collect();
    v.sort();
    v
}

fn micro(wei: u128) -> u64 {
    (wei / WEI_PER_MICRO).min(u64::MAX as u128) as u64
}

fn addr(a: &Addr) -> String {
    eth::addr_hex(a).to_lowercase()
}

fn files_of(d: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    fn walk(base: &Path, d: &Path, out: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
        let mut es: Vec<_> = std::fs::read_dir(d)
            .map_err(|e| e.to_string())?
            .flatten()
            .collect();
        es.sort_by_key(|e| e.path());
        for e in es {
            let p = e.path();
            if p.is_dir() {
                walk(base, &p, out)?;
            } else if p.is_file() {
                let rel = p
                    .strip_prefix(base)
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .into_owned();
                out.push((rel, std::fs::read(&p).map_err(|e| e.to_string())?));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(d, d, &mut out)?;
    Ok(out)
}

/// Info: (20261219 - Luphia) 一次同步；回傳做了什麼（給 log）。
pub fn sync(root: &Path, chain_url: &str, key_hex: &str) -> Result<Vec<String>, String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    let sk = key_from_hex(key_hex)?;
    let chain = crate::connect_drone(chain_url, sk.clone()).map_err(s)?;
    let vin = Vinculum::new(crate::connect_drone(chain_url, sk.clone()).map_err(s)?);
    let me = chain.address();
    let me_hex = addr(&me);
    let d = dir(root);
    let mut st = load(root);
    let mut log = Vec::new();

    // Info: (20261219 - Luphia) 1. 節點 id
    let pk = borg_vinculum::escrow::public_key(&sk);
    if !st.node_id_set {
        if chain.node_id_of(&me).map_err(s)? != pk {
            chain.set_node_id(&pk).map_err(s)?;
            log.push("published the node id".into());
        }
        st.node_id_set = true;
        save(root, &st)?;
    }

    // Info: (20261219 - Luphia) 2. 發布
    for (_, p) in toml_files(&d.join("post")) {
        let req = PostRequest::parse(&std::fs::read_to_string(&p).map_err(|e| e.to_string())?)?;
        let spec = vin.put(&[req.spec.clone().into_bytes()])?[0];
        let assignee = if req.assignee.is_empty() {
            None
        } else {
            Some(eth::parse_addr(&req.assignee)?)
        };
        match chain.post_commission(
            &spec,
            req.reward as u128 * WEI_PER_MICRO,
            None,
            assignee.as_ref(),
            req.deliver_blocks,
            format!("{}-{}", req.task, req.n).as_bytes(),
        ) {
            Ok(id) => {
                st.watch.insert(
                    id,
                    Watch {
                        role: "client".into(),
                        task: req.task.clone(),
                        status: CM_OPEN,
                        ..Default::default()
                    },
                );
                st.seen.push(id);
                save(root, &st)?;
                write(
                    &d.join(format!("posted/{id}.toml")),
                    &Note {
                        id,
                        task: req.task.clone(),
                        reward: req.reward,
                        peer: req.assignee.clone(),
                        ..Default::default()
                    }
                    .to_toml(),
                )?;
                move_to(&p, "sent")?;
                log.push(format!("posted commission {id}"));
            }
            Err(e) => log.push(format!("post {}: {e}", p.display())),
        }
    }

    // Info: (20261219 - Luphia) 3. 發現
    let head = chain.height();
    let found = chain.commissions_posted(st.from_block, None).map_err(s)?;
    for (id, _) in found {
        if st.seen.contains(&id) {
            continue;
        }
        st.seen.push(id);
        let Some(c) = chain.commission_of(id).map_err(s)? else {
            continue;
        };
        let assigned = c.assignee == me;
        if c.client == me || c.status != CM_OPEN || (c.assignee != [0u8; 20] && !assigned) {
            continue;
        }
        match offer_of(&chain, &vin, &c, assigned) {
            Ok(o) => {
                write(&d.join(format!("offers/{id}.toml")), &o.to_toml())?;
                log.push(format!("offer {id} for the kernel"));
            }
            Err(e) => log.push(format!("offer {id}: {e}")),
        }
    }
    st.from_block = head.saturating_sub(1).max(st.from_block);
    save(root, &st)?;

    // Info: (20261219 - Luphia) 4. 承接、拒絕指定
    for (id, p) in numbered(&d.join("accept"), "") {
        let res = chain.accept_commission(id);
        let c = chain.commission_of(id).map_err(s)?;
        match (res, c) {
            (Ok(()), Some(c)) if c.provider == me => {
                let (_, deliver, accepted, _, _) = chain.commission_times(id).map_err(s)?;
                let mut o = offer_of(&chain, &vin, &c, c.assignee == me)?;
                o.deadline = accepted + deliver;
                write(&d.join(format!("accepted/{id}.toml")), &o.to_toml())?;
                st.watch.insert(
                    id,
                    Watch {
                        role: "provider".into(),
                        status: CM_ASSIGNED,
                        provider: me_hex.clone(),
                        ..Default::default()
                    },
                );
                log.push(format!("accepted commission {id}"));
            }
            (r, _) => log.push(format!(
                "accept {id}: {}",
                r.err()
                    .map_or("taken by someone else".into(), |e| e.to_string())
            )),
        }
        move_to(&p, "sent")?;
        save(root, &st)?;
    }
    for (id, p) in numbered(&d.join("decline"), "") {
        if let Err(e) = chain.decline_commission(id) {
            log.push(format!("decline {id}: {e}"));
        }
        move_to(&p, "sent")?;
    }

    // Info: (20261219 - Luphia) 5. 交付
    for (id, p) in toml_files(&d.join("deliver")) {
        let files_dir = d.join("deliver").join(id.to_string());
        let r = (|| -> Result<(), String> {
            let c = chain
                .commission_of(id)
                .map_err(s)?
                .ok_or("no such commission")?;
            let client_pk = chain.node_id_of(&c.client).map_err(s)?;
            if client_pk.len() != 33 {
                return Err("the client has not published its node id".into());
            }
            let files = files_of(&files_dir)?;
            let (env, k) = vin.put_delivery(&files, &[(addr(&c.client), client_pk)])?;
            write(&d.join(format!("keys/{id}")), &hex::encode(k))?;
            chain.deliver_commission(id, &env).map_err(s)?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                move_to(&files_dir, "sent")?;
                std::fs::remove_file(&p).map_err(|e| e.to_string())?;
                log.push(format!("delivered commission {id}"));
            }
            Err(e) => log.push(format!("deliver {id}: {e}")),
        }
    }

    // Info: (20261219 - Luphia) 6–7. 驗收、退件、仲裁
    for (file, what) in [
        ("approve", "approve"),
        ("reject", "reject"),
        ("dispute", "dispute"),
    ] {
        for (id, p) in numbered(&d.join(file), "") {
            let r = match what {
                "approve" => chain.approve_commission(id),
                "reject" => chain.reject_commission(id),
                _ => chain.dispute_commission(id),
            };
            match r {
                Ok(()) => log.push(format!("{what} commission {id}")),
                Err(e) => log.push(format!("{what} {id}: {e}")),
            }
            move_to(&p, "sent")?;
        }
    }

    // Info: (20261219 - Luphia) 8–9. 觀察中的委託
    let ids: Vec<u64> = st.watch.keys().copied().collect();
    for id in ids {
        let Some(c) = chain.commission_of(id).map_err(s)? else {
            continue;
        };
        let w = st.watch.get_mut(&id).expect("watched");
        let client = w.role == "client";
        let closed = |outcome: &str, peer: String| Note {
            id,
            peer,
            task: w.task.clone(),
            outcome: outcome.into(),
            role: w.role.clone(),
            award_pct: c.award_pct,
            reward: micro(c.reward_wei),
            ..Default::default()
        };
        let peer = if client {
            addr(&c.provider)
        } else {
            addr(&c.client)
        };
        let mut done: Option<Note> = None;
        match c.status {
            CM_COMPLETED => done = Some(closed("completed", peer.clone())),
            CM_RESOLVED => {
                done = Some(closed(
                    if c.case_id == 0 {
                        "refunded"
                    } else {
                        "resolved"
                    },
                    peer.clone(),
                ))
            }
            CM_CANCELLED => done = Some(closed("cancelled", String::new())),
            CM_OPEN if w.status == CM_ASSIGNED => {
                // Info: (20261219 - Luphia) 逾期沒交付，委託重新開放
                done = Some(closed("reopened", w.provider.clone()));
            }
            _ => {}
        }
        if c.status == CM_ASSIGNED {
            w.provider = addr(&c.provider);
        }
        if let Some(n) = done {
            if !(client && n.outcome == "reopened") || !w.provider.is_empty() {
                write(&d.join(format!("closed/{id}.toml")), &n.to_toml())?;
            }
            if n.outcome == "reopened" {
                // Info: (20261219 - Luphia) 委託方繼續等下一位承接者
                w.status = CM_OPEN;
                w.provider.clear();
                w.noted.clear();
                if !client {
                    st.watch.remove(&id);
                }
            } else {
                st.watch.remove(&id);
            }
            log.push(format!("commission {id} closed"));
            continue;
        }
        w.status = c.status;
        // Info: (20261219 - Luphia) 委託方收貨
        if client && c.status == CM_DELIVERED && !w.noted.iter().any(|x| x == "received") {
            match receive(root, &vin, &c, &me_hex, &sk) {
                Ok(names) => {
                    let spec = String::from_utf8(vin.get_one(&c.spec)?).unwrap_or_default();
                    write(
                        &d.join(format!("received/{id}.toml")),
                        &Note {
                            id,
                            peer: addr(&c.provider),
                            task: w.task.clone(),
                            spec,
                            ..Default::default()
                        }
                        .to_toml(),
                    )?;
                    w.noted.push("received".into());
                    log.push(format!("received commission {id} ({} files)", names.len()));
                }
                Err(e) => log.push(format!("receive {id}: {e}")),
            }
        }
        // Info: (20261219 - Luphia) 承接方被退件
        if !client && c.status == CM_REJECTED && !w.noted.iter().any(|x| x == "rejected") {
            let spec = String::from_utf8(vin.get_one(&c.spec)?).unwrap_or_default();
            write(
                &d.join(format!("rejected/{id}.toml")),
                &Note {
                    id,
                    peer: addr(&c.client),
                    spec,
                    ..Default::default()
                }
                .to_toml(),
            )?;
            w.noted.push("rejected".into());
        }
        // Info: (20261219 - Luphia) 仲裁中：把金鑰封給抽中的陪審
        if !client && c.status == CM_DISPUTED && c.case_id != 0 {
            match share_with_jurors(
                root,
                chain_url,
                key_hex,
                &chain,
                id,
                c.case_id,
                &mut w.jurors,
            ) {
                Ok(n) if n > 0 => log.push(format!("sealed the delivery of {id} to {n} juror(s)")),
                Ok(_) => {}
                Err(e) => log.push(format!("jurors of {id}: {e}")),
            }
        }
        // Info: (20261219 - Luphia) 期限
        let advance = match (client, c.status) {
            (false, CM_DELIVERED) | (true, CM_ASSIGNED) | (true, CM_REJECTED) => {
                chain.advance_commission(id, c.status).unwrap_or(false)
            }
            _ => false,
        };
        if advance {
            log.push(format!("advanced commission {id}"));
        }
    }
    save(root, &st)?;
    Ok(log)
}

fn toml_files(d: &Path) -> Vec<(u64, PathBuf)> {
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .map(|p| {
            let n = p
                .file_stem()
                .and_then(|x| x.to_str())
                .and_then(|x| x.parse().ok())
                .unwrap_or(0);
            (n, p)
        })
        .collect();
    v.sort();
    v
}

/// Info: (20261219 - Luphia) 給 Kernel 的公開委託。
fn offer_of(
    chain: &RpcChain,
    vin: &Vinculum,
    c: &CommissionInfo,
    assigned: bool,
) -> Result<Offer, String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    let spec = vin.get_one(&c.spec)?;
    if borg_vinculum::chain::digest(&spec) != c.spec {
        return Err("the spec does not match its digest".into());
    }
    let (_, deliver, _, _, _) = chain.commission_times(c.id).map_err(s)?;
    let me = chain.life_of(&chain.address()).map_err(s)?;
    let client = chain.life_of(&c.client).ok();
    let reserve = me.regen_fee.saturating_mul(7);
    let free = me
        .balance
        .saturating_sub(me.floor)
        .saturating_sub(me.debt)
        .saturating_sub(reserve);
    Ok(Offer {
        id: c.id,
        client: addr(&c.client),
        reward: micro(c.reward_wei),
        deposit: micro(c.deposit_wei),
        deliver_blocks: deliver,
        deadline: 0,
        assigned,
        spec: String::from_utf8(spec).map_err(|_| "the spec is not UTF-8")?,
        public_red: chain.has_incidents(&c.client).map_err(s)?,
        client_low: client.is_some_and(|l| l.debt > 0 || l.balance < l.regen_fee.saturating_mul(7)),
        free,
        in_debt: me.debt > 0,
    })
}

/// Info: (20261219 - Luphia) 委託方解密交付到 `received/<編號>/`。
fn receive(
    root: &Path,
    vin: &Vinculum,
    c: &CommissionInfo,
    me: &str,
    sk: &k256::ecdsa::SigningKey,
) -> Result<Vec<String>, String> {
    let env = vin.envelope(&c.result)?;
    let k = borg_vinculum::delivery::open_key(&env.keys, me, sk)?;
    let files = vin.delivery_files(&env, &k)?;
    let out = dir(root).join("received").join(c.id.to_string());
    let _ = std::fs::remove_dir_all(&out);
    let mut names = Vec::new();
    for (p, data) in files {
        write(&out.join(&p), "")?;
        std::fs::write(out.join(&p), data).map_err(|e| e.to_string())?;
        names.push(p);
    }
    Ok(names)
}

/// Info: (20261219 - Luphia) 把交付的金鑰封給每一層抽中的陪審，公開在 `commissions` 倉庫；回傳新加入的陪審數。
fn share_with_jurors(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    chain: &RpcChain,
    id: u64,
    case: u64,
    done: &mut Vec<String>,
) -> Result<usize, String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    let k: [u8; 32] = std::fs::read_to_string(dir(root).join(format!("keys/{id}")))
        .ok()
        .and_then(|t| hex::decode(t.trim()).ok())
        .and_then(|v| v.try_into().ok())
        .ok_or("the delivery key is not kept")?;
    let mut jurors = Vec::new();
    let mut c = case;
    while c != 0 {
        let Some(info) = chain.case_of(c).map_err(s)? else {
            break;
        };
        jurors.extend(info.jurors.iter().map(addr));
        // Info: (20261219 - Luphia) 上訴的下一層
        let next = chain
            .view(eth::call("caseOf(uint64)", &[eth::Abi::uint(c as u128)]))
            .ok()
            .and_then(|out| eth::Ret(&out).u64(8).ok())
            .unwrap_or(0);
        c = next;
    }
    let new: Vec<String> = jurors.into_iter().filter(|j| !done.contains(j)).collect();
    if new.is_empty() {
        return Ok(0);
    }
    let path = format!("disputes/{id}.json");
    let local = root.join("state").join(COMMISSION_REPO).join(&path);
    let mut keys: BTreeMap<String, String> = std::fs::read_to_string(&local)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut readers = Vec::new();
    for j in &new {
        let pk = chain.node_id_of(&eth::parse_addr(j)?).map_err(s)?;
        if pk.len() == 33 {
            readers.push((j.clone(), pk));
        }
    }
    keys.extend(borg_vinculum::delivery::seal_keys(&k, &readers)?);
    publish_to(
        root,
        chain_url,
        key_hex,
        (COMMISSION_REPO, REPO_CODE, "private-evidence"),
        &path,
        &serde_json::to_string_pretty(&keys).map_err(|e| e.to_string())?,
        &format!("jurors of commission {id}"),
    )?;
    let n = readers.len();
    done.extend(readers.into_iter().map(|(j, _)| j));
    Ok(n)
}

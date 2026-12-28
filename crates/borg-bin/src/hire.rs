//! Info: (20261219 - Luphia)
//! droned 的按天雇用（PLAN §7.6「指定與雇用」；CHAIN.md §4.12；M6 第 4 段）：鏈、雇用通道、RPC 的雇主角色與
//! Kernel 之間的交接。判斷在 Kernel（`borg-kernel::hire`）。每次同步（`droned run` 每 `chain.commission_poll_s`
//! 秒，和委託一起）：
//!
//! 1. **邀約**：讀新的 `HireState` 事件，給自己的邀約連同工作範圍寫成 `offers/<編號>.toml`。
//! 2. **接受**：`accept/<編號>` → `acceptHire` → `accepted/<編號>.toml`。
//! 3. **雇用中**：回報雇主（droned 把它設成 RPC 的雇主角色）；對每個付費的 Locutus 以推論預算開雇用通道
//!    （`hireChannel`），放進 Kernel 共用的雇用通道表；剩不到四分之一時從預算補。
//! 4. **每日工作報告**：每一期結束後請 Kernel 寫上一期的報告，加密給雇主，公開在自己的 `hires` 倉庫
//!    `reports/<編號>/<期>.json`；雇主對某一天提出爭議時，把那一天報告的金鑰封給抽中的陪審。
//! 5. **結束**：要求關閉雇用通道（剩下的退給雇主），寫 `ended/<編號>.toml`。

use crate::units::publish_to;
use borg_chain::eth::{self, Addr};
use borg_chain::rpc::{
    key_from_hex, RpcChain, CASE_COMMISSION, HIRE_ACTIVE, HIRE_OFFERED, WEI_PER_MICRO,
};
use borg_chain::Chain;
use borg_llm::pool::HireChannels;
use borg_llm::Channel;
use borg_mind::hire::Offer;
use borg_vinculum::chain::{Vinculum, REPO_CODE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 每日工作報告的倉庫。
pub const HIRE_REPO: &str = "hires";
/// Info: (20261219 - Luphia) 無主 drone 的宿主分成（預設 10%，鏈上沒有檢視時保守地這樣算）。
const HOST_SHARE_BP: u64 = 1_000;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    from_block: u64,
    seen: Vec<u64>,
    active: Option<u64>,
    employer: String,
    /// Info: (20261219 - Luphia) 已要過報告的最後一期。
    reported: u64,
    /// Info: (20261219 - Luphia) 已公開的報告的期。
    published: Vec<u64>,
    /// Info: (20261219 - Luphia) 下一個要看的陪審案件。
    next_case: u64,
    /// Info: (20261219 - Luphia) 案件 → 已封給的陪審。
    sealed: BTreeMap<u64, Vec<String>>,
    /// Info: (20261219 - Luphia) 還沒結案的雇用爭議：(案件, 雇用, 期)。
    #[serde(default)]
    disputes: Vec<(u64, u64, u64)>,
    /// Info: (20261219 - Luphia) Locutus id → 雇用通道編號。
    channels: BTreeMap<String, u64>,
}

/// Info: (20261219 - Luphia) 同步的結果：做了什麼，以及現在的雇主（droned 據此設定 RPC 的雇主角色）。
pub struct Synced {
    pub log: Vec<String>,
    pub employer: Option<String>,
}

fn dir(root: &Path) -> PathBuf {
    root.join("state").join("hire")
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

fn micro(wei: u128) -> u64 {
    (wei / WEI_PER_MICRO).min(u64::MAX as u128) as u64
}

fn addr(a: &Addr) -> String {
    eth::addr_hex(a).to_lowercase()
}

/// Info: (20261219 - Luphia) 雇用爭議的對象（協定以 `H`、雇用編號、期組成）。
pub fn hire_subject(s: &[u8; 32]) -> Option<(u64, u64)> {
    (s[0] == 0x48).then(|| {
        (
            u64::from_be_bytes(s[16..24].try_into().expect("8 bytes")),
            u64::from_be_bytes(s[24..].try_into().expect("8 bytes")),
        )
    })
}

/// Info: (20261219 - Luphia) 一次同步。`ops`：付費 Locutus 的（id, 營運者地址）；`hire`：Kernel 共用的雇用通道表。
pub fn sync(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    ops: &[(String, Addr)],
    hire: &HireChannels,
) -> Result<Synced, String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    let sk = key_from_hex(key_hex)?;
    let chain = crate::connect_drone(chain_url, sk.clone()).map_err(s)?;
    let vin = Vinculum::new(crate::connect_drone(chain_url, sk.clone()).map_err(s)?);
    let me = chain.address();
    let d = dir(root);
    let mut st = load(root);
    let mut log = Vec::new();

    // Info: (20261219 - Luphia) 1. 邀約
    let head = chain.height();
    for id in chain.hires_seen(st.from_block).map_err(s)? {
        if st.seen.contains(&id) {
            continue;
        }
        let Some(h) = chain.hire_of(id).map_err(s)? else {
            continue;
        };
        if h.status != HIRE_OFFERED {
            if h.drone != me || h.status != HIRE_ACTIVE {
                st.seen.push(id);
            }
            continue;
        }
        st.seen.push(id);
        if h.drone != me {
            continue;
        }
        let (scope, _) = chain.hire_scope(id).map_err(s)?;
        let scope = vin
            .get_one(&scope)
            .ok()
            .filter(|b| borg_vinculum::chain::digest(b) == scope)
            .and_then(|b| String::from_utf8(b).ok())
            .unwrap_or_default();
        let ownerless = chain.protocol_account(&me).map_err(s)?.owner_id == 0;
        let o = Offer {
            id,
            employer: addr(&h.employer),
            days: h.days,
            daily: micro(h.daily_wei),
            budget: micro(h.budget_wei),
            scope,
            host_share_bp: if ownerless { HOST_SHARE_BP } else { 0 },
            public_red: chain.has_incidents(&h.employer).map_err(s)?,
            start_epoch: 0,
        };
        write(&d.join(format!("offers/{id}.toml")), &o.to_toml())?;
        log.push(format!("hire offer {id} for the kernel"));
    }
    st.from_block = head.saturating_sub(1).max(st.from_block);

    // Info: (20261219 - Luphia) 2. 接受
    for p in std::fs::read_dir(d.join("accept"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        let Some(id) = p
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.parse::<u64>().ok())
        else {
            continue;
        };
        match chain.accept_hire(id) {
            Ok(()) => {
                let h = chain.hire_of(id).map_err(s)?.ok_or("no such hire")?;
                let (_, start) = chain.hire_scope(id).map_err(s)?;
                let mut o = Offer::parse(
                    &std::fs::read_to_string(d.join(format!("offers/seen/{id}.toml")))
                        .unwrap_or_default(),
                )
                .unwrap_or(Offer {
                    id,
                    employer: addr(&h.employer),
                    days: h.days,
                    daily: micro(h.daily_wei),
                    budget: micro(h.budget_wei),
                    ..Default::default()
                });
                o.start_epoch = start;
                write(&d.join(format!("accepted/{id}.toml")), &o.to_toml())?;
                st.active = Some(id);
                st.employer = addr(&h.employer);
                st.reported = start.saturating_sub(1);
                log.push(format!("hired: {id}"));
            }
            Err(e) => log.push(format!("accept hire {id}: {e}")),
        }
        let done = d.join("accept/sent");
        std::fs::create_dir_all(&done).map_err(|e| e.to_string())?;
        let _ = std::fs::rename(&p, done.join(p.file_name().unwrap_or_default()));
    }

    // Info: (20261219 - Luphia) 3–5. 雇用中
    if let Some(id) = st.active {
        let h = chain.hire_of(id).map_err(s)?.ok_or("no such hire")?;
        if h.status != HIRE_ACTIVE {
            // Info: (20261219 - Luphia) 結束：關閉雇用通道（剩下的退給雇主）
            for (lid, cid) in std::mem::take(&mut st.channels) {
                if let Err(e) = chain.request_close(cid) {
                    log.push(format!("close hire channel {cid}: {e}"));
                }
                if let Ok(mut m) = hire.lock() {
                    m.remove(&lid);
                }
            }
            write(
                &d.join(format!("ended/{id}.toml")),
                &Offer {
                    id,
                    employer: st.employer.clone(),
                    ..Default::default()
                }
                .to_toml(),
            )?;
            st.active = None;
            st.employer.clear();
            log.push(format!("hire {id} ended"));
        } else {
            open_hire_channels(
                &chain,
                root,
                &sk,
                id,
                h.budget_wei,
                ops,
                hire,
                &mut st,
                &mut log,
            )?;
            // Info: (20261219 - Luphia) 每日工作報告：上一期結束了就要
            let e = chain.life_of(&me).map_err(s)?.epoch;
            if e > 0 && st.reported < e - 1 {
                let want = e - 1;
                write(&d.join(format!("report/{id}-{want}")), "")?;
                st.reported = want;
            }
        }
    }
    // Info: (20261219 - Luphia) 公開 Kernel 寫好的報告
    for p in std::fs::read_dir(d.join("reports"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
    {
        let Some((id, epoch)) = p
            .file_stem()
            .and_then(|n| n.to_str())
            .and_then(|n| n.split_once('-'))
            .and_then(|(a, b)| Some((a.parse::<u64>().ok()?, b.parse::<u64>().ok()?)))
        else {
            continue;
        };
        if st.published.contains(&epoch) || p.extension().is_none_or(|x| x != "md") {
            continue;
        }
        let text = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
        let r = (|| -> Result<(), String> {
            let h = chain.hire_of(id).map_err(s)?.ok_or("no such hire")?;
            let pk = chain.node_id_of(&h.employer).map_err(s)?;
            let readers = if pk.len() == 33 {
                vec![(addr(&h.employer), pk)]
            } else {
                vec![]
            };
            let (env, k) =
                vin.put_delivery(&[("report.md".into(), text.into_bytes())], &readers)?;
            write(&d.join(format!("keys/{id}-{epoch}")), &hex::encode(k))?;
            let body = serde_json::json!({"envelope": hex::encode(env), "keys": {}});
            publish_to(
                root,
                chain_url,
                key_hex,
                (HIRE_REPO, REPO_CODE, "private-evidence"),
                &format!("reports/{id}/{epoch}.json"),
                &serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?,
                &format!("hire {id} epoch {epoch}"),
            )?;
            Ok(())
        })();
        match r {
            Ok(()) => {
                st.published.push(epoch);
                log.push(format!("published the report of hire {id} epoch {epoch}"));
            }
            Err(e) => log.push(format!("report {id}-{epoch}: {e}")),
        }
    }
    // Info: (20261219 - Luphia) 雇主對某一天提出爭議：把那一天報告的金鑰封給陪審
    let mut c = st.next_case.max(1);
    let mut open_disputes = Vec::new();
    while let Some(info) = chain.case_of(c).map_err(s)? {
        if info.kind == CASE_COMMISSION {
            if let Some((hid, epoch)) = hire_subject(&info.subject) {
                if chain
                    .hire_of(hid)
                    .map_err(s)?
                    .is_some_and(|h| h.drone == me)
                {
                    open_disputes.push((c, hid, epoch));
                }
            }
        }
        c += 1;
    }
    st.next_case = c;
    for d in open_disputes {
        if !st.disputes.contains(&d) {
            st.disputes.push(d);
        }
    }
    for (case, hid, epoch) in st.disputes.clone() {
        if chain
            .case_of(case)
            .map_err(s)?
            .is_none_or(|i| i.status == 3)
        {
            st.disputes.retain(|x| x.0 != case);
            continue;
        }
        match seal_report(root, chain_url, key_hex, &chain, case, hid, epoch, &mut st) {
            Ok(n) if n > 0 => log.push(format!(
                "sealed the report of hire {hid} epoch {epoch} to {n} juror(s)"
            )),
            Ok(_) => {}
            Err(e) => log.push(format!("dispute {case}: {e}")),
        }
    }
    save(root, &st)?;
    let employer = st.active.map(|_| st.employer.clone());
    Ok(Synced { log, employer })
}

#[allow(clippy::too_many_arguments)]
fn open_hire_channels(
    chain: &RpcChain,
    root: &Path,
    sk: &k256::ecdsa::SigningKey,
    id: u64,
    budget_wei: u128,
    ops: &[(String, Addr)],
    hire: &HireChannels,
    st: &mut State,
    log: &mut Vec<String>,
) -> Result<(), String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    if ops.is_empty() {
        return Ok(());
    }
    let ledger_path = crate::channels::ledger_path(root);
    let share = budget_wei / ops.len() as u128;
    for (lid, op) in ops {
        let cid = st.channels.get(lid).copied().unwrap_or(0);
        if cid == 0 {
            if share == 0 {
                continue;
            }
            let cid = match chain.hire_channel(id, op, share) {
                Ok(c) => c,
                Err(e) => {
                    log.push(format!("hire channel to {lid}: {e}"));
                    continue;
                }
            };
            let info = chain.channel_of(cid).map_err(s)?;
            let ledger = crate::channels::load_ledger(&ledger_path);
            let ch = Channel::open(cid.to_string(), micro(info.locked_wei))
                .with_signer(crate::channels::signer(
                    sk.clone(),
                    chain.chain_id(),
                    ledger_path.clone(),
                ))
                .resume(crate::channels::spent(&info, ledger.get(&cid)), 0);
            if let Ok(mut m) = hire.lock() {
                m.insert(lid.clone(), ch);
            }
            st.channels.insert(lid.clone(), cid);
            log.push(format!(
                "hire channel {cid} to {lid}: {} nanite",
                micro(info.locked_wei) as f64 / 1e6
            ));
            continue;
        }
        // Info: (20261219 - Luphia) 剩不到四分之一：從預算補
        let left = hire
            .lock()
            .ok()
            .and_then(|m| m.get(lid).map(|c| c.remaining()))
            .unwrap_or(0);
        let locked = micro(chain.channel_of(cid).map_err(s)?.locked_wei);
        let top = share.min(budget_wei);
        if left < locked / 4 && top > 0 && chain.hire_channel(id, op, top).is_ok() {
            if let Ok(mut m) = hire.lock() {
                if let Some(c) = m.get_mut(lid) {
                    c.add_deposit(micro(top));
                }
            }
            log.push(format!("topped up hire channel {cid}"));
        }
    }
    Ok(())
}

/// Info: (20261219 - Luphia) 把爭議那一天的報告金鑰封給案件（含上訴的每一層）的陪審；回傳新加入的陪審數。
#[allow(clippy::too_many_arguments)]
fn seal_report(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    chain: &RpcChain,
    case: u64,
    hid: u64,
    epoch: u64,
    st: &mut State,
) -> Result<usize, String> {
    let s = |e: borg_chain::ChainError| e.to_string();
    let Some(k) = std::fs::read_to_string(dir(root).join(format!("keys/{hid}-{epoch}")))
        .ok()
        .and_then(|t| hex::decode(t.trim()).ok())
        .and_then(|v| <[u8; 32]>::try_from(v).ok())
    else {
        return Err(format!("no report key for epoch {epoch} yet"));
    };
    let mut jurors = Vec::new();
    let mut c = case;
    while c != 0 {
        let Some(info) = chain.case_of(c).map_err(s)? else {
            break;
        };
        jurors.extend(info.jurors.iter().map(addr));
        c = chain
            .view(eth::call("caseOf(uint64)", &[eth::Abi::uint(c as u128)]))
            .ok()
            .and_then(|out| eth::Ret(&out).u64(8).ok())
            .unwrap_or(0);
    }
    let done = st.sealed.entry(case).or_default();
    let new: Vec<String> = jurors.into_iter().filter(|j| !done.contains(j)).collect();
    if new.is_empty() {
        return Ok(0);
    }
    let path = format!("reports/{hid}/{epoch}.json");
    let local = root.join("state").join(HIRE_REPO).join(&path);
    let mut body: serde_json::Value = std::fs::read_to_string(&local)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .ok_or("the report is not published")?;
    let mut readers = Vec::new();
    for j in &new {
        let pk = chain.node_id_of(&eth::parse_addr(j)?).map_err(s)?;
        if pk.len() == 33 {
            readers.push((j.clone(), pk));
        }
    }
    for (a, sealed) in borg_vinculum::delivery::seal_keys(&k, &readers)? {
        body["keys"][a] = serde_json::Value::String(sealed);
    }
    publish_to(
        root,
        chain_url,
        key_hex,
        (HIRE_REPO, REPO_CODE, "private-evidence"),
        &path,
        &serde_json::to_string_pretty(&body).map_err(|e| e.to_string())?,
        &format!("jurors of hire {hid} epoch {epoch}"),
    )?;
    let n = readers.len();
    done.extend(readers.into_iter().map(|(j, _)| j));
    Ok(n)
}

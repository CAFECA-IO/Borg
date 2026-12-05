//! droned 的陪審值勤（PLAN §9.6.4；CHAIN.md §4.10；M6 第 2 段）。規則在 `borg_mind::jury`，判斷在 Kernel。
//!
//! 每次同步（`droned run` 每 `chain.jury_poll_s` 秒，或 `droned jury`）：
//! 1. **發現**：從游標往後讀新案件（`caseOf`），還沒結案的放進觀察清單（`state/jury/state.json`）；觀察清單
//!    每次重讀，所以迴避後被補上的席次也看得到。
//! 2. **交給 Kernel**：自己被抽中、還沒投票、期限未到的案件寫進 `state/jury/inbox/<案件>.toml`：抽樣審核附上
//!    單元原文（依 `UnitClaimed` 找到貢獻者的資料集倉庫與 commit）與貢獻者其他單元的問題。
//! 3. **迴避**：Kernel 寫的 `state/jury/recuse/<案件>` → `recuse`（免費；協定重抽一位）。
//! 4. **投票**：Kernel 收下的結論 `state/jury/verdicts/<案件>.md` → `attest`（押 `jury.bond`），再把結論公開在
//!    自己的資料集倉庫 `attests/<案件>.md`。期限已過或已不是陪審時移到 `verdicts/failed/`；其他錯誤（例如
//!    餘額不夠押金）留到下一次。
//! 5. **推進與結案**：投過票的案件可以決定時 `finalizeCase`、上訴期過後 `closeCase`（押金退回、計分）；
//!    結案後寫 `state/jury/results/<案件>.toml` 給 Kernel，移出觀察清單。

use crate::genome::git;
use crate::units::{publish, DATASET_REPO};
use borg_chain::rpc::{key_from_hex, CaseInfo, RpcChain, CASE_AUDIT, WEI_PER_MICRO};
use borg_chain::Chain;
use borg_mind::jury::{Case, Closed};
use borg_vinculum::chain::Vinculum;
use borg_vinculum::local::Local;
use borg_vinculum::remote::Remote;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const STATUS_OPEN: u8 = 1;
const STATUS_DECIDED: u8 = 2;
const STATUS_CLOSED: u8 = 3;
/// 比對近似重複時最多讀的其他單元數。
const OTHERS_MAX: usize = 200;

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    /// 下一個要讀的案件編號。
    next: u64,
    /// 還沒結案、可能和自己有關的案件。
    watch: Vec<u64>,
}

fn jury(root: &Path) -> PathBuf {
    root.join("state").join("jury")
}

fn load(root: &Path) -> State {
    std::fs::read_to_string(jury(root).join("state.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save(root: &Path, s: &State) -> Result<(), String> {
    let dir = jury(root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join("state.json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(s).map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dir.join("state.json")).map_err(|e| e.to_string())
}

fn exists_any(root: &Path, case: u64) -> bool {
    let j = jury(root);
    [
        format!("inbox/{case}.toml"),
        format!("cases/{case}.toml"),
        format!("recuse/{case}"),
        format!("recuse/sent/{case}"),
        format!("verdicts/{case}.md"),
        format!("verdicts/sent/{case}.md"),
        format!("verdicts/failed/{case}.md"),
    ]
    .iter()
    .any(|p| j.join(p).exists())
}

/// 取單元原文與貢獻者其他單元的問題：(原文, 貢獻者, commit, 其他) 或取不到的原因。
type Fetched = (String, String, String, Vec<(String, String)>);

fn fetch_unit(
    root: &Path,
    chain: &RpcChain,
    chain_url: &str,
    key_hex: &str,
    unit: &[u8; 32],
) -> Result<Fetched, String> {
    let (who, _repo, commit) = chain
        .unit_claim(unit)
        .map_err(|e| e.to_string())?
        .ok_or("沒有找到這個單元的認領紀錄")?;
    let who_hex = borg_chain::eth::addr_hex(&who);
    let commit_hex = hex::encode(commit);
    let dir = jury(root)
        .join("repos")
        .join(who_hex.trim_start_matches("0x"));
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        git(
            &dir,
            &[],
            &["init", "-q", "--object-format=sha256", "-b", "main"],
            None,
        )?;
    }
    let remote = Remote::new(
        Vinculum::new(
            RpcChain::connect(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?,
        ),
        who,
        DATASET_REPO,
        None,
    );
    let mut local = Local::open(&dir.join(".git"))?;
    remote.fetch(&mut local)?;
    let id = hex::encode(unit);
    let md = git(
        &dir,
        &[],
        &["show", &format!("{commit_hex}:units/{id}.md")],
        None,
    )
    .map_err(|e| {
        format!(
            "資料集倉庫的 commit {} 裡沒有這個單元：{e}",
            &commit_hex[..12]
        )
    })?;
    let names = git(
        &dir,
        &[],
        &["ls-tree", "--name-only", &commit_hex, "units/"],
        None,
    )
    .unwrap_or_default();
    let mut others = Vec::new();
    for n in names.lines().take(OTHERS_MAX) {
        let Some(other) = n.strip_prefix("units/").and_then(|x| x.strip_suffix(".md")) else {
            continue;
        };
        if other == id {
            continue;
        }
        if let Ok(t) = git(&dir, &[], &["show", &format!("{commit_hex}:{n}")], None) {
            if let Ok(u) = borg_mind::unit::Unit::parse(&t) {
                others.push((other.to_owned(), u.question));
            }
        }
    }
    Ok((md, who_hex, commit_hex, others))
}

/// 一次同步；回傳做了什麼（給 log）。
pub fn sync(root: &Path, chain_url: &str, key_hex: &str) -> Result<Vec<String>, String> {
    let chain = RpcChain::connect(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?;
    let me = chain.address();
    let mut st = load(root);
    let mut log = Vec::new();
    // 1. 發現新案件
    let mut id = st.next.max(1);
    while let Some(c) = chain.case_of(id).map_err(|e| e.to_string())? {
        if c.status != STATUS_CLOSED && !st.watch.contains(&id) {
            st.watch.push(id);
        }
        id += 1;
    }
    st.next = id;
    save(root, &st)?;
    let height = chain.height();
    let bond_base = chain.param("jury.bond").map_err(|e| e.to_string())?;
    // 3. 迴避
    let recuse = jury(root).join("recuse");
    for (case, path) in numbered(&recuse, "") {
        match chain.recuse(case) {
            Ok(()) => {
                log.push(format!("recused case {case}"));
                move_to(&path, "sent")?;
            }
            Err(e) => {
                log.push(format!("recuse case {case}: {e}"));
                if gone(&e.to_string()) {
                    move_to(&path, "failed")?;
                }
            }
        }
    }
    // 4. 投票
    let verdicts = jury(root).join("verdicts");
    for (case, path) in numbered(&verdicts, "md") {
        let md = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let option = md
            .lines()
            .find_map(|l| l.strip_prefix("verdict = "))
            .map(|v| v.trim_matches('"'))
            .and_then(|v| match v {
                "accept" => Some(1u8),
                "reject" => Some(2),
                "flag" => Some(3),
                _ => None,
            });
        let Some(option) = option else {
            move_to(&path, "failed")?;
            continue;
        };
        match chain.attest(case, option) {
            Ok(()) => {
                log.push(format!("attested case {case}: {option}"));
                move_to(&path, "sent")?;
                // 結論公開在自己的資料集倉庫（失敗不影響投票）
                if let Err(e) = publish(
                    root,
                    chain_url,
                    key_hex,
                    &format!("attests/{case}.md"),
                    &md,
                    &format!("attest {case}"),
                ) {
                    log.push(format!("publish attest {case}: {e}"));
                }
            }
            Err(e) => {
                log.push(format!("attest case {case}: {e}"));
                if gone(&e.to_string()) {
                    move_to(&path, "failed")?;
                }
            }
        }
    }
    // 2、5. 觀察中的案件
    let mut keep = Vec::new();
    for case in st.watch.clone() {
        let Some(c) = chain.case_of(case).map_err(|e| e.to_string())? else {
            continue;
        };
        let seat = c.seat(&me);
        if c.status == STATUS_CLOSED {
            if let Some((i, _)) = seat {
                write_closed(root, &c, i)?;
            }
            continue;
        }
        keep.push(case);
        match seat {
            Some((_, false)) if c.status == STATUS_OPEN && height <= c.deadline => {
                if !exists_any(root, case) {
                    let bond = bond_base << (c.level.saturating_sub(1) as u32);
                    write_inbox(root, &chain, (chain_url, key_hex), &c, height, bond)?;
                    log.push(format!("case {case} for the kernel"));
                }
            }
            Some((_, true)) => {
                // 推進：可以決定就決定，上訴期過後結案（試算會成功才送出）
                let moved = if c.status == STATUS_OPEN {
                    chain.finalize_case(case).unwrap_or(false)
                } else if c.status == STATUS_DECIDED && c.level < 3 {
                    chain.close_case(case).unwrap_or(false)
                } else {
                    false
                };
                if moved {
                    log.push(format!("advanced case {case}"));
                }
            }
            _ => {}
        }
    }
    // 上一級的結案會連帶關閉下一級：結案的狀態在下一次同步讀到
    st.watch = keep;
    save(root, &st)?;
    Ok(log)
}

fn write_inbox(
    root: &Path,
    chain: &RpcChain,
    (chain_url, key_hex): (&str, &str),
    c: &CaseInfo,
    height: u64,
    bond_wei: u128,
) -> Result<(), String> {
    let mut case = Case {
        case: c.id,
        kind: c.kind,
        level: c.level,
        subject: hex::encode(c.subject),
        deadline: c.deadline,
        height,
        bond: (bond_wei / WEI_PER_MICRO) as u64,
        ..Default::default()
    };
    if c.kind == CASE_AUDIT {
        match fetch_unit(root, chain, chain_url, key_hex, &c.subject) {
            Ok((md, who, commit, others)) => {
                case.unit = md;
                case.contributor = who;
                case.commit = commit;
                case.others = others;
            }
            Err(e) => case.fetch_error = e,
        }
    }
    let dir = jury(root).join("inbox");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{}.tmp", c.id));
    std::fs::write(&tmp, case.to_toml()).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, dir.join(format!("{}.toml", c.id))).map_err(|e| e.to_string())
}

fn write_closed(root: &Path, c: &CaseInfo, seat: usize) -> Result<(), String> {
    let dir = jury(root).join("results");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let r = Closed {
        case: c.id,
        vote: c.votes.get(seat).copied().unwrap_or(0),
        outcome: if c.final_outcome != 0 {
            c.final_outcome
        } else {
            c.outcome
        },
    };
    std::fs::write(dir.join(format!("{}.toml", c.id)), r.to_toml()).map_err(|e| e.to_string())
}

/// 鏈的回覆表示這件事已經不可能做到（不用再試）。
fn gone(e: &str) -> bool {
    [
        "deadline has passed",
        "not a juror",
        "not open",
        "already attested",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// 目錄裡以案件編號命名的檔案（`ext` 空字串表示沒有副檔名）。
fn numbered(dir: &Path, ext: &str) -> Vec<(u64, PathBuf)> {
    let mut v: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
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

fn move_to(path: &Path, sub: &str) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new(".")).join(sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::rename(path, dir.join(path.file_name().unwrap_or_default())).map_err(|e| e.to_string())
}

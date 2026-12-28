//! Info: (20261219 - Luphia)
//! 送出 `state/outbox/` 的訓練資料單元（PLAN §9.6.2；CHAIN.md §4.2；M5 第 2 步）。
//!
//! 每個單元：
//! 1. **承諾**：`promise(keccak256(unit ‖ 自己))`，等下一個區塊。
//! 2. **指定**：讀鏈上信標指定的 Collective Locutus（`frontierLocutus`）。和單元裡前沿檢查問過的營運者不同
//!    時不送出，移到 `outbox/recheck/` 並寫下指定的營運者（`<單元>.designated`）；Kernel 睡眠時依指定重做
//!    前沿檢查（`Kernel::recheck_units`），合格就放回 outbox，下次送出時接著做（承諾不用重送）。
//! 3. **推送**：把單元寫進自己的公開資料集倉庫 `borg://<自己>/dataset`（`units/<單元>.md`），push。
//! 4. **認領**：`claimFrontier`（模板、前沿檢查紀錄的雜湊、問過的營運者、申報的查詢費）。成功後移到
//!    `outbox/sent/`。成熟期的入門練習（`kind: starter`）跳過第 2 步，以一般的 `claim` 認領。
//!
//! 進度寫在 `outbox/<單元>.state`（`promised`），中斷後重跑會接著做。

use crate::genome::git;
use borg_chain::rpc::{key_from_hex, WEI_PER_MICRO};
use borg_chain::{Chain, RpcChain};
use borg_mind::unit::Unit;
use borg_vinculum::chain::{repo_id, Vinculum, REPO_DATASET};
use borg_vinculum::local::Local;
use borg_vinculum::remote::{CreateAs, Remote, Update};
use std::path::{Path, PathBuf};

pub const DATASET_REPO: &str = "dataset";

/// Info: (20261219 - Luphia) 一個單元的送出結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Sent {
        unit: String,
        commit: String,
    },
    /// Info: (20261219 - Luphia) 鏈上指定的 Locutus 與前沿檢查問過的不同：要重做前沿檢查。
    Recheck {
        unit: String,
    },
    Failed {
        unit: String,
        why: String,
    },
}

fn w32(hex_id: &str) -> Result<[u8; 32], String> {
    hex::decode(hex_id)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(|| format!("{hex_id}: not a 32-byte hex id"))
}

/// Info: (20261219 - Luphia) `keccak256(unit ‖ contributor)`（與協定的 `vinculum::commitment` 相同）。
pub fn commitment(unit: &[u8; 32], me: &[u8; 20]) -> [u8; 32] {
    let mut b = unit.to_vec();
    b.extend_from_slice(me);
    borg_chain::eth::keccak(&b)
}

/// Info: (20261219 - Luphia) 模板鍵（16 個十六進位字元）在鏈上的 32 位元組形式。
pub fn template_word(t: &str) -> [u8; 32] {
    borg_types::sha256(t.as_bytes()).0
}

/// Info: (20261219 - Luphia) 前沿檢查紀錄的雜湊（標頭中 `frontier` 的 TOML）。
pub fn record_hash(u: &Unit) -> [u8; 32] {
    #[derive(serde::Serialize)]
    struct R<'a> {
        frontier: &'a [borg_mind::unit::Attempt],
    }
    let t = toml::to_string(&R {
        frontier: &u.header.frontier,
    })
    .unwrap_or_default();
    borg_types::sha256(t.as_bytes()).0
}

fn wait_next_block(chain: &RpcChain, after: u64) -> Result<(), String> {
    for _ in 0..120 {
        if chain.height() > after {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err("the chain did not produce a block within a minute".into())
}

fn move_to(path: &Path, sub: &str) -> Result<(), String> {
    let dir = path.parent().unwrap_or(Path::new(".")).join(sub);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::rename(path, dir.join(path.file_name().unwrap_or_default())).map_err(|e| e.to_string())
}

/// Info: (20261219 - Luphia)
/// 把一個檔案寫進自己的公開資料集倉庫 `borg://<自己>/dataset`（沒有就建立）並推送；回傳 HEAD。
/// 單元放 `units/`，陪審的結論放 `attests/`。
pub fn publish(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    rel: &str,
    content: &str,
    message: &str,
) -> Result<String, String> {
    publish_to(
        root,
        chain_url,
        key_hex,
        (DATASET_REPO, REPO_DATASET, "per-unit"),
        rel,
        content,
        message,
    )
}

/// Info: (20261219 - Luphia) 寫進自己的公開倉庫 `borg://<自己>/<名稱>`（本機在 `state/<名稱>`）並推送；回傳 HEAD。
pub fn publish_to(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    (repo, kind, license): (&str, u8, &str),
    rel: &str,
    content: &str,
    message: &str,
) -> Result<String, String> {
    let dir = root.join("state").join(repo);
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        git(
            &dir,
            &[],
            &["init", "-q", "--object-format=sha256", "-b", "main"],
            None,
        )?;
    }
    let path = dir.join(rel);
    std::fs::create_dir_all(path.parent().unwrap_or(&dir)).map_err(|e| e.to_string())?;
    std::fs::write(&path, content).map_err(|e| e.to_string())?;
    git(&dir, &[], &["add", rel], None)?;
    if !git(&dir, &[], &["status", "--porcelain"], None)?.is_empty() {
        git(&dir, &[], &["commit", "-q", "-m", message], None)?;
    }
    let head = git(&dir, &[], &["rev-parse", "HEAD"], None)?;
    let chain =
        crate::connect_drone(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?;
    let me = chain.address();
    let remote = Remote::new(Vinculum::new(chain), me, repo, None);
    let mut local = Local::open(&dir.join(".git"))?;
    remote.push(
        &mut local,
        &[Update {
            src: Some("refs/heads/main".into()),
            dst: "refs/heads/main".into(),
            force: false,
        }],
        Some(&CreateAs {
            kind,
            private: false,
            license: license.into(),
        }),
    )?;
    Ok(head.trim().to_owned())
}

/// Info: (20261219 - Luphia)
/// 取回別人的公開倉庫 `borg://<owner>/<名稱>`（本機在 `state/peer-repos/<owner>/<名稱>`）；回傳本機目錄與遠端
/// main 的 commit（倉庫是空的時 None）。
pub fn fetch_public(
    root: &Path,
    chain_url: &str,
    key_hex: &str,
    owner: &[u8; 20],
    repo: &str,
) -> Result<(PathBuf, Option<String>), String> {
    let dir = root
        .join("state")
        .join("peer-repos")
        .join(hex::encode(owner))
        .join(repo);
    if !dir.join(".git").exists() {
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        git(
            &dir,
            &[],
            &["init", "-q", "--object-format=sha256", "-b", "main"],
            None,
        )?;
    }
    let chain =
        crate::connect_drone(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?;
    let remote = Remote::new(Vinculum::new(chain), *owner, repo, None);
    let mut local = Local::open(&dir.join(".git"))?;
    remote.fetch(&mut local)?;
    let head = remote
        .list(local.format)?
        .into_iter()
        .find(|(n, _)| n == "refs/heads/main")
        .map(|(_, h)| hex::encode(h));
    Ok((dir, head))
}

/// Info: (20261219 - Luphia) 送出 outbox 裡的所有單元。
pub fn submit(root: &Path, chain_url: &str, key_hex: &str) -> Result<Vec<Outcome>, String> {
    let outbox = root.join("state").join("outbox");
    let mut files: Vec<PathBuf> = std::fs::read_dir(&outbox)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md"))
        .collect();
    files.sort();
    let mut out = Vec::new();
    for f in files {
        let name = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match submit_one(root, chain_url, key_hex, &f) {
            Ok(o) => out.push(o),
            Err(why) => out.push(Outcome::Failed { unit: name, why }),
        }
    }
    Ok(out)
}

fn submit_one(root: &Path, chain_url: &str, key_hex: &str, f: &Path) -> Result<Outcome, String> {
    let md = std::fs::read_to_string(f).map_err(|e| e.to_string())?;
    let u = Unit::parse(&md)?;
    if u.hash() != u.header.unit {
        return Err("the unit's hash does not match its content".into());
    }
    let unit = w32(&u.header.unit)?;
    let chain =
        crate::connect_drone(chain_url, key_from_hex(key_hex)?).map_err(|e| e.to_string())?;
    let me = chain.address();
    let vin = Vinculum::new(chain);
    let c = commitment(&unit, &me);
    // Info: (20261219 - Luphia) 1. 承諾
    let state = f.with_extension("state");
    if !state.exists() {
        let h = vin.chain.height();
        vin.promise(&c)?;
        std::fs::write(&state, "promised\n").map_err(|e| e.to_string())?;
        wait_next_block(&vin.chain, h + 1)?;
    }
    let starter = u.header.kind == borg_mind::unit::STARTER;
    // Info: (20261219 - Luphia) 2. 指定（入門練習沒有前沿檢查，跳過）
    let mut want: Vec<String> = vin
        .frontier_locutus(&c)?
        .iter()
        .map(|a| borg_chain::eth::addr_hex(a).to_lowercase())
        .collect();
    want.sort();
    let mut asked: Vec<String> = u
        .header
        .frontier
        .iter()
        .map(|a| a.operator.to_lowercase())
        .filter(|o| !o.is_empty())
        .collect();
    asked.sort();
    asked.dedup();
    if starter {
        want.clear();
    } else if want.is_empty() {
        return Err("no Locutus serving the Collective model is designated yet".into());
    }
    if !starter && asked != want {
        // Info: (20261219 - Luphia) Kernel 依鏈上的指定重做前沿檢查（睡眠時，`Kernel::recheck_units`）；單元編號與承諾不變
        let dir = f.parent().unwrap_or(root).join("recheck");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        std::fs::write(
            dir.join(format!("{}.designated", u.header.unit)),
            want.join("\n") + "\n",
        )
        .map_err(|e| e.to_string())?;
        move_to(f, "recheck")?;
        let _ = std::fs::rename(&state, dir.join(state.file_name().unwrap_or_default()));
        return Ok(Outcome::Recheck {
            unit: u.header.unit.clone(),
        });
    }
    // Info: (20261219 - Luphia) 3. 推送到資料集倉庫
    let head = publish(
        root,
        chain_url,
        key_hex,
        &format!("units/{}.md", u.header.unit),
        &md,
        &format!("unit {}", &u.header.unit[..16]),
    )?;
    // Info: (20261219 - Luphia) 4. 認領（入門練習用一般認領；成熟期過後鏈會要求前沿檢查而拒收）
    if starter {
        vin.claim(&repo_id(&me, DATASET_REPO), &unit, &w32(head.trim())?)?;
        move_to(f, "sent")?;
        let _ = std::fs::remove_file(&state);
        return Ok(Outcome::Sent {
            unit: u.header.unit.clone(),
            commit: head.trim().to_owned(),
        });
    }
    let ops: Vec<[u8; 20]> = want
        .iter()
        .map(|o| {
            hex::decode(o.trim_start_matches("0x"))
                .ok()
                .and_then(|v| v.try_into().ok())
                .ok_or_else(|| format!("{o}: not an address"))
        })
        .collect::<Result<_, _>>()?;
    vin.claim_frontier(
        &repo_id(&me, DATASET_REPO),
        &unit,
        &w32(head.trim())?,
        &template_word(&u.header.template),
        &record_hash(&u),
        &ops,
        u.header.frontier_cost as u128 * WEI_PER_MICRO,
    )?;
    move_to(f, "sent")?;
    let _ = std::fs::remove_file(&state);
    Ok(Outcome::Sent {
        unit: u.header.unit.clone(),
        commit: head.trim().to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commitment_and_template_words_are_stable() {
        let c = commitment(&[1; 32], &[2; 20]);
        assert_eq!(c, commitment(&[1; 32], &[2; 20]));
        assert_ne!(c, commitment(&[1; 32], &[3; 20]));
        assert_ne!(template_word("aaaa"), template_word("aaab"));
    }
}

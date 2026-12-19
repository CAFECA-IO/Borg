//! Info: (20261219 - Luphia)
//! 隱私掃描在 Kernel 的部分（PLAN §6.7；規則在 `borg_mind::privacy`）。
//!
//! 主人資料的來源：主人或雇主交辦的請求，以及讀過 `fs.allow` 授權路徑的步驟的輸出。秘密：Pool 的
//! secret 值。發問（`ask_remote`，之後的 Hive 發文與分享）送出前都要通過。

use crate::task::TaskState;
use crate::Kernel;
use borg_mind::privacy::{scan, Finding, Sources};

impl Kernel {
    /// Info: (20261219 - Luphia) 這個任務的主人資料來源。
    pub(crate) fn owner_data(&self, state: &TaskState) -> Vec<String> {
        let mut v = Vec::new();
        if state.from == "owner" || borg_mind::hire::is_employer(&state.from) {
            v.push(state.request.clone());
        }
        let grants: Vec<String> = self
            .engine
            .as_ref()
            .map(|e| {
                e.fs_grants()
                    .iter()
                    .map(|g| {
                        let p = g.pattern.trim();
                        p.strip_suffix("/**")
                            .or_else(|| p.strip_suffix("/*"))
                            .unwrap_or(p)
                            .to_owned()
                    })
                    .filter(|p| p.len() > 2)
                    .collect()
            })
            .unwrap_or_default();
        let home = std::env::var("HOME").unwrap_or_default();
        for r in state.visible() {
            let (Some(a), Some(o)) = (r.action.as_deref(), r.observation.as_deref()) else {
                continue;
            };
            let touches = grants.iter().any(|g| {
                a.contains(g.as_str())
                    || g.strip_prefix("~/").is_some_and(|rest| {
                        !home.is_empty() && a.contains(&format!("{home}/{rest}"))
                    })
            });
            if touches {
                v.push(o.to_owned());
            }
        }
        v
    }

    /// Info: (20261219 - Luphia) 掃描要送出的文字。
    pub fn privacy_scan(&self, state: &TaskState, text: &str) -> Vec<Finding> {
        let owner = self.owner_data(state);
        let src = Sources {
            owner: owner.iter().map(String::as_str).collect(),
            secrets: self.pool.vault.values().collect(),
        };
        scan(text, &src)
    }
}

//! Info: (20261219 - Luphia)
//! 互動記憶與互動姿態在 Kernel 的部分（PLAN §6.5；規則在 `borg_mind::peers`）。
//!
//! - **紀錄**：往來的結果以 `Interaction` 事件寫進日誌（委託的結算、陪審判決、Locutus 的懷疑由各自的流程
//!   呼叫 [`Kernel::record_interaction`]）。
//! - **快取**：`<state>/cache/peers.db`（JSON）是日誌的快取視圖，記下已累計到的事件序號，之後只累計新的
//!   事件；檔案不見或序號對不上就從日誌重建。本機日誌只留 30 天後，較舊部分的彙總隨 Vinculum 的推送保存
//!   （M5），重建時先載入那份彙總。
//! - **姿態**：別的 Borg 交辦的任務（`from = peer:<地址>`）開始時，Kernel 算出姿態與曝險上限，以 `Stage`
//!   事件（`peer`）記下並放進上下文標頭；陪審任務不放。
//! - 遠期想像的「關係」存量讀 [`Kernel::peer_spent`]（對方過去實際付出的 nanite）。

use crate::{Kernel, KernelError};
use borg_events::EventBody;
use borg_mind::peers::{self as pm, Peers, Situation};
use borg_types::NANITE;

/// Info: (20261219 - Luphia) 別的 Borg 交辦的任務的 `from` 前綴。
pub const PEER_FROM: &str = "peer:";
/// Info: (20261219 - Luphia) 放對象摘要的 `Stage` 名稱。
pub const PEER_STAGE: &str = "peer";

impl Kernel {
    fn peers_path(&self) -> std::path::PathBuf {
        self.cfg.state_dir.join("cache/peers.db")
    }

    /// Info: (20261219 - Luphia) 記一次往來。
    pub fn record_interaction(
        &mut self,
        now: u64,
        task: Option<&str>,
        peer: &str,
        outcome: &str,
        amount: u64,
        paid: u64,
    ) -> Result<(), KernelError> {
        if ![pm::SUCCESS, pm::FAILURE, pm::BAD_FAITH, pm::SUSPECT].contains(&outcome) {
            return Err(KernelError::Invalid(format!("bad outcome {outcome}")));
        }
        self.log.append(
            now,
            task,
            EventBody::Interaction {
                peer: peer.to_owned(),
                outcome: outcome.to_owned(),
                amount,
                paid,
            },
        )?;
        Ok(())
    }

    /// Info: (20261219 - Luphia) 從日誌重建全部紀錄（不讀快取）。
    pub fn peers_rebuild(&self) -> Peers {
        self.peers_fold(Peers::default())
    }

    fn peers_fold(&self, mut p: Peers) -> Peers {
        let mut last_ts = 0;
        let from = p.seq;
        for e in self.log.events().iter().filter(|e| e.seq >= from) {
            if let EventBody::Interaction {
                peer,
                outcome,
                amount,
                paid,
            } = &e.body
            {
                p.add(e.ts, peer, outcome, *amount, *paid);
            }
            p.seq = e.seq + 1;
            last_ts = e.ts;
        }
        if last_ts > 0 {
            p.prune(last_ts);
        }
        p
    }

    /// Info: (20261219 - Luphia) 目前的紀錄：讀快取、累計新的事件後寫回；快取不見或對不上日誌就重建。
    pub fn peers(&self) -> Peers {
        let path = self.peers_path();
        let cached: Option<Peers> = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .filter(|p: &Peers| p.seq <= self.log.len() as u64);
        let p = self.peers_fold(cached.unwrap_or_default());
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(b) = serde_json::to_vec(&p) {
            let _ = std::fs::write(&path, b);
        }
        p
    }

    /// Info: (20261219 - Luphia) 交辦者過去在自己身上實際付出的 nanite（遠期想像的「關係」；不是 `peer:` 的交辦者是 0）。
    pub(crate) fn peer_spent(&self, from: &str) -> f64 {
        let Some(peer) = from.strip_prefix(PEER_FROM) else {
            return 0.0;
        };
        self.peers()
            .peers
            .get(peer)
            .map_or(0.0, |r| r.paid as f64 / NANITE as f64)
    }

    /// Info: (20261219 - Luphia) 個性（`mind/creed.md`）：(耐心 30–180 天, 寬恕 1–3)；沒寫就用設定的預設值。
    pub fn character(&self) -> (f64, usize) {
        let creed =
            std::fs::read_to_string(self.cfg.genome_dir.join("mind/creed.md")).unwrap_or_default();
        let patience = pm::creed_number(&creed, "patience")
            .unwrap_or(self.cfg.foresight.patience)
            .clamp(30.0, 180.0);
        let forgive = pm::creed_number(&creed, "forgive")
            .map_or(self.cfg.forgive, |f| f as usize)
            .clamp(1, 3);
        (patience, forgive)
    }

    /// Info: (20261219 - Luphia) 和 `peer` 往來的姿態與曝險上限（micro-nanite）。
    pub fn peer_limit(&self, now: u64, peer: &str, s: &Situation) -> (pm::Stance, u64) {
        let p = self.peers();
        let fee = (self.cfg.foresight.regen_fee * NANITE as f64) as u64;
        pm::stance(p.peers.get(peer), s, now, self.character().1, fee)
    }

    /// Info: (20261219 - Luphia) 和 `peer` 往來的姿態與摘要。
    pub fn peer_stance(&self, now: u64, peer: &str, s: &Situation) -> (pm::Stance, String) {
        let p = self.peers();
        let r = p.peers.get(peer);
        let fee = (self.cfg.foresight.regen_fee * NANITE as f64) as u64;
        let (st, limit) = pm::stance(r, s, now, self.character().1, fee);
        (st, pm::summary(peer, r, st, limit, now))
    }

    /// Info: (20261219 - Luphia) 任務開始時：別的 Borg 交辦的任務記下對象摘要（之後每一步放進上下文標頭）。
    pub(crate) fn note_peer(&mut self, now: u64, id: &str, from: &str) -> Result<(), KernelError> {
        let Some(peer) = from.strip_prefix(PEER_FROM) else {
            return Ok(());
        };
        let (_, text) = self.peer_stance(now, peer, &Situation::default());
        let report = self.blobs.put(text.as_bytes())?;
        self.log.append(
            now,
            Some(id),
            EventBody::Stage {
                name: PEER_STAGE.into(),
                report,
            },
        )?;
        Ok(())
    }
}

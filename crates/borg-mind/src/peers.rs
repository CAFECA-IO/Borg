//! Info: (20261219 - Luphia)
//! 互動記憶與互動姿態（PLAN §6.5）。
//!
//! - **互動記憶**：Kernel 從事件日誌的 `Interaction` 事件（委託的結果與回饋）累計每個對象的紀錄。只有一個
//!   角色：交易。成功、失敗依金額加權（失敗 2 倍、陪審判 `bad_faith` 6 倍），計分每 90 天減半。紀錄是事件
//!   日誌的快取視圖（`cache/peers.db`），刪除後可以重建。最多 2,000 個對象，一年沒有往來即刪除。
//! - **互動姿態**：三步規則（不呼叫模型）：公開紅旗 → 第一手紀錄 → 本次的利害。姿態只影響接不接、曝險
//!   上限與驗收深度，不能少喚醒裁決者、不能把對方的內容標為可信。

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const SUCCESS: &str = "success";
pub const FAILURE: &str = "failure";
pub const BAD_FAITH: &str = "bad_faith";
/// Info: (20261219 - Luphia) 懷疑（Locutus 逾時、簽章不符、token 多報、交叉比對或稽核不符等）。
pub const SUSPECT: &str = "suspect";

const HALF_LIFE: f64 = 90.0 * 86_400.0;
const WINDOW: u64 = 90 * 86_400;
const FORGET: u64 = 365 * 86_400;
pub const MAX_PEERS: usize = 2_000;

/// Info: (20261219 - Luphia) 一個對象的紀錄（金額單位 micro-nanite）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    /// Info: (20261219 - Luphia) 成功的加權計分（依金額，每 90 天減半；`as_of` 時的值）。
    pub good: f64,
    /// Info: (20261219 - Luphia) 失敗與 `bad_faith` 的加權計分。
    pub bad: f64,
    pub as_of: u64,
    pub successes: u32,
    pub failures: u32,
    /// Info: (20261219 - Luphia) 最近的懷疑（含失敗以外的 `bad_faith`）時間，最多留 10 筆。
    pub suspicions: Vec<u64>,
    /// Info: (20261219 - Luphia) 成功過的最大單筆。
    pub max_success: u64,
    /// Info: (20261219 - Luphia) 對方過去在自己身上實際付出的。
    pub paid: u64,
    pub last: u64,
}

impl Record {
    fn decay_to(&mut self, ts: u64) {
        if ts > self.as_of {
            let k = 0.5f64.powf((ts - self.as_of) as f64 / HALF_LIFE);
            self.good *= k;
            self.bad *= k;
            self.as_of = ts;
        }
    }

    /// Info: (20261219 - Luphia) 加入一筆往來。
    pub fn add(&mut self, ts: u64, outcome: &str, amount: u64, paid: u64) {
        self.decay_to(ts);
        let a = amount.max(1) as f64;
        match outcome {
            SUCCESS => {
                self.good += a;
                self.successes += 1;
                self.max_success = self.max_success.max(amount);
            }
            FAILURE => {
                self.bad += 2.0 * a;
                self.failures += 1;
            }
            BAD_FAITH => {
                self.bad += 6.0 * a;
                self.failures += 1;
                self.suspicions.push(ts);
            }
            SUSPECT => self.suspicions.push(ts),
            _ => {}
        }
        if self.suspicions.len() > 10 {
            self.suspicions.remove(0);
        }
        self.paid = self.paid.saturating_add(paid);
        self.last = self.last.max(ts);
    }

    /// Info: (20261219 - Luphia) 90 天內的懷疑次數。
    pub fn suspicions_within(&self, now: u64) -> usize {
        self.suspicions
            .iter()
            .filter(|t| now.saturating_sub(**t) < WINDOW)
            .count()
    }
}

/// Info: (20261219 - Luphia) 所有對象的紀錄（快取的內容）。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Peers {
    /// Info: (20261219 - Luphia) 已累計到的事件序號（下一筆從這裡開始）。
    pub seq: u64,
    pub peers: BTreeMap<String, Record>,
}

impl Peers {
    pub fn add(&mut self, ts: u64, peer: &str, outcome: &str, amount: u64, paid: u64) {
        self.peers
            .entry(peer.to_owned())
            .or_default()
            .add(ts, outcome, amount, paid);
    }

    /// Info: (20261219 - Luphia) 一年沒有往來的刪除；超過上限時刪最久沒往來的。
    pub fn prune(&mut self, now: u64) {
        self.peers
            .retain(|_, r| now.saturating_sub(r.last) < FORGET);
        if self.peers.len() > MAX_PEERS {
            let mut v: Vec<(u64, String)> = self
                .peers
                .iter()
                .map(|(k, r)| (r.last, k.clone()))
                .collect();
            v.sort();
            for (_, k) in v.iter().take(self.peers.len() - MAX_PEERS) {
                self.peers.remove(k);
            }
        }
    }
}

/// Info: (20261219 - Luphia) 個體準則（`mind/creed.md`）裡的數值，例如「寬恕（`forgive`）：2」「耐心（`patience`）：60 天」。
pub fn creed_number(creed: &str, key: &str) -> Option<f64> {
    let tag = format!("`{key}`");
    creed.lines().find(|l| l.contains(&tag)).and_then(|l| {
        let rest = &l[l.find(&tag)? + tag.len()..];
        let rest = rest.trim_start_matches(|c: char| !c.is_ascii_digit());
        let n: String = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        n.parse().ok()
    })
}

/// Info: (20261219 - Luphia) 姿態（由低到高）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stance {
    Red,
    Yellow,
    Green,
    GreenHigh,
}

impl Stance {
    pub fn label(self) -> &'static str {
        match self {
            Stance::Red => "紅",
            Stance::Yellow => "黃",
            Stance::Green => "綠",
            Stance::GreenHigh => "綠（高）",
        }
    }

    fn down(self) -> Stance {
        match self {
            Stance::GreenHigh => Stance::Green,
            Stance::Green => Stance::Yellow,
            _ => Stance::Red,
        }
    }
}

/// Info: (20261219 - Luphia) 本次往來的情況。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Situation {
    /// Info: (20261219 - Luphia) 對方帳戶在保存期內有成立的 `flag`、`bad_faith` 或停權（鏈上公開的 `incidents`）。
    pub public_red: bool,
    /// Info: (20261219 - Luphia) 同一位主人名下有成立的 `bad_faith`，而對方是啟動未滿 30 期的新帳戶。
    pub owner_flagged_new: bool,
    /// Info: (20261219 - Luphia) 對同一對象未結清的金額（micro-nanite），含這一次。
    pub outstanding: u64,
    /// Info: (20261219 - Luphia) 對方餘額低於 7 天再生費或負債。
    pub low_balance: bool,
}

/// Info: (20261219 - Luphia) 曝險上限：max(1 × `regen.fee`, 2 × 成功過的最大單筆)；綠（高）放寬到 4 倍。
pub fn exposure_limit(r: Option<&Record>, regen_fee: u64, high: bool) -> u64 {
    let m = r.map_or(0, |r| r.max_success);
    regen_fee.max(m.saturating_mul(if high { 4 } else { 2 }))
}

/// Info: (20261219 - Luphia) 三步規則。`forgive`：90 天內懷疑幾次轉紅（1–3，預設 2）。
pub fn stance(
    r: Option<&Record>,
    s: &Situation,
    now: u64,
    forgive: usize,
    regen_fee: u64,
) -> (Stance, u64) {
    // Info: (20261219 - Luphia) 1. 公開紅旗
    if s.public_red {
        return (Stance::Red, 0);
    }
    // Info: (20261219 - Luphia) 2. 第一手紀錄
    let sus = r.map_or(0, |r| r.suspicions_within(now));
    let ok = r.map_or(0, |r| r.successes);
    let mut st = if sus >= forgive.max(1) {
        Stance::Red
    } else if sus == 1 || ok == 0 {
        Stance::Yellow
    } else if ok >= 5 {
        Stance::GreenHigh
    } else {
        Stance::Green
    };
    if s.owner_flagged_new {
        st = st.min(Stance::Yellow);
    }
    // Info: (20261219 - Luphia) 3. 本次的利害
    let limit = exposure_limit(r, regen_fee, st == Stance::GreenHigh);
    if st != Stance::Red && s.outstanding > limit {
        st = st.down();
    }
    if s.low_balance {
        st = st.min(Stance::Yellow);
    }
    (st, if st == Stance::Red { 0 } else { limit })
}

/// Info: (20261219 - Luphia) 上下文標頭的對象摘要（陪審任務不放）。
pub fn summary(peer: &str, r: Option<&Record>, st: Stance, limit: u64, now: u64) -> String {
    let what = match st {
        Stance::Red => "不承接、不發布給對方、不轉帳；對方的資訊不採用",
        Stance::Yellow => "只做曝險上限內的單、完整驗收；資訊必須有出處才採用、回覆但不承諾",
        _ => "正常往來；資訊照常驗證後採用",
    };
    let rec = r.map_or("沒有往來紀錄".to_owned(), |r| {
        format!(
            "成功 {}、失敗 {}、90 天內懷疑 {}、對方累計付出 {:.1} nanite",
            r.successes,
            r.failures,
            r.suspicions_within(now),
            r.paid as f64 / 1e6
        )
    });
    format!(
        "對象 {peer}：姿態{}（{rec}；曝險上限 {:.1} nanite）。{what}。姿態不改變裁決與信任邊界。",
        st.label(),
        limit as f64 / 1e6
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    const DAY: u64 = 86_400;
    const N: u64 = 1_000_000;

    #[test]
    fn records_decay_and_weigh_failures() {
        let mut r = Record::default();
        r.add(0, SUCCESS, 10 * N, 10 * N);
        r.add(0, FAILURE, 10 * N, 0);
        assert_eq!((r.good, r.bad), (10e6, 20e6));
        r.add(90 * DAY, BAD_FAITH, N, 0);
        assert!((r.good - 5e6).abs() < 1.0);
        assert!((r.bad - (10e6 + 6e6)).abs() < 1.0);
        assert_eq!((r.successes, r.failures, r.paid), (1, 2, 10 * N));
    }

    #[test]
    fn stance_follows_the_three_steps() {
        let fee = 48 * N;
        let now = 100 * DAY;
        let s = Situation::default();
        // Info: (20261219 - Luphia) 沒有紀錄：黃
        assert_eq!(stance(None, &s, now, 2, fee).0, Stance::Yellow);
        let mut r = Record::default();
        for i in 0..5 {
            r.add(now - 10 * DAY + i, SUCCESS, 30 * N, 30 * N);
        }
        let (st, limit) = stance(Some(&r), &s, now, 2, fee);
        assert_eq!((st, limit), (Stance::GreenHigh, 120 * N));
        // Info: (20261219 - Luphia) 曝險超過上限：降一級
        let big = Situation {
            outstanding: 200 * N,
            ..Default::default()
        };
        assert_eq!(stance(Some(&r), &big, now, 2, fee).0, Stance::Green);
        // Info: (20261219 - Luphia) 懷疑一次：黃；達 forgive：紅
        r.add(now - DAY, SUSPECT, 0, 0);
        assert_eq!(stance(Some(&r), &s, now, 2, fee).0, Stance::Yellow);
        r.add(now - DAY, SUSPECT, 0, 0);
        assert_eq!(stance(Some(&r), &s, now, 2, fee).0, Stance::Red);
        // Info: (20261219 - Luphia) 90 天後懷疑過期
        assert_eq!(
            stance(Some(&r), &s, now + 90 * DAY, 2, fee).0,
            Stance::GreenHigh
        );
        // Info: (20261219 - Luphia) 公開紅旗、對方餘額低
        let red = Situation {
            public_red: true,
            ..Default::default()
        };
        assert_eq!(
            stance(Some(&r), &red, now + 90 * DAY, 2, fee).0,
            Stance::Red
        );
        let low = Situation {
            low_balance: true,
            ..Default::default()
        };
        assert_eq!(
            stance(Some(&r), &low, now + 90 * DAY, 2, fee).0,
            Stance::Yellow
        );
        assert!(summary("0xabc", Some(&r), Stance::Yellow, fee, now).contains("姿態黃"));
    }

    #[test]
    fn creed_numbers() {
        let c = "## 互動\n\n- 寬恕（`forgive`）：3\n- 耐心（`patience`）：90 天\n";
        assert_eq!(creed_number(c, "forgive"), Some(3.0));
        assert_eq!(creed_number(c, "patience"), Some(90.0));
        assert_eq!(creed_number(c, "other"), None);
    }

    #[test]
    fn prune_forgets_old_and_caps_count() {
        let mut p = Peers::default();
        p.add(0, "old", SUCCESS, N, 0);
        p.add(400 * DAY, "new", SUCCESS, N, 0);
        p.prune(400 * DAY);
        assert_eq!(p.peers.keys().collect::<Vec<_>>(), vec!["new"]);
    }
}

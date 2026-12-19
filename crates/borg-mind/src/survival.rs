//! Info: (20261219 - Luphia)
//! 生存監視器與風險承擔（PLAN §5.3、§7.4）：Kernel 每次心跳計算，不呼叫模型。
//!
//! | 指標 | 計算 | 警戒 |
//! |---|---|---|
//! | 生命續航 | （餘額 − 負債 ＋ 死亡線 ＋ 主人承諾的撥款）÷ 每天再生費 | < 7 天黃、< 2 天紅 |
//! | 收入缺口 | 最近幾期的淨變化（不含主人撥款） | 連續 3 期為負：黃 |
//! | 今日貢獻 | 已得分 ÷ 門檻、距結算的區塊數 | 允許貢獻、續航 < 7 天、剩不到 4,800 個區塊仍未達標：黃 |
//! | 待審風險 | 最近被判 `reject` 的比例 | > 10%：黃 |
//! | 連線 | 鏈或 Locutus 連不上的時間 | > 1 小時黃、> 6 小時紅 |
//! | 身體 | 磁碟 | 剩不到 1 GB：黃 |
//!
//! 財務：餘額分三區（儲備 = 7 天再生費、營運 = 再 7 天、冒險 = 其餘）；餘額低於儲備線時冬眠（停止花 nanite 的
//! 非必要行動）；每次投入以 ¼ Kelly 為上限。

use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) 警戒等級（由低到高）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Level {
    Green,
    Yellow,
    Red,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Level::Green => "green",
            Level::Yellow => "yellow",
            Level::Red => "red",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Level::Green => "綠",
            Level::Yellow => "黃",
            Level::Red => "紅",
        }
    }
    pub fn parse(s: &str) -> Option<Level> {
        match s {
            "green" => Some(Level::Green),
            "yellow" => Some(Level::Yellow),
            "red" => Some(Level::Red),
            _ => None,
        }
    }
}

/// Info: (20261219 - Luphia) 監視器的輸入（金額為 micro-nanite）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Inputs {
    pub balance: i128,
    pub debt: i128,
    pub regen_fee: i128,
    /// Info: (20261219 - Luphia) 死亡線（`regen.death_line`，預設 3 × 再生費）。
    pub death_line: i128,
    /// Info: (20261219 - Luphia) 主人承諾的撥款（尚未入帳）。
    pub pledged: i128,
    pub score_half: u64,
    pub score_needed_half: u64,
    pub blocks_left: u64,
    /// Info: (20261219 - Luphia) 主人指令允許貢獻（`data.contribute` 沒有被禁止）。
    pub contribute_allowed: bool,
    /// Info: (20261219 - Luphia) 最近幾期的淨變化（舊到新；不含主人撥款）。
    pub net_by_epoch: Vec<i128>,
    /// Info: (20261219 - Luphia) 最近被判 `reject` 的比例。
    pub reject_ratio: f64,
    /// Info: (20261219 - Luphia) 鏈或 Locutus 連不上多久（秒）。
    pub offline_secs: u64,
    pub disk_low: bool,
}

/// Info: (20261219 - Luphia) 三區餘額。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Zones {
    pub reserve: i128,
    pub operating: i128,
    pub risk: i128,
}

/// Info: (20261219 - Luphia) 監視器的結果。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub level: Level,
    /// Info: (20261219 - Luphia) 距離餓死還有幾天。
    pub runway_days: f64,
    pub reasons: Vec<String>,
    /// Info: (20261219 - Luphia) 冬眠：餘額低於儲備線，停止花 nanite 的非必要行動。
    pub hibernate: bool,
    /// Info: (20261219 - Luphia) 今天還沒達到貢獻門檻。
    pub contribution_short: bool,
    pub zones: Zones,
}

/// Info: (20261219 - Luphia) 儲備與營運各幾天的再生費。
pub const RESERVE_DAYS: i128 = 7;
/// Info: (20261219 - Luphia) 「今日貢獻」警戒：距結算剩不到這麼多區塊（約 8 小時）。
pub const CONTRIBUTION_BLOCKS: u64 = 4_800;

pub fn zones(balance: i128, regen_fee: i128) -> Zones {
    let b = balance.max(0);
    let reserve = b.min(RESERVE_DAYS * regen_fee);
    let operating = (b - reserve).min(RESERVE_DAYS * regen_fee);
    Zones {
        reserve,
        operating,
        risk: b - reserve - operating,
    }
}

pub fn assess(i: &Inputs) -> Status {
    let fee = i.regen_fee.max(1);
    let runway = (i.balance - i.debt + i.death_line + i.pledged) as f64 / fee as f64;
    let mut level = Level::Green;
    let mut reasons = Vec::new();
    let mut raise = |l: Level, why: String, level: &mut Level| {
        if l > *level {
            *level = l;
        }
        reasons.push(why);
    };
    if runway < 2.0 {
        raise(
            Level::Red,
            format!("生命續航 {runway:.1} 天（< 2）"),
            &mut level,
        );
    } else if runway < 7.0 {
        raise(
            Level::Yellow,
            format!("生命續航 {runway:.1} 天（< 7）"),
            &mut level,
        );
    }
    let n = i.net_by_epoch.len();
    if n >= 3 && i.net_by_epoch[n - 3..].iter().all(|x| *x < 0) {
        raise(
            Level::Yellow,
            "收入缺口：連續 3 期淨收入為負".into(),
            &mut level,
        );
    }
    let short = i.score_half < i.score_needed_half;
    if i.contribute_allowed && runway < 7.0 && short && i.blocks_left < CONTRIBUTION_BLOCKS {
        raise(
            Level::Yellow,
            format!(
                "今日貢獻 {:.1}／{:.1} 分，距結算剩 {} 個區塊",
                i.score_half as f64 / 2.0,
                i.score_needed_half as f64 / 2.0,
                i.blocks_left
            ),
            &mut level,
        );
    }
    if i.reject_ratio > 0.10 {
        raise(
            Level::Yellow,
            format!("待審風險：最近 {:.0}% 被判 reject", i.reject_ratio * 100.0),
            &mut level,
        );
    }
    if i.offline_secs > 6 * 3600 {
        raise(
            Level::Red,
            format!("連線中斷 {} 小時", i.offline_secs / 3600),
            &mut level,
        );
    } else if i.offline_secs > 3600 {
        raise(
            Level::Yellow,
            format!("連線中斷 {} 分鐘", i.offline_secs / 60),
            &mut level,
        );
    }
    if i.disk_low {
        raise(Level::Yellow, "身體：磁碟剩不到 1 GB".into(), &mut level);
    }
    Status {
        level,
        runway_days: runway,
        reasons,
        hibernate: i.balance - i.debt < RESERVE_DAYS * fee,
        contribution_short: short,
        zones: zones(i.balance - i.debt, fee),
    }
}

/// Info: (20261219 - Luphia) ¼ Kelly（`risk_appetite`）：成功機率 `p`、賠率 `b`（淨收益 ÷ 投入）時，最多投入冒險區的比例。
pub fn kelly_fraction(p: f64, b: f64, appetite: f64) -> f64 {
    if b <= 0.0 {
        return 0.0;
    }
    (appetite * (p * b - (1.0 - p)) / b).clamp(0.0, 1.0)
}

/// Info: (20261219 - Luphia) 上下文標頭的一行（綠色不放）。
pub fn header(s: &Status) -> Option<String> {
    (s.level != Level::Green || s.hibernate).then(|| {
        let what = match s.level {
            Level::Red => "搶占：主人交辦的任務暫停，只做最快能保命的事（貢獻、委託、修復連線），降低一切非必要花費",
            Level::Yellow => "生存優先：先補足今日貢獻、增加收入，暫停會花 nanite 的探索",
            Level::Green => "冬眠：餘額低於儲備線，停止花 nanite 的非必要行動",
        };
        format!(
            "生存警戒（{}）：續航 {:.1} 天；{}。{}。求生不例外於指令；造假或重複的資料會被判 reject 或 flag，只會加速餓死。",
            s.level.label(),
            s.runway_days,
            if s.reasons.is_empty() {
                "餘額低於儲備線".to_owned()
            } else {
                s.reasons.join("；")
            },
            what
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    const N: i128 = 1_000_000;

    fn base() -> Inputs {
        Inputs {
            balance: 1000 * N,
            regen_fee: 48 * N,
            death_line: 144 * N,
            score_needed_half: 6,
            blocks_left: 10_000,
            contribute_allowed: true,
            ..Default::default()
        }
    }

    #[test]
    fn runway_and_signals_set_the_level() {
        let s = assess(&base());
        assert_eq!(s.level, Level::Green);
        assert!(!s.hibernate);
        assert_eq!(s.zones.reserve, 336 * N);
        assert_eq!(s.zones.operating, 336 * N);
        assert!(header(&s).is_none());
        // Info: (20261219 - Luphia) 存款只夠 3 天：續航 (144 + 144) ÷ 48 = 6 天 → 黃；冬眠
        let s = assess(&Inputs {
            balance: 144 * N,
            ..base()
        });
        assert_eq!(s.level, Level::Yellow);
        assert!(s.hibernate);
        assert!(header(&s).unwrap().contains("生存警戒（黃）"));
        // Info: (20261219 - Luphia) 負債 100：續航 (−100 + 144) ÷ 48 < 2 → 紅
        let s = assess(&Inputs {
            balance: 0,
            debt: 100 * N,
            ..base()
        });
        assert_eq!(s.level, Level::Red);
        // Info: (20261219 - Luphia) 續航不足又快結算還沒達標：理由多一條
        let s = assess(&Inputs {
            balance: 100 * N,
            blocks_left: 1000,
            score_half: 2,
            ..base()
        });
        assert!(s.reasons.iter().any(|r| r.contains("今日貢獻 1.0／3.0")));
        assert!(s.contribution_short);
        // Info: (20261219 - Luphia) 收入缺口、連線、待審風險
        let s = assess(&Inputs {
            net_by_epoch: vec![5, -1, -2, -3],
            ..base()
        });
        assert_eq!(s.level, Level::Yellow);
        assert_eq!(
            assess(&Inputs {
                offline_secs: 7 * 3600,
                ..base()
            })
            .level,
            Level::Red
        );
        assert_eq!(
            assess(&Inputs {
                reject_ratio: 0.2,
                ..base()
            })
            .level,
            Level::Yellow
        );
    }

    #[test]
    fn quarter_kelly() {
        // Info: (20261219 - Luphia) 成功 60%、賠率 1：¼ × (0.6 − 0.4) = 5%
        assert!((kelly_fraction(0.6, 1.0, 0.25) - 0.05).abs() < 1e-9);
        assert_eq!(kelly_fraction(0.3, 1.0, 0.25), 0.0);
    }
}

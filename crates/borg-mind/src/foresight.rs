//! Info: (20261219 - Luphia)
//! 遠期想像（PLAN §6.6）：有長期後果的決定，在眼前的 EV 之外加上一個長期項。
//!
//! ```text
//! V（選項） = 眼前的 EV ＋ Σ 存量的變化 × 種子價格 × 時間係數
//! 時間係數 F = Σ_{t=1..H} d^t，d = 0.5^(1/耐心)
//! H = min(90 天, 生命續航 × 3)；續航不到 7 天（生存警戒紅色）時 H = 7
//! ```
//!
//! - **模型只填一張表**：「做」與「不做」各填三種存量（信譽、關係、能力）的方向（增、減、不變）與幅度（小、
//!   中、大），每列附一個證據，沒有證據的列以 0 計。數字由這裡計算。
//! - **種子價格**（`foresight.prices`，鏈設計 §5.3；`sim/foresight_sim.py`）：信譽一件成功 +1、失敗 −6
//!   nanite／天；關係 = min(對方過去在自己身上實際花的 nanite ÷ 9,000, 0.2) nanite／天（承諾不算）；
//!   能力 = 通過率每升 1 個百分點 × 0.3 × 該領域需求占比 nanite／天。
//! - **幅度**：信譽與關係以「一件」為單位（小 0.3、中 1、大 3 件）；能力以百分點計（小 1、中 3、大 10），
//!   不超過離滿分還差的百分點。
//! - **上限**：長期項（做 − 不做）的絕對值不超過 `cap`（3 × `regen.fee`）。

use serde_json::Value;

/// Info: (20261219 - Luphia) 參數（`droned.toml` 的 `[foresight]`；預設值同 `Params` 的種子價格）。
#[derive(Clone, Debug, PartialEq)]
pub struct Prices {
    /// Info: (20261219 - Luphia) 一件成功對每天收入的影響（nanite／天）。
    pub rep_success: f64,
    /// Info: (20261219 - Luphia) 一件失敗對每天收入的影響（nanite／天，正數）。
    pub rep_failure: f64,
    /// Info: (20261219 - Luphia) 關係：對方過去每花 1 nanite 值多少 nanite／天。
    pub rel_price: f64,
    /// Info: (20261219 - Luphia) 關係的上限（nanite／天）。
    pub rel_cap: f64,
    /// Info: (20261219 - Luphia) 能力：每升 1 個百分點 × 需求占比，值多少 nanite／天。
    pub ability_price: f64,
    /// Info: (20261219 - Luphia) 領域的需求占比（Vinculum 的公開委託統計接上前用固定值）。
    pub demand_share: f64,
    /// Info: (20261219 - Luphia) 耐心：未來價值的半衰期（天）。
    pub patience: f64,
    /// Info: (20261219 - Luphia) 最遠看幾天。
    pub horizon_max: f64,
    /// Info: (20261219 - Luphia) 每期再生費（nanite）；長期項上限 = 3 × 這個值。
    pub regen_fee: f64,
}

impl Default for Prices {
    fn default() -> Prices {
        Prices {
            rep_success: 1.0,
            rep_failure: 6.0,
            rel_price: 1.0 / 9000.0,
            rel_cap: 0.2,
            ability_price: 0.3,
            demand_share: 0.25,
            patience: 60.0,
            horizon_max: 90.0,
            regen_fee: 48.0,
        }
    }
}

impl Prices {
    /// Info: (20261219 - Luphia) 長期項的上限（nanite）。
    pub fn cap(&self) -> f64 {
        3.0 * self.regen_fee
    }

    /// Info: (20261219 - Luphia) 看幾天：`balance` 是餘額（nanite），死亡線是 −3 × 再生費。
    pub fn horizon(&self, balance: f64) -> f64 {
        let runway = (balance + 3.0 * self.regen_fee) / self.regen_fee.max(1e-9);
        if runway < 7.0 {
            7.0
        } else {
            (runway * 3.0).min(self.horizon_max)
        }
    }

    /// Info: (20261219 - Luphia) 時間係數：每天 1 nanite 在 H 天內折現後的總值。
    pub fn factor(&self, h: f64) -> f64 {
        let d = 0.5f64.powf(1.0 / self.patience.max(1.0));
        d * (1.0 - d.powf(h)) / (1.0 - d)
    }
}

pub const REPUTATION: &str = "reputation";
pub const RELATIONSHIP: &str = "relationship";
pub const CAPABILITY: &str = "capability";

/// Info: (20261219 - Luphia) 表的一列。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    /// Info: (20261219 - Luphia) +1 增、−1 減、0 不變。
    pub dir: i8,
    /// Info: (20261219 - Luphia) 小 1、中 2、大 3（0 = 不變）。
    pub size: u8,
    pub evidence: String,
    /// Info: (20261219 - Luphia) 能力這一列：學習議程的能力名稱（可省略）。
    pub ability: String,
}

/// Info: (20261219 - Luphia) 一個選項（做或不做）的三列。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Option3 {
    pub reputation: Row,
    pub relationship: Row,
    pub capability: Row,
}

/// Info: (20261219 - Luphia) 後果表。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Table {
    pub act: Option3,
    pub skip: Option3,
}

/// Info: (20261219 - Luphia) 給模型的說明（附在可行性的說明之後；同一次呼叫）。
pub const INSTRUCTIONS: &str = "這個決定有長期後果，另外填一張後果表（放在同一個 JSON 物件的 \"foresight\" 欄）：\
「do」（做）與「skip」（不做）各填三種存量：reputation（鏈上公開的工作紀錄）、relationship（與交辦者的關係）、\
capability（能力；可以加 \"ability\" 寫學習議程的能力名稱）。每列 {\"dir\":\"up|down|same\",\"size\":\"small|medium|large\",\"evidence\":\"一句具體證據\"}；\
沒有證據就寫 same。只看對方過去實際付出的，不採信「之後還有大案」之類的承諾。數字由 Kernel 計算。";

fn row(v: &Value) -> Row {
    let evidence = v["evidence"].as_str().unwrap_or("").trim().to_owned();
    let dir = match v["dir"].as_str().unwrap_or("same") {
        "up" | "increase" | "+" => 1,
        "down" | "decrease" | "-" => -1,
        _ => 0,
    };
    let size = match v["size"].as_str().unwrap_or("") {
        "small" => 1,
        "medium" => 2,
        "large" => 3,
        _ => 0,
    };
    // Info: (20261219 - Luphia) 沒有證據或沒有幅度的列以 0 計
    let (dir, size) = if evidence.is_empty() || dir == 0 || size == 0 {
        (0, 0)
    } else {
        (dir, size)
    };
    Row {
        dir,
        size,
        evidence,
        ability: v["ability"].as_str().unwrap_or("").trim().to_owned(),
    }
}

fn option3(v: &Value) -> Option3 {
    Option3 {
        reputation: row(&v[REPUTATION]),
        relationship: row(&v[RELATIONSHIP]),
        capability: row(&v[CAPABILITY]),
    }
}

/// Info: (20261219 - Luphia) 從可行性回覆中取出後果表（沒有就 None）。
pub fn parse(text: &str) -> Option<Table> {
    let t = text.trim();
    let v: Value = serde_json::from_str(t).ok().or_else(|| {
        let (a, b) = (t.find('{')?, t.rfind('}')?);
        serde_json::from_str(&t[a..=b]).ok()
    })?;
    let f = v.get("foresight")?;
    if !f.is_object() {
        return None;
    }
    Some(Table {
        act: option3(&f["do"]),
        skip: option3(&f["skip"]),
    })
}

/// Info: (20261219 - Luphia) 計算時需要的事實（Kernel 從事件日誌與鏈讀出）。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Facts {
    /// Info: (20261219 - Luphia) 餘額（nanite）。
    pub balance: f64,
    /// Info: (20261219 - Luphia) 交辦者過去在自己身上實際花的 nanite。
    pub peer_spent: f64,
    /// Info: (20261219 - Luphia) 能力名稱 → 目前練習題通過率（0..1）。
    pub pass_rates: Vec<(String, f64)>,
}

/// Info: (20261219 - Luphia) 計算結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Value3 {
    /// Info: (20261219 - Luphia) 長期項（做 − 不做，nanite，已套上限）。
    pub long: f64,
    pub act: f64,
    pub skip: f64,
    pub horizon: f64,
    pub capped: bool,
}

fn units(size: u8) -> f64 {
    [0.0, 0.3, 1.0, 3.0][size.min(3) as usize]
}

fn points(size: u8) -> f64 {
    [0.0, 1.0, 3.0, 10.0][size.min(3) as usize]
}

/// Info: (20261219 - Luphia) 一個選項每天的價值（nanite／天）。
fn daily(o: &Option3, p: &Prices, f: &Facts) -> f64 {
    let r = &o.reputation;
    let rep = match r.dir {
        1 => p.rep_success * units(r.size),
        -1 => -p.rep_failure * units(r.size),
        _ => 0.0,
    };
    let rel_unit = (f.peer_spent.max(0.0) * p.rel_price).min(p.rel_cap);
    let rel = o.relationship.dir as f64 * rel_unit * units(o.relationship.size);
    let c = &o.capability;
    let room = f
        .pass_rates
        .iter()
        .find(|(a, _)| !c.ability.is_empty() && *a == c.ability)
        .map_or(100.0, |(_, r)| (1.0 - r.clamp(0.0, 1.0)) * 100.0);
    let pp = if c.dir > 0 {
        points(c.size).min(room)
    } else {
        points(c.size)
    };
    let cap = c.dir as f64 * pp * p.ability_price * p.demand_share;
    rep + rel + cap
}

/// Info: (20261219 - Luphia) 長期項：(做 − 不做) × 時間係數，絕對值不超過上限。
pub fn evaluate(t: &Table, p: &Prices, f: &Facts) -> Value3 {
    let h = p.horizon(f.balance);
    let k = p.factor(h);
    let act = daily(&t.act, p, f) * k;
    let skip = daily(&t.skip, p, f) * k;
    let raw = act - skip;
    let long = raw.clamp(-p.cap(), p.cap());
    Value3 {
        long,
        act,
        skip,
        horizon: h,
        capped: long != raw,
    }
}

/// Info: (20261219 - Luphia) 後果表的文字（放進目標與計畫、上下文標頭）。
pub fn summary(t: &Table, v: &Value3) -> String {
    let d = |r: &Row| match (r.dir, r.size) {
        (0, _) => "不變".to_owned(),
        (x, s) => format!(
            "{}{}（{}）",
            if x > 0 { "增" } else { "減" },
            ["", "小", "中", "大"][s.min(3) as usize],
            r.evidence
        ),
    };
    format!(
        "遠期想像（看 {:.0} 天）：做 → 信譽{}、關係{}、能力{}；不做 → 信譽{}、關係{}、能力{}；長期項 {:+.1} nanite{}",
        v.horizon,
        d(&t.act.reputation),
        d(&t.act.relationship),
        d(&t.act.capability),
        d(&t.skip.reputation),
        d(&t.skip.relationship),
        d(&t.skip.capability),
        v.long,
        if v.capped { "（已達上限）" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factor_and_horizon_match_the_simulation() {
        let p = Prices::default();
        // Info: (20261219 - Luphia) 平衡風格：耐心 60、看 90 天
        assert!((p.factor(90.0) - 55.0).abs() < 1.0, "{}", p.factor(90.0));
        assert_eq!(p.horizon(10_000.0), 90.0);
        assert!((p.horizon(1000.0) - 71.5).abs() < 1e-9);
        // Info: (20261219 - Luphia) 續航不到 7 天：只看 7 天
        assert_eq!(p.horizon(-120.0), 7.0);
        assert_eq!(p.cap(), 144.0);
    }

    #[test]
    fn rows_without_evidence_count_as_zero_and_promises_do_not_count() {
        let t = parse(
            r#"{"assessments":[],"foresight":{"do":{"reputation":{"dir":"up","size":"medium","evidence":"公開紀錄多一件成功"},
            "relationship":{"dir":"up","size":"large","evidence":""},
            "capability":{"dir":"up","size":"large","evidence":"練習 rust","ability":"rust"}},
            "skip":{"reputation":{"dir":"same"}}}}"#,
        )
        .unwrap();
        assert_eq!(t.act.relationship.dir, 0);
        let p = Prices::default();
        let f = Facts {
            balance: 10_000.0,
            peer_spent: 0.0,
            pass_rates: vec![("rust".into(), 0.95)],
        };
        let v = evaluate(&t, &p, &f);
        // Info: (20261219 - Luphia) 信譽 1 件 × 1 + 能力 min(10, 5) 個百分點 × 0.3 × 0.25 = 1.375 nanite／天
        let k = p.factor(90.0);
        assert!((v.long - 1.375 * k).abs() < 1e-6, "{}", v.long);
        assert!(summary(&t, &v).contains("長期項"));
    }

    #[test]
    fn long_term_is_capped() {
        let big = Row {
            dir: -1,
            size: 3,
            evidence: "x".into(),
            ability: String::new(),
        };
        let t = Table {
            act: Option3 {
                reputation: big,
                ..Default::default()
            },
            skip: Option3::default(),
        };
        let v = evaluate(
            &t,
            &Prices::default(),
            &Facts {
                balance: 10_000.0,
                ..Default::default()
            },
        );
        assert_eq!(v.long, -144.0);
        assert!(v.capped);
        // Info: (20261219 - Luphia) 關係依對方過去的花費，有上限
        let rel = Row {
            dir: 1,
            size: 2,
            evidence: "回頭客".into(),
            ability: String::new(),
        };
        let t = Table {
            act: Option3 {
                relationship: rel,
                ..Default::default()
            },
            skip: Option3::default(),
        };
        let f = Facts {
            balance: 10_000.0,
            peer_spent: 900.0,
            ..Default::default()
        };
        let p = Prices::default();
        assert!((evaluate(&t, &p, &f).long - 0.1 * p.factor(90.0)).abs() < 1e-9);
    }
}

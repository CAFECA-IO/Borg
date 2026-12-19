//! Info: (20261219 - Luphia)
//! 財務反思（PLAN §7.4、§7.5）：睡眠時由 Kernel 對帳，不呼叫模型。
//!
//! - 餘額的變化先扣掉主人的撥款與提領，剩下的才是 drone 自己的盈虧。
//! - 推論花費依任務的來源（主人、雇主、其他 Borg、各個驅力）歸戶，對上那個來源帶來的收入：別人實際付的
//!   nanite，以及貢獻的單元（以「當期達標可領的身份獎勵 ÷ 門檻分數」估計，標明是估計）。
//! - 規則化的建議：哪個來源一直賠、生存花費是否超過換到的獎勵、主動花費要不要收緊。

use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) 一個任務在這段期間的帳。金額都是 micro-nanite。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskLine {
    /// Info: (20261219 - Luphia) 交辦者（`owner`、`employer`、`peer:…`、`drive:survival`…）。
    pub from: String,
    pub ok: bool,
    /// Info: (20261219 - Luphia) 推論花費（含子任務）。
    pub cost: u64,
    /// Info: (20261219 - Luphia) 別人實際付給自己的。
    pub paid: u64,
    /// Info: (20261219 - Luphia) 放進 outbox 的訓練資料單元數。
    pub units: u32,
}

/// Info: (20261219 - Luphia) 這段期間的輸入。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Period {
    pub epoch_from: u64,
    pub epoch_to: u64,
    /// Info: (20261219 - Luphia) 期初與期末的餘額 − 負債；沒有上一次的紀錄時 None。
    pub net_from: Option<i128>,
    pub net_to: i128,
    /// Info: (20261219 - Luphia) 這段期間主人的撥款與提領。
    pub funded: i128,
    pub withdrawn: i128,
    /// Info: (20261219 - Luphia) 每期的再生費，與一個單元估計值多少（當期身份獎勵 ÷ 門檻分數）。
    pub regen_fee: i128,
    pub unit_value: i128,
    pub tasks: Vec<TaskLine>,
}

/// Info: (20261219 - Luphia) 一個來源的小計。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub origin: String,
    pub tasks: u32,
    pub ok: u32,
    pub cost: u64,
    pub paid: u64,
    pub units: u32,
    /// Info: (20261219 - Luphia) 單元的估計價值。
    pub unit_value: i128,
    /// Info: (20261219 - Luphia) 收入（含估計）− 花費。
    pub net: i128,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub epochs: u64,
    /// Info: (20261219 - Luphia) 餘額的變化；沒有期初紀錄時 None。
    pub change: Option<i128>,
    pub funded: i128,
    pub withdrawn: i128,
    /// Info: (20261219 - Luphia) 扣掉撥款與提領後自己的盈虧。
    pub own_net: Option<i128>,
    pub spent: u64,
    pub origins: Vec<Origin>,
    pub advice: Vec<String>,
    /// Info: (20261219 - Luphia) 自己的盈虧為負而且有主動花費：下一天的主動額度減半。
    pub tighten: bool,
}

/// Info: (20261219 - Luphia) 來源的分組：`peer:0xabc` → `peer`、`drive:growth` 保留、學習的練習（`drive:learning:…`）歸 `learning`。
pub fn origin_of(from: &str) -> String {
    if from.starts_with("peer:") {
        "peer".into()
    } else if from.starts_with("drive:learning") {
        "learning".into()
    } else if crate::hire::is_employer(from) {
        "employer".into()
    } else if from.starts_with(crate::jury::JURY_FROM) {
        "jury".into()
    } else if from.is_empty() {
        "owner".into()
    } else {
        from.to_owned()
    }
}

pub fn label(origin: &str) -> String {
    match origin {
        "owner" => "主人交辦".into(),
        "employer" => "雇主交辦".into(),
        "peer" => "其他 Borg 交辦".into(),
        "learning" => "學習".into(),
        "jury" => "陪審".into(),
        "sleep" => "睡眠反思".into(),
        "drive:survival" => "生存驅力".into(),
        "drive:growth" => "成長驅力".into(),
        "drive:maintenance" => "維護驅力".into(),
        o => o.to_owned(),
    }
}

fn nanite(m: i128) -> String {
    format!("{:+.2}", m as f64 / 1_000_000.0)
}

pub fn reflect(p: &Period) -> Report {
    let mut origins: Vec<Origin> = Vec::new();
    for t in &p.tasks {
        let o = origin_of(&t.from);
        let i = match origins.iter().position(|x| x.origin == o) {
            Some(i) => i,
            None => {
                origins.push(Origin {
                    origin: o,
                    ..Default::default()
                });
                origins.len() - 1
            }
        };
        let e = &mut origins[i];
        e.tasks += 1;
        e.ok += u32::from(t.ok);
        e.cost += t.cost;
        e.paid += t.paid;
        e.units += t.units;
    }
    for o in &mut origins {
        o.unit_value = o.units as i128 * p.unit_value;
        o.net = o.paid as i128 + o.unit_value - o.cost as i128;
    }
    origins.sort_by(|a, b| a.net.cmp(&b.net).then(a.origin.cmp(&b.origin)));
    let spent: u64 = origins.iter().map(|o| o.cost).sum();
    let change = p.net_from.map(|f| p.net_to - f);
    let own_net = change.map(|c| c - p.funded + p.withdrawn);
    let proactive: u64 = origins
        .iter()
        .filter(|o| o.origin.starts_with("drive:") && o.origin != "drive:survival")
        .map(|o| o.cost)
        .sum();
    let tighten = own_net.is_some_and(|n| n < 0) && proactive > 0;
    let mut advice = Vec::new();
    if let Some(n) = own_net {
        if n < 0 && p.funded > 0 {
            advice.push(format!(
                "這段期間靠主人撥款 {} nanite 撐著；自己的盈虧是 {} nanite，撥款不是收入",
                nanite(p.funded),
                nanite(n)
            ));
        }
    }
    for o in &origins {
        // Info: (20261219 - Luphia) 主人交辦的工作不以 nanite 計盈虧
        if o.origin == "owner" || o.origin == "sleep" {
            continue;
        }
        if o.origin == "drive:survival" {
            if o.cost > 0 && o.units == 0 {
                advice.push(format!(
                    "生存驅力花了 {} nanite 卻沒有放出任何單元：換題目的來源或做法，不要重複同一種嘗試",
                    nanite(o.cost as i128)
                ));
            } else if o.net < 0 {
                advice.push(format!(
                    "生存驅力每個單元平均花 {} nanite，超過它估計換到的 {} nanite：縮短步驟或改做成功率高的題型",
                    nanite(o.cost as i128 / o.units.max(1) as i128),
                    nanite(p.unit_value)
                ));
            }
            continue;
        }
        if o.net < 0 && o.tasks >= 3 && o.ok * 2 < o.tasks {
            advice.push(format!(
                "{}：{} 件只成功 {} 件、淨 {} nanite：少接或先提高成功率",
                label(&o.origin),
                o.tasks,
                o.ok,
                nanite(o.net)
            ));
        } else if o.net < 0 && o.paid == 0 && o.units == 0 && o.cost > 0 {
            advice.push(format!(
                "{}：花了 {} nanite，沒有帶來收入",
                label(&o.origin),
                nanite(o.cost as i128)
            ));
        }
    }
    if tighten {
        advice.push("自己的盈虧為負而且有主動花費：下一天的主動額度減半".into());
    }
    Report {
        epochs: p.epoch_to.saturating_sub(p.epoch_from),
        change,
        funded: p.funded,
        withdrawn: p.withdrawn,
        own_net,
        spent,
        origins,
        advice,
        tighten,
    }
}

/// Info: (20261219 - Luphia) 報告全文（成長報告的一節，也寫進 `memory/notes/finance.md`）。
pub fn render(r: &Report) -> String {
    let mut t = String::from("## 財務反思\n\n");
    match (r.change, r.own_net) {
        (Some(c), Some(n)) => t.push_str(&format!(
            "- 餘額變化 {} nanite（{} 期）；主人撥款 {}、提領 {}（不算自己的盈虧）；**自己的盈虧 {} nanite**。\n",
            nanite(c),
            r.epochs,
            nanite(r.funded),
            nanite(-r.withdrawn),
            nanite(n)
        )),
        _ => t.push_str("- 第一次對帳：沒有上一次的餘額可以比較，只列花費。\n"),
    }
    t.push_str(&format!(
        "- 推論花費合計 {} nanite。\n",
        nanite(-(r.spent as i128))
    ));
    if !r.origins.is_empty() {
        t.push_str("\n| 來源 | 任務（成功） | 花費 | 別人付的 | 單元（估計值） | 淨 |\n|---|---|---|---|---|---|\n");
        for o in &r.origins {
            t.push_str(&format!(
                "| {} | {}（{}） | {:.2} | {:.2} | {}（{:.2}） | {} |\n",
                label(&o.origin),
                o.tasks,
                o.ok,
                o.cost as f64 / 1e6,
                o.paid as f64 / 1e6,
                o.units,
                o.unit_value as f64 / 1e6,
                nanite(o.net)
            ));
        }
        t.push_str("\n單元的價值是估計：當期達標可領的身份獎勵 ÷ 門檻分數；實際要達標、過暫留與抽樣才會入帳。\n");
    }
    if !r.advice.is_empty() {
        t.push_str("\n建議：\n");
        for a in &r.advice {
            t.push_str(&format!("- {a}\n"));
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    const N: i128 = 1_000_000;

    fn line(from: &str, ok: bool, cost: u64, paid: u64, units: u32) -> TaskLine {
        TaskLine {
            from: from.into(),
            ok,
            cost,
            paid,
            units,
        }
    }

    #[test]
    fn owner_funding_is_not_the_drones_own_profit() {
        let p = Period {
            epoch_from: 10,
            epoch_to: 12,
            net_from: Some(100 * N),
            net_to: 150 * N,
            funded: 80 * N,
            withdrawn: 0,
            regen_fee: 48 * N,
            unit_value: 16 * N,
            tasks: vec![
                line("owner", true, 2_000_000, 0, 0),
                line("drive:survival", true, 500_000, 0, 2),
                line("drive:growth", false, 900_000, 0, 0),
                line("peer:0xa", false, 3_000_000, 0, 0),
                line("peer:0xb", false, 2_000_000, 0, 0),
                line("peer:0xa", true, 1_000_000, 4_000_000, 0),
            ],
        };
        let r = reflect(&p);
        assert_eq!(r.change, Some(50 * N));
        assert_eq!(r.own_net, Some(-30 * N));
        assert_eq!(r.spent, 9_400_000);
        assert!(r.tighten);
        let peer = r.origins.iter().find(|o| o.origin == "peer").unwrap();
        assert_eq!((peer.tasks, peer.ok, peer.net), (3, 1, -2 * N));
        let sv = r
            .origins
            .iter()
            .find(|o| o.origin == "drive:survival")
            .unwrap();
        assert_eq!(sv.net, 32 * N - 500_000);
        assert!(r.advice.iter().any(|a| a.contains("靠主人撥款")));
        assert!(r
            .advice
            .iter()
            .any(|a| a.contains("其他 Borg 交辦：3 件只成功 1 件")));
        assert!(r.advice.iter().any(|a| a.contains("成長驅力：花了")));
        assert!(!r.advice.iter().any(|a| a.contains("主人交辦")));
        let text = render(&r);
        assert!(
            text.contains("**自己的盈虧 -30.00 nanite**") && text.contains("| 生存驅力 | 1（1） |"),
            "{text}"
        );
    }

    #[test]
    fn withdrawals_and_a_first_report() {
        // Info: (20261219 - Luphia) 主人提領 40：餘額少 40 不是虧損
        let r = reflect(&Period {
            net_from: Some(100 * N),
            net_to: 65 * N,
            withdrawn: 40 * N,
            ..Default::default()
        });
        assert_eq!(r.own_net, Some(5 * N));
        assert!(!r.tighten);
        // Info: (20261219 - Luphia) 生存驅力花錢卻沒有單元
        let r = reflect(&Period {
            net_to: 10 * N,
            unit_value: 16 * N,
            tasks: vec![line("drive:survival", false, 700_000, 0, 0)],
            ..Default::default()
        });
        assert_eq!(r.own_net, None);
        assert!(r.advice[0].contains("沒有放出任何單元"));
        assert!(render(&r).contains("第一次對帳"));
    }
}

//! Info: (20261219 - Luphia)
//! 按天雇用的規則（PLAN §7.6「指定與雇用」；CHAIN.md §4.12；DRONE.md §5；M6 第 4 段）：雇主任務的交辦者、
//! 接受雇用的判斷、每日工作報告。
//!
//! - 雇主交辦的任務 `from = employer:<雇主地址>`：雇主只看得到、只能操作自己交辦的任務；推論費從雇用通道
//!   （雇主的推論預算）付。
//! - 接受：日薪扣掉 2% 銷毀（無主 drone 再扣宿主分成）後，要高於「不被雇用時接委託」的機會成本（近 7 期委託
//!   淨收入的每期平均），而且大於 0；雇主的互動姿態不是紅、工作範圍說明看得懂。
//! - 每日工作報告：每期結束時把雇主任務的請求、步數、結果、花費與被拒絕的理由寫成一份，加密給雇主；雇主對
//!   那一天提出爭議時，報告的金鑰封給陪審（和委託同一套）。

use serde::{Deserialize, Serialize};

pub const EMPLOYER_FROM: &str = "employer:";
pub const NANITE: u64 = 1_000_000;

/// Info: (20261219 - Luphia) 是不是雇主交辦的任務。
pub fn is_employer(from: &str) -> bool {
    from == "employer" || from.starts_with(EMPLOYER_FROM)
}

/// Info: (20261219 - Luphia) 雇主的地址（`employer:<地址>`）。
pub fn employer_of(from: &str) -> Option<&str> {
    from.strip_prefix(EMPLOYER_FROM)
}

/// Info: (20261219 - Luphia) droned 交給 Kernel 的雇用邀約（`state/hire/offers/<編號>.toml`）；接受後加上開始的期放進 `accepted/`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: u64,
    pub employer: String,
    pub days: u64,
    /// Info: (20261219 - Luphia) 日薪與推論預算（micro-nanite）。
    pub daily: u64,
    pub budget: u64,
    /// Info: (20261219 - Luphia) 工作範圍說明（Vinculum 物件的內容；取不到時空字串）。
    #[serde(default)]
    pub scope: String,
    /// Info: (20261219 - Luphia) 無主 drone 付給宿主的比例（basis points）。
    #[serde(default)]
    pub host_share_bp: u64,
    #[serde(default)]
    pub public_red: bool,
    #[serde(default)]
    pub start_epoch: u64,
}

impl Offer {
    pub fn parse(text: &str) -> Result<Offer, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }
    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

/// Info: (20261219 - Luphia) 日薪實際入帳：扣 2% 銷毀，再扣宿主分成。
pub fn net_daily(daily: u64, host_share_bp: u64) -> u64 {
    let after_burn = daily - daily / 50;
    after_burn - after_burn * host_share_bp.min(10_000) / 10_000
}

/// Info: (20261219 - Luphia) 接受與否與理由。`opportunity`：不被雇用時每期接委託的淨收入（micro-nanite）。
pub fn decide(o: &Offer, opportunity: u64) -> Result<String, String> {
    if o.public_red {
        return Err(format!("雇主 {} 有公開紅旗", o.employer));
    }
    if o.scope.trim().is_empty() {
        return Err("取不到工作範圍說明".into());
    }
    let net = net_daily(o.daily, o.host_share_bp);
    let n = |m: u64| format!("{:.2}", m as f64 / NANITE as f64);
    if net == 0 || net <= opportunity {
        return Err(format!(
            "日薪實得 {} nanite 不高於不被雇用時每期的委託收入 {} nanite",
            n(net),
            n(opportunity)
        ));
    }
    Ok(format!(
        "日薪實得 {} nanite（{} 天），高於委託的機會成本 {} nanite；推論預算 {} nanite",
        n(net),
        o.days,
        n(opportunity),
        n(o.budget)
    ))
}

/// Info: (20261219 - Luphia) 一個雇主任務在報告裡的一行。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskLine {
    pub task: String,
    pub request: String,
    pub steps: u32,
    /// Info: (20261219 - Luphia) `success`、`running`、`directive_stopped`…
    pub outcome: String,
    /// Info: (20261219 - Luphia) 推論花費（micro-nanite）。
    pub spent: u64,
    /// Info: (20261219 - Luphia) 被指令擋下或拒絕的理由。
    #[serde(default)]
    pub refused: Vec<String>,
    /// Info: (20261219 - Luphia) 最後的摘要或觀察。
    #[serde(default)]
    pub last: String,
}

/// Info: (20261219 - Luphia) 每日工作報告。
pub fn report(hire: u64, epoch: u64, employer: &str, lines: &[TaskLine]) -> String {
    let mut s = format!(
        "# 雇用 #{hire} 第 {epoch} 期的工作報告\n\n雇主：{employer}\n\n| 任務 | 請求 | 步數 | 結果 | 推論花費 |\n|---|---|---|---|---|\n"
    );
    for l in lines {
        s.push_str(&format!(
            "| {} | {} | {} | {} | {:.3} |\n",
            l.task,
            l.request
                .replace('|', "／")
                .replace('\n', " ")
                .chars()
                .take(80)
                .collect::<String>(),
            l.steps,
            l.outcome,
            l.spent as f64 / NANITE as f64
        ));
    }
    if lines.is_empty() {
        s.push_str("| — | 這一期沒有交辦的任務 | 0 | — | 0 |\n");
    }
    let refused: Vec<String> = lines
        .iter()
        .flat_map(|l| l.refused.iter().map(move |r| format!("- {}：{r}", l.task)))
        .collect();
    if !refused.is_empty() {
        s.push_str("\n## 依指令拒絕的動作（不扣薪，PLAN §7.6）\n\n");
        s.push_str(&refused.join("\n"));
        s.push('\n');
    }
    let last: Vec<String> = lines
        .iter()
        .filter(|l| !l.last.is_empty())
        .map(|l| {
            format!(
                "- {}：{}",
                l.task,
                l.last.chars().take(300).collect::<String>()
            )
        })
        .collect();
    if !last.is_empty() {
        s.push_str("\n## 最後的結果\n\n");
        s.push_str(&last.join("\n"));
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hires_pay_more_than_commissions_or_are_declined() {
        assert!(is_employer("employer:0xabc") && is_employer("employer") && !is_employer("owner"));
        assert_eq!(employer_of("employer:0xabc"), Some("0xabc"));
        assert_eq!(net_daily(10 * NANITE, 0), 9_800_000);
        assert_eq!(net_daily(10 * NANITE, 1_000), 8_820_000);
        let o = Offer {
            id: 1,
            employer: "0xe".into(),
            days: 3,
            daily: 10 * NANITE,
            budget: NANITE,
            scope: "幫忙整理資料".into(),
            ..Default::default()
        };
        assert!(decide(&o, 5 * NANITE).is_ok());
        assert!(decide(&o, 10 * NANITE).unwrap_err().contains("委託收入"));
        let red = Offer {
            public_red: true,
            ..o.clone()
        };
        assert!(decide(&red, 0).is_err());
        let r = report(
            1,
            7,
            "0xe",
            &[TaskLine {
                task: "t1".into(),
                request: "整理".into(),
                steps: 3,
                outcome: "success".into(),
                spent: 20_000,
                refused: vec!["刪除主人資料（條文 3）".into()],
                last: "完成".into(),
            }],
        );
        assert!(r.contains("第 7 期") && r.contains("不扣薪") && r.contains("0.020"));
    }
}

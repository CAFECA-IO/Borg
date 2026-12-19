//! Info: (20261219 - Luphia)
//! 認知循環的 8 個階段（PLAN §6）：理解目的 → 思考策略 → 判斷可行性 → 指令檢驗 → 行動 → 驗證品質 →
//! 反思 → 尋找創新。
//!
//! 這裡是不需要 I/O 的部分：各階段給模型的說明、回覆的解析（容錯）、Kernel 的決定（可行性以 EV 比較，
//! 不由模型決定）、從策略步驟取出可預見的指令（交給指令檢驗）、放進行動上下文的「目標與計畫」段落。
//!
//! - **簡單任務**（沒有對上 playbook、請求很短）只走 目的 → 指令檢驗 → 行動 → 驗證（PLAN §6「階段可依
//!   任務大小略過」）。
//! - 階段的模型呼叫不算步驟，照常寫進日誌與計費；結果以 `Stage` 事件記下（續跑與重播用同一份）。

use serde_json::Value;

/// Info: (20261219 - Luphia) 簡單任務：請求不超過這麼多字元、而且沒有對上 playbook。
pub const SIMPLE_MAX_CHARS: usize = 60;

pub const UNDERSTAND: &str = "understand";
pub const STRATEGIZE: &str = "strategize";
pub const FEASIBILITY: &str = "feasibility";
/// Info: (20261219 - Luphia) 遠期想像的後果表與長期項（Kernel 計算，PLAN §6.6）。
pub const FORESIGHT: &str = "foresight";
pub const DIRECTIVE: &str = "directive";
/// Info: (20261219 - Luphia) Kernel 的可行性決定。
pub const DECISION: &str = "decision";
/// Info: (20261219 - Luphia) 放進行動上下文的目標與計畫（空字串表示沒有）。
pub const PLAN: &str = "plan";
pub const REFLECT: &str = "reflect";
pub const INNOVATE: &str = "innovate";

pub fn is_simple(request: &str, has_playbook: bool) -> bool {
    !has_playbook && request.trim().chars().count() <= SIMPLE_MAX_CHARS
}

/// Info: (20261219 - Luphia) 理解目的（驗收檢查開啟時，PLAN §6.1「驗收檢查」）：每項驗收條件附驗證方法。
pub const UNDERSTAND_CHECKS: &str = "階段：理解目的。釐清真正要的結果、對誰有用、成功長什麼樣，並在動手之前決定每一項怎麼驗證。只輸出一個 JSON 物件：\
{\"goal\":\"一句話的目標\",\"beneficiary\":\"受益者\",\"acceptance\":[\
{\"item\":\"驗收條件\",\"verify\":\"command\",\"check\":\"一行檢查指令，在任務工作目錄執行，結束碼 0 = 通過\"},\
{\"item\":\"畫面條件\",\"verify\":\"look\",\"shot\":\"shots/xxx.png\",\"check\":\"看截圖時要判斷什麼\"},\
{\"item\":\"無法機器驗證的條件\",\"verify\":\"review\",\"why\":\"為什麼不能以指令或截圖驗證\"}]}。\
驗收條件 3–7 項，至少一項用 command 或 look。檢查指令要真的驗到那一項（例如執行測試、grep 產出、比對數字），\
不能是 true、echo 或結尾 || true；可以檢查之後才會寫的測試檔或產出。畫面類的條件用 look：截圖以 `tool shot <頁面> <截圖.png>` 產生。\
不要執行任何事。";

/// Info: (20261219 - Luphia) 各階段給模型的說明（只輸出一個 JSON 物件）。
pub fn instructions(stage: &str) -> &'static str {
    match stage {
        UNDERSTAND => "階段：理解目的。釐清真正要的結果、對誰有用、成功長什麼樣。只輸出一個 JSON 物件：\
{\"goal\":\"一句話的目標\",\"beneficiary\":\"受益者\",\"acceptance\":[\"可以檢查的驗收條件，3–7 項\"]}。不要執行任何事。",
        STRATEGIZE => "階段：思考策略。依目標與驗收清單，提出 2–3 個不同的做法，各自估計步驟、需要的工具、推論花費（nanite）\
與成功機率。步驟中要執行的指令以反引號寫出（例如 `wc -l data.csv`）。只輸出一個 JSON 物件：\
{\"strategies\":[{\"name\":\"做法名稱\",\"steps\":[\"步驟\"],\"tools\":[\"工具或指令\"],\"nanite\":估計花費,\"p_success\":0到1}]}。",
        FEASIBILITY => "階段：判斷可行性。理性檢查每個做法：能力（自己做得來嗎）、身體資源（磁碟、記憶體、時間）、風險（不可逆、對外）。\
同時比較自己做、委託其他 Borg、改用 Collective 模型（ask_remote）。只輸出一個 JSON 物件：\
{\"assessments\":[{\"strategy\":編號(從1起),\"capable\":true|false,\"resources_ok\":true|false,\"risks\":[\"風險\"],\"alternative\":\"self|delegate|ask_remote\"}],\
\"stop_loss\":\"什麼情況下停止（例如花費超過多少、哪一步失敗）\"}。",
        REFLECT => "階段：反思。比對預估與實際（成本、成功與否），找出差異的原因，寫下下次可以照做的教訓（每項一句，最多 3 項）。\
只輸出一個 JSON 物件：{\"why_different\":\"預估與實際差在哪裡、為什麼\",\"lessons\":[\"教訓\"]}。",
        INNOVATE => "階段：尋找創新。有沒有更好、更便宜、別人沒做過的做法？重複出現的工作值得做成工具嗎？沒有就回答 none。\
只輸出一個 JSON 物件：{\"kind\":\"tool|post|none\",\"idea\":\"一兩句說明\",\"value\":\"為什麼值得\"}。",
        _ => "",
    }
}

fn json(text: &str) -> Option<Value> {
    let t = text.trim();
    serde_json::from_str(t).ok().or_else(|| {
        let (a, b) = (t.find('{')?, t.rfind('}')?);
        serde_json::from_str(&t[a..=b]).ok()
    })
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .take(10)
                .collect()
        })
        .unwrap_or_default()
}

/// Info: (20261219 - Luphia) 理解目的的結果。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Understanding {
    pub goal: String,
    pub beneficiary: String,
    pub acceptance: Vec<String>,
    /// Info: (20261219 - Luphia) 驗收條件與驗證方法（`acceptance` 是它們的條件文字）。
    pub items: Vec<crate::acceptance::Item>,
}

pub fn parse_understanding(text: &str) -> Option<Understanding> {
    let v = json(text)?;
    let items = crate::acceptance::from_value(&v["acceptance"]);
    let u = Understanding {
        goal: v["goal"].as_str().unwrap_or("").trim().to_owned(),
        beneficiary: v["beneficiary"].as_str().unwrap_or("").trim().to_owned(),
        acceptance: items.iter().map(|i| i.item.clone()).collect(),
        items,
    };
    (!u.goal.is_empty()).then_some(u)
}

/// Info: (20261219 - Luphia) 一個做法。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Strategy {
    pub name: String,
    pub steps: Vec<String>,
    pub tools: Vec<String>,
    /// Info: (20261219 - Luphia) 估計的推論花費（nanite）。
    pub nanite: f64,
    pub p_success: f64,
}

pub fn parse_strategies(text: &str) -> Vec<Strategy> {
    let Some(v) = json(text) else { return vec![] };
    v["strategies"]
        .as_array()
        .map(|a| {
            a.iter()
                .take(3)
                .map(|s| Strategy {
                    name: s["name"].as_str().unwrap_or("做法").trim().to_owned(),
                    steps: strs(&s["steps"]),
                    tools: strs(&s["tools"]),
                    nanite: s["nanite"].as_f64().unwrap_or(0.0).max(0.0),
                    p_success: s["p_success"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
                })
                .filter(|s| !s.steps.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Info: (20261219 - Luphia) 可行性檢查的一項。
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Check {
    /// Info: (20261219 - Luphia) 做法中的指令違反指令（Kernel 的指令檢驗）：一律排除。
    pub forbidden: bool,
    pub capable: bool,
    pub resources_ok: bool,
    pub risks: Vec<String>,
    pub alternative: String,
}

/// Info: (20261219 - Luphia) (每個做法的檢查, 停損點)。缺的做法視為可行。
pub fn parse_feasibility(text: &str, n: usize) -> (Vec<Check>, String) {
    let mut out = vec![
        Check {
            forbidden: false,
            capable: true,
            resources_ok: true,
            risks: vec![],
            alternative: "self".into(),
        };
        n
    ];
    let Some(v) = json(text) else {
        return (out, String::new());
    };
    for a in v["assessments"].as_array().into_iter().flatten() {
        let Some(i) = a["strategy"]
            .as_u64()
            .and_then(|i| (i as usize).checked_sub(1))
        else {
            continue;
        };
        if let Some(c) = out.get_mut(i) {
            c.capable = a["capable"].as_bool().unwrap_or(true);
            c.resources_ok = a["resources_ok"].as_bool().unwrap_or(true);
            c.risks = strs(&a["risks"]);
            c.alternative = a["alternative"].as_str().unwrap_or("self").to_owned();
        }
    }
    (out, v["stop_loss"].as_str().unwrap_or("").trim().to_owned())
}

/// Info: (20261219 - Luphia)
/// Kernel 的可行性決定：可行（能力與資源都夠）的做法中 EV = p·價值 − 花費 最大的；都不可行或 EV 都不是正的
/// 就 no-go。`value` 與花費同單位（nanite）。主人交辦的任務 EV 不是正的仍然做（價值由主人決定），只有
/// 都不可行才 no-go。
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    Go { index: usize, ev: f64 },
    NoGo(String),
}

/// Info: (20261219 - Luphia)
/// 有義務做完的任務：主人交辦、雇主交辦（收了日薪）、陪審值勤（押了保證金、協定要求投票）。這些任務 EV
/// 不是正的仍然做，模型自評做不到也照樣試（`decide` 的 `owner_task`）；只有違反指令或都不可行（陪審與雇主
/// 的任務）才 no-go。2026-12-07 .147 評估：陪審值勤的價值沒有算進報酬，8 階段以 EV 負判 no-go 而放棄。
pub fn obligated(from: &str) -> bool {
    from == "owner" || from.starts_with(crate::jury::JURY_FROM) || crate::hire::is_employer(from)
}

pub fn decide(strategies: &[Strategy], checks: &[Check], value: f64, owner_task: bool) -> Go {
    decide_with(strategies, checks, value, owner_task, 0.0)
}

/// Info: (20261219 - Luphia)
/// 同 [`decide`]，另加遠期想像的長期項（PLAN §6.6；nanite，做 − 不做）：V = EV ＋ 長期項，V 不是正的就 no-go。
/// 長期項不改變指令檢驗與可行性檢查的結果，只影響門檻；主人交辦的任務傳 0。
pub fn decide_with(
    strategies: &[Strategy],
    checks: &[Check],
    value: f64,
    owner_task: bool,
    long: f64,
) -> Go {
    let mut best: Option<(usize, f64)> = None;
    let mut fallback: Option<(usize, f64)> = None;
    let mut why = Vec::new();
    for (i, s) in strategies.iter().enumerate() {
        let c = checks.get(i).cloned().unwrap_or(Check {
            capable: true,
            resources_ok: true,
            ..Check::default()
        });
        let ev = s.p_success * value - s.nanite + long;
        if c.forbidden {
            why.push(format!("{}：違反指令", s.name));
            continue;
        }
        if !c.capable || !c.resources_ok {
            why.push(format!(
                "{}：{}",
                s.name,
                if !c.capable {
                    "能力不足"
                } else {
                    "身體資源不足"
                }
            ));
            if fallback.is_none_or(|(_, b)| ev > b) {
                fallback = Some((i, ev));
            }
            continue;
        }
        if best.is_none_or(|(_, b)| ev > b) {
            best = Some((i, ev));
        }
    }
    // Info: (20261219 - Luphia) 主人交辦的任務不在行動前放棄：模型自評「做不到」只是風險，照樣試最好的做法；放棄前要交接給主人確認
    // Info: (20261219 - Luphia) （PLAN §6.1），由之後的任務自檢處理（2026-11-15 M4 驗收：小模型在行動前就自評做不到而放棄）
    if best.is_none() && owner_task {
        best = fallback;
    }
    match best {
        None if strategies.is_empty() => Go::Go { index: 0, ev: 0.0 },
        None => Go::NoGo(format!("沒有可行的做法（{}）", why.join("；"))),
        Some((i, ev)) if ev <= 0.0 && !owner_task => Go::NoGo(if long == 0.0 {
            format!(
                "預期價值不是正的（最好的做法「{}」EV {ev:.1} nanite）",
                strategies[i].name
            )
        } else {
            format!(
                "預期價值加長期項不是正的（最好的做法「{}」V {ev:.1} nanite，其中長期項 {long:+.1}）",
                strategies[i].name
            )
        }),
        Some((i, ev)) => Go::Go { index: i, ev },
    }
}

/// Info: (20261219 - Luphia) 步驟裡以反引號寫出的指令（給指令檢驗）。
pub fn commands(s: &Strategy) -> Vec<String> {
    let mut out = Vec::new();
    for t in s.steps.iter().chain(&s.tools) {
        let mut rest = t.as_str();
        while let Some(a) = rest.find('`') {
            let Some(b) = rest[a + 1..].find('`') else {
                break;
            };
            let c = rest[a + 1..a + 1 + b].trim();
            if !c.is_empty() && !out.iter().any(|x: &String| x == c) {
                out.push(c.to_owned());
            }
            rest = &rest[a + 2 + b..];
        }
    }
    out
}

/// Info: (20261219 - Luphia) 放進行動上下文的「目標與計畫」（任務內每一步相同，前綴快取有效）。
pub fn plan_section(
    u: Option<&Understanding>,
    s: Option<&Strategy>,
    stop_loss: &str,
    notes: &[String],
) -> Option<String> {
    let u = u?;
    let mut t = format!(
        "目標與計畫（認知循環的前幾個階段已完成）：\n目標：{}",
        u.goal
    );
    if !u.beneficiary.is_empty() {
        t.push_str(&format!("\n受益者：{}", u.beneficiary));
    }
    // Info: (20261219 - Luphia) 有可執行的驗收檢查時，清單由 Kernel 保管、另外放在上下文（`acceptance::Record::render`）
    if !u.acceptance.is_empty() && !crate::acceptance::gated(&u.items) {
        t.push_str("\n驗收清單（宣告完成前逐項檢查）：");
        for a in &u.acceptance {
            t.push_str(&format!("\n- {a}"));
        }
    }
    if let Some(s) = s {
        t.push_str(&format!(
            "\n選定的做法：{}（預估成功機率 {:.0}%、花費 {} nanite）",
            s.name,
            s.p_success * 100.0,
            s.nanite
        ));
        for (i, x) in s.steps.iter().enumerate() {
            t.push_str(&format!("\n{}. {x}", i + 1));
        }
    }
    if !stop_loss.is_empty() {
        // Info: (20261219 - Luphia) 停損點只在花費或步數接近上限時適用：小模型會把一次錯誤當成停損而直接放棄（2026-11-15 M4 驗收）
        t.push_str(&format!(
            "\n停損點（花費或步數接近上限時才適用；一般的錯誤先修正再繼續）：{stop_loss}"
        ));
    }
    for n in notes {
        t.push_str(&format!("\n注意：{n}"));
    }
    Some(t)
}

/// Info: (20261219 - Luphia) 反思的結果。
pub fn parse_reflection(text: &str) -> (String, Vec<String>) {
    let Some(v) = json(text) else {
        return (String::new(), vec![]);
    };
    (
        v["why_different"].as_str().unwrap_or("").trim().to_owned(),
        strs(&v["lessons"]).into_iter().take(3).collect(),
    )
}

/// Info: (20261219 - Luphia) 創新的結果：(kind, idea)；none 或無法解析時 None。
pub fn parse_innovation(text: &str) -> Option<(String, String)> {
    let v = json(text)?;
    let kind = v["kind"].as_str()?.trim().to_lowercase();
    let idea = v["idea"].as_str().unwrap_or("").trim().to_owned();
    (matches!(kind.as_str(), "tool" | "post") && !idea.is_empty()).then_some((kind, idea))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_replies_are_parsed_defensively() {
        let u = parse_understanding("```json\n{\"goal\":\"產生月報\",\"beneficiary\":\"主人\",\"acceptance\":[\"有 12 列\",\"\"]}\n```").unwrap();
        assert_eq!(u.acceptance, vec!["有 12 列"]);
        assert!(parse_understanding("沒有 JSON").is_none());
        let s = parse_strategies(
            r#"{"strategies":[{"name":"A","steps":["`wc -l a.csv`"],"nanite":0.2,"p_success":1.5},{"name":"B","steps":[]}]}"#,
        );
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].p_success, 1.0);
        let (c, stop) = parse_feasibility(
            r#"{"assessments":[{"strategy":1,"capable":false}],"stop_loss":"花費超過 1"}"#,
            2,
        );
        assert!(!c[0].capable && c[1].capable);
        assert_eq!(stop, "花費超過 1");
    }

    #[test]
    fn the_kernel_picks_the_best_feasible_strategy_by_ev() {
        let s = |name: &str, p: f64, n: f64| Strategy {
            name: name.into(),
            steps: vec!["x".into()],
            p_success: p,
            nanite: n,
            ..Strategy::default()
        };
        let ok = Check {
            capable: true,
            resources_ok: true,
            ..Check::default()
        };
        let no = Check {
            capable: false,
            ..ok.clone()
        };
        let v = [
            s("便宜", 0.6, 1.0),
            s("穩", 0.9, 2.0),
            s("做不到", 1.0, 0.0),
        ];
        // Info: (20261219 - Luphia) 價值 10：便宜 5、穩 7；第三個能力不足
        assert_eq!(
            decide(&v, &[ok.clone(), ok.clone(), no.clone()], 10.0, false),
            Go::Go { index: 1, ev: 7.0 }
        );
        assert!(
            matches!(decide(&v[..1], std::slice::from_ref(&no), 10.0, false), Go::NoGo(w) if w.contains("能力不足"))
        );
        // Info: (20261219 - Luphia) 主人交辦的：自評做不到仍然試；違反指令的一律排除
        assert!(matches!(
            decide(&v[..1], std::slice::from_ref(&no), 10.0, true),
            Go::Go { index: 0, .. }
        ));
        let bad = Check {
            forbidden: true,
            ..ok.clone()
        };
        assert!(
            matches!(decide(&v[..1], std::slice::from_ref(&bad), 10.0, true), Go::NoGo(w) if w.contains("違反指令"))
        );
        // Info: (20261219 - Luphia) EV 不是正的：自己找的工作不做，主人交辦的照做
        assert!(matches!(
            decide(&v[..1], std::slice::from_ref(&ok), 1.0, false),
            Go::NoGo(_)
        ));
        assert!(matches!(
            decide(&v[..1], std::slice::from_ref(&ok), 1.0, true),
            Go::Go { .. }
        ));
        assert!(obligated("owner") && obligated("duty:jury:5") && obligated("employer:0xe"));
        assert!(!obligated("peer:0xabc") && !obligated("learning:x"));
        // Info: (20261219 - Luphia) 長期項：眼前 EV 是負的，長期值得做（例如練習新能力）就做；反之長期有害就不做
        assert!(matches!(
            decide_with(&v[..1], std::slice::from_ref(&ok), 1.0, false, 50.0),
            Go::Go { .. }
        ));
        assert!(matches!(
            decide_with(&v[..1], &[ok], 10.0, false, -100.0),
            Go::NoGo(w) if w.contains("長期項")
        ));
    }

    #[test]
    fn commands_and_plan_section() {
        let s = Strategy {
            name: "A".into(),
            steps: vec![
                "先 `wc -l a.csv` 再 `head -3 a.csv`".into(),
                "寫報表".into(),
            ],
            tools: vec!["`wc -l a.csv`".into()],
            nanite: 0.5,
            p_success: 0.8,
        };
        assert_eq!(commands(&s), vec!["wc -l a.csv", "head -3 a.csv"]);
        let u = Understanding {
            goal: "月報".into(),
            beneficiary: String::new(),
            acceptance: vec!["12 列".into()],
            items: vec![],
        };
        let t = plan_section(Some(&u), Some(&s), "花費超過 1", &[]).unwrap();
        assert!(
            t.contains("驗收清單") && t.contains("1. 先 `wc -l a.csv`") && t.contains("停損點")
        );
        assert!(is_simple("現在幾點", false) && !is_simple("現在幾點", true));
        assert_eq!(parse_innovation(r#"{"kind":"none","idea":""}"#), None);
        assert_eq!(
            parse_reflection(r#"{"why_different":"x","lessons":["a","b","c","d"]}"#)
                .1
                .len(),
            3
        );
    }
}

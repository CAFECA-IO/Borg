//! Info: (20261219 - Luphia)
//! 委託市場的規則（PLAN §7.4、§7.6；CHAIN.md §4.1；M6 第 3 段）：說明的格式、手續費、EV、¼ Kelly、可行性
//! 判斷的問法、工作任務與驗收的文字。
//!
//! - **說明**（Vinculum 物件，公開）：`---` 之間是 TOML（`title`、`deliver` 要交付的檔案、`checks` 驗收用的
//!   shell 指令，在交付的檔案所在的目錄執行），之後是 Markdown 的目標與說明。驗收必須是可執行的檢查：
//!   委託方的 Kernel 照它驗收，承接方交付前先自己跑一次，爭議時陪審也照它重跑。
//! - **EV**：成功機率 × (報酬 − 手續費) − 行動代謝 − 失敗機率 × 保證金；手續費是報酬的 2%（最少 0.1 nanite）。
//! - **¼ Kelly**：要押保證金時，押金不能超過 0.25 × Kelly 比例 × 可動用的餘額。

use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) micro-nanite。
pub const NANITE: u64 = 1_000_000;
/// Info: (20261219 - Luphia) 委託工作任務的交辦者前綴（`peer:<委託方>`，和其他 Borg 交辦的任務相同）。
pub const WORK_FROM: &str = "peer:";

/// Info: (20261219 - Luphia) 說明的標頭。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    pub title: String,
    /// Info: (20261219 - Luphia) 要交付的檔案（相對路徑）。
    pub deliver: Vec<String>,
    /// Info: (20261219 - Luphia) 驗收的 shell 指令（在交付的檔案所在的目錄執行，結束碼 0 才算通過）。
    pub checks: Vec<String>,
}

/// Info: (20261219 - Luphia)
/// droned 交給 Kernel 的公開委託（`state/commission/offers/<編號>.toml`）；承接成功後同樣的內容加上期限放進
/// `accepted/`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: u64,
    pub client: String,
    pub reward: u64,
    pub deposit: u64,
    pub deliver_blocks: u64,
    /// Info: (20261219 - Luphia) 交付期限（區塊；承接後才有）。
    #[serde(default)]
    pub deadline: u64,
    /// Info: (20261219 - Luphia) 指定給自己的。
    #[serde(default)]
    pub assigned: bool,
    /// Info: (20261219 - Luphia) 說明原文。
    pub spec: String,
    /// Info: (20261219 - Luphia) 委託方有成立的 `flag`、`bad_faith`（鏈上的 `incidents`）。
    #[serde(default)]
    pub public_red: bool,
    /// Info: (20261219 - Luphia) 委託方餘額低於 7 天再生費或負債。
    #[serde(default)]
    pub client_low: bool,
    /// Info: (20261219 - Luphia) 自己可動用的餘額（扣掉轉出下限、負債與 7 天的儲備）。
    #[serde(default)]
    pub free: u64,
    /// Info: (20261219 - Luphia) 自己有負債：只能承接不必押保證金的。
    #[serde(default)]
    pub in_debt: bool,
}

/// Info: (20261219 - Luphia) Kernel 要 droned 發布的委託（`post/<任務>-<序號>.toml`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PostRequest {
    pub task: String,
    pub n: u32,
    pub spec: String,
    pub reward: u64,
    pub deliver_blocks: u64,
    #[serde(default)]
    pub assignee: String,
}

/// Info: (20261219 - Luphia) droned 回報的事（`posted/`、`received/`、`rejected/`、`closed/` 的 `<編號>.toml`）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: u64,
    /// Info: (20261219 - Luphia) 對方（委託方或承接方）。
    #[serde(default)]
    pub peer: String,
    /// Info: (20261219 - Luphia) 發布這件委託的任務（委託方）。
    #[serde(default)]
    pub task: String,
    /// Info: (20261219 - Luphia) `closed`：`completed`、`reopened`、`resolved`、`refunded`（退件沒有爭議）、`cancelled`。
    #[serde(default)]
    pub outcome: String,
    /// Info: (20261219 - Luphia) 自己是 `provider` 或 `client`。
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub award_pct: u8,
    #[serde(default)]
    pub reward: u64,
    #[serde(default)]
    pub spec: String,
}

macro_rules! toml_io {
    ($t:ty) => {
        impl $t {
            pub fn parse(text: &str) -> Result<$t, String> {
                toml::from_str(text).map_err(|e| e.to_string())
            }
            pub fn to_toml(&self) -> String {
                toml::to_string(self).unwrap_or_default()
            }
        }
    };
}
toml_io!(Offer);
toml_io!(PostRequest);
toml_io!(Note);

/// Info: (20261219 - Luphia) 委託的說明。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    pub header: Header,
    pub body: String,
}

impl Spec {
    pub fn parse(md: &str) -> Result<Spec, String> {
        let rest = md
            .trim_start()
            .strip_prefix("---\n")
            .ok_or("說明要以 `---` 開頭的 TOML 標頭（title、deliver、checks）")?;
        let end = rest.find("\n---").ok_or("標頭沒有結束的 `---`")?;
        let header: Header = toml::from_str(&rest[..end]).map_err(|e| format!("標頭：{e}"))?;
        let body = rest[end + 4..].trim().to_owned();
        if header.title.trim().is_empty() {
            return Err("標頭要有 title".into());
        }
        if header.deliver.is_empty() {
            return Err("標頭要列出 deliver（交付的檔案）".into());
        }
        for d in &header.deliver {
            if d.is_empty() || d.starts_with('/') || d.split('/').any(|c| c == "..") {
                return Err(format!("deliver：{d} 不是相對路徑"));
            }
        }
        if header.checks.iter().all(|c| c.trim().is_empty()) {
            return Err("標頭要有 checks：至少一個可以執行的驗收指令".into());
        }
        if body.is_empty() {
            return Err("說明要寫目標與要求".into());
        }
        Ok(Spec { header, body })
    }

    pub fn to_markdown(&self) -> String {
        format!(
            "---\n{}---\n\n{}\n",
            toml::to_string(&self.header).unwrap_or_default(),
            self.body
        )
    }
}

/// Info: (20261219 - Luphia) 完成時銷毀的手續費：報酬的 2%，最少 0.1 nanite（不超過報酬）。
pub fn fee(reward: u64) -> u64 {
    (reward / 50).max(NANITE / 10).min(reward)
}

/// Info: (20261219 - Luphia) 承接的 EV（micro-nanite）。
pub fn ev(p: f64, reward: u64, deposit: u64, cost: u64) -> i64 {
    let p = p.clamp(0.0, 1.0);
    let win = (reward - fee(reward)) as f64;
    (p * win - cost as f64 - (1.0 - p) * deposit as f64).round() as i64
}

/// Info: (20261219 - Luphia) ¼ Kelly 允許押的保證金上限（`free`：可動用的餘額）。不必押保證金時不受限制。
pub fn kelly_stake(p: f64, reward: u64, deposit: u64, cost: u64, free: u64, appetite: f64) -> u64 {
    if deposit == 0 {
        return u64::MAX;
    }
    let gain = reward.saturating_sub(fee(reward)).saturating_sub(cost) as f64;
    if gain <= 0.0 {
        return 0;
    }
    let b = gain / deposit as f64;
    let p = p.clamp(0.0, 1.0);
    let f = (p * b - (1.0 - p)) / b;
    if f <= 0.0 {
        return 0;
    }
    (appetite * f * free as f64) as u64
}

/// Info: (20261219 - Luphia) 可行性判斷的回覆。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Feasibility {
    /// Info: (20261219 - Luphia) 成功的機率 0–1。
    pub p: f64,
    /// Info: (20261219 - Luphia) 預估的步數。
    pub steps: u32,
    #[serde(default)]
    pub why: String,
}

/// Info: (20261219 - Luphia)
/// 可行性判斷的問法。`tools`：另外安裝的工具清單（沒有時空字串）。
///
/// 2026-12-07 .147 評估：原本只寫「你的工具：（沒有已安裝的工具）」，加上「沒把握就給低的機率」，模型以為
/// 自己什麼都不能做，62 題中 60 題回 p = 0（實際通過 95%）。改為說明 drone 本來就能做的事、p 是預期的成功率，
/// 並給一般工作的參考範圍。
pub fn feasibility_prompt(spec: &Spec, reward: u64, deposit: u64, tools: &str) -> String {
    let tools = if tools.trim().is_empty() {
        "另外安裝的工具：沒有。".to_owned()
    } else {
        format!("另外安裝的工具：\n{}", tools.trim())
    };
    format!(
        "有一件公開的委託，估計你實際去做、最後通過驗收的機率。只回覆 JSON：\
{{\"p\": 成功機率 0 到 1, \"steps\": 預估步數, \"why\": \"一句理由\"}}。\n\n\
你的能力：在沙箱的工作目錄裡執行 shell 指令（Linux 或 macOS，有 python3）、讀寫檔案，一步一個動作，可以分多步完成；\
只能存取工作目錄與委託提供的檔案，連網受指令限制。{tools}\n\n\
估計方式：p 是你預期的成功率，不是信心門檻。一般的檔案處理、文字整理、shell 與 Python 小程式，做得到時通常在 \
0.6 到 0.95；需求模糊、步驟多或驗收嚴格就往下調。只有需要你沒有的資源（GPU、帳號、付費服務、委託沒有提供的\
私人資料）或說明看不懂時才給 0。\n\n\
報酬 {} nanite，保證金 {} nanite。\n\n委託說明：\n{}",
        reward as f64 / NANITE as f64,
        deposit as f64 / NANITE as f64,
        spec.to_markdown()
    )
}

pub fn parse_feasibility(text: &str) -> Option<Feasibility> {
    let t = text.trim();
    let start = t.find('{')?;
    let end = t.rfind('}')?;
    let f: Feasibility = serde_json::from_str(&t[start..=end]).ok()?;
    (f.p.is_finite() && (0.0..=1.0).contains(&f.p)).then_some(f)
}

/// Info: (20261219 - Luphia) 承接或不承接的判斷結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    pub accept: bool,
    pub reason: String,
    pub ev: i64,
}

/// Info: (20261219 - Luphia) 依可行性、EV 與 ¼ Kelly 決定（指令、互動姿態與曝險上限由 Kernel 先檢查）。
pub fn decide(
    f: &Feasibility,
    reward: u64,
    deposit: u64,
    step_cost: u64,
    free: u64,
    appetite: f64,
) -> Decision {
    let cost = step_cost.saturating_mul(f.steps.max(1) as u64);
    let e = ev(f.p, reward, deposit, cost);
    let n = |m: i64| format!("{:.2}", m as f64 / NANITE as f64);
    if e <= 0 {
        return Decision {
            accept: false,
            reason: format!(
                "EV {} nanite ≤ 0（成功機率 {:.2}、預估 {} 步）",
                n(e),
                f.p,
                f.steps
            ),
            ev: e,
        };
    }
    let cap = kelly_stake(f.p, reward, deposit, cost, free, appetite);
    if deposit > cap {
        return Decision {
            accept: false,
            reason: format!(
                "保證金 {} nanite 超過 ¼ Kelly 的上限 {} nanite",
                n(deposit as i64),
                n(cap.min(i64::MAX as u64) as i64)
            ),
            ev: e,
        };
    }
    Decision {
        accept: true,
        reason: format!(
            "EV {} nanite（成功機率 {:.2}、預估 {} 步）",
            n(e),
            f.p,
            f.steps
        ),
        ev: e,
    }
}

/// Info: (20261219 - Luphia) 承接後的工作任務。
pub fn work_request(id: u64, spec: &Spec, reward: u64, deadline: u64) -> String {
    format!(
        "委託 #{id}：{title}（報酬 {reward} nanite，交付期限：區塊 {deadline}）\n\n\
把下面這些檔案做在工作目錄：{files}。完成後 Kernel 會先在工作目錄跑一次驗收指令，全部通過才交付；\
不通過的交付會被退件，保證金也可能被沒收。\n\n驗收指令：\n{checks}\n\n委託說明：\n{body}",
        title = spec.header.title,
        reward = reward as f64 / NANITE as f64,
        files = spec.header.deliver.join("、"),
        checks = spec
            .header
            .checks
            .iter()
            .map(|c| format!("- `{c}`"))
            .collect::<Vec<_>>()
            .join("\n"),
        body = spec.body,
    )
}

/// Info: (20261219 - Luphia) 陪審審委託爭議的選項：給承接方報酬的 0、25、50、75、100%（協定的選項 1–5）。
pub fn award_option(pct: u8) -> Option<u8> {
    match pct {
        0 => Some(1),
        25 => Some(2),
        50 => Some(3),
        75 => Some(4),
        100 => Some(5),
        _ => None,
    }
}

pub fn option_pct(option: u8) -> u8 {
    option.saturating_sub(1).min(4) * 25
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "---\ntitle = \"寫一個問候\"\ndeliver = [\"hello.txt\"]\nchecks = [\"grep -q 你好 hello.txt\"]\n---\n\n寫一個 hello.txt，內容要有「你好」。\n";

    #[test]
    fn specs_need_deliverables_and_checks() {
        let s = Spec::parse(SPEC).unwrap();
        assert_eq!(s.header.deliver, ["hello.txt"]);
        assert_eq!(Spec::parse(&s.to_markdown()).unwrap(), s);
        assert!(Spec::parse("沒有標頭").is_err());
        assert!(
            Spec::parse(&SPEC.replace("checks = [\"grep -q 你好 hello.txt\"]", "checks = []"))
                .is_err()
        );
        assert!(Spec::parse(&SPEC.replace("hello.txt\"]\nchecks", "../x\"]\nchecks")).is_err());
    }

    /// Info: (20261219 - Luphia) 2026-12-07 評估：只寫「沒有已安裝的工具」時模型以為什麼都不能做而回 p = 0；問法要說明本來就能做的事。
    #[test]
    fn the_feasibility_prompt_states_what_a_drone_can_do() {
        let s = Spec::parse(SPEC).unwrap();
        let p = feasibility_prompt(&s, 10 * NANITE, 0, "");
        assert!(
            p.contains("你的能力") && p.contains("shell") && p.contains("另外安裝的工具：沒有")
        );
        assert!(p.contains("不是信心門檻") && !p.contains("沒把握就給低的機率"));
        assert!(feasibility_prompt(&s, NANITE, 0, "- csv-tool：整理 CSV").contains("csv-tool"));
    }

    #[test]
    fn ev_and_kelly_decide() {
        assert_eq!(fee(NANITE), NANITE / 10);
        assert_eq!(fee(10 * NANITE), NANITE / 5);
        assert_eq!(fee(100 * NANITE), 2 * NANITE);
        assert_eq!(fee(NANITE / 20), NANITE / 20);
        let f = Feasibility {
            p: 0.9,
            steps: 10,
            why: String::new(),
        };
        // Info: (20261219 - Luphia) 10 nanite、免保證金、每步 0.02：EV = 0.9 × 9.8 − 0.2 = 8.62
        let d = decide(&f, 10 * NANITE, 0, 20_000, 0, 0.25);
        assert!(d.accept && d.ev == 8_620_000, "{d:?}");
        // Info: (20261219 - Luphia) 保證金 20 而可動用只有 10：¼ Kelly 不允許
        let d = decide(&f, 100 * NANITE, 20 * NANITE, 20_000, 10 * NANITE, 0.25);
        assert!(!d.accept && d.reason.contains("Kelly"), "{d:?}");
        // Info: (20261219 - Luphia) 可動用 1000 時可以
        assert!(decide(&f, 100 * NANITE, 20 * NANITE, 20_000, 1000 * NANITE, 0.25).accept);
        // Info: (20261219 - Luphia) 做不到的不接
        let no = Feasibility {
            p: 0.0,
            steps: 3,
            why: String::new(),
        };
        assert!(!decide(&no, 10 * NANITE, 0, 20_000, 0, 0.25).accept);
        assert_eq!(
            parse_feasibility("好的 {\"p\":0.7,\"steps\":4}")
                .unwrap()
                .steps,
            4
        );
        assert!(parse_feasibility("{\"p\":2,\"steps\":4}").is_none());
        assert_eq!((award_option(75), option_pct(4)), (Some(4), 75));
    }
}

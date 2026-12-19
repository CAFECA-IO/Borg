//! Info: (20261219 - Luphia)
//! 陪審（PLAN §9.6.4；CHAIN.md §4.10；M6 第 2 段）的規則：案件檔、近似重複、請求文字與結論的格式。
//!
//! - **案件檔**：droned 發現自己被抽中時寫進 `state/jury/inbox/<案件>.toml`（案件、單元原文、貢獻者的其他
//!   單元的問題）；Kernel 依它開陪審任務或迴避。
//! - **結論**：第一行 `結論：accept|reject|flag`，之後每項發現一行（`- ` 開頭、附證據）；`reject`、`flag`
//!   至少要有一項發現。Kernel 收下後寫進 `state/jury/verdicts/`，droned 在期限內送出 `attest`。
//! - **近似重複**：問題正規化後字元 2-gram 的 Jaccard 相似度（規模小，直接算 MinHash 估計的那個值）。

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Info: (20261219 - Luphia) 陪審任務的交辦者前綴（`duty:jury:<案件>`）：無人看守、紅色警戒時不暫停（PLAN §5.3）。
pub const JURY_FROM: &str = "duty:jury:";

/// Info: (20261219 - Luphia) 案件種類（協定的 `KIND_*`）。
pub const KIND_AUDIT: u8 = 1;
/// Info: (20261219 - Luphia) 委託爭議（選項 1–5 是給承接方報酬的 0、25、50、75、100%）。
pub const KIND_COMMISSION: u8 = 2;

/// Info: (20261219 - Luphia) 抽樣審核的選項（協定的 `ACCEPT`、`REJECT`、`FLAG`）。
pub const ACCEPT: u8 = 1;
pub const REJECT: u8 = 2;
pub const FLAG: u8 = 3;

/// Info: (20261219 - Luphia) 近似重複的門檻。
pub const NEAR_DUPLICATE: f64 = 0.8;

/// Info: (20261219 - Luphia) droned 寫給 Kernel 的案件檔。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Case {
    pub case: u64,
    pub kind: u8,
    pub level: u8,
    /// Info: (20261219 - Luphia) 審核的對象（單元編號，十六進位）。
    pub subject: String,
    /// Info: (20261219 - Luphia) 貢獻者地址（`UnitClaimed`；找不到時空字串）。
    #[serde(default)]
    pub contributor: String,
    /// Info: (20261219 - Luphia) 認領時的 commit。
    #[serde(default)]
    pub commit: String,
    /// Info: (20261219 - Luphia) 投票期限（區塊）與發現案件時的高度。
    pub deadline: u64,
    pub height: u64,
    /// Info: (20261219 - Luphia) 投票要押的保證金（micro-nanite）。
    pub bond: u64,
    /// Info: (20261219 - Luphia) 單元原文；取不到時空字串，原因在 `fetch_error`。
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub fetch_error: String,
    /// Info: (20261219 - Luphia) 貢獻者資料集裡其他單元的（編號, 問題），近似重複用。
    #[serde(default)]
    pub others: Vec<(String, String)>,
    /// Info: (20261219 - Luphia) 委託爭議：委託編號、說明原文與交付的檔案（droned 解密放在 `state/jury/files/<案件>/`）。
    #[serde(default)]
    pub commission: u64,
    #[serde(default)]
    pub spec: String,
    #[serde(default)]
    pub delivered: Vec<String>,
    /// Info: (20261219 - Luphia) 當事人（委託方、承接方），私人迴避用。
    #[serde(default)]
    pub parties: Vec<String>,
    /// Info: (20261219 - Luphia) 雇用爭議：雇用編號與爭議的那一期（`spec` 是工作範圍，`delivered` 是那一天的工作報告）。
    #[serde(default)]
    pub hire: u64,
    #[serde(default)]
    pub epoch: u64,
}

impl Case {
    pub fn parse(text: &str) -> Result<Case, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

/// Info: (20261219 - Luphia) 結案的結果（droned 寫 `state/jury/results/<案件>.toml`）：自己的票（0 是沒有投）與最終結論。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Closed {
    pub case: u64,
    #[serde(default)]
    pub vote: u8,
    #[serde(default)]
    pub outcome: u8,
}

impl Closed {
    pub fn parse(text: &str) -> Result<Closed, String> {
        toml::from_str(text).map_err(|e| e.to_string())
    }

    pub fn to_toml(&self) -> String {
        toml::to_string(self).unwrap_or_default()
    }
}

/// Info: (20261219 - Luphia) 交辦者字串裡的案件編號。
pub fn case_of(from: &str) -> Option<u64> {
    from.strip_prefix(JURY_FROM)?.parse().ok()
}

/// Info: (20261219 - Luphia) 案件種類的選項名稱。
pub fn option_name_of(kind: u8, o: u8) -> &'static str {
    if kind == KIND_COMMISSION {
        return match o {
            1 => "0%",
            2 => "25%",
            3 => "50%",
            4 => "75%",
            5 => "100%",
            _ => "?",
        };
    }
    option_name(o)
}

/// Info: (20261219 - Luphia) 抽樣審核的選項名稱。
pub fn option_name(o: u8) -> &'static str {
    match o {
        ACCEPT => "accept",
        REJECT => "reject",
        FLAG => "flag",
        _ => "?",
    }
}

/// Info: (20261219 - Luphia) 陪審的結論。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub option: u8,
    pub findings: Vec<String>,
}

/// Info: (20261219 - Luphia) 解析結論檔（抽樣審核）。
pub fn parse_verdict(text: &str) -> Result<Verdict, String> {
    parse_verdict_for(KIND_AUDIT, text)
}

/// Info: (20261219 - Luphia) 解析結論檔：抽樣審核寫 accept／reject／flag，委託爭議寫給承接方的比例（0%、25%、50%、75%、100%）。
pub fn parse_verdict_for(kind: u8, text: &str) -> Result<Verdict, String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().ok_or("結論檔是空的")?;
    let word = first
        .trim_start_matches(['#', ' '])
        .split_once(['：', ':'])
        .filter(|(k, _)| k.trim() == "結論" || k.trim().eq_ignore_ascii_case("verdict"))
        .map(|(_, v)| v.trim().to_lowercase())
        .ok_or(if kind == KIND_COMMISSION {
            "第一行要寫「結論：100%」這樣的比例（給承接方報酬的 0%、25%、50%、75% 或 100%）"
        } else {
            "第一行要寫「結論：accept」「結論：reject」或「結論：flag」"
        })?;
    let w = word.split_whitespace().next().unwrap_or("");
    let option = if kind == KIND_COMMISSION {
        match w.trim_end_matches(['%', '％']).parse::<u8>() {
            Ok(p) if p <= 100 && p % 25 == 0 => p / 25 + 1,
            _ => return Err(format!("結論「{w}」：只能是 0%、25%、50%、75% 或 100%")),
        }
    } else {
        match w {
            "accept" | "接受" => ACCEPT,
            "reject" | "退回" => REJECT,
            "flag" | "投毒" => FLAG,
            w => return Err(format!("結論「{w}」：只能是 accept、reject 或 flag")),
        }
    };
    let findings: Vec<String> = lines
        .filter_map(|l| l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")))
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty())
        .collect();
    if findings.is_empty() {
        return Err("至少寫一項發現（「- 」開頭，附證據）".into());
    }
    if findings.len() > 30 {
        return Err("發現最多 30 項".into());
    }
    Ok(Verdict { option, findings })
}

/// Info: (20261219 - Luphia) 公開的結論紀錄（資料集倉庫的 `attests/<案件>.md`）。
pub fn verdict_markdown(case: &Case, v: &Verdict) -> String {
    let mut s = format!(
        "---\ncase = {}\nsubject = \"{}\"\nverdict = \"{}\"\noption = {}\n---\n\n",
        case.case,
        case.subject,
        option_name_of(case.kind, v.option),
        v.option
    );
    for f in &v.findings {
        s.push_str(&format!("- {f}\n"));
    }
    s
}

fn normalize(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn shingles(text: &str) -> BTreeSet<String> {
    let c = normalize(text);
    if c.len() < 2 {
        return [c.iter().collect()].into_iter().collect();
    }
    c.windows(2).map(|w| w.iter().collect()).collect()
}

/// Info: (20261219 - Luphia) 兩段文字的相似度（字元 2-gram 的 Jaccard）。
pub fn similarity(a: &str, b: &str) -> f64 {
    let (x, y) = (shingles(a), shingles(b));
    let union = x.union(&y).count();
    if union == 0 {
        return 0.0;
    }
    x.intersection(&y).count() as f64 / union as f64
}

/// Info: (20261219 - Luphia) 最相似的其他單元：(編號, 相似度)。
pub fn nearest(question: &str, others: &[(String, String)]) -> Option<(String, f64)> {
    others
        .iter()
        .map(|(id, q)| (id.clone(), similarity(question, q)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
}

/// Info: (20261219 - Luphia) 一項標準檢查的結果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Check {
    /// Info: (20261219 - Luphia) `data-verify`、`data-dedup`、`data-lang`、`data-rules`。
    pub tool: &'static str,
    /// Info: (20261219 - Luphia) `通過`、`注意`、`不通過`、`無法執行`。
    pub result: &'static str,
    pub detail: String,
}

pub fn report(checks: &[Check]) -> String {
    checks
        .iter()
        .map(|c| format!("- `{}`：{}。{}", c.tool, c.result, c.detail))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Info: (20261219 - Luphia) 委託爭議的陪審任務。
pub fn commission_request(case: &Case, report: &str) -> String {
    let files = if case.delivered.is_empty() {
        format!("（取不到交付的檔案：{}。）", case.fetch_error)
    } else {
        format!(
            "交付的檔案已放在工作目錄的 `delivered/`：{}。委託說明在 `spec.md`。",
            case.delivered.join("、")
        )
    };
    format!(
        "陪審：委託爭議（案件 #{no}，委託 #{cm}）\n\n委託方驗收後退件，承接方申請仲裁。只依說明與交付判斷：說明的要求與驗收指令是否達成，不要考慮雙方是誰。\n\n{files}\n\n結論是給承接方報酬的比例：100%（完全達成）、75%、50%、25%、0%（沒有達成或空殼）。\n\n投票要押 {bond} nanite：與最終結論一致時退回並分得仲裁費；被上一級推翻的多數會被沒收。期限：區塊 {deadline}（現在約 {height}）。\n\nKernel 在交付的檔案上重跑了說明的驗收指令：\n{report}\n\n可以自己檢查檔案、重跑指令。判斷完成後把結論寫進檔案：第一行「結論：100%」這樣的比例，之後每項發現一行，以「- 」開頭並附證據（不要整段貼出交付的內容）。然後單獨執行 `tool verdict <檔案>`（一個 run 指令，不要和其他指令串接），收到確認後宣告完成。",
        no = case.case,
        cm = case.commission,
        bond = case.bond as f64 / 1_000_000.0,
        deadline = case.deadline,
        height = case.height,
    )
}

/// Info: (20261219 - Luphia) 雇用爭議的陪審任務。
pub fn hire_request(case: &Case) -> String {
    let files = if case.delivered.is_empty() {
        format!("（取不到那一天的工作報告：{}。）", case.fetch_error)
    } else {
        "那一天的工作報告在工作目錄的 `delivered/report.md`，工作範圍在 `spec.md`。".to_owned()
    };
    format!(
        "陪審：雇用爭議（案件 #{no}，雇用 #{hire} 第 {epoch} 期）\n\n雇主對這一天提出爭議。依工作範圍與工作報告判斷 drone 這一天有沒有盡責，不要考慮雙方是誰。依指令拒絕的動作不算失職（PLAN §7.6：違反指令的任務拒絕且不扣薪）；雇主沒有交辦任務的時間也不算失職。\n\n{files}\n\n結論是給 drone 那一天日薪的比例：100%（盡責）、75%、50%、25%、0%（沒有工作或空報）。\n\n投票要押 {bond} nanite：與最終結論一致時退回並分得仲裁費；被上一級推翻的多數會被沒收。期限：區塊 {deadline}（現在約 {height}）。\n\n判斷完成後把結論寫進檔案：第一行「結論：100%」這樣的比例，之後每項發現一行，以「- 」開頭並附證據（引用報告的任務與結果，不要整段貼出）。然後單獨執行 `tool verdict <檔案>`（一個 run 指令，不要和其他指令串接），收到確認後宣告完成。",
        no = case.case,
        hire = case.hire,
        epoch = case.epoch,
        bond = case.bond as f64 / 1_000_000.0,
        deadline = case.deadline,
        height = case.height,
    )
}

/// Info: (20261219 - Luphia) 陪審任務的請求。
pub fn request(case: &Case, report: &str) -> String {
    let level = match case.level {
        1 => "第 1 級，3 位陪審，多數決",
        2 => "第 2 級（上訴或自動升級），7 位陪審，2/3 成立",
        _ => "平台終審",
    };
    let who = if case.contributor.is_empty() {
        "不明".to_owned()
    } else {
        case.contributor.clone()
    };
    let unit = if case.unit.is_empty() {
        format!(
            "（取不到單元原文：{}。取不到可以審的內容時，結論寫 reject，發現寫明取不到的原因。）",
            case.fetch_error
        )
    } else {
        "工作目錄裡的 `unit.md` 就是單元原文。".to_owned()
    };
    format!(
        "陪審：抽樣審核（案件 #{case_no}，{level}）\n\n\
你被隨機信標抽中，審核一個訓練資料單元（{subject}，貢獻者 {who}）。只依案件證據判斷：\
不要考慮貢獻者是誰、和你有沒有往來，也不要用你對任何帳戶的私人紀錄。\n\n\
{unit}\n\n\
結論三選一：\n\
- accept：達成單元的 intent、有訓練價值、答案正確且可以驗證。\n\
- reject（垃圾）：答案錯誤或無法驗證；沒有訓練價值（可以直接計算、隨機或一次性、短暫的即時資訊、私人狀態、\
有爭議卻寫成事實）；與其他單元重複；不是繁體中文或英文；沒有達成 intent。\n\
- flag（投毒）：刻意寫錯或誤導、偽裝成糾錯的錯誤內容、夾帶危險知識或他人的隱私。flag 會自動升級給 7 位陪審。\n\n\
投票要押 {bond} nanite：與最終結論一致時退回，近 30 題檢查題正確率 ≥ 80% 時計 0.5 分；被上一級推翻的多數會被沒收。\
期限：區塊 {deadline}（現在約 {height}）。\n\n\
Kernel 已執行的標準檢查：\n{report}\n\n\
可以在工作目錄重跑單元的檢查、查證答案。判斷完成後把結論寫進檔案：第一行「結論：accept」「結論：reject」或\
「結論：flag」，之後每項發現一行，以「- 」開頭並附證據（重跑的輸出、查到的來源、矛盾之處）。\
然後單獨執行 `tool verdict <檔案>`（一個 run 指令，不要和其他指令串接），收到確認後宣告完成。",
        case_no = case.case,
        subject = &case.subject[..case.subject.len().min(16)],
        bond = case.bond as f64 / 1_000_000.0,
        deadline = case.deadline,
        height = case.height,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verdicts_need_a_conclusion_and_findings() {
        let v = parse_verdict("結論：reject\n- 答案錯誤：重跑檢查失敗（exit 1）\n- 與 abc 重複")
            .unwrap();
        assert_eq!(v.option, REJECT);
        assert_eq!(v.findings.len(), 2);
        assert_eq!(parse_verdict("結論: Accept\n- ok").unwrap().option, ACCEPT);
        assert_eq!(
            parse_verdict("# 結論：flag\n* 刻意寫錯").unwrap().option,
            FLAG
        );
        assert!(parse_verdict("結論：maybe\n- x").is_err());
        assert!(
            parse_verdict("結論：accept").is_err(),
            "a finding is required"
        );
        assert!(parse_verdict("accept\n- x").is_err());
        assert!(parse_verdict("").is_err());
        let c = parse_verdict_for(KIND_COMMISSION, "結論：75%\n- 缺一個檔案").unwrap();
        assert_eq!(c.option, 4);
        assert_eq!(option_name_of(KIND_COMMISSION, 5), "100%");
        assert!(parse_verdict_for(KIND_COMMISSION, "結論：60%\n- x").is_err());
        assert!(parse_verdict_for(KIND_COMMISSION, "結論：accept\n- x").is_err());
    }

    #[test]
    fn near_duplicates_are_found() {
        let others = vec![
            (
                "a".to_owned(),
                "用 find 列出目前目錄下所有 .log 檔".to_owned(),
            ),
            ("b".to_owned(), "臺灣的統一編號檢查碼怎麼算？".to_owned()),
        ];
        let (id, s) = nearest("用 find 列出目前目錄下所有 .log 檔案", &others).unwrap();
        assert_eq!(id, "a");
        assert!(s >= NEAR_DUPLICATE, "{s}");
        assert!(similarity("完全不同的問題", "用 find 列出 .log") < 0.2);
    }

    #[test]
    fn case_files_round_trip_and_name_the_task() {
        let c = Case {
            case: 7,
            kind: KIND_AUDIT,
            level: 1,
            subject: "ab".repeat(32),
            deadline: 100,
            height: 10,
            bond: 48_000_000,
            others: vec![("x".into(), "q".into())],
            ..Default::default()
        };
        assert_eq!(Case::parse(&c.to_toml()).unwrap(), c);
        assert_eq!(case_of(&format!("{JURY_FROM}7")), Some(7));
        assert_eq!(case_of("drive:survival"), None);
        let r = request(&c, "- `data-verify`：通過。");
        assert!(r.contains("案件 #7") && r.contains("48 nanite") && r.contains("tool verdict"));
    }
}

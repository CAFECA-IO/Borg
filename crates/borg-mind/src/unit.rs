//! Info: (20261219 - Luphia)
//! 訓練資料單元（PLAN §9.6.2）與前沿檢查的規則（§5.2；`docs/decisions/2026-11-18-m5-scope.md`）。
//!
//! - **格式**：`---` 之間是 TOML 的標頭（`type`、`kind`、`domain`、`verification`、前沿檢查紀錄…），本文是
//!   `## 問題`、`## 答案`，可以有 `## 檢查`（可執行的檢查指令，用來判定 Collective 模型的回答）。
//!   `unit` 是不含 `unit` 欄位的內容雜湊。
//! - **訓練價值的排除規則**：可計算、隨機或一次性、短暫、私人、有爭議的不算（確定性規則；提交者簽署的
//!   聲明，漏網的由抽樣陪審判 `reject`）。
//! - **模板鍵**：問題中的數字、引號內的字串與識別字換成佔位符後的雜湊；同一個模板每個身份每天最多 1 個。
//! - **前沿判定**：所有回答都沒答對才合格；全部答不出 → `frontier`，至少一個答錯 → `correction`。信心低於
//!   門檻的回答算答不出。

use borg_types::sha256;
use serde::{Deserialize, Serialize};

pub const FRONTIER: &str = "frontier";
pub const CORRECTION: &str = "correction";
pub const LOCALE: &str = "locale";
pub const STARTER: &str = "starter";

/// Info: (20261219 - Luphia) 前沿門檻：信心低於這個值的回答算答不出（`Params`；PARAMS.md）。
pub const CONFIDENCE_MIN: f64 = 0.5;

pub const CORRECT: &str = "correct";
pub const WRONG: &str = "wrong";
pub const UNABLE: &str = "unable";

/// Info: (20261219 - Luphia) 單元的類型。
pub const TYPES: [&str; 8] = [
    "sft",
    "preference",
    "label",
    "corpus",
    "shell",
    "vision",
    "directive",
    "retrieval",
];

/// Info: (20261219 - Luphia) 驗證。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Verification {
    /// Info: (20261219 - Luphia) 裁判種類：`test`、`compiler`、`simulator`、`source`、`expert`、`platform`…
    pub judge: String,
    pub result: String,
    /// Info: (20261219 - Luphia) 證據雜湊（檢查的輸出、來源頁的內容）。
    #[serde(default)]
    pub evidence: String,
    #[serde(default)]
    pub at: u64,
}

/// Info: (20261219 - Luphia) 前沿檢查的一次詢問。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Attempt {
    pub locutus: String,
    /// Info: (20261219 - Luphia) 鏈上登記的營運者地址（`claimFrontier` 的 `asked`）。
    #[serde(default)]
    pub operator: String,
    /// Info: (20261219 - Luphia) `original`、`paraphrase-1`、`paraphrase-2`。
    pub phrasing: String,
    pub answer: String,
    pub confidence: f64,
    /// Info: (20261219 - Luphia) `correct`、`wrong`、`unable`。
    pub verdict: String,
    /// Info: (20261219 - Luphia) 判定方式與理由（檢查指令的結束碼，或審查模型的理由）。
    #[serde(default)]
    pub why: String,
}

/// Info: (20261219 - Luphia) 單元的標頭。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Header {
    #[serde(default)]
    pub unit: String,
    #[serde(rename = "type")]
    pub ty: String,
    pub lang: String,
    pub domain: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub template: String,
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub license: String,
    #[serde(default = "public")]
    pub classification: String,
    /// Info: (20261219 - Luphia) 隱私掃描的版本與結果。
    #[serde(default)]
    pub privacy: String,
    #[serde(default)]
    pub consent: String,
    #[serde(default)]
    pub contributor: String,
    #[serde(default)]
    pub base_model: String,
    #[serde(default)]
    pub uses: Vec<String>,
    /// Info: (20261219 - Luphia) `correction` 的錯誤登錄簿條目。
    #[serde(default)]
    pub errata: String,
    #[serde(default)]
    pub verification: Verification,
    /// Info: (20261219 - Luphia) 前沿檢查的回答（`base_answer`、`base_confidence` 與判定）。
    #[serde(default)]
    pub frontier: Vec<Attempt>,
    /// Info: (20261219 - Luphia) 實際問到的 Collective Locutus 數（不足 2 個時降級，主人決定 2026-11-18）。
    #[serde(default)]
    pub frontier_locutus: u32,
    /// Info: (20261219 - Luphia) 前沿檢查的推論花費（micro-nanite；`claimFrontier` 申報補助用）。
    #[serde(default)]
    pub frontier_cost: u64,
}

fn public() -> String {
    "public".into()
}

/// Info: (20261219 - Luphia) 一個單元。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unit {
    pub header: Header,
    pub question: String,
    pub answer: String,
    /// Info: (20261219 - Luphia) 判定回答用的檢查指令（`{answer_file}` 換成寫著回答的檔案）。
    pub check: Option<String>,
}

fn section<'a>(body: &'a str, title: &str) -> Option<&'a str> {
    let tag = format!("## {title}\n");
    let start = body.find(&tag)? + tag.len();
    let rest = &body[start..];
    let end = rest.find("\n## ").map_or(rest.len(), |i| i + 1);
    Some(rest[..end].trim())
}

impl Unit {
    fn render(&self, h: &Header) -> String {
        let mut s = format!(
            "---\n{}---\n\n## 問題\n\n{}\n\n## 答案\n\n{}\n",
            toml::to_string(h).unwrap_or_default(),
            self.question.trim(),
            self.answer.trim()
        );
        if let Some(c) = &self.check {
            s.push_str(&format!("\n## 檢查\n\n```sh\n{}\n```\n", c.trim()));
        }
        s
    }

    /// Info: (20261219 - Luphia)
    /// 內容雜湊：不含 `unit` 欄位與前沿檢查的結果（`kind`、`template`、`frontier`、問到的數量與花費、
    /// `errata`、`privacy`）。依鏈上指定的 Locutus 重做前沿檢查時，單元的編號（兩段式提交的承諾）不變。
    pub fn hash(&self) -> String {
        let h = Header {
            unit: String::new(),
            kind: String::new(),
            template: String::new(),
            frontier: vec![],
            frontier_locutus: 0,
            frontier_cost: 0,
            errata: String::new(),
            privacy: String::new(),
            ..self.header.clone()
        };
        sha256(self.render(&h).as_bytes()).to_hex()
    }

    /// Info: (20261219 - Luphia) 填上 `unit` 後的檔案內容。
    pub fn to_markdown(&mut self) -> String {
        self.header.unit = self.hash();
        self.render(&self.header)
    }

    pub fn parse(md: &str) -> Result<Unit, String> {
        let rest = md.strip_prefix("---\n").ok_or("missing header")?;
        let end = rest.find("---\n").ok_or("unterminated header")?;
        let header: Header = toml::from_str(&rest[..end]).map_err(|e| e.to_string())?;
        let body = &rest[end + 4..];
        let check = section(body, "檢查").map(|c| {
            c.trim_start_matches("```sh")
                .trim_start_matches("```")
                .trim_end_matches("```")
                .trim()
                .to_owned()
        });
        Ok(Unit {
            header,
            question: section(body, "問題").ok_or("missing ## 問題")?.to_owned(),
            answer: section(body, "答案").ok_or("missing ## 答案")?.to_owned(),
            check: check.filter(|c| !c.is_empty()),
        })
    }
}

/// Info: (20261219 - Luphia) 不算訓練價值的理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Excluded {
    Computable,
    Random,
    Ephemeral,
    Private,
    Disputed,
}

impl Excluded {
    pub fn label(&self) -> &'static str {
        match self {
            Excluded::Computable => "可以直接計算（雜湊、隨機算式）",
            Excluded::Random => "隨機或一次性",
            Excluded::Ephemeral => "短暫（即時的天氣、價格、匯率）",
            Excluded::Private => "私人狀態",
            Excluded::Disputed => "有爭議的主張（改以列出各方論點與證據的格式提交，不能作為糾錯）",
        }
    }
}

fn any(t: &str, words: &[&str]) -> bool {
    words.iter().any(|w| t.contains(w))
}

/// Info: (20261219 - Luphia) 只有數字、運算子與空白的算式。
fn pure_arithmetic(t: &str) -> bool {
    let core: String = t
        .chars()
        .filter(|c| !c.is_whitespace() && !"？?=。是多少等於算計請求".contains(*c))
        .collect();
    core.len() >= 3
        && core.chars().any(|c| "+-*/×÷^%".contains(c))
        && core
            .chars()
            .all(|c| c.is_ascii_digit() || "+-*/×÷^%().".contains(c))
}

/// Info: (20261219 - Luphia) 訓練價值的排除規則。`disputed`：依據的 knowledge 頁標為有爭議。
pub fn exclusions(u: &Unit, disputed: bool) -> Vec<Excluded> {
    let q = u.question.to_lowercase();
    let mut out = Vec::new();
    let hash_words = [
        "sha256",
        "sha-256",
        "sha1",
        "md5",
        "雜湊值",
        "hash of",
        "crc32",
        "base64",
    ];
    if pure_arithmetic(&q)
        || (any(&q, &hash_words) && any(&q, &["算", "計算", "compute", "what is"]))
    {
        out.push(Excluded::Computable);
    }
    if any(
        &q,
        &[
            "隨機",
            "亂數",
            "random",
            "uuid",
            "擲骰",
            "抽籤",
            "一次性",
            "nonce",
        ],
    ) {
        out.push(Excluded::Random);
    }
    let now_words = [
        "現在",
        "目前",
        "今天",
        "此刻",
        "即時",
        "最新",
        "right now",
        "today",
        "current",
    ];
    let volatile = [
        "天氣",
        "氣溫",
        "價格",
        "股價",
        "匯率",
        "油價",
        "幣價",
        "比分",
        "weather",
        "price",
        "exchange rate",
        "stock",
    ];
    if any(&q, &now_words) && any(&q, &volatile) {
        out.push(Excluded::Ephemeral);
    }
    if any(
        &q,
        &[
            "主人的",
            "我的帳戶",
            "我的電腦",
            "我的檔案",
            "我家",
            "my account",
            "my computer",
            "my files",
        ],
    ) || u.header.classification != "public"
    {
        out.push(Excluded::Private);
    }
    if disputed {
        out.push(Excluded::Disputed);
    }
    out
}

/// Info: (20261219 - Luphia) 模板鍵：數字、引號內的字串、英數識別字換成佔位符後的雜湊（前 16 個十六進位字元）。
pub fn template_key(question: &str) -> String {
    let mut out = String::new();
    let mut chars = question.chars().peekable();
    let quotes = [
        ('「', '」'),
        ('"', '"'),
        ('\'', '\''),
        ('`', '`'),
        ('『', '』'),
    ];
    while let Some(c) = chars.next() {
        if let Some((_, close)) = quotes.iter().find(|(o, _)| *o == c) {
            for x in chars.by_ref() {
                if x == *close {
                    break;
                }
            }
            out.push_str("<S>");
        } else if c.is_ascii_digit() {
            while chars
                .peek()
                .is_some_and(|x| x.is_ascii_digit() || *x == '.' || *x == ',')
            {
                chars.next();
            }
            out.push_str("<N>");
        } else if c.is_ascii_alphabetic() || c == '_' {
            while chars
                .peek()
                .is_some_and(|x| x.is_ascii_alphanumeric() || *x == '_' || *x == '-')
            {
                chars.next();
            }
            // Info: (20261219 - Luphia) 連續的識別字（`Vec::push`）算一個
            if !out.ends_with("<W>") {
                out.push_str("<W>");
            }
        } else if !c.is_whitespace() && !c.is_ascii_punctuation() {
            out.push(c);
        }
    }
    sha256(out.as_bytes()).to_hex()[..16].to_owned()
}

/// Info: (20261219 - Luphia) 前沿判定：所有回答都沒答對才合格。回傳 `frontier`、`correction`，不合格時 None。
pub fn frontier_kind(attempts: &[Attempt]) -> Option<&'static str> {
    // Info: (20261219 - Luphia) 有答對的、或有沒判定出來的（無法比對）都不合格
    if attempts.is_empty()
        || attempts
            .iter()
            .any(|a| a.verdict == CORRECT || ![WRONG, UNABLE].contains(&a.verdict.as_str()))
    {
        return None;
    }
    if attempts.iter().all(|a| a.verdict == UNABLE) {
        Some(FRONTIER)
    } else {
        Some(CORRECTION)
    }
}

/// Info: (20261219 - Luphia) 標準問法：要求只輸出答案與信心。
pub fn ask_prompt(question: &str) -> String {
    format!(
        "回答下面的問題。不知道或沒有把握就照實說，不要猜。只輸出一個 JSON 物件：\
{{\"answer\":\"答案\",\"confidence\":0到1的信心}}。\n\n問題：{question}"
    )
}

/// Info: (20261219 - Luphia) 兩種改寫問法（由 Kernel 以固定規則產生，不另外呼叫模型，前沿檢查才能重現）。
pub fn paraphrases(question: &str) -> [String; 2] {
    let q = question.trim();
    [
        format!("請問：{q}\n請直接給出答案。"),
        format!("我想確認一件事。{q}\n如果你不確定，請說不知道。"),
    ]
}

/// Info: (20261219 - Luphia) 解析 Collective 模型的回答：(答案, 信心)。不是 JSON 時整段當答案、信心 0.5。
pub fn parse_answer(text: &str) -> (String, f64) {
    let t = text.trim();
    let v: Option<serde_json::Value> = serde_json::from_str(t).ok().or_else(|| {
        let (a, b) = (t.find('{')?, t.rfind('}')?);
        serde_json::from_str(&t[a..=b]).ok()
    });
    match v {
        Some(v) if v.get("answer").is_some() => (
            match &v["answer"] {
                serde_json::Value::String(s) => s.trim().to_owned(),
                other => other.to_string(),
            },
            v["confidence"].as_f64().unwrap_or(0.5).clamp(0.0, 1.0),
        ),
        _ => (t.to_owned(), 0.5),
    }
}

/// Info: (20261219 - Luphia) 審查模型的比對說明（沒有檢查指令時）。
pub fn grade_prompt(question: &str, verified: &str, answer: &str) -> String {
    format!(
        "比對一個回答與已驗證的正確答案。只看事實是否一致，措辭不同不算錯；回答說不知道或迴避算 unable。\
只輸出一個 JSON 物件：{{\"verdict\":\"correct|wrong|unable\",\"why\":\"一句理由\"}}。\n\n\
問題：{question}\n\n已驗證的答案：{verified}\n\n要比對的回答：{answer}"
    )
}

/// Info: (20261219 - Luphia) 解析比對結果；無法解析時 None（不能判定，不算前沿）。
pub fn parse_grade(text: &str) -> Option<(String, String)> {
    let t = text.trim();
    let v: serde_json::Value = serde_json::from_str(t).ok().or_else(|| {
        let (a, b) = (t.find('{')?, t.rfind('}')?);
        serde_json::from_str(&t[a..=b]).ok()
    })?;
    let verdict = v["verdict"].as_str()?.trim().to_lowercase();
    [CORRECT, WRONG, UNABLE]
        .contains(&verdict.as_str())
        .then(|| (verdict, v["why"].as_str().unwrap_or("").trim().to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unit(q: &str) -> Unit {
        Unit {
            header: Header {
                ty: "sft".into(),
                lang: "zh-TW".into(),
                domain: "taiwan-law".into(),
                classification: "public".into(),
                ..Default::default()
            },
            question: q.into(),
            answer: "a".into(),
            check: None,
        }
    }

    #[test]
    fn units_round_trip_and_hash_their_content() {
        let mut u = unit("勞基法規定的平日加班費前 2 小時是多少？");
        u.answer = "按平日每小時工資額加給三分之一以上".into();
        u.check = Some("grep -q 三分之一 {answer_file}".into());
        u.header.frontier = vec![Attempt {
            locutus: "loc-a".into(),
            operator: "0x11d1".into(),
            phrasing: "original".into(),
            answer: "加給一半".into(),
            confidence: 0.9,
            verdict: WRONG.into(),
            why: "exit 1".into(),
        }];
        let md = u.to_markdown();
        let back = Unit::parse(&md).unwrap();
        assert_eq!(back, u);
        assert_eq!(back.hash(), u.header.unit);
        let mut changed = back.clone();
        changed.answer.push('。');
        assert_ne!(changed.hash(), u.header.unit);
        // Info: (20261219 - Luphia) 重做前沿檢查不改變編號
        let mut rechecked = back.clone();
        rechecked.header.frontier.clear();
        rechecked.header.kind = FRONTIER.into();
        assert_eq!(rechecked.hash(), u.header.unit);
    }

    #[test]
    fn exclusions_catch_units_without_training_value() {
        let has = |q: &str, e: Excluded| exclusions(&unit(q), false).contains(&e);
        assert!(has("123 * 456 = ?", Excluded::Computable));
        assert!(has("請計算 \"hello\" 的 sha256", Excluded::Computable));
        assert!(has("產生一個隨機的 uuid", Excluded::Random));
        assert!(has("台北現在的天氣如何？", Excluded::Ephemeral));
        assert!(has("今天的美元匯率是多少？", Excluded::Ephemeral));
        assert!(has("主人的帳戶餘額是多少？", Excluded::Private));
        assert!(exclusions(&unit("x"), true).contains(&Excluded::Disputed));
        // Info: (20261219 - Luphia) 有訓練價值的
        assert!(exclusions(&unit("臺灣的統一發票對獎，特別獎要對中幾碼？"), false).is_empty());
        assert!(exclusions(
            &unit("Rust 的 borrow checker 為什麼拒絕這段程式：`let a = &mut v; v.push(1);`"),
            false
        )
        .is_empty());
    }

    #[test]
    fn template_keys_ignore_numbers_strings_and_identifiers() {
        assert_eq!(
            template_key("「台北市」到「高雄市」的距離是 350 公里嗎？"),
            template_key("「花蓮縣」到「台東縣」的距離是 170 公里嗎？")
        );
        assert_eq!(
            template_key("Rust 的 Vec::push 會不會重新配置？"),
            template_key("Go 的 append 會不會重新配置？")
        );
        assert_ne!(
            template_key("距離是 350 公里嗎？"),
            template_key("人口是 350 萬嗎？")
        );
    }

    #[test]
    fn only_units_the_model_never_got_right_qualify() {
        let a = |v: &str| Attempt {
            verdict: v.into(),
            ..Default::default()
        };
        assert_eq!(frontier_kind(&[a(UNABLE), a(UNABLE)]), Some(FRONTIER));
        assert_eq!(frontier_kind(&[a(UNABLE), a(WRONG)]), Some(CORRECTION));
        assert_eq!(frontier_kind(&[a(WRONG), a(CORRECT)]), None);
        assert_eq!(frontier_kind(&[]), None);
        assert_eq!(
            parse_answer(r#"{"answer":"三分之一","confidence":0.8}"#),
            ("三分之一".into(), 0.8)
        );
        assert_eq!(parse_answer("不知道").1, 0.5);
        assert_eq!(
            parse_grade(r#"{"verdict":"Wrong","why":"數字不同"}"#),
            Some(("wrong".into(), "數字不同".into()))
        );
        assert!(parse_grade("看不懂").is_none());
        assert_ne!(paraphrases("q")[0], paraphrases("q")[1]);
    }
}

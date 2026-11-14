//! 主張分級（PLAN §6.4）：交付、回報與 knowledge 頁裡的主張標為**實測**、**推論**或**猜測**。
//!
//! - 標記寫在主張後面：`〔實測：#123〕`、`〔實測：out/report.csv:12〕`、`〔實測：commit 3f2a9c1〕`、
//!   `〔推論〕`、`〔猜測〕`（也接受半形 `[實測: …]`）。實測可以附多個證據，以 `、` 或 `,` 分隔。
//! - **實測必須附證據指標**：事件編號、檔案:行號、Vinculum commit。沒有證據、或證據解析不到的實測，
//!   Kernel 視為不合格（[`Grade::Measured`] 的條目 `ok == false`）。
//! - 引用的外部來源（網址）必須是這個任務實際讀過的（[`unread_urls`]）。
//! - knowledge 頁的 `status: verified` 只能來自實測主張（[`verified_ok`]）；訓練資料單元只收實測
//!   （[`only_measured`]）。
//! - 解析與檢查是純函式；證據能不能解析由呼叫者提供的 `resolve` 判斷。

/// 主張的等級。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grade {
    Measured,
    Inferred,
    Guess,
}

impl Grade {
    pub fn label(self) -> &'static str {
        match self {
            Grade::Measured => "實測",
            Grade::Inferred => "推論",
            Grade::Guess => "猜測",
        }
    }
}

/// 證據指標。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    Event(u64),
    FileLine(String, u32),
    Commit(String),
    /// 看不懂的指標（原文）。
    Unknown(String),
}

/// 一個主張。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub grade: Grade,
    /// 標記前面的文字（同一行、上一個標記之後）。
    pub text: String,
    pub evidence: Vec<Evidence>,
}

fn parse_evidence(s: &str) -> Evidence {
    let s = s.trim();
    if let Some(n) = s.strip_prefix('#').and_then(|n| n.parse().ok()) {
        return Evidence::Event(n);
    }
    let lower = s.to_lowercase();
    if let Some(h) = lower.strip_prefix("commit").map(str::trim) {
        if (7..=64).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit()) {
            return Evidence::Commit(h.to_owned());
        }
    }
    if let Some((path, line)) = s.rsplit_once(':') {
        if let Ok(l) = line.trim().parse::<u32>() {
            if !path.is_empty() && !path.contains(char::is_whitespace) && l > 0 {
                return Evidence::FileLine(path.to_owned(), l);
            }
        }
    }
    Evidence::Unknown(s.to_owned())
}

/// 解析文字裡的主張標記。
pub fn parse(text: &str) -> Vec<Claim> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        loop {
            let open = [("〔", "〕"), ("[", "]")]
                .iter()
                .filter_map(|(o, c)| rest.find(o).map(|i| (i, *o, *c)))
                .min_by_key(|(i, ..)| *i);
            let Some((i, o, c)) = open else { break };
            let inner_start = i + o.len();
            let Some(j) = rest[inner_start..].find(c) else {
                break;
            };
            let inner = &rest[inner_start..inner_start + j];
            let (head, tail) = match inner.split_once(['：', ':']) {
                Some((h, t)) => (h.trim(), Some(t)),
                None => (inner.trim(), None),
            };
            let grade = match head {
                "實測" => Some(Grade::Measured),
                "推論" => Some(Grade::Inferred),
                "猜測" => Some(Grade::Guess),
                _ => None,
            };
            if let Some(grade) = grade {
                let evidence = tail
                    .map(|t| {
                        t.split(['、', ',', '，'])
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .map(parse_evidence)
                            .collect()
                    })
                    .unwrap_or_default();
                out.push(Claim {
                    grade,
                    text: rest[..i]
                        .trim()
                        .trim_start_matches(['。', '；', '-', ' '])
                        .trim()
                        .to_owned(),
                    evidence,
                });
            }
            rest = &rest[inner_start + j + c.len()..];
        }
    }
    out
}

/// 不合格的實測主張：沒有證據，或有證據解析不到。回傳給模型看的說明。
pub fn invalid(claims: &[Claim], resolve: impl Fn(&Evidence) -> bool) -> Vec<String> {
    claims
        .iter()
        .filter(|c| c.grade == Grade::Measured)
        .filter_map(|c| {
            let short: String = c.text.chars().take(40).collect();
            if c.evidence.is_empty() {
                return Some(format!("「{short}」標為實測但沒有證據"));
            }
            let bad: Vec<String> = c
                .evidence
                .iter()
                .filter(|e| !resolve(e))
                .map(|e| match e {
                    Evidence::Event(n) => format!("#{n}"),
                    Evidence::FileLine(p, l) => format!("{p}:{l}"),
                    Evidence::Commit(h) => format!("commit {h}"),
                    Evidence::Unknown(s) => s.clone(),
                })
                .collect();
            (!bad.is_empty()).then(|| format!("「{short}」的證據解析不到：{}", bad.join("、")))
        })
        .collect()
}

/// 文字裡的網址（http、https）。
pub fn urls(text: &str) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for (i, _) in text.match_indices("http") {
        let rest = &text[i..];
        if !(rest.starts_with("http://") || rest.starts_with("https://")) {
            continue;
        }
        let end = rest
            .find(|c: char| c.is_whitespace() || "〕]）)」>\"'、，。".contains(c))
            .unwrap_or(rest.len());
        let u = rest[..end].trim_end_matches(['.', ',', ';']).to_owned();
        if !v.contains(&u) {
            v.push(u);
        }
    }
    v
}

/// 引用了、但這個任務沒有讀過的網址（`seen` 是任務的動作與結果）。
pub fn unread_urls(text: &str, seen: &[&str]) -> Vec<String> {
    urls(text)
        .into_iter()
        .filter(|u| {
            let base = u.trim_end_matches('/');
            !seen.iter().any(|s| s.contains(base))
        })
        .collect()
}

/// knowledge 頁可以標 `verified`：至少一個主張、全部是實測且都有證據。
pub fn verified_ok(body: &str) -> bool {
    let c = parse(body);
    !c.is_empty()
        && c.iter()
            .all(|c| c.grade == Grade::Measured && !c.evidence.is_empty())
}

/// 訓練資料單元只收實測的主張。
pub fn only_measured(claims: &[Claim]) -> Vec<&Claim> {
    claims
        .iter()
        .filter(|c| c.grade == Grade::Measured && !c.evidence.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claims_are_parsed() {
        let c = parse(
            "共 12 筆〔實測：#42、out/report.csv:3〕。原因可能是編碼〔推論〕；明天會更多[猜測]\n版本 1.2〔實測: commit 3f2a9c1d〕",
        );
        assert_eq!(c.len(), 4);
        assert_eq!(c[0].grade, Grade::Measured);
        assert_eq!(c[0].text, "共 12 筆");
        assert_eq!(
            c[0].evidence,
            vec![
                Evidence::Event(42),
                Evidence::FileLine("out/report.csv".into(), 3)
            ]
        );
        assert_eq!(c[1].grade, Grade::Inferred);
        assert_eq!(c[2].grade, Grade::Guess);
        assert_eq!(c[3].evidence, vec![Evidence::Commit("3f2a9c1d".into())]);
        // 其他方括號不是主張
        assert!(parse("見 [README] 與 [1]").is_empty());
    }

    #[test]
    fn measured_claims_need_resolvable_evidence() {
        let c = parse("A〔實測〕 B〔實測：#5〕 C〔實測：#9〕 D〔推論〕");
        let bad = invalid(&c, |e| *e == Evidence::Event(5));
        assert_eq!(bad.len(), 2, "{bad:?}");
        assert!(bad[0].contains("沒有證據") && bad[1].contains("#9"));
        assert_eq!(only_measured(&c).len(), 2);
    }

    #[test]
    fn sources_must_have_been_read() {
        let t = "依 https://example.com/a 與 https://gov.tw/x。";
        let seen = ["curl -s https://example.com/a"];
        assert_eq!(unread_urls(t, &seen), vec!["https://gov.tw/x"]);
    }

    #[test]
    fn verified_pages_need_measured_claims_only() {
        assert!(verified_ok("稅率 5%〔實測：#1〕"));
        assert!(!verified_ok("稅率 5%〔實測：#1〕\n可能會調整〔猜測〕"));
        assert!(!verified_ok("沒有標記的頁"));
    }
}

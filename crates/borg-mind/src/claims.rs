//! Info: (20261219 - Luphia)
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

/// Info: (20261219 - Luphia) 主張的等級。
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

/// Info: (20261219 - Luphia) 證據指標。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// Info: (20261219 - Luphia) `#N`：事件編號，或這個任務的第 N 步（模型常以步驟編號引用）。
    Event(u64),
    /// Info: (20261219 - Luphia) 「第 N 步」「step N」。
    Step(u32),
    FileLine(String, u32),
    Commit(String),
    /// Info: (20261219 - Luphia) 看不懂的指標（原文）。
    Unknown(String),
}

/// Info: (20261219 - Luphia) 一個主張。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claim {
    pub grade: Grade,
    /// Info: (20261219 - Luphia) 標記前面的文字（同一行、上一個標記之後）。
    pub text: String,
    pub evidence: Vec<Evidence>,
}

fn digits_at(cs: &[char], mut i: usize) -> Option<(u64, usize)> {
    while i < cs.len() && cs[i] == ' ' {
        i += 1;
    }
    let start = i;
    while i < cs.len() && cs[i].is_ascii_digit() {
        i += 1;
    }
    (i > start)
        .then(|| cs[start..i].iter().collect::<String>().parse().ok())
        .flatten()
        .map(|n| (n, i))
}

/// Info: (20261219 - Luphia)
/// 一段證據文字裡的指標：`#N`、「第 N 步」、`step N`、`檔案:行`（或 `檔案:起-迄`，取迄）、`commit <hex>`。
/// 模型常把指標寫在說明文字裡（「第 3 步 tar 建立成功」），所以在整段裡找；找不到就是 `Unknown`。
fn parse_evidence(s: &str) -> Vec<Evidence> {
    let s = s.trim();
    let cs: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < cs.len() {
        if cs[i] == '#' {
            if let Some((n, j)) = digits_at(&cs, i + 1) {
                out.push(Evidence::Event(n));
                i = j;
                continue;
            }
            // Info: (20261219 - Luphia) 「#第3步」
        }
        if cs[i] == '第' {
            if let Some((n, j)) = digits_at(&cs, i + 1) {
                let mut k = j;
                while k < cs.len() && cs[k] == ' ' {
                    k += 1;
                }
                if k < cs.len() && cs[k] == '步' {
                    out.push(Evidence::Step(n as u32));
                    i = k + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    let lower = s.to_lowercase();
    for (i, _) in lower.match_indices("step") {
        let rest: Vec<char> = lower[i + 4..].chars().collect();
        if let Some((n, _)) = digits_at(&rest, 0) {
            out.push(Evidence::Step(n as u32));
        }
    }
    let words: Vec<&str> = s
        .split(|c: char| c.is_whitespace() || "（）()「」".contains(c))
        .filter(|w| !w.is_empty())
        .collect();
    for (k, w) in words.iter().enumerate() {
        let wl = w.to_lowercase();
        if wl == "commit" {
            if let Some(h) = words.get(k + 1) {
                if (7..=64).contains(&h.len()) && h.chars().all(|c| c.is_ascii_hexdigit()) {
                    out.push(Evidence::Commit(h.to_lowercase()));
                }
            }
            continue;
        }
        let w = w.trim_end_matches(['。', '；', '：']);
        if let Some((path, line)) = w.rsplit_once(':') {
            let end = line.rsplit('-').next().unwrap_or(line);
            if let Ok(l) = end.trim().parse::<u32>() {
                if !path.is_empty() && !path.starts_with('#') && l > 0 && path.contains('.') {
                    out.push(Evidence::FileLine(path.to_owned(), l));
                }
            }
        }
    }
    if out.is_empty() && !s.is_empty() {
        out.push(Evidence::Unknown(s.to_owned()));
    }
    out
}

/// Info: (20261219 - Luphia) 解析文字裡的主張標記。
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
                        t.split(['、', ',', '，', '；', ';'])
                            .map(str::trim)
                            .filter(|x| !x.is_empty())
                            .flat_map(parse_evidence)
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

/// Info: (20261219 - Luphia) 不合格的實測主張：沒有證據，或有證據解析不到。回傳給模型看的說明。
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
                    Evidence::Step(n) => format!("第 {n} 步"),
                    Evidence::FileLine(p, l) => format!("{p}:{l}"),
                    Evidence::Commit(h) => format!("commit {h}"),
                    Evidence::Unknown(s) => s.clone(),
                })
                .collect();
            (!bad.is_empty()).then(|| format!("「{short}」的證據解析不到：{}", bad.join("、")))
        })
        .collect()
}

/// Info: (20261219 - Luphia) 文字裡的網址（http、https）。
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

/// Info: (20261219 - Luphia) 引用了、但這個任務沒有讀過的網址（`seen` 是任務的動作與結果）。
pub fn unread_urls(text: &str, seen: &[&str]) -> Vec<String> {
    urls(text)
        .into_iter()
        .filter(|u| {
            let base = u.trim_end_matches('/');
            !seen.iter().any(|s| s.contains(base))
        })
        .collect()
}

/// Info: (20261219 - Luphia) knowledge 頁可以標 `verified`：至少一個主張、全部是實測且都有證據。
pub fn verified_ok(body: &str) -> bool {
    let c = parse(body);
    !c.is_empty()
        && c.iter()
            .all(|c| c.grade == Grade::Measured && !c.evidence.is_empty())
}

/// Info: (20261219 - Luphia) 訓練資料單元只收實測的主張。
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
        // Info: (20261219 - Luphia) 模型常見的寫法：步驟編號、行號範圍、寫在說明裡的指標
        let c = parse("A〔實測：第 3 步 tar 建立成功；#第7步、errors.csv:2-4〕 B〔實測：#4 #7〕");
        assert_eq!(
            c[0].evidence,
            vec![
                Evidence::Step(3),
                Evidence::Step(7),
                Evidence::FileLine("errors.csv".into(), 4)
            ]
        );
        assert_eq!(c[1].evidence, vec![Evidence::Event(4), Evidence::Event(7)]);
        assert!(matches!(
            &parse("C〔實測：驗證程式執行結果〕")[0].evidence[0],
            Evidence::Unknown(_)
        ));
        // Info: (20261219 - Luphia) 其他方括號不是主張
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

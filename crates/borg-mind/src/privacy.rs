//! Info: (20261219 - Luphia)
//! 隱私掃描（PLAN §6.7、§10）：要離開 drone 的文字（發問、分享）送出前，找出主人資料與個資。
//!
//! 確定性的規則，不呼叫模型：
//! - **個資樣式**：電子郵件、臺灣身分證字號、手機號碼、通過 Luhn 檢查的卡號、使用者家目錄的路徑。
//! - **秘密**：私鑰區塊、常見的 API 金鑰前綴，以及設定中標為秘密的值。
//! - **主人資料**：與主人資料的來源（主人交辦的請求、從 `fs.allow` 授權路徑讀到的內容）有一段連續相同的
//!   文字（空白正規化後至少 [`SHINGLE`] 個字元）。錯誤訊息、版本等不是來自主人資料的文字不受影響，
//!   所以「最小重現」可以通過。

/// Info: (20261219 - Luphia) 判定為照抄主人資料的連續字元數。
pub const SHINGLE: usize = 16;

/// Info: (20261219 - Luphia) 一項發現。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: &'static str,
    /// Info: (20261219 - Luphia) 遮蔽後的片段（不把找到的內容原樣寫回日誌）。
    pub sample: String,
}

/// Info: (20261219 - Luphia) 掃描的依據。
#[derive(Clone, Debug, Default)]
pub struct Sources<'a> {
    /// Info: (20261219 - Luphia) 主人資料的來源文字。
    pub owner: Vec<&'a str>,
    /// Info: (20261219 - Luphia) 不能外流的值（秘密、主人地址等）。
    pub secrets: Vec<&'a str>,
}

fn mask(s: &str) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= 4 {
        return "****".into();
    }
    format!(
        "{}…{}",
        c[..2].iter().collect::<String>(),
        c[c.len() - 2..].iter().collect::<String>()
    )
}

fn norm(s: &str) -> Vec<char> {
    let mut out = Vec::new();
    let mut space = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !space && !out.is_empty() {
                out.push(' ');
            }
            space = true;
        } else {
            out.push(ch);
            space = false;
        }
    }
    out
}

fn luhn(d: &[u32]) -> bool {
    let mut sum = 0;
    for (i, x) in d.iter().rev().enumerate() {
        let mut v = *x;
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum % 10 == 0
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "\"'`()[]{}<>,;=，。；：、「」（）".contains(c))
        .filter(|w| !w.is_empty())
}

fn patterns(text: &str, out: &mut Vec<Finding>) {
    for w in words(text) {
        let w = w.trim_matches(|c: char| c == '.' || c == ':');
        // Info: (20261219 - Luphia) 電子郵件
        if let Some((a, b)) = w.split_once('@') {
            if !a.is_empty()
                && b.contains('.')
                && !b.starts_with('.')
                && !b.ends_with('.')
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c))
                && b.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-".contains(c))
            {
                out.push(Finding {
                    kind: "email",
                    sample: mask(w),
                });
                continue;
            }
        }
        let c: Vec<char> = w.chars().collect();
        // Info: (20261219 - Luphia) 臺灣身分證字號
        if c.len() == 10
            && c[0].is_ascii_uppercase()
            && (c[1] == '1' || c[1] == '2')
            && c[2..].iter().all(|x| x.is_ascii_digit())
        {
            out.push(Finding {
                kind: "national_id",
                sample: mask(w),
            });
            continue;
        }
        // Info: (20261219 - Luphia) 手機
        let digits: String = w.chars().filter(|x| x.is_ascii_digit()).collect();
        let only = w.chars().all(|x| x.is_ascii_digit() || "-+ ".contains(x));
        if only
            && ((digits.len() == 10 && digits.starts_with("09"))
                || (digits.len() == 12 && digits.starts_with("8869")))
        {
            out.push(Finding {
                kind: "phone",
                sample: mask(w),
            });
            continue;
        }
        // Info: (20261219 - Luphia) 秘密的常見前綴
        let secret_prefix = ["sk-", "ghp_", "gho_", "xoxb-", "xoxp-", "AKIA", "AIza"];
        if secret_prefix
            .iter()
            .any(|p| w.starts_with(p) && w.len() >= p.len() + 16)
        {
            out.push(Finding {
                kind: "secret",
                sample: mask(w),
            });
            continue;
        }
        // Info: (20261219 - Luphia) 家目錄路徑（透露使用者名稱）
        for home in ["/Users/", "/home/"] {
            if let Some(i) = w.find(home) {
                let user = w[i + home.len()..].split('/').next().unwrap_or("");
                if !user.is_empty() {
                    out.push(Finding {
                        kind: "home_path",
                        sample: format!("{home}{}", mask(user)),
                    });
                }
            }
        }
    }
    // Info: (20261219 - Luphia) 卡號：13–19 位數字，可有空白或 - 分隔，通過 Luhn
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_alphanumeric()) {
            let mut j = i;
            let mut d = Vec::new();
            while j < chars.len()
                && (chars[j].is_ascii_digit() || chars[j] == ' ' || chars[j] == '-')
            {
                if let Some(x) = chars[j].to_digit(10) {
                    d.push(x);
                }
                j += 1;
            }
            if (13..=19).contains(&d.len()) && luhn(&d) {
                out.push(Finding {
                    kind: "card",
                    sample: "****".into(),
                });
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    if text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        out.push(Finding {
            kind: "secret",
            sample: "-----BEGIN … PRIVATE KEY".into(),
        });
    }
}

/// Info: (20261219 - Luphia) 掃描 `text`；沒有發現時回傳空的清單。
pub fn scan(text: &str, src: &Sources) -> Vec<Finding> {
    let mut out = Vec::new();
    patterns(text, &mut out);
    for s in &src.secrets {
        let s = s.trim();
        if s.len() >= 6 && text.contains(s) {
            out.push(Finding {
                kind: "secret",
                sample: mask(s),
            });
        }
    }
    let t = norm(text);
    if t.len() >= SHINGLE {
        let grams: std::collections::HashSet<&[char]> = t.windows(SHINGLE).collect();
        for o in &src.owner {
            let o = norm(o);
            if let Some(w) = o.windows(SHINGLE).find(|w| grams.contains(w)) {
                out.push(Finding {
                    kind: "owner_data",
                    sample: mask(&w.iter().collect::<String>()),
                });
                break;
            }
        }
    }
    out
}

/// Info: (20261219 - Luphia) 給模型看的說明（不含找到的原文）。
pub fn explain(f: &[Finding]) -> String {
    f.iter()
        .map(|x| {
            let what = match x.kind {
                "email" => "電子郵件",
                "national_id" => "身分證字號",
                "phone" => "電話",
                "card" => "卡號",
                "secret" => "金鑰或秘密",
                "home_path" => "含使用者名稱的路徑",
                "owner_data" => "照抄主人資料的文字",
                _ => "個資",
            };
            format!("{what}（{}）", x.sample)
        })
        .collect::<Vec<_>>()
        .join("、")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_personal_data_and_secrets() {
        let s = Sources::default();
        let kinds = |t: &str| scan(t, &s).iter().map(|f| f.kind).collect::<Vec<_>>();
        assert_eq!(kinds("請寄到 amy.lin@example.com.tw"), vec!["email"]);
        assert_eq!(kinds("身分證 A123456789"), vec!["national_id"]);
        assert_eq!(kinds("電話 0912-345-678"), vec!["phone"]);
        assert_eq!(kinds("卡號 4111 1111 1111 1111 過期"), vec!["card"]);
        assert_eq!(kinds("key=sk-abcdefghijklmnopqrstuv"), vec!["secret"]);
        assert_eq!(
            kinds("在 /Users/amy/project/a.rs 第 3 行"),
            vec!["home_path"]
        );
        // Info: (20261219 - Luphia) 一般的錯誤訊息與版本：通過
        assert!(kinds(
            "rustc 1.84 報錯 error[E0502]: cannot borrow `p` as mutable，時間 1731900000，在 src/lib.rs:68"
        )
        .is_empty());
    }

    #[test]
    fn copied_owner_data_is_caught_but_a_minimal_repro_passes() {
        let owner = "客戶名單：王小明 台北市信義區松仁路 100 號 12 樓，訂單 3 筆，總額 45,600 元";
        let s = Sources {
            owner: vec![owner],
            secrets: vec!["hunter2-secret"],
        };
        let bad = scan(
            "怎麼解析這種地址？例如「王小明 台北市信義區松仁路 100 號 12 樓」",
            &s,
        );
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].kind, "owner_data");
        assert!(!explain(&bad).contains("王小明"));
        let ok = scan(
            "怎麼用 Python 把「縣市 區 路名 號 樓」格式的中文地址拆成欄位？csv 模組讀到全形空白時 split() 不會切開。",
            &s,
        );
        assert!(ok.is_empty(), "{ok:?}");
        assert_eq!(scan("密碼是 hunter2-secret", &s)[0].kind, "secret");
    }
}

//! Info: (20261219 - Luphia)
//! 上下文預算與壓縮（PLAN §6.1「上下文標頭」「上下文預算」）。
//!
//! - token 估算不呼叫模型：非 ASCII（中文）一個字元算 1 token，ASCII 每 4 個字元算 1 token。
//!   只用來決定截斷與壓縮；實際計費仍以 Locutus 回報的 token 數為準。
//! - **標頭**：依優先順序放項目，超過預算時從最後面的項目開始丟；`always` 的項目（預算與進度行、
//!   格式提醒）一定保留、不計入預算。
//! - **歷史**：超過預算時，先把最舊的完整步驟改成一行（清掉舊的工具輸出），再把最舊的一行摘要合併成
//!   一段統計；最近一步永遠完整保留。最近一步本身就超過預算時截斷它，並回報「壓縮失敗」——
//!   同一個大輸出連續失敗 3 次，Kernel 停止任務並回報（[`MAX_COMPRESSION_FAILURES`]）。
//! - 純函式：輸入只來自事件日誌推導的任務狀態，重播時結果相同。

use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) 同一個大輸出讓壓縮連續失敗幾次就停止任務。
pub const MAX_COMPRESSION_FAILURES: usize = 3;

/// Info: (20261219 - Luphia) 各段的 token 預算（`droned.toml` 的 `[context]`；PLAN 稱為 `body.toml`）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Budget {
    /// Info: (20261219 - Luphia) 上下文標頭（預設 400）。
    pub header: usize,
    /// Info: (20261219 - Luphia) 步驟歷史（預設 6,000）。
    pub history: usize,
    /// Info: (20261219 - Luphia) 最多保留幾步完整的動作與結果（其餘一行）。
    pub full_steps: usize,
    /// Info: (20261219 - Luphia) 一步的結果最多幾個字元（超過的截斷，頭尾都留）。
    pub observation_chars: usize,
    /// Info: (20261219 - Luphia) 工具與知識頁常駐說明的字元上限。
    pub purpose_chars: usize,
    /// Info: (20261219 - Luphia) 工具超過這個數量時不列全表，改用 `tool find`。
    pub tool_list_max: usize,
    /// Info: (20261219 - Luphia) 壓縮後重新附上最近用過的幾個工具說明。
    pub recent_tools: usize,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            header: 400,
            history: 6_000,
            full_steps: 12,
            observation_chars: 4_000,
            purpose_chars: 200,
            tool_list_max: 30,
            recent_tools: 3,
        }
    }
}

/// Info: (20261219 - Luphia) 估算 token 數。
pub fn estimate_tokens(s: &str) -> usize {
    let (mut ascii, mut other) = (0usize, 0usize);
    for c in s.chars() {
        if c.is_ascii() {
            ascii += 1;
        } else {
            other += 1;
        }
    }
    other + ascii.div_ceil(4)
}

/// Info: (20261219 - Luphia) 截到 `max` 個字元：保留開頭與結尾（錯誤訊息常在最後）。
pub fn clip_middle(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_owned();
    }
    let tail = max / 4;
    let head = max - tail;
    let h: String = s.chars().take(head).collect();
    let t: String = s.chars().skip(n - tail).collect();
    format!("{h}\n…（中間省略 {} 字元）…\n{t}", n - head - tail)
}

/// Info: (20261219 - Luphia) 截到 `max` 個 token（以估算為準），保留開頭與結尾。
fn clip_tokens(s: &str, max: usize) -> String {
    if estimate_tokens(s) <= max {
        return s.to_owned();
    }
    // Info: (20261219 - Luphia) 二分搜尋字元數
    let (mut lo, mut hi) = (0usize, s.chars().count());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if estimate_tokens(&clip_middle(s, mid)) <= max {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    clip_middle(s, lo)
}

/// Info: (20261219 - Luphia) 一行（單位：字元）。
pub fn one_line(s: &str, max: usize) -> String {
    let first = s.lines().next().unwrap_or("");
    if first.chars().count() <= max {
        return first.to_owned();
    }
    let h: String = first.chars().take(max).collect();
    format!("{h}…")
}

/// Info: (20261219 - Luphia) 標頭的一個項目。
#[derive(Clone, Debug)]
pub struct HeaderItem {
    pub text: String,
    /// Info: (20261219 - Luphia) 一定保留、不計入預算。
    pub always: bool,
}

impl HeaderItem {
    pub fn keep(text: impl Into<String>) -> HeaderItem {
        HeaderItem {
            text: text.into(),
            always: true,
        }
    }
    pub fn optional(text: impl Into<String>) -> HeaderItem {
        HeaderItem {
            text: text.into(),
            always: false,
        }
    }
}

/// Info: (20261219 - Luphia) 依順序放進標頭；超過預算的項目整項丟掉（後面較短的仍可能放得下）。回傳文字與丟掉的項目數。
pub fn fit_header(items: &[HeaderItem], budget: usize) -> (String, usize) {
    let mut used = 0;
    let mut dropped = 0;
    let mut out: Vec<&str> = Vec::new();
    for it in items {
        if it.text.is_empty() {
            continue;
        }
        if it.always {
            out.push(&it.text);
            continue;
        }
        let t = estimate_tokens(&it.text);
        if used + t <= budget {
            used += t;
            out.push(&it.text);
        } else {
            dropped += 1;
        }
    }
    let mut s = out.join("\n");
    if dropped > 0 {
        s.push_str(&format!("\n（標頭超過預算，略過 {dropped} 項）"));
    }
    (s, dropped)
}

/// Info: (20261219 - Luphia) 歷史中的一步。
#[derive(Clone, Debug)]
pub struct HistStep<'a> {
    pub n: u32,
    pub action: &'a str,
    pub observation: &'a str,
}

/// Info: (20261219 - Luphia) 壓縮後的歷史。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub text: String,
    /// Info: (20261219 - Luphia) 改成一行的步驟（清掉工具輸出）。
    pub cleared: Vec<u32>,
    /// Info: (20261219 - Luphia) 合併進統計的步驟。
    pub summarized: Vec<u32>,
    /// Info: (20261219 - Luphia) 最近一步本身超過預算而被截斷（壓縮失敗）。
    pub failed: bool,
}

impl History {
    /// Info: (20261219 - Luphia) 有沒有壓縮（清掉輸出或摘要）。
    pub fn compressed(&self) -> bool {
        !self.cleared.is_empty() || !self.summarized.is_empty()
    }
}

/// Info: (20261219 - Luphia) 結果以這個開頭的是錯誤（與 Kernel 的 `ERROR_PREFIX` 相同）。
const ERROR_PREFIX: &str = "[error] ";

fn full(s: &HistStep, obs_chars: usize) -> String {
    format!(
        "### 第 {} 步\n動作：{}\n結果：\n{}\n\n",
        s.n,
        s.action,
        clip_middle(s.observation, obs_chars)
    )
}

fn line(s: &HistStep) -> String {
    format!(
        "- 第 {} 步：{} → {}\n",
        s.n,
        one_line(s.action, 160),
        one_line(s.observation, 160)
    )
}

fn summary(steps: &[HistStep]) -> String {
    let (Some(a), Some(b)) = (steps.first(), steps.last()) else {
        return String::new();
    };
    let errors: Vec<String> = steps
        .iter()
        .filter(|s| s.observation.starts_with(ERROR_PREFIX))
        .map(|s| s.n.to_string())
        .collect();
    format!(
        "- 第 {}–{} 步（{} 步）已壓縮{}；需要細節時以 recall 查詢\n",
        a.n,
        b.n,
        steps.len(),
        if errors.is_empty() {
            "，沒有錯誤".to_owned()
        } else {
            format!("，出錯的步驟：{}", errors.join("、"))
        }
    )
}

/// Info: (20261219 - Luphia) 依預算組出歷史：先清舊的工具輸出，再摘要；最近一步永遠完整（必要時截斷）。
pub fn compress_history(steps: &[HistStep], b: &Budget) -> History {
    let mut h = History::default();
    if steps.is_empty() {
        return h;
    }
    let len = steps.len();
    // Info: (20261219 - Luphia) [0, sum) 合併成統計、[sum, cut) 一行、[cut, len) 完整
    let mut sum = 0;
    let mut cut = len.saturating_sub(b.full_steps.max(1));
    let full_txt: Vec<String> = steps.iter().map(|s| full(s, b.observation_chars)).collect();
    let line_txt: Vec<String> = steps.iter().map(line).collect();
    let cost = |sum: usize, cut: usize| {
        estimate_tokens(&summary(&steps[..sum]))
            + line_txt[sum..cut]
                .iter()
                .chain(&full_txt[cut..])
                .map(|t| estimate_tokens(t))
                .sum::<usize>()
    };
    while cut < len - 1 && cost(sum, cut) > b.history {
        cut += 1;
    }
    while sum < cut && cost(sum, cut) > b.history {
        sum += 1;
    }
    h.summarized = steps[..sum].iter().map(|s| s.n).collect();
    h.cleared = steps[sum..cut].iter().map(|s| s.n).collect();
    let mut text = summary(&steps[..sum]);
    for t in &line_txt[sum..cut] {
        text.push_str(t);
    }
    let last = &full_txt[len - 1];
    let used = estimate_tokens(&text);
    if used + estimate_tokens(last) > b.history {
        h.failed = true;
        text.push_str(&clip_tokens(last, b.history.saturating_sub(used).max(50)));
        text.push_str("（這一步的結果太大，已截斷；請改用 grep、head、wc 等只取需要的部分）\n");
    } else {
        for t in &full_txt[cut..] {
            text.push_str(t);
        }
    }
    h.text = text;
    h
}

/// Info: (20261219 - Luphia) 從動作中找出用到的工具（`tool <名稱>`），由新到舊、不重複、最多 `max` 個。
pub fn tools_used<'a>(
    actions: impl DoubleEndedIterator<Item = &'a str>,
    max: usize,
) -> Vec<String> {
    const SUB: &[&str] = &[
        "list",
        "help",
        "new",
        "test",
        "save",
        "rollback",
        "find",
        "import-skill",
    ];
    let mut out: Vec<String> = Vec::new();
    for a in actions.rev() {
        let words: Vec<&str> = a
            .split(|c: char| c.is_whitespace() || "|&;()`$<>\"',[]{}".contains(c))
            .filter(|w| !w.is_empty())
            .collect();
        for w in words.windows(2) {
            let cmd = w[0].rsplit('/').next().unwrap_or(w[0]);
            let name = w[1].trim_end_matches('\\');
            if cmd == "tool"
                && !SUB.contains(&name)
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !out.iter().any(|x| x == name)
            {
                out.push(name.to_owned());
            }
        }
        if out.len() >= max {
            out.truncate(max);
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(n: u32, obs: &str) -> (u32, String, String) {
        (n, format!("run ls step{n}"), obs.to_owned())
    }

    fn hist(v: &[(u32, String, String)]) -> Vec<HistStep<'_>> {
        v.iter()
            .map(|(n, a, o)| HistStep {
                n: *n,
                action: a,
                observation: o,
            })
            .collect()
    }

    #[test]
    fn tokens_are_estimated() {
        assert_eq!(estimate_tokens("abcd"), 1);
        assert_eq!(estimate_tokens("abcde"), 2);
        assert_eq!(estimate_tokens("中文字"), 3);
    }

    #[test]
    fn header_drops_lowest_priority_but_keeps_always() {
        let items = vec![
            HeaderItem::keep("預算：步數 3/30"),
            HeaderItem::optional("甲".repeat(30)),
            HeaderItem::optional("乙".repeat(30)),
            HeaderItem::optional("丙".repeat(5)),
            HeaderItem::keep("請只輸出一個 JSON"),
        ];
        let (s, dropped) = fit_header(&items, 40);
        assert_eq!(dropped, 1);
        assert!(s.starts_with("預算") && s.contains("甲") && !s.contains("乙") && s.contains("丙"));
        assert!(s.contains("請只輸出一個 JSON"));
        let body: Vec<&HeaderItem> = items.iter().filter(|i| !i.always).collect();
        let kept: usize = body
            .iter()
            .filter(|i| s.contains(&i.text))
            .map(|i| estimate_tokens(&i.text))
            .sum();
        assert!(kept <= 40);
    }

    #[test]
    fn history_clears_old_outputs_then_summarizes() {
        let big = "輸出".repeat(400); // Info: (20261219 - Luphia) 800 token
        let v: Vec<_> = (1..=10).map(|n| st(n, &big)).collect();
        let b = Budget {
            history: 3_000,
            ..Budget::default()
        };
        let h = compress_history(&hist(&v), &b);
        assert!(
            estimate_tokens(&h.text) <= 3_000,
            "{}",
            estimate_tokens(&h.text)
        );
        assert!(!h.cleared.is_empty() && h.summarized.is_empty() && !h.failed);
        assert!(h.text.contains("### 第 10 步"));
        assert!(h.text.contains("- 第 1 步："));
        // Info: (20261219 - Luphia) 一行也放不下時合併成統計
        let mut v: Vec<_> = (1..=200)
            .map(|n| st(n, &"很長的第一行".repeat(30)))
            .collect();
        v[4].2 = format!("{ERROR_PREFIX}exit 1");
        let b = Budget {
            history: 2_000,
            ..Budget::default()
        };
        let h = compress_history(&hist(&v), &b);
        assert!(!h.summarized.is_empty() && !h.failed);
        assert!(h.text.contains("出錯的步驟：5"), "{}", &h.text[..300]);
        assert!(estimate_tokens(&h.text) <= 2_000);
        // Info: (20261219 - Luphia) 小的歷史不壓縮
        let v: Vec<_> = (1..=3).map(|n| st(n, "ok")).collect();
        let h = compress_history(&hist(&v), &Budget::default());
        assert!(!h.compressed() && h.text.contains("### 第 1 步"));
    }

    #[test]
    fn oversized_last_output_is_clipped_and_reported() {
        let v = vec![st(1, "ok"), st(2, &format!("頭{}尾", "大".repeat(3_000)))];
        let b = Budget {
            history: 500,
            observation_chars: 10_000,
            ..Budget::default()
        };
        let h = compress_history(&hist(&v), &b);
        assert!(h.failed);
        assert!(h.text.contains("頭") && h.text.contains("尾") && h.text.contains("已截斷"));
        assert!(estimate_tokens(&h.text) <= 600);
    }

    #[test]
    fn tools_are_found_newest_first() {
        let acts = [
            r#"{"action":"run","shell":"tool csv-sum a.csv | head"}"#,
            r#"{"action":"run","argv":["tool","help","x"]}"#,
            r#"{"action":"run","shell":"tool pdf-text b.pdf && tool csv-sum c"}"#,
        ];
        assert_eq!(
            tools_used(acts.iter().copied(), 3),
            vec!["pdf-text", "csv-sum"]
        );
    }
}

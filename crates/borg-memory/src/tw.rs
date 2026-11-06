//! 臺灣用語檢查（PLAN §3.5 `tw-term-check`，M3）：找出繁體中文裡的中國大陸用語，建議臺灣用法。
//! 對照表在 `tw-terms.txt`（只收誤報少的詞），基因組的 `knowledge/` 之後可以加上主人或社群的補充。

const TERMS: &str = include_str!("tw-terms.txt");

/// 一個發現：用語、建議、位置（字元索引）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub term: String,
    pub suggest: String,
    pub at: usize,
}

fn table() -> Vec<(&'static str, &'static str)> {
    let mut t: Vec<(&str, &str)> = TERMS
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| l.split_once('\t'))
        .collect();
    // 長詞先比（「打印機」先於「打印」）
    t.sort_by_key(|(a, _)| std::cmp::Reverse(a.chars().count()));
    t
}

/// 檢查文字；同一個詞重複出現只報第一次。程式碼區塊（``` 之間）與行內程式碼不檢查。
pub fn check(text: &str) -> Vec<Finding> {
    let mut masked: Vec<char> = text.chars().collect();
    // 遮掉程式碼
    let mut in_fence = false;
    let mut i = 0;
    let s: String = masked.iter().collect();
    for line in s.split_inclusive('\n') {
        let n = line.chars().count();
        if line.trim_start().starts_with("```") {
            in_fence = !in_fence;
            masked[i..i + n].iter_mut().for_each(|c| *c = ' ');
        } else if in_fence {
            masked[i..i + n].iter_mut().for_each(|c| *c = ' ');
        } else {
            let mut tick = false;
            for c in masked[i..i + n].iter_mut() {
                if *c == '`' {
                    tick = !tick;
                    *c = ' ';
                } else if tick {
                    *c = ' ';
                }
            }
        }
        i += n;
    }
    let mut out: Vec<Finding> = Vec::new();
    for (term, suggest) in table() {
        let t: Vec<char> = term.chars().collect();
        // 第一個沒有被更長的詞涵蓋的位置（「打印機」裡的「打印」不算）
        let covered = |at: usize| {
            out.iter()
                .any(|f| at >= f.at && at < f.at + f.term.chars().count())
        };
        let found = masked
            .windows(t.len())
            .enumerate()
            .find(|(at, w)| *w == t.as_slice() && !covered(*at))
            .map(|(at, _)| at);
        if let Some(at) = found {
            out.push(Finding {
                term: term.into(),
                suggest: suggest.into(),
                at,
            });
        }
    }
    out.sort_by_key(|f| f.at);
    out
}

/// 一行提醒，例如「用語：「視頻」→「影片」、「軟件」→「軟體」」；沒有發現時是 None。
pub fn hint(text: &str) -> Option<String> {
    let f = check(text);
    (!f.is_empty()).then(|| {
        format!(
            "臺灣用語提醒：{}",
            f.iter()
                .map(|f| format!("「{}」→「{}」", f.term, f.suggest))
                .collect::<Vec<_>>()
                .join("、")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mainland_terms_are_found_with_taiwan_suggestions() {
        let f = check("請把視頻上傳到服務器，再用打印機打印出來。");
        let terms: Vec<&str> = f.iter().map(|x| x.term.as_str()).collect();
        assert_eq!(terms, vec!["視頻", "服務器", "打印機", "打印"]);
        assert_eq!(f[0].suggest, "影片");
        assert_eq!(hint("影片已上傳到伺服器。"), None);
    }

    #[test]
    fn code_is_not_checked_and_each_term_is_reported_once() {
        let t = "設定預設值：\n```python\n# 默認 timeout\n```\n用 `默認值` 參數。默認是 30；默認不能改。";
        let f = check(t);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].term, "默認");
    }
}

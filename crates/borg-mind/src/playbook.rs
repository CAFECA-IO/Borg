//! Info: (20261219 - Luphia)
//! Playbook（PLAN §6.3）：常見任務的流程範本，帶小模型做長任務。
//!
//! `mind/playbooks/<名稱>.md`：
//!
//! ```text
//! ---
//! id: data-report
//! use_when: 從多個資料檔彙整、計算並產出報表
//! keywords: [彙整, 報表, csv]     # Kernel 以規則比對任務請求（不靠模型）
//! min_keywords: 2                 # 至少命中幾個（預設 2）
//! stall_steps: 6                  # 任務自檢的門檻（PLAN §6.1）
//! volatile: false
//! required: false                 # 平台維護的必用 playbook
//! ---
//! # 標題
//!
//! 1. 盤點輸入：列出所有輸入檔
//!    完成條件：知道每個檔的欄位與筆數
//!    check: test -s inventory.txt   # 選用：Kernel 在工作目錄執行，結束碼 0 才算完成
//! 2. …
//! ```
//!
//! 步驟就是任務自檢的子目標。沒有 `keywords` 的 playbook（例如「失敗處理」）不參與比對。

/// Info: (20261219 - Luphia) 一個步驟（子目標）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaybookStep {
    pub n: u32,
    pub title: String,
    /// Info: (20261219 - Luphia) 完成條件（給模型看）。
    pub done_when: String,
    /// Info: (20261219 - Luphia) 機器可判定的完成條件：`sh -c` 在任務工作目錄執行，結束碼 0 = 完成。
    pub check: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playbook {
    pub id: String,
    pub title: String,
    pub use_when: String,
    pub keywords: Vec<String>,
    pub min_keywords: usize,
    pub stall_steps: Option<u32>,
    pub volatile: bool,
    pub required: bool,
    pub steps: Vec<PlaybookStep>,
}

fn list(v: &str) -> Vec<String> {
    v.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split([',', '，'])
        .map(|s| s.trim().trim_matches(['"', '\'']).to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Info: (20261219 - Luphia) 去掉行尾的 `# 註解`（值裡的 `#` 前面要有空白才算註解）。
fn strip_comment(v: &str) -> &str {
    match v.find(" #") {
        Some(i) => &v[..i],
        None => v,
    }
}

impl Playbook {
    pub fn parse(text: &str) -> Result<Playbook, String> {
        let rest = text
            .strip_prefix("---\n")
            .ok_or("playbook starts with frontmatter (---)")?;
        let end = rest
            .find("\n---")
            .ok_or("frontmatter is not closed (---)")?;
        let mut p = Playbook {
            id: String::new(),
            title: String::new(),
            use_when: String::new(),
            keywords: vec![],
            min_keywords: 2,
            stall_steps: None,
            volatile: false,
            required: false,
            steps: vec![],
        };
        for line in rest[..end].lines() {
            let Some((k, v)) = line.split_once(':') else {
                continue;
            };
            let v = strip_comment(v).trim();
            match k.trim() {
                "id" => p.id = v.to_owned(),
                "use_when" => p.use_when = v.to_owned(),
                "keywords" => p.keywords = list(v),
                "min_keywords" => {
                    p.min_keywords = v.parse().map_err(|_| "min_keywords: a number")?
                }
                "stall_steps" => {
                    p.stall_steps = Some(v.parse().map_err(|_| "stall_steps: a number")?)
                }
                "volatile" => p.volatile = v == "true",
                "required" => p.required = v == "true",
                _ => {}
            }
        }
        if p.id.is_empty() {
            return Err("playbook has no id".into());
        }
        let body = &rest[end + 4..];
        let mut cur: Option<PlaybookStep> = None;
        // Info: (20261219 - Luphia) 步驟清單之後的段落（附註等）不再解析成步驟
        let mut ended = false;
        for line in body.lines() {
            if ended {
                break;
            }
            let t = line.trim_start();
            if p.title.is_empty() {
                if let Some(h) = line.strip_prefix("# ") {
                    p.title = h.trim().to_owned();
                    continue;
                }
            }
            // Info: (20261219 - Luphia) 頂層的編號項目才是步驟（縮排的是說明）
            let numbered = line
                .split_once(". ")
                .filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            if let Some((n, title)) = numbered {
                if let Some(s) = cur.take() {
                    p.steps.push(s);
                }
                cur = Some(PlaybookStep {
                    n: n.parse().unwrap_or(0),
                    title: title.trim().to_owned(),
                    done_when: String::new(),
                    check: None,
                });
                continue;
            }
            let Some(s) = cur.as_mut() else { continue };
            if line.starts_with(' ') || line.starts_with('\t') {
                if let Some(c) = t.strip_prefix("check:") {
                    s.check = Some(c.trim().to_owned());
                } else if let Some(d) = t
                    .strip_prefix("完成條件：")
                    .or_else(|| t.strip_prefix("完成條件:"))
                {
                    s.done_when = d.trim().to_owned();
                }
            } else if !t.is_empty() {
                // Info: (20261219 - Luphia) 步驟清單之後的其他段落
                p.steps.push(cur.take().expect("checked above"));
                ended = true;
            }
        }
        if let Some(s) = cur {
            p.steps.push(s);
        }
        for (i, s) in p.steps.iter().enumerate() {
            if s.n as usize != i + 1 {
                return Err(format!(
                    "steps must be numbered 1, 2, 3… (found {} at {})",
                    s.n,
                    i + 1
                ));
            }
        }
        Ok(p)
    }

    /// Info: (20261219 - Luphia) 這個 playbook 與請求共用幾個關鍵詞（不分大小寫）。
    pub fn score(&self, request: &str) -> usize {
        let r = request.to_lowercase();
        self.keywords
            .iter()
            .filter(|k| r.contains(&k.to_lowercase()))
            .count()
    }

    /// Info: (20261219 - Luphia) 給模型的待辦清單（放進輸入的固定開頭，同一個任務每一步相同）。
    pub fn todo(&self) -> String {
        let mut out = format!(
            "這個任務依「{}」playbook（{}）進行。步驟就是子目標：\n",
            self.title, self.id
        );
        for s in &self.steps {
            out.push_str(&format!("{}. {}", s.n, s.title));
            if !s.done_when.is_empty() {
                out.push_str(&format!("（完成條件：{}）", s.done_when));
            }
            if s.check.is_some() {
                out.push_str("〔Kernel 會檢查〕");
            }
            out.push('\n');
        }
        out.push_str(
            "完成一步時，在證明它完成的那個動作（例如讀出驗證結果的 run，或最後的 done）加上 \
\"subgoal\":{\"step\":<編號>,\"status\":\"done\",\"note\":\"<證據：檔案、數字、指令輸出>\"}，不必另外送一步。\
不需要的步驟送 {\"action\":\"subgoal\",\"step\":<編號>,\"status\":\"skip\",\"note\":\"<理由>\"}（不計入步數）。\
所有步驟都完成或說明理由略過之後，才能 done。",
        );
        out
    }
}

/// Info: (20261219 - Luphia) 依請求選 playbook：命中關鍵詞最多、且達到該 playbook 的 `min_keywords`；同分取 id 較小者。沒有就回傳 None（通用流程）。
pub fn select<'a>(playbooks: &'a [Playbook], request: &str) -> Option<&'a Playbook> {
    playbooks
        .iter()
        .filter(|p| !p.keywords.is_empty() && !p.steps.is_empty())
        .map(|p| (p.score(request), p))
        .filter(|(s, p)| *s >= p.min_keywords.max(1))
        .max_by(|a, b| a.0.cmp(&b.0).then_with(|| b.1.id.cmp(&a.1.id)))
        .map(|(_, p)| p)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "---\nid: data-report\nuse_when: 彙整資料檔產出報表\nkeywords: [彙整, 報表, CSV, 統計]\nmin_keywords: 2\nstall_steps: 6 # 封閉任務\n---\n# 資料處理與報表\n\n1. 盤點輸入：列出所有輸入檔\n   完成條件：知道每個檔的欄位與筆數\n2. 寫出處理程式\n   check: test -f report.csv\n3. 驗證並回報\n\n## 附註\n\n其他說明。\n";

    #[test]
    fn parses_steps_and_frontmatter() {
        let p = Playbook::parse(DATA).unwrap();
        assert_eq!(p.id, "data-report");
        assert_eq!(p.title, "資料處理與報表");
        assert_eq!(p.stall_steps, Some(6));
        assert_eq!(p.keywords, vec!["彙整", "報表", "CSV", "統計"]);
        assert_eq!(p.steps.len(), 3);
        assert_eq!(p.steps[0].done_when, "知道每個檔的欄位與筆數");
        assert_eq!(p.steps[1].check.as_deref(), Some("test -f report.csv"));
        assert!(p.todo().contains("2. 寫出處理程式〔Kernel 會檢查〕"));
        // Info: (20261219 - Luphia) 附註裡的編號清單不是步驟
        let q = Playbook::parse(&format!("{DATA}\n1. 不是步驟\n")).unwrap();
        assert_eq!(q.steps.len(), 3);
        assert!(Playbook::parse("---\nid: x\n---\n1. a\n3. b\n")
            .unwrap_err()
            .contains("numbered"));
    }

    #[test]
    fn selection_is_by_rules() {
        let a = Playbook::parse(DATA).unwrap();
        let b = Playbook::parse(
            "---\nid: fix-bug\nkeywords: [錯誤, 測試失敗, bug, 修正]\n---\n# 修錯\n\n1. 重現\n",
        )
        .unwrap();
        let none = Playbook::parse("---\nid: failure-handling\n---\n# 失敗處理\n\n1. x\n").unwrap();
        let all = vec![a, b, none];
        assert_eq!(
            select(&all, "請彙整 data/*.csv 做成報表").map(|p| p.id.as_str()),
            Some("data-report")
        );
        assert_eq!(
            select(&all, "測試失敗，請修正程式的錯誤").map(|p| p.id.as_str()),
            Some("fix-bug")
        );
        // Info: (20261219 - Luphia) 只命中一個關鍵詞：不夠
        assert_eq!(select(&all, "幫我看一下這份報表"), None);
        assert_eq!(select(&all, "寫一首詩"), None);
    }
}

//! Info: (20261219 - Luphia)
//! 教訓的路由與自動升級（PLAN §9「教訓結構化」「自動升級」、§9.7 單一失敗管線）。
//!
//! - **路由**：正式的經驗依強度分流，**能強制的就不寫文字**：條文的修改建議 → 平台；工具的自我測試或
//!   執行期檢查 → `tool/`；playbook 步驟 → `mind/playbooks/`；只有需要判斷的才寫進 `knowledge/`，並附一個
//!   失敗範例。機制類的變更先寫成提案（`mind/proposals/`），通過修正閘門才套用（§9.7.8）。
//! - **同類錯誤**：以「層級＋正規化後的錯誤行」為鍵（數字、路徑、十六進位換成記號）。同一個任務同一個鍵
//!   只算一次。
//! - **自動升級**：同類錯誤在 30 天內出現在 3 個任務，就產生工具或條文的修改建議，不再只記一次教訓；
//!   歸到模型的錯誤另外進模型錯誤登錄簿（§9.7.3），以 `triggers` 讓相同情境出現時先提示模型；
//!   歸到環境的只記錄。
//! - 純函式：輸入由 Kernel 從事件日誌推導。

use std::collections::BTreeMap;

/// Info: (20261219 - Luphia) 自動升級的視窗與次數。
pub const ESCALATE_WINDOW_SECS: u64 = 30 * 86_400;
pub const ESCALATE_COUNT: usize = 3;
/// Info: (20261219 - Luphia) 提案超過幾天還沒處理，算「記錄了但沒落實」。
pub const PROPOSAL_STALE_SECS: u64 = 7 * 86_400;

/// Info: (20261219 - Luphia) 教訓或升級的去處。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    /// Info: (20261219 - Luphia) 機器判定條文的修改建議，交給平台（drone 不能改條文）。
    Directive,
    /// Info: (20261219 - Luphia) 工具的自我測試或執行期檢查；`None` 是建議做一個新工具。
    Tool(Option<String>),
    /// Info: (20261219 - Luphia) playbook 的步驟。
    Playbook(String),
    /// Info: (20261219 - Luphia) 需要判斷的：寫進 `knowledge/`，附失敗範例。
    Knowledge,
    /// Info: (20261219 - Luphia) 模型錯誤登錄簿（§9.7.3）。
    ModelErrata,
    /// Info: (20261219 - Luphia) 環境的問題：只記錄。
    RecordOnly,
}

impl Route {
    pub fn label(&self) -> String {
        match self {
            Route::Directive => "directive".into(),
            Route::Tool(Some(t)) => format!("tool:{t}"),
            Route::Tool(None) => "tool:new".into(),
            Route::Playbook(p) => format!("playbook:{p}"),
            Route::Knowledge => "knowledge".into(),
            Route::ModelErrata => "model-errata".into(),
            Route::RecordOnly => "record".into(),
        }
    }

    /// Info: (20261219 - Luphia) 機制（可以強制）而不是文字。
    pub fn is_mechanism(&self) -> bool {
        matches!(self, Route::Directive | Route::Tool(_) | Route::Playbook(_))
    }

    /// Info: (20261219 - Luphia) 中文說明。
    pub fn describe(&self) -> String {
        match self {
            Route::Directive => "條文修改建議（交平台）".into(),
            Route::Tool(Some(t)) => format!("工具 {t} 加上自我測試或執行期檢查"),
            Route::Tool(None) => "做成新工具".into(),
            Route::Playbook(p) => format!("加進 playbook {p} 的步驟"),
            Route::Knowledge => "寫進 knowledge（附失敗範例）".into(),
            Route::ModelErrata => "模型錯誤登錄簿".into(),
            Route::RecordOnly => "只記錄（環境）".into(),
        }
    }
}

/// Info: (20261219 - Luphia) 指令、條文相關的字（教訓提到時建議改條文）。
const DIRECTIVE_WORDS: &[&str] = &["條文", "指令不允許", "被指令", "違反指令", "directive"];

/// Info: (20261219 - Luphia) 從文字裡找 `tool <名稱>`。
pub fn tool_in(text: &str) -> Option<String> {
    crate::context::tools_used(std::iter::once(text), 1)
        .into_iter()
        .next()
}

/// Info: (20261219 - Luphia) 正式經驗的路由（依強度）。
pub fn route_lesson(text: &str, scope: &str, refs: &[String]) -> Route {
    let lower = text.to_lowercase();
    if DIRECTIVE_WORDS.iter().any(|w| lower.contains(w)) {
        return Route::Directive;
    }
    if let Some(t) = tool_in(text).or_else(|| {
        refs.iter()
            .find_map(|r| r.split_once('@').map(|(n, _)| n.to_owned()))
    }) {
        return Route::Tool(Some(t));
    }
    if scope != "general" && !scope.is_empty() {
        return Route::Playbook(scope.to_owned());
    }
    Route::Knowledge
}

/// Info: (20261219 - Luphia) 升級的去處：依歸因的層級。
pub fn route_escalation(layer: &str, tool: Option<&str>, line: &str) -> Route {
    let lower = line.to_lowercase();
    match layer {
        "environment" => Route::RecordOnly,
        "model" => Route::ModelErrata,
        "knowledge" | "memory" => Route::Knowledge,
        _ if DIRECTIVE_WORDS.iter().any(|w| lower.contains(w)) => Route::Directive,
        _ => Route::Tool(tool.map(str::to_owned)),
    }
}

/// Info: (20261219 - Luphia) 正規化一行錯誤：小寫、數字 → `#`、含 `/` 的字 → `<path>`、十六進位 → `<hex>`、空白合併；最多 100 字元。
pub fn normalize(line: &str) -> String {
    let words: Vec<String> = line
        .trim()
        .trim_start_matches("[error]")
        .split_whitespace()
        .map(|w| {
            let w = w.to_lowercase();
            if w.contains('/') {
                "<path>".to_owned()
            } else if w.len() >= 8
                && w.trim_start_matches("0x")
                    .chars()
                    .all(|c| c.is_ascii_hexdigit())
            {
                "<hex>".to_owned()
            } else {
                let mut s = String::new();
                for c in w.chars() {
                    let c = if c.is_ascii_digit() { '#' } else { c };
                    if !(c == '#' && s.ends_with('#')) {
                        s.push(c);
                    }
                }
                s
            }
        })
        .collect();
    words.join(" ").chars().take(100).collect()
}

/// Info: (20261219 - Luphia) 同類錯誤的鍵。
pub fn key(layer: &str, line: &str) -> String {
    format!("{layer}:{}", normalize(line))
}

/// Info: (20261219 - Luphia) 給 knowledge `triggers` 用的正規表示式：錯誤行裡最長一段不含數字與路徑的文字（至少 8 字元）。
pub fn trigger(line: &str) -> Option<String> {
    let mut best = String::new();
    let mut cur = String::new();
    for w in line.split_whitespace() {
        let ok = !w.contains('/') && !w.chars().any(|c| c.is_ascii_digit());
        if ok {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(w);
            if cur.chars().count() > best.chars().count() {
                best = cur.clone();
            }
        } else {
            cur.clear();
        }
    }
    (best.chars().count() >= 8).then(|| {
        best.chars()
            .flat_map(|c| {
                let esc = "\\.+*?()|[]{}^$".contains(c);
                esc.then_some('\\').into_iter().chain(std::iter::once(c))
            })
            .collect()
    })
}

/// Info: (20261219 - Luphia) 一次錯誤。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Occurrence {
    pub ts: u64,
    pub layer: String,
    pub task: String,
    /// Info: (20261219 - Luphia) 證據：事件編號。
    pub seq: u64,
    /// Info: (20261219 - Luphia) 錯誤行（原文）。
    pub line: String,
    /// Info: (20261219 - Luphia) 出錯的動作用到的工具。
    pub tool: Option<String>,
}

impl Occurrence {
    pub fn key(&self) -> String {
        key(&self.layer, &self.line)
    }
}

/// Info: (20261219 - Luphia) 達到升級門檻的一類錯誤。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Escalation {
    pub key: String,
    pub layer: String,
    pub route: Route,
    pub tasks: Vec<String>,
    pub events: Vec<u64>,
    /// Info: (20261219 - Luphia) 最近一次的錯誤行（失敗範例）。
    pub example: String,
}

/// Info: (20261219 - Luphia) 30 天內出現在 ≥ 3 個任務的同類錯誤（依鍵排序）。
pub fn escalations(occ: &[Occurrence], now: u64) -> Vec<Escalation> {
    let mut by: BTreeMap<String, Vec<&Occurrence>> = BTreeMap::new();
    for o in occ
        .iter()
        .filter(|o| now.saturating_sub(o.ts) <= ESCALATE_WINDOW_SECS)
    {
        let v = by.entry(o.key()).or_default();
        if !v.iter().any(|x| x.task == o.task) {
            v.push(o);
        }
    }
    by.into_iter()
        .filter(|(_, v)| v.len() >= ESCALATE_COUNT)
        .map(|(k, v)| {
            let last = v.iter().max_by_key(|o| o.seq).copied().unwrap_or(v[0]);
            let tool = v.iter().rev().find_map(|o| o.tool.clone());
            Escalation {
                route: route_escalation(&last.layer, tool.as_deref(), &last.line),
                key: k,
                layer: last.layer.clone(),
                tasks: v.iter().map(|o| o.task.clone()).collect(),
                events: v.iter().map(|o| o.seq).collect(),
                example: last.line.clone(),
            }
        })
        .collect()
}

/// Info: (20261219 - Luphia) 穩定的短 id（鍵的雜湊前 8 個十六進位）。
pub fn short_id(key: &str) -> String {
    let h = borg_types::sha256(key.as_bytes());
    h.to_string().chars().take(8).collect()
}

/// Info: (20261219 - Luphia) 升級提案（`mind/proposals/<id>.md`）。
pub fn proposal_markdown(e: &Escalation, id: &str, now: u64) -> String {
    format!(
        "---\nid: {id}\nkind: escalation\nroute: {}\nkey: {}\nstatus: pending\ncreated: {now}\nevents: {}\n---\n\
# 修改建議：{}\n\n同類錯誤在 30 天內出現在 {} 個任務（{}），不再只記一次教訓。\n\n失敗範例：\n\n```\n{}\n```\n\n\
建議：{}。套用前要通過修正閘門（PLAN §9.7.8）：工具 → 自我測試且不比舊版差；playbook 與提示 → 評估集不退步；條文 → 交平台。\n",
        e.route.label(),
        e.key,
        join_events(&e.events),
        e.route.describe(),
        e.tasks.len(),
        e.tasks.join("、"),
        e.example,
        e.route.describe()
    )
}

/// Info: (20261219 - Luphia) 教訓的提案（機制類）。
pub fn lesson_proposal_markdown(
    id: &str,
    entry: &str,
    route: &Route,
    text: &str,
    source: &str,
    now: u64,
) -> String {
    format!(
        "---\nid: {id}\nkind: lesson\nroute: {}\nentry: {entry}\nstatus: pending\ncreated: {now}\nsource: {source}\n---\n\
# 修改建議：{}\n\n已驗證的經驗 {entry}：\n\n> {}\n\n能強制的就不寫文字：請做成機制，通過修正閘門（PLAN §9.7.8）後套用，並刪掉對應的文字提示。\n",
        route.label(),
        route.describe(),
        text.replace('\n', "\n> ")
    )
}

/// Info: (20261219 - Luphia) 寫進 knowledge 的教訓頁（附失敗範例）。
pub fn knowledge_page(
    title: &str,
    text: &str,
    example: &str,
    source: &str,
    triggers: Option<&str>,
) -> String {
    format!(
        "---\ntitle: {title}\nuse_when: {}\n{}tags: 教訓\nstatus: unverified\nsources: {source}\n---\n# {title}\n\n{text}\n\n失敗範例（{source}）：\n\n```\n{example}\n```\n",
        title,
        triggers.map(|t| format!("triggers: {t}\n")).unwrap_or_default()
    )
}

/// Info: (20261219 - Luphia) 模型錯誤登錄簿的條目（§9.7.3）。
pub fn errata_page(id: &str, model: &str, e: &Escalation, now: u64) -> String {
    format!(
        "---\ntitle: 模型的已知錯誤 {id}\nuse_when: 遇到「{}」這類錯誤時\n{}tags: 模型錯誤登錄簿\nmodel: {model}\npattern: {}\nevidence: {}\nstatus: active\nupdated: {now}\n---\n\
# 模型的已知錯誤 {id}\n\n在 {} 個任務中出現同樣的錯誤（歸到模型）：\n\n```\n{}\n```\n\n對策：遇到這個錯誤時先停下來，換一種做法或查 knowledge，不要重試同樣的動作。\n",
        one(&e.example),
        trigger(&e.example)
            .map(|t| format!("triggers: {t}\n"))
            .unwrap_or_default(),
        e.key,
        join_events(&e.events),
        e.tasks.len(),
        e.example
    )
}

fn one(s: &str) -> String {
    crate::context::one_line(s, 80)
}

fn join_events(v: &[u64]) -> String {
    v.iter()
        .map(|s| format!("#{s}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Info: (20261219 - Luphia) 讀提案或頁面的 frontmatter 欄位。
pub fn field<'a>(md: &'a str, name: &str) -> Option<&'a str> {
    let fm = md.strip_prefix("---\n")?;
    let end = fm.find("\n---")?;
    fm[..end].lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        (k.trim() == name).then(|| v.trim())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn occ(ts: u64, task: &str, seq: u64, layer: &str, line: &str) -> Occurrence {
        Occurrence {
            ts,
            layer: layer.into(),
            task: task.into(),
            seq,
            line: line.into(),
            tool: None,
        }
    }

    #[test]
    fn lessons_are_routed_by_strength() {
        assert_eq!(
            route_lesson("執行 `tool csv-sum` 前先檢查欄位", "general", &[]),
            Route::Tool(Some("csv-sum".into()))
        );
        assert_eq!(
            route_lesson("不要用 sed -i", "data-report", &[]),
            Route::Playbook("data-report".into())
        );
        assert_eq!(
            route_lesson("建議修改條文：允許讀 /proc", "general", &[]),
            Route::Directive
        );
        assert_eq!(
            route_lesson("民國日期要加 1911", "general", &[]),
            Route::Knowledge
        );
        assert!(Route::Tool(None).is_mechanism() && !Route::Knowledge.is_mechanism());
    }

    #[test]
    fn similar_errors_share_a_key() {
        assert_eq!(
            key("tool", "[error] exit 2: /tmp/a/b.csv: line 13: bad field"),
            key("tool", "[error] exit 2: /home/x.csv: line 7: bad field")
        );
        assert_ne!(key("tool", "bad field"), key("model", "bad field"));
        assert_eq!(
            normalize("hash deadbeef00 at 0x1234abcd"),
            "hash <hex> at <hex>"
        );
    }

    #[test]
    fn three_tasks_in_thirty_days_escalate() {
        let d = 86_400;
        let line = |n: u32| format!("[error] exit 1: sed: -i requires an argument (line {n})");
        let mut v = vec![
            occ(1, "t1", 10, "tool", &line(1)),
            occ(2, "t1", 11, "tool", &line(2)), // Info: (20261219 - Luphia) 同一個任務只算一次
            occ(3 * d, "t2", 20, "tool", &line(3)),
        ];
        assert!(escalations(&v, 4 * d).is_empty());
        v.push(occ(10 * d, "t3", 30, "tool", &line(4)));
        let e = escalations(&v, 10 * d);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].tasks, vec!["t1", "t2", "t3"]);
        assert_eq!(e[0].route, Route::Tool(None));
        // Info: (20261219 - Luphia) 超過 30 天的不算
        assert!(escalations(&v, 40 * d).is_empty());
        // Info: (20261219 - Luphia) 模型與環境
        let m: Vec<_> = (0..3)
            .map(|i| {
                occ(
                    i,
                    &format!("m{i}"),
                    i,
                    "model",
                    "used GNU sed syntax on macOS",
                )
            })
            .collect();
        assert_eq!(escalations(&m, 5)[0].route, Route::ModelErrata);
        let page = errata_page("e1", "drone-lm", &escalations(&m, 5)[0], 5);
        assert_eq!(field(&page, "status"), Some("active"));
        assert_eq!(
            field(&page, "triggers"),
            Some("used GNU sed syntax on macOS")
        );
    }

    #[test]
    fn triggers_skip_numbers_and_paths() {
        assert_eq!(
            trigger("exit 2: /a/b: No such file or directory (os error 2)").as_deref(),
            Some("No such file or directory \\(os error")
        );
        assert_eq!(trigger("exit 1"), None);
    }
}

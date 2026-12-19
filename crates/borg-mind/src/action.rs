//! Info: (20261219 - Luphia) 模型的行動格式（PLAN §3.1「行動格式」）。Locutus 以文法約束解碼產生，Kernel 這裡再驗證一次。

use serde::{Deserialize, Serialize};

/// Info: (20261219 - Luphia) 自由文字欄位的上限（字元），超過就拒絕，避免模型一步塞進大量內容。
pub const MAX_TEXT: usize = 8_000;
/// Info: (20261219 - Luphia) `write` 內容的上限（位元組）。
pub const MAX_WRITE: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ModelAction {
    Think {
        text: String,
    },
    /// Info: (20261219 - Luphia) 預設是 argv；需要 shell 語法時才給 `shell`（由 Kernel 以語法樹解析出每個實際執行的指令）。
    Run {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        argv: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shell: Option<String>,
    },
    Write {
        path: String,
        content: String,
    },
    Look {
        paths: Vec<String>,
        check: String,
    },
    Recall {
        query: String,
    },
    /// Info: (20261219 - Luphia) 這一步改用 Collective 模型。
    AskRemote {
        question: String,
    },
    Delegate {
        brief: String,
        #[serde(default)]
        tools: Vec<String>,
        max_steps: u32,
        budget: u64,
    },
    /// Info: (20261219 - Luphia) 回報 playbook 的一個步驟（子目標）完成或略過（PLAN §6.3）。不計入步數。
    Subgoal {
        step: u32,
        status: SubgoalStatus,
        note: String,
    },
    /// Info: (20261219 - Luphia) 轉向（PLAN §6.1）：把目前的軌跡壓縮成摘要，之後的上下文只放摘要，不放先前的推理。不計入步數。
    Pivot {
        /// Info: (20261219 - Luphia) 已確認的事實。
        facts: Vec<String>,
        /// Info: (20261219 - Luphia) 走不通的路與原因（「方法：原因」）。
        dead_ends: Vec<String>,
        /// Info: (20261219 - Luphia) 還沒試過、接下來要試的方向。
        next: Vec<String>,
    },
    /// Info: (20261219 - Luphia) 判斷無法完成（PLAN §6.1「必須放棄」）：Kernel 以這些內容加上日誌產生交接包。
    Abandon {
        /// Info: (20261219 - Luphia) 成立的放棄條件與理由。
        reason: String,
        /// Info: (20261219 - Luphia) 試過的方法與失敗原因（「方法：原因」）。
        tried: Vec<String>,
        /// Info: (20261219 - Luphia) 建議接手者的下一步。
        next: Vec<String>,
    },
    Done {
        summary: String,
    },
    /// Info: (20261219 - Luphia) 修改 Kernel 保管的驗收清單（PLAN §6.1「驗收檢查」）：整份新清單與正當理由。
    ReviseAcceptance {
        acceptance: Vec<crate::acceptance::Item>,
        reason: String,
    },
    /// Info: (20261219 - Luphia)
    /// 同一步的多個唯讀動作（PLAN §6.1「平行執行」）：`commands` 是唯讀的 shell 指令（由 Kernel 以規則引擎
    /// 確認是工作目錄內的讀取、不需要裁決），同時執行；`recalls` 是檢索。合計最多 [`MAX_BATCH`] 個。
    Batch {
        #[serde(default)]
        commands: Vec<String>,
        #[serde(default)]
        recalls: Vec<String>,
    },
}

/// Info: (20261219 - Luphia) `batch` 一次最多幾個動作。
pub const MAX_BATCH: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SubgoalStatus {
    Done,
    /// Info: (20261219 - Luphia) 不需要這一步；`note` 寫理由（略過也要記錄，PLAN §6.3）。
    Skip,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ActionError {
    #[error("not a valid action: {0}")]
    Parse(String),
    #[error("run needs exactly one of argv or shell")]
    RunShape,
    #[error("{0} must not be empty")]
    Empty(&'static str),
    #[error("{field} is too long ({len} > {max})")]
    TooLong {
        field: &'static str,
        len: usize,
        max: usize,
    },
    #[error("delegate needs max_steps >= 1")]
    DelegateSteps,
    #[error("batch needs 1 to {MAX_BATCH} actions")]
    BatchSize,
    #[error("acceptance needs 1 to {} items", crate::acceptance::MAX_ITEMS)]
    AcceptanceSize,
}

/// Info: (20261219 - Luphia)
/// 去掉包住整個回覆的 Markdown 程式碼框（```json … ```）：有些模型（例如經 Ollama 的 Gemma 4）
/// 在思考之後不受文法約束，仍會加上程式碼框。只處理整段包住的情況，內容本身不改。
fn strip_code_fence(s: &str) -> &str {
    let t = s.trim();
    let Some(rest) = t.strip_prefix("```") else {
        return t;
    };
    let Some(body) = rest.strip_suffix("```") else {
        return t;
    };
    // Info: (20261219 - Luphia) 第一行是語言標記（json）或空的
    match body.split_once('\n') {
        Some((lang, inner)) if !lang.trim_start().starts_with('{') => inner.trim(),
        _ => body.trim(),
    }
}

/// Info: (20261219 - Luphia)
/// 附在任何動作上的子目標回報：`"subgoal":{"step":2,"status":"done","note":"…"}`（PLAN §6.3）。
/// 完成一步時不必另外送一次 `subgoal` 動作，省一次推論（主人決定，2026-11-07）。
pub fn attached_subgoal(json: &str) -> Option<(u32, SubgoalStatus, String)> {
    let v: serde_json::Value = serde_json::from_str(strip_code_fence(json)).ok()?;
    if v["action"] == "subgoal" {
        return None;
    }
    let g = v.get("subgoal")?;
    let step = u32::try_from(g["step"].as_u64()?).ok().filter(|n| *n > 0)?;
    let status = serde_json::from_value(g.get("status").cloned().unwrap_or("done".into())).ok()?;
    let note = g["note"].as_str().unwrap_or("").to_owned();
    Some((step, status, note))
}

impl ModelAction {
    pub fn parse(json: &str) -> Result<ModelAction, ActionError> {
        let a: ModelAction = serde_json::from_str(strip_code_fence(json))
            .map_err(|e| ActionError::Parse(e.to_string()))?;
        a.validate()?;
        Ok(a)
    }

    pub fn is_read_only(&self) -> bool {
        matches!(
            self,
            ModelAction::Think { .. }
                | ModelAction::Look { .. }
                | ModelAction::Recall { .. }
                | ModelAction::Subgoal { .. }
                | ModelAction::Batch { .. }
        )
    }

    pub fn validate(&self) -> Result<(), ActionError> {
        fn text(field: &'static str, s: &str, max: usize) -> Result<(), ActionError> {
            if s.trim().is_empty() {
                return Err(ActionError::Empty(field));
            }
            let len = s.chars().count();
            if len > max {
                return Err(ActionError::TooLong { field, len, max });
            }
            Ok(())
        }
        match self {
            ModelAction::Think { text: t } => text("text", t, MAX_TEXT),
            ModelAction::Run { argv, shell } => match (argv.is_empty(), shell) {
                (false, None) => {
                    if argv[0].trim().is_empty() {
                        Err(ActionError::Empty("argv[0]"))
                    } else {
                        Ok(())
                    }
                }
                (true, Some(s)) => text("shell", s, MAX_TEXT),
                _ => Err(ActionError::RunShape),
            },
            ModelAction::Write { path, content } => {
                text("path", path, 4096)?;
                if content.len() > MAX_WRITE {
                    return Err(ActionError::TooLong {
                        field: "content",
                        len: content.len(),
                        max: MAX_WRITE,
                    });
                }
                Ok(())
            }
            ModelAction::Look { paths, check } => {
                if paths.is_empty() {
                    return Err(ActionError::Empty("paths"));
                }
                text("check", check, MAX_TEXT)
            }
            ModelAction::Recall { query } => text("query", query, MAX_TEXT),
            ModelAction::ReviseAcceptance { acceptance, reason } => {
                text("reason", reason, MAX_TEXT)?;
                if acceptance.is_empty() || acceptance.len() > crate::acceptance::MAX_ITEMS {
                    return Err(ActionError::AcceptanceSize);
                }
                for a in acceptance {
                    text("item", &a.item, MAX_TEXT)?;
                }
                Ok(())
            }
            ModelAction::AskRemote { question } => text("question", question, MAX_TEXT),
            ModelAction::Delegate {
                brief, max_steps, ..
            } => {
                text("brief", brief, MAX_TEXT)?;
                if *max_steps == 0 {
                    return Err(ActionError::DelegateSteps);
                }
                Ok(())
            }
            ModelAction::Subgoal { step, note, .. } => {
                if *step == 0 {
                    return Err(ActionError::Empty("step"));
                }
                text("note", note, MAX_TEXT)
            }
            ModelAction::Pivot {
                facts,
                dead_ends,
                next,
            } => {
                if next.is_empty() {
                    return Err(ActionError::Empty("next"));
                }
                for x in facts.iter().chain(dead_ends).chain(next) {
                    text("pivot item", x, MAX_TEXT)?;
                }
                Ok(())
            }
            ModelAction::Abandon {
                reason,
                tried,
                next,
            } => {
                text("reason", reason, MAX_TEXT)?;
                for x in tried.iter().chain(next) {
                    text("abandon item", x, MAX_TEXT)?;
                }
                Ok(())
            }
            ModelAction::Done { summary } => text("summary", summary, MAX_TEXT),
            ModelAction::Batch { commands, recalls } => {
                let n = commands.len() + recalls.len();
                if n == 0 || n > MAX_BATCH {
                    return Err(ActionError::BatchSize);
                }
                for c in commands {
                    text("command", c, MAX_TEXT)?;
                }
                for q in recalls {
                    text("recall", q, MAX_TEXT)?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_each_action() {
        let cases = [
            r#"{"action":"think","text":"先看測試"}"#,
            r#"{"action":"run","argv":["cargo","test"]}"#,
            r#"{"action":"run","shell":"ls | wc -l"}"#,
            r#"{"action":"write","path":"a.md","content":"- hi"}"#,
            r#"{"action":"look","paths":["shot.png"],"check":"文字是否重疊"}"#,
            r#"{"action":"recall","query":"上次的部署步驟"}"#,
            r#"{"action":"ask_remote","question":"這個定理成立嗎？"}"#,
            r#"{"action":"delegate","brief":"整理清單","max_steps":10,"budget":5000000}"#,
            r#"{"action":"subgoal","step":2,"status":"done","note":"report.csv 有 5 列"}"#,
            r#"{"action":"subgoal","step":3,"status":"skip","note":"沒有圖表需求"}"#,
            r#"{"action":"pivot","facts":["a.csv 用 Big5"],"dead_ends":["pandas 讀取：編碼錯誤"],"next":["先轉成 UTF-8"]}"#,
            r#"{"action":"abandon","reason":"缺少資料且無法取得：伺服器拒絕連線","tried":["curl：連線被拒"],"next":["請主人提供帳號"]}"#,
            r#"{"action":"done","summary":"完成"}"#,
            r#"{"action":"batch","commands":["wc -l a.csv","head -3 b.csv"],"recalls":["民國日期"]}"#,
        ];
        for c in cases {
            ModelAction::parse(c).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
    }

    #[test]
    fn a_subgoal_can_ride_on_any_action() {
        let j = r#"{"action":"run","argv":["cat","out.csv"],"subgoal":{"step":3,"status":"done","note":"5 列"}}"#;
        assert!(matches!(ModelAction::parse(j), Ok(ModelAction::Run { .. })));
        assert_eq!(
            attached_subgoal(j),
            Some((3, SubgoalStatus::Done, "5 列".into()))
        );
        assert_eq!(attached_subgoal(r#"{"action":"run","argv":["ls"]}"#), None);
        assert_eq!(
            attached_subgoal(
                r#"{"action":"subgoal","step":1,"status":"done","note":"x","subgoal":{"step":2}}"#
            ),
            None
        );
    }

    #[test]
    fn rejects_bad_shapes() {
        assert_eq!(
            ModelAction::parse(r#"{"action":"run","argv":["ls"],"shell":"ls"}"#),
            Err(ActionError::RunShape)
        );
        assert_eq!(
            ModelAction::parse(r#"{"action":"run"}"#),
            Err(ActionError::RunShape)
        );
        assert_eq!(
            ModelAction::parse(r#"{"action":"done","summary":"  "}"#),
            Err(ActionError::Empty("summary"))
        );
        assert!(matches!(
            ModelAction::parse(r#"{"action":"fly"}"#),
            Err(ActionError::Parse(_))
        ));
        assert_eq!(
            ModelAction::parse(r#"{"action":"delegate","brief":"x","max_steps":0,"budget":1}"#),
            Err(ActionError::DelegateSteps)
        );
        let long = format!(
            r#"{{"action":"think","text":"{}"}}"#,
            "字".repeat(MAX_TEXT + 1)
        );
        assert!(matches!(
            ModelAction::parse(&long),
            Err(ActionError::TooLong { .. })
        ));
    }

    #[test]
    fn read_only_actions() {
        assert!(ModelAction::Recall { query: "x".into() }.is_read_only());
        assert!(!ModelAction::Run {
            argv: vec!["ls".into()],
            shell: None
        }
        .is_read_only());
    }
}

/// Info: (20261219 - Luphia) 行動格式的 JSON Schema，交給 Locutus 做文法約束解碼（PLAN §3.1）。
pub fn action_schema() -> serde_json::Value {
    use serde_json::json;
    // Info: (20261219 - Luphia) 長度上限不放進 schema：llama.cpp 把 `maxLength` 展開成同樣次數的重複規則，上限一大
    // Info: (20261219 - Luphia) （8,000、1,000,000）文法就無法建立（Ollama：「failed to parse grammar」，HTTP 400）。
    // Info: (20261219 - Luphia) 上限由 `ModelAction::parse` 檢查（MAX_TEXT、MAX_WRITE）。
    let s = |_max: usize| json!({"type": "string", "minLength": 1});
    let variant = |name: &str, props: serde_json::Value, required: &[&str]| {
        let mut p = props.as_object().cloned().unwrap_or_default();
        p.insert("action".into(), json!({"const": name}));
        if name != "subgoal" {
            p.insert(
                "subgoal".into(),
                json!({"type": "object", "properties": {
                    "step": {"type": "integer", "minimum": 1},
                    "status": {"enum": ["done", "skip"]},
                    "note": {"type": "string"}
                }, "required": ["step", "status", "note"], "additionalProperties": false}),
            );
        }
        let mut req: Vec<&str> = vec!["action"];
        req.extend_from_slice(required);
        json!({"type": "object", "properties": p, "required": req, "additionalProperties": false})
    };
    json!({
        "oneOf": [
            variant("think", json!({"text": s(MAX_TEXT)}), &["text"]),
            variant("run", json!({"argv": {"type": "array", "items": {"type": "string"}, "minItems": 1}}), &["argv"]),
            variant("run", json!({"shell": s(MAX_TEXT)}), &["shell"]),
            variant("write", json!({"path": s(4096), "content": {"type": "string"}}), &["path", "content"]),
            variant("look", json!({"paths": {"type": "array", "items": {"type": "string"}, "minItems": 1}, "check": s(MAX_TEXT)}), &["paths", "check"]),
            variant("recall", json!({"query": s(MAX_TEXT)}), &["query"]),
            variant("ask_remote", json!({"question": s(MAX_TEXT)}), &["question"]),
            variant("delegate", json!({
                "brief": s(MAX_TEXT),
                "tools": {"type": "array", "items": {"type": "string"}},
                "max_steps": {"type": "integer", "minimum": 1},
                "budget": {"type": "integer", "minimum": 0}
            }), &["brief", "max_steps", "budget"]),
            variant("subgoal", json!({
                "step": {"type": "integer", "minimum": 1},
                "status": {"enum": ["done", "skip"]},
                "note": s(MAX_TEXT)
            }), &["step", "status", "note"]),
            variant("pivot", json!({
                "facts": {"type": "array", "items": s(MAX_TEXT)},
                "dead_ends": {"type": "array", "items": s(MAX_TEXT)},
                "next": {"type": "array", "items": s(MAX_TEXT), "minItems": 1}
            }), &["facts", "dead_ends", "next"]),
            variant("abandon", json!({
                "reason": s(MAX_TEXT),
                "tried": {"type": "array", "items": s(MAX_TEXT)},
                "next": {"type": "array", "items": s(MAX_TEXT)}
            }), &["reason", "tried", "next"]),
            variant("done", json!({"summary": s(MAX_TEXT)}), &["summary"]),
            variant("revise_acceptance", json!({
                "acceptance": {"type": "array", "minItems": 1, "items": {"type": "object", "properties": {
                    "item": s(MAX_TEXT),
                    "verify": {"enum": ["command", "look", "review"]},
                    "check": {"type": "string"},
                    "shot": {"type": "string"},
                    "why": {"type": "string"}
                }, "required": ["item", "verify"], "additionalProperties": false}},
                "reason": s(MAX_TEXT)
            }), &["acceptance", "reason"]),
            variant("batch", json!({
                "commands": {"type": "array", "items": s(MAX_TEXT)},
                "recalls": {"type": "array", "items": s(MAX_TEXT)}
            }), &["commands"]),
        ]
    })
}

#[cfg(test)]
mod schema_tests {
    use super::*;

    /// Info: (20261219 - Luphia) llama.cpp 的文法轉換無法處理大的 `maxLength`：schema 不能帶長度上限。
    #[test]
    fn code_fenced_replies_are_accepted() {
        let done = ModelAction::Done {
            summary: "ok".into(),
        };
        for r in [
            "```json\n{\"action\":\"done\",\"summary\":\"ok\"}\n```",
            "```\n{\"action\":\"done\",\"summary\":\"ok\"}\n```",
            " {\"action\":\"done\",\"summary\":\"ok\"} ",
        ] {
            assert_eq!(ModelAction::parse(r).unwrap(), done, "{r}");
        }
        assert!(ModelAction::parse("```json\n{\"action\":\"done\"").is_err());
    }

    #[test]
    fn schema_has_no_length_bounds() {
        assert!(!action_schema().to_string().contains("maxLength"));
    }

    #[test]
    fn schema_lists_every_action() {
        let v = action_schema();
        let names: std::collections::BTreeSet<String> = v["oneOf"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| {
                x["properties"]["action"]["const"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect();
        for n in [
            "think",
            "run",
            "write",
            "look",
            "recall",
            "ask_remote",
            "delegate",
            "subgoal",
            "pivot",
            "abandon",
            "done",
        ] {
            assert!(names.contains(n), "{n}");
        }
    }
}

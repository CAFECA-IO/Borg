//! 模型的行動格式（PLAN §3.1「行動格式」）。Locutus 以文法約束解碼產生，Kernel 這裡再驗證一次。

use serde::{Deserialize, Serialize};

/// 自由文字欄位的上限（字元），超過就拒絕，避免模型一步塞進大量內容。
pub const MAX_TEXT: usize = 8_000;
/// `write` 內容的上限（位元組）。
pub const MAX_WRITE: usize = 1_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum ModelAction {
    Think {
        text: String,
    },
    /// 預設是 argv；需要 shell 語法時才給 `shell`（由 Kernel 以語法樹解析出每個實際執行的指令）。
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
    /// 這一步改用 Collective 模型。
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
    Done {
        summary: String,
    },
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
}

impl ModelAction {
    pub fn parse(json: &str) -> Result<ModelAction, ActionError> {
        let a: ModelAction =
            serde_json::from_str(json).map_err(|e| ActionError::Parse(e.to_string()))?;
        a.validate()?;
        Ok(a)
    }

    pub fn is_read_only(&self) -> bool {
        matches!(
            self,
            ModelAction::Think { .. } | ModelAction::Look { .. } | ModelAction::Recall { .. }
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
            ModelAction::Done { summary } => text("summary", summary, MAX_TEXT),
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
            r#"{"action":"done","summary":"完成"}"#,
        ];
        for c in cases {
            ModelAction::parse(c).unwrap_or_else(|e| panic!("{c}: {e}"));
        }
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

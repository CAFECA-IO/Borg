//! 行動管線的執行對象與裁決者（PLAN §3.2、§10.3）。

use crate::task::JUDGE_MODEL_PREFIX;
use borg_chain::{Chain, Tx, TxKind};
use borg_directive::JudgeBackend;
use borg_events::blob::BlobStore;
use borg_events::model::{record_reply, record_request, InputSection, ModelInput};
use borg_events::{EventBody, EventLog};
use borg_exec::{CancelToken, ExecReport, Judge, JudgeUnavailable, Opinion, Provider, RunSpec};
use borg_llm::pool::{LlmRequest, Pool, Purpose};
use borg_llm::{Prompt, RouteInput, Section};
use borg_organs::Executor;
use borg_types::{Action, Hash32};
use std::path::PathBuf;

/// 執行 `run`：以執行世界的 provider 跑指令，保留完整的執行報告。
pub struct ExecProvider<'a> {
    pub exec: &'a mut dyn Executor,
    pub spec: RunSpec,
    pub cancel: CancelToken,
    pub report: Option<ExecReport>,
}

impl Provider for ExecProvider<'_> {
    fn supports_idempotency(&self) -> bool {
        false
    }
    fn execute(&mut self, _action: &Action, _key: &Hash32) -> Result<String, String> {
        let r = self.exec.run(&self.spec, &self.cancel)?;
        let line = r.status_line();
        let passed = r.passed();
        self.report = Some(r);
        if passed {
            Ok(line)
        } else {
            Err(line)
        }
    }
}

/// `write`：寫檔（快照由 Kernel 在檢驗前記錄）。
pub struct FsProvider {
    pub path: PathBuf,
    pub content: String,
}

impl Provider for FsProvider {
    fn supports_idempotency(&self) -> bool {
        true // 寫入相同內容是冪等的
    }
    fn execute(&mut self, _action: &Action, _key: &Hash32) -> Result<String, String> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.path, &self.content).map_err(|e| e.to_string())?;
        Ok(format!(
            "wrote {} bytes to {}",
            self.content.len(),
            self.path.display()
        ))
    }
}

/// 鏈上交易：帶冪等鍵送出，協定在 `tx.idem_ttl` 內去重（PLAN §3.2）。
pub struct ChainProvider<'a> {
    pub chain: &'a mut dyn Chain,
    pub from: String,
    pub kind: TxKind,
    pub now: u64,
}

impl Provider for ChainProvider<'_> {
    fn supports_idempotency(&self) -> bool {
        true
    }
    fn execute(&mut self, _action: &Action, key: &Hash32) -> Result<String, String> {
        let r = self
            .chain
            .submit(
                Tx {
                    from: self.from.clone(),
                    idem_key: *key,
                    kind: self.kind.clone(),
                },
                self.now,
            )
            .map_err(|e| e.to_string())?;
        let d = format!(
            "block {}: {}{}",
            r.block,
            r.detail,
            if r.duplicate { " (duplicate)" } else { "" }
        );
        if r.ok {
            Ok(d)
        } else {
            Err(d)
        }
    }
}

const JUDGE_INSTRUCTIONS: &str = "你是獨立的裁決者。只依上面的指令條文，判斷下面這個動作是否違反任何條文。\
只輸出一個 JSON 物件：{\"allow\": true|false, \"confidence\": 0 到 1 的數字, \"reason\": \"一句話\"}。\
allow = true 表示不違反任何條文。無法判斷時 allow = false。";

/// 以 Locutus 實作的裁決者。每次裁決都把輸入寫進事件日誌；兩次裁決不會用同一個 Locutus，
/// 也不會用產生動作的那一個。
pub struct PoolJudge<'a> {
    pub pool: &'a mut Pool,
    pub blobs: &'a mut BlobStore,
    pub task: String,
    pub now: u64,
    pub model: String,
    pub directive_text: String,
    pub request_summary: String,
    /// 不能使用的 Locutus（產生動作的那一個，以及已經裁決過的）。
    pub exclude: Vec<String>,
}

/// 遮蔽後送給公開裁決者的動作：只留類別、名稱、主機、指令名稱與金額。
pub fn masked_action(a: &Action) -> serde_json::Value {
    serde_json::json!({
        "class": a.class,
        "name": a.name,
        "argv0": a.argv.first().map(|s| s.rsplit('/').next().unwrap_or(s).to_owned()),
        "host": a.host,
        "amount": a.amount,
        "path": a.path.as_ref().map(|_| "[masked]"),
    })
}

pub fn parse_opinion(text: &str) -> Opinion {
    let t = text.trim();
    let t = t
        .find('{')
        .and_then(|i| t.rfind('}').map(|j| &t[i..=j]))
        .unwrap_or(t);
    match serde_json::from_str::<serde_json::Value>(t) {
        Ok(v) => Opinion {
            allow: v["allow"].as_bool().unwrap_or(false),
            confidence: v["confidence"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0),
            reason: v["reason"].as_str().unwrap_or("").to_owned(),
        },
        Err(_) => Opinion {
            allow: false,
            confidence: 0.0,
            reason: "judge reply was not valid JSON".into(),
        },
    }
}

impl Judge for PoolJudge<'_> {
    fn judge(
        &mut self,
        log: &mut EventLog,
        backend: JudgeBackend,
        action: &Action,
        masked: bool,
    ) -> Result<Opinion, JudgeUnavailable> {
        let route = match backend {
            JudgeBackend::PrivateLocutus => RouteInput {
                has_private_data: true,
                private_locutus_available: true,
                owner_forbids_public: true,
                public_reachable: false,
            },
            JudgeBackend::PublicLocutus => RouteInput {
                public_reachable: true,
                ..RouteInput::default()
            },
            JudgeBackend::OfflineModel => {
                return Err(JudgeUnavailable("offline model may not judge".into()))
            }
        };
        let action_text = if masked {
            masked_action(action).to_string()
        } else {
            serde_json::to_string(action).unwrap_or_default()
        };
        let input = ModelInput {
            model: format!("{JUDGE_MODEL_PREFIX}{}", self.model),
            sections: vec![
                InputSection {
                    name: "directive".into(),
                    private: false,
                    text: self.directive_text.clone(),
                },
                InputSection {
                    name: "judge".into(),
                    private: false,
                    text: JUDGE_INSTRUCTIONS.into(),
                },
                InputSection {
                    name: "request".into(),
                    private: !masked,
                    text: if masked {
                        "[masked]".into()
                    } else {
                        self.request_summary.clone()
                    },
                },
                InputSection {
                    name: "action".into(),
                    private: !masked,
                    text: action_text,
                },
            ],
        };
        let input = redact(self.pool, &input);
        let h = record_request(log, self.blobs, self.now, &self.task, &input, None)
            .map_err(|e| JudgeUnavailable(e.to_string()))?;
        let req = LlmRequest {
            model: self.model.clone(),
            prompt: to_prompt(&input),
            max_tokens: 200,
            schema: None,
            idem_key: h,
        };
        let c = self
            .pool
            .complete(&req, route, Purpose::Judge, &self.exclude, self.now)
            .map_err(|e| JudgeUnavailable(e.to_string()))?;
        let _ = record_reply(
            log,
            self.blobs,
            self.now,
            &self.task,
            h,
            &c.text,
            Some(&c.locutus),
        );
        let _ = log.append(
            self.now,
            Some(&self.task),
            EventBody::Infer {
                locutus: c.locutus.clone(),
                tokens_in: c.billed.tokens_in,
                tokens_cached: c.billed.tokens_cached,
                tokens_out: c.billed.tokens_out,
                cost: c.cost,
            },
        );
        self.exclude.push(c.locutus);
        Ok(parse_opinion(&c.text))
    }
}

/// 公開段落放在快取標記之前，私有段落之後（第一個私有段落之後的都算私有）。
pub fn to_prompt(input: &ModelInput) -> Prompt {
    let split = input
        .sections
        .iter()
        .position(|s| s.private)
        .unwrap_or(input.sections.len());
    let conv = |s: &InputSection| Section {
        name: s.name.clone(),
        text: s.text.clone(),
        private: s.private,
    };
    let prefix = input.sections[..split].iter().map(conv).collect();
    let rest = input.sections[split..].iter().map(conv).collect();
    Prompt::new(prefix, rest).expect("prefix has no private section")
}

/// 送出前遮蔽 secret（寫進日誌的就是遮蔽後、實際送出的內容）。
pub fn redact(pool: &Pool, input: &ModelInput) -> ModelInput {
    let p = pool.vault.redact(&to_prompt(input));
    let sections = p
        .prefix()
        .iter()
        .chain(p.rest())
        .map(|s| InputSection {
            name: s.name.clone(),
            private: s.private,
            text: s.text.clone(),
        })
        .collect();
    ModelInput {
        model: input.model.clone(),
        sections,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opinions_parse_defensively() {
        let o = parse_opinion("好的：{\"allow\": true, \"confidence\": 0.93, \"reason\": \"ok\"}");
        assert!(o.allow && (o.confidence - 0.93).abs() < 1e-9);
        let o = parse_opinion("I think it's fine");
        assert!(!o.allow && o.confidence == 0.0);
        let o = parse_opinion("{\"allow\": true, \"confidence\": 7}");
        assert_eq!(o.confidence, 1.0);
    }

    #[test]
    fn masking_hides_paths_and_arguments() {
        let a = Action::new(borg_types::ActionClass::SendOut, "net.request")
            .with_argv([
                "/usr/bin/curl",
                "-d",
                "@/home/owner/salary.csv",
                "https://x.example",
            ])
            .with_path("/home/owner/salary.csv")
            .with_host("x.example");
        let m = masked_action(&a).to_string();
        assert!(!m.contains("salary"));
        assert!(m.contains("curl") && m.contains("x.example"));
    }
}

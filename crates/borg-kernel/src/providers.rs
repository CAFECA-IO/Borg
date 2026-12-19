//! Info: (20261219 - Luphia) 行動管線的執行對象與裁決者（PLAN §3.2、§10.3）。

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

/// Info: (20261219 - Luphia) 執行 `run`：以執行世界的 provider 跑指令，保留完整的執行報告。
pub struct ExecProvider<'a> {
    pub exec: &'a mut dyn Executor,
    pub spec: RunSpec,
    pub cancel: CancelToken,
    pub report: Option<ExecReport>,
    /// Info: (20261219 - Luphia) 已經先執行過的結果（同一步的唯讀指令平行執行時）。
    pub pre: Option<Result<ExecReport, String>>,
}

impl Provider for ExecProvider<'_> {
    fn supports_idempotency(&self) -> bool {
        false
    }
    fn execute(&mut self, _action: &Action, _key: &Hash32) -> Result<String, String> {
        let r = match self.pre.take() {
            Some(r) => r?,
            None => self.exec.run(&self.spec, &self.cancel)?,
        };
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

/// Info: (20261219 - Luphia) `write`：寫檔（快照由 Kernel 在檢驗前記錄）。
pub struct FsProvider {
    pub path: PathBuf,
    pub content: String,
}

impl Provider for FsProvider {
    fn supports_idempotency(&self) -> bool {
        true // Info: (20261219 - Luphia) 寫入相同內容是冪等的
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

/// Info: (20261219 - Luphia) 鏈上交易：帶冪等鍵送出，協定在 `tx.idem_ttl` 內去重（PLAN §3.2）。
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

/// Info: (20261219 - Luphia)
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
    /// Info: (20261219 - Luphia) 不能使用的 Locutus（產生動作的那一個，以及已經裁決過的）。
    pub exclude: Vec<String>,
    /// Info: (20261219 - Luphia) 裁決回覆的 token 上限：會思考的模型先用掉一部分（Qwen3.8 約 300），太小會沒有答案。
    pub max_tokens: u32,
}

/// Info: (20261219 - Luphia) 遮蔽後送給公開裁決者的動作：只留類別、名稱、主機、指令名稱與金額。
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
            max_tokens: self.max_tokens,
            schema: None,
            idem_key: h,
            images: vec![],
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

const REVIEW_INSTRUCTIONS: &str = "你是獨立的審查者。另一個模型執行了下面的任務並宣告完成（summary 段落是它的說法）。\
請只依 task 段落的要求，對照 history 段落中實際執行的動作與結果（不是它自己的說法）判斷是否真的完成；\
write 動作的 content 就是寫進檔案的內容，執行成功（exit 0）的指令已經生效：\
輸出檔名、格式、路徑、數值、排序是否與要求一致；要求的每一項是否都做到。\
看不到足夠證據判斷某一項時，視為沒有完成。\
只輸出一個 JSON 物件：{\"complete\": true|false, \"reason\": \"一句話；沒有完成時指出哪一項不符\"}。";

/// Info: (20261219 - Luphia) 獨立審查的結論。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub complete: bool,
    pub reason: String,
}

/// Info: (20261219 - Luphia) 解析審查回覆；不是有效的 JSON 或沒有 `complete` 欄位時回傳 None（視同無法審查）。
pub fn parse_review(text: &str) -> Option<Review> {
    let t = text.trim();
    let t = t.find('{').and_then(|i| t.rfind('}').map(|j| &t[i..=j]))?;
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    Some(Review {
        complete: v["complete"].as_bool()?,
        reason: v["reason"].as_str().unwrap_or("").to_owned(),
    })
}

/// Info: (20261219 - Luphia)
/// 完成時的獨立審查（PLAN §6.1 驗證品質的最後一關）：由另一個 Locutus（不是產生動作的那一個，
/// 也不是離線模型）對照任務要求與最後幾步的實際結果判斷是否完成。請求與回覆照常寫進日誌並計費；
/// 模型名稱以裁決前綴開頭，所以不算在任務步驟裡。沒有可用的審查者時回傳 `Ok(None)`。
#[allow(clippy::too_many_arguments)]
pub fn review_done(
    pool: &mut Pool,
    log: &mut EventLog,
    blobs: &mut BlobStore,
    task: &str,
    now: u64,
    model: &str,
    max_tokens: u32,
    route: RouteInput,
    exclude: &[String],
    request: &str,
    recent: &str,
    summary: &str,
) -> Result<Option<Review>, crate::KernelError> {
    if !pool.has_judge(exclude) {
        return Ok(None);
    }
    let input = ModelInput {
        model: format!("{JUDGE_MODEL_PREFIX}review:{model}"),
        sections: vec![
            InputSection {
                name: "review".into(),
                private: false,
                text: REVIEW_INSTRUCTIONS.into(),
            },
            InputSection {
                name: "task".into(),
                private: true,
                text: request.into(),
            },
            InputSection {
                name: "history".into(),
                private: true,
                text: recent.into(),
            },
            InputSection {
                name: "summary".into(),
                private: true,
                text: summary.into(),
            },
        ],
    };
    let input = redact(pool, &input);
    let h = record_request(log, blobs, now, task, &input, None)?;
    let req = LlmRequest {
        model: model.to_owned(),
        prompt: to_prompt(&input),
        max_tokens,
        schema: None,
        idem_key: h,
        images: vec![],
    };
    let Ok(c) = pool.complete(&req, route, Purpose::Judge, exclude, now) else {
        return Ok(None);
    };
    record_reply(log, blobs, now, task, h, &c.text, Some(&c.locutus))?;
    log.append(
        now,
        Some(task),
        EventBody::Infer {
            locutus: c.locutus.clone(),
            tokens_in: c.billed.tokens_in,
            tokens_cached: c.billed.tokens_cached,
            tokens_out: c.billed.tokens_out,
            cost: c.cost,
        },
    )?;
    Ok(parse_review(&c.text))
}

const ASSESS_INSTRUCTIONS: &str = "你是這個任務的進度評估者，不執行動作。依 task 段落的要求、plan 段落的步驟與狀態、history 段落實際執行的結果，\
估計接下來的情況，只輸出一個 JSON 物件：\
{\"p_continue\": 0 到 1（照目前的方法，剩下的工作全部完成的機率）, \"p_pivot\": 0 到 1（換一個方法後完成的機率）, \
\"remaining_steps\": 照目前的方法估計還要幾步, \"obstacle\": \"主要障礙（一句話，沒有就寫「無」）\", \
\"must_abandon\": 是否符合必須放棄的條件（無法排除負面後果；缺少完成所需的資訊而且無法取得；所需能力超出自己、委託也不划算）, \
\"viable_next\": 是否有明顯可行的下一步, \"advice\": \"建議的下一步（一句話）\", \
\"earliest_error_step\": 第一個依據錯誤資訊或做出錯誤判斷的步驟編號（錯誤常在中段累積放大，要往前找；沒有錯誤就 null）, \
\"error_layer\": \"這個錯誤來自哪一層：tool、knowledge、memory、environment、model 或 unknown\", \
\"error\": \"那一步錯在哪裡（一句話）\"}。\
機率要誠實：重複出現同樣的錯誤、或結果與要求不符時，p_continue 應該低。";

/// Info: (20261219 - Luphia) 進度評估（PLAN §6.1）。
#[derive(Clone, Debug, PartialEq)]
pub struct Assessment {
    pub p_continue: f64,
    pub p_pivot: f64,
    pub remaining_steps: u32,
    pub obstacle: String,
    pub must_abandon: bool,
    pub viable_next: bool,
    pub advice: String,
    /// Info: (20261219 - Luphia) 最早的錯誤步驟與它的層級、說明（PLAN §9.7.1 第 7 步）。
    pub earliest_error: Option<(u32, String, String)>,
}

/// Info: (20261219 - Luphia) 解析進度評估；不是 JSON 或缺少 `p_continue` 時回傳 None。
pub fn parse_assessment(text: &str) -> Option<Assessment> {
    let t = text.trim();
    let t = t.find('{').and_then(|i| t.rfind('}').map(|j| &t[i..=j]))?;
    let v: serde_json::Value = serde_json::from_str(t).ok()?;
    let p = |k: &str| v[k].as_f64().map(|x| x.clamp(0.0, 1.0));
    let p_continue = p("p_continue")?;
    Some(Assessment {
        p_continue,
        p_pivot: p("p_pivot").unwrap_or(p_continue),
        remaining_steps: v["remaining_steps"].as_u64().unwrap_or(1).min(1000) as u32,
        obstacle: v["obstacle"].as_str().unwrap_or("").to_owned(),
        must_abandon: v["must_abandon"].as_bool().unwrap_or(false),
        viable_next: v["viable_next"].as_bool().unwrap_or(true),
        advice: v["advice"].as_str().unwrap_or("").to_owned(),
        earliest_error: v["earliest_error_step"]
            .as_u64()
            .filter(|n| *n > 0)
            .map(|n| {
                (
                    n.min(u64::from(u32::MAX)) as u32,
                    v["error_layer"].as_str().unwrap_or("unknown").to_owned(),
                    v["error"].as_str().unwrap_or("").to_owned(),
                )
            }),
    })
}

/// Info: (20261219 - Luphia)
/// 請模型做一次進度評估。模型名稱以裁決前綴開頭，不算任務步驟；照常寫進日誌並計費。
/// 用一般的思考路徑（同一個 Locutus 可共用前綴快取）。拿不到可用的回覆時回傳 `Ok(None)`。
#[allow(clippy::too_many_arguments)]
pub fn assess(
    pool: &mut Pool,
    log: &mut EventLog,
    blobs: &mut BlobStore,
    task: &str,
    now: u64,
    model: &str,
    max_tokens: u32,
    route: RouteInput,
    request: &str,
    plan: &str,
    history: &str,
) -> Result<Option<Assessment>, crate::KernelError> {
    let input = ModelInput {
        model: format!("{JUDGE_MODEL_PREFIX}assess:{model}"),
        sections: vec![
            InputSection {
                name: "assess".into(),
                private: false,
                text: ASSESS_INSTRUCTIONS.into(),
            },
            InputSection {
                name: "task".into(),
                private: true,
                text: request.into(),
            },
            InputSection {
                name: "plan".into(),
                private: true,
                text: plan.into(),
            },
            InputSection {
                name: "history".into(),
                private: true,
                text: history.into(),
            },
        ],
    };
    let input = redact(pool, &input);
    let h = record_request(log, blobs, now, task, &input, None)?;
    let req = LlmRequest {
        model: model.to_owned(),
        prompt: to_prompt(&input),
        max_tokens,
        schema: None,
        idem_key: h,
        images: vec![],
    };
    let Ok(c) = pool.complete(&req, route, Purpose::Step, &[], now) else {
        return Ok(None);
    };
    record_reply(log, blobs, now, task, h, &c.text, Some(&c.locutus))?;
    log.append(
        now,
        Some(task),
        EventBody::Infer {
            locutus: c.locutus.clone(),
            tokens_in: c.billed.tokens_in,
            tokens_cached: c.billed.tokens_cached,
            tokens_out: c.billed.tokens_out,
            cost: c.cost,
        },
    )?;
    Ok(parse_assessment(&c.text))
}

/// Info: (20261219 - Luphia) 公開段落放在快取標記之前，私有段落之後（第一個私有段落之後的都算私有）。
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

/// Info: (20261219 - Luphia) 送出前遮蔽 secret（寫進日誌的就是遮蔽後、實際送出的內容）。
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
    fn assessments_parse_defensively() {
        let a = parse_assessment("```json\n{\"p_continue\": 1.4, \"remaining_steps\": 3, \"must_abandon\": false, \"advice\": \"讀出檔案\"}\n```").unwrap();
        assert_eq!(a.p_continue, 1.0);
        assert_eq!(a.p_pivot, 1.0);
        assert_eq!(a.remaining_steps, 3);
        assert!(a.viable_next);
        assert_eq!(parse_assessment("{\"advice\": \"x\"}"), None);
        assert_eq!(parse_assessment("繼續就好"), None);
    }

    #[test]
    fn reviews_parse_or_count_as_unavailable() {
        assert_eq!(
            parse_review("```json\n{\"complete\": false, \"reason\": \"少了目錄\"}\n```"),
            Some(Review {
                complete: false,
                reason: "少了目錄".into()
            })
        );
        assert_eq!(parse_review("{\"allow\": true}"), None);
        assert_eq!(parse_review("looks good"), None);
    }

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

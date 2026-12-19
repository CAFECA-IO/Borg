//! Info: (20261219 - Luphia)
//! 模型輸入的紀錄、重建與重播所需的查詢（PLAN §10.4）。
//!
//! 不變式：送進任何模型的每個輸入都必須能從日誌重建。[`record_request`] 先把每段內容寫進 blob、
//! 把請求事件寫進日誌，再從日誌重建一次並比對雜湊；不符就記錄失敗並拒絕送出。

use crate::blob::BlobStore;
use crate::{Event, EventBody, EventLog, LogError, SectionRef};
use borg_types::{sha256, Hash32};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSection {
    pub name: String,
    pub private: bool,
    pub text: String,
}

/// Info: (20261219 - Luphia) 送進模型的完整輸入。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelInput {
    pub model: String,
    pub sections: Vec<InputSection>,
}

impl ModelInput {
    pub fn canonical(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("ModelInput serializes")
    }
    pub fn hash(&self) -> Hash32 {
        sha256(&self.canonical())
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ModelLogError {
    #[error(transparent)]
    Log(#[from] LogError),
    #[error("blob: {0}")]
    Blob(#[from] std::io::Error),
    #[error("event {0} is not a model request")]
    NotARequest(u64),
    #[error("model input of event {seq} cannot be rebuilt from the log: {why}")]
    NotReconstructible { seq: u64, why: String },
}

/// Info: (20261219 - Luphia) 從一筆 `ModelRequest` 事件重建輸入。
pub fn reconstruct(ev: &Event, blobs: &BlobStore) -> Result<ModelInput, ModelLogError> {
    let EventBody::ModelRequest {
        model,
        sections,
        input_hash,
        ..
    } = &ev.body
    else {
        return Err(ModelLogError::NotARequest(ev.seq));
    };
    let mut out = Vec::with_capacity(sections.len());
    for s in sections {
        let bytes = blobs
            .get(&s.blob)
            .map_err(|e| ModelLogError::NotReconstructible {
                seq: ev.seq,
                why: e.to_string(),
            })?;
        out.push(InputSection {
            name: s.name.clone(),
            private: s.private,
            text: String::from_utf8(bytes).map_err(|e| ModelLogError::NotReconstructible {
                seq: ev.seq,
                why: e.to_string(),
            })?,
        });
    }
    let input = ModelInput {
        model: model.clone(),
        sections: out,
    };
    if input.hash() != *input_hash {
        return Err(ModelLogError::NotReconstructible {
            seq: ev.seq,
            why: "rebuilt input hash differs".into(),
        });
    }
    Ok(input)
}

/// Info: (20261219 - Luphia) 送出前記錄輸入並驗證可以重建。回傳輸入雜湊；錯誤時呼叫者不得送出。
pub fn record_request(
    log: &mut EventLog,
    blobs: &mut BlobStore,
    ts: u64,
    task: &str,
    input: &ModelInput,
    locutus: Option<&str>,
) -> Result<Hash32, ModelLogError> {
    let mut sections = Vec::with_capacity(input.sections.len());
    for s in &input.sections {
        sections.push(SectionRef {
            name: s.name.clone(),
            private: s.private,
            blob: blobs.put(s.text.as_bytes())?,
        });
    }
    let input_hash = input.hash();
    let ev = log
        .append(
            ts,
            Some(task),
            EventBody::ModelRequest {
                input_hash,
                model: input.model.clone(),
                locutus: locutus.map(str::to_owned),
                sections,
            },
        )?
        .clone();
    match reconstruct(&ev, blobs) {
        Ok(rebuilt) if rebuilt == *input => Ok(input_hash),
        Ok(_) => fail(log, ts, task, ev.seq, "rebuilt input differs".into()),
        Err(e) => fail(log, ts, task, ev.seq, e.to_string()),
    }
}

fn fail<T>(
    log: &mut EventLog,
    ts: u64,
    task: &str,
    seq: u64,
    why: String,
) -> Result<T, ModelLogError> {
    log.append(
        ts,
        Some(task),
        EventBody::Failure {
            step: 0,
            reason: format!("model input not reconstructible; request refused: {why}"),
        },
    )?;
    Err(ModelLogError::NotReconstructible { seq, why })
}

pub fn record_reply(
    log: &mut EventLog,
    blobs: &mut BlobStore,
    ts: u64,
    task: &str,
    input_hash: Hash32,
    output: &str,
    locutus: Option<&str>,
) -> Result<Hash32, ModelLogError> {
    let output = blobs.put(output.as_bytes())?;
    log.append(
        ts,
        Some(task),
        EventBody::ModelReply {
            input_hash,
            output,
            locutus: locutus.map(str::to_owned),
            signature: None,
        },
    )?;
    Ok(output)
}

pub fn record_tool_result(
    log: &mut EventLog,
    blobs: &mut BlobStore,
    ts: u64,
    task: &str,
    step: u32,
    key: Hash32,
    report_json: &[u8],
) -> Result<(), ModelLogError> {
    let report = blobs.put(report_json)?;
    log.append(ts, Some(task), EventBody::ToolResult { step, key, report })?;
    Ok(())
}

/// Info: (20261219 - Luphia) 一個任務錄下的模型互動，依時間順序：(輸入雜湊, 輸出)。
pub fn recorded_replies(
    log: &EventLog,
    blobs: &BlobStore,
    task: &str,
) -> Result<Vec<(Hash32, String)>, ModelLogError> {
    let mut out = Vec::new();
    for e in log
        .events()
        .iter()
        .filter(|e| e.task.as_deref() == Some(task))
    {
        if let EventBody::ModelReply {
            input_hash, output, ..
        } = &e.body
        {
            let text = String::from_utf8_lossy(&blobs.get(output)?).into_owned();
            out.push((*input_hash, text));
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) 一個任務錄下的工具結果：(步驟, 冪等鍵, 報告 JSON)。
pub fn recorded_tool_results(
    log: &EventLog,
    blobs: &BlobStore,
    task: &str,
) -> Result<Vec<(u32, Hash32, Vec<u8>)>, ModelLogError> {
    let mut out = Vec::new();
    for e in log
        .events()
        .iter()
        .filter(|e| e.task.as_deref() == Some(task))
    {
        if let EventBody::ToolResult { step, key, report } = &e.body {
            out.push((*step, *key, blobs.get(report)?));
        }
    }
    Ok(out)
}

/// Info: (20261219 - Luphia) 檢查日誌中每一個模型請求都能重建；回傳檢查的筆數。
pub fn verify_inputs(log: &EventLog, blobs: &BlobStore) -> Result<usize, ModelLogError> {
    let mut n = 0;
    for e in log.events() {
        if matches!(e.body, EventBody::ModelRequest { .. }) {
            reconstruct(e, blobs)?;
            n += 1;
        }
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(task_text: &str) -> ModelInput {
        ModelInput {
            model: "drone-lm@sha256:00".into(),
            sections: vec![
                InputSection {
                    name: "directive".into(),
                    private: false,
                    text: "rules".into(),
                },
                InputSection {
                    name: "task".into(),
                    private: true,
                    text: task_text.into(),
                },
            ],
        }
    }

    #[test]
    fn requests_are_reconstructible_and_shared_sections_dedupe() {
        let mut log = EventLog::in_memory();
        let mut blobs = BlobStore::in_memory();
        let h1 = record_request(&mut log, &mut blobs, 1, "t", &input("a"), Some("loc-1")).unwrap();
        record_reply(
            &mut log,
            &mut blobs,
            2,
            "t",
            h1,
            "{\"action\":\"done\",\"summary\":\"x\"}",
            Some("loc-1"),
        )
        .unwrap();
        let h2 = record_request(&mut log, &mut blobs, 3, "t", &input("b"), Some("loc-1")).unwrap();
        assert_ne!(h1, h2);
        assert_eq!(verify_inputs(&log, &blobs).unwrap(), 2);
        let rebuilt = reconstruct(&log.events()[0], &blobs).unwrap();
        assert_eq!(rebuilt, input("a"));
        let replies = recorded_replies(&log, &blobs, "t").unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].0, h1);
    }

    #[test]
    fn lost_content_makes_the_log_fail_verification() {
        let mut log = EventLog::in_memory();
        let mut blobs = BlobStore::in_memory();
        record_request(&mut log, &mut blobs, 1, "t", &input("secret task"), None).unwrap();
        let blob = match &log.events()[0].body {
            EventBody::ModelRequest { sections, .. } => sections[1].blob,
            _ => unreachable!(),
        };
        blobs.tamper(&blob, b"other");
        assert!(matches!(
            verify_inputs(&log, &blobs),
            Err(ModelLogError::NotReconstructible { seq: 0, .. })
        ));
    }

    #[test]
    fn unreconstructible_request_is_refused() {
        // Info: (20261219 - Luphia) blob 儲存寫入後讀不回來（例如磁碟損壞）：記錄失敗並拒絕送出
        let mut log = EventLog::in_memory();
        let dir = std::env::temp_dir().join(format!("borg-model-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut blobs = BlobStore::open(&dir).unwrap();
        // Info: (20261219 - Luphia) 先寫入一次，再把檔案換成別的內容；第二次寫入時 put 看到檔案已存在不會覆寫
        let h = blobs.put(b"rules").unwrap();
        blobs.tamper(&h, b"rulez");
        let r = record_request(&mut log, &mut blobs, 1, "t", &input("x"), None);
        assert!(matches!(r, Err(ModelLogError::NotReconstructible { .. })));
        assert!(matches!(
            log.events().last().unwrap().body,
            EventBody::Failure { .. }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

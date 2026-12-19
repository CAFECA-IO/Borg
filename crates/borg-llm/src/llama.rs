//! Info: (20261219 - Luphia)
//! 內嵌 llama.cpp 的離線後備模型與 embedding（LOCUTUS §8、PLAN §1）。需要 `offline-llama` feature。
//!
//! - [`LlamaLocutus`]：載入 GGUF，以模型內建的 chat template 組提示，溫度 0（greedy），
//!   有行動格式時以 GBNF 文法約束解碼（[`ACTION_GBNF`]），只能產生合法的行動 JSON。
//!   它是 `Route::Offline`：不收費、不能當裁決者。
//! - [`LlamaEmbedder`]：以 embedding 模型（例如 bge-small）計算向量，L2 正規化。

use crate::pool::{LlmReply, LlmRequest, Locutus, LocutusError};
use crate::{Price, Route, Section, Usage};
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::model::{LlamaChatMessage, LlamaModel};
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Info: (20261219 - Luphia) 行動格式的 GBNF（對應 `borg_mind::action_schema`）：第一個鍵一定是 `action`，欄位依動作而定。
pub const ACTION_GBNF: &str = r#"
root      ::= "{" ws "\"action\"" ws ":" ws body ws "}"
body      ::= think | run | write | look | recall | askremote | delegate | subgoal | pivot | abandon | done | batch
think     ::= "\"think\"" sep "\"text\"" ws ":" ws string
run       ::= "\"run\"" sep ( "\"argv\"" ws ":" ws strarray | "\"shell\"" ws ":" ws string )
write     ::= "\"write\"" sep "\"path\"" ws ":" ws string sep "\"content\"" ws ":" ws string
look      ::= "\"look\"" sep "\"paths\"" ws ":" ws strarray sep "\"check\"" ws ":" ws string
recall    ::= "\"recall\"" sep "\"query\"" ws ":" ws string
askremote ::= "\"ask_remote\"" sep "\"question\"" ws ":" ws string
delegate  ::= "\"delegate\"" sep "\"brief\"" ws ":" ws string sep "\"tools\"" ws ":" ws strarray sep "\"max_steps\"" ws ":" ws posint sep "\"budget\"" ws ":" ws int
subgoal   ::= "\"subgoal\"" sep "\"step\"" ws ":" ws posint sep "\"status\"" ws ":" ws ( "\"done\"" | "\"skip\"" ) sep "\"note\"" ws ":" ws string
pivot     ::= "\"pivot\"" sep "\"facts\"" ws ":" ws anyarray sep "\"dead_ends\"" ws ":" ws anyarray sep "\"next\"" ws ":" ws strarray
abandon   ::= "\"abandon\"" sep "\"reason\"" ws ":" ws string sep "\"tried\"" ws ":" ws anyarray sep "\"next\"" ws ":" ws anyarray
anyarray  ::= "[" ws "]" | strarray
done      ::= "\"done\"" sep "\"summary\"" ws ":" ws string
batch     ::= "\"batch\"" sep "\"commands\"" ws ":" ws anyarray ( sep "\"recalls\"" ws ":" ws anyarray )?
sep       ::= ws "," ws
strarray  ::= "[" ws string ( sep string )* ws "]"
string    ::= "\"" char+ "\""
char      ::= [^"\\\x7F\x00-\x1F] | "\\" ( ["\\/bfnrt] | "u" [0-9a-fA-F] [0-9a-fA-F] [0-9a-fA-F] [0-9a-fA-F] )
posint    ::= [1-9] [0-9]{0,5}
int       ::= "0" | [1-9] [0-9]{0,11}
ws        ::= [ \t\n]{0,2}
"#;

fn backend() -> Result<&'static LlamaBackend, String> {
    static B: OnceLock<Result<LlamaBackend, String>> = OnceLock::new();
    B.get_or_init(|| {
        let mut b = LlamaBackend::init().map_err(|e| e.to_string())?;
        b.void_logs();
        Ok(b)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Info: (20261219 - Luphia)
/// 模型參數。`gpu_layers` 為 `Some(0)` 時只用 CPU；`None` 時看環境變數 `BORG_LLAMA_GPU_LAYERS`，
/// 都沒有就用 llama.cpp 的預設（有 GPU 時全部放到 GPU，例如 macOS 的 Metal）。
fn model_params(gpu_layers: Option<u32>) -> LlamaModelParams {
    let n = gpu_layers.or_else(|| {
        std::env::var("BORG_LLAMA_GPU_LAYERS")
            .ok()
            .and_then(|v| v.parse().ok())
    });
    match n {
        Some(n) => LlamaModelParams::default().with_n_gpu_layers(n),
        None => LlamaModelParams::default(),
    }
}

fn threads() -> i32 {
    std::thread::available_parallelism()
        .map(|n| n.get() as i32)
        .unwrap_or(4)
}

/// Info: (20261219 - Luphia) 載入與生成的量測（基準測試與 `borg_status` 用）。
#[derive(Clone, Debug, Default)]
pub struct GenStats {
    pub load_ms: u64,
    pub prompt_tokens: usize,
    pub generated: usize,
    pub prompt_ms: u64,
    pub gen_ms: u64,
}

impl GenStats {
    pub fn tokens_per_s(&self) -> f64 {
        if self.gen_ms == 0 {
            0.0
        } else {
            self.generated as f64 * 1000.0 / self.gen_ms as f64
        }
    }
}

pub struct LlamaLocutus {
    id: String,
    model: LlamaModel,
    n_ctx: u32,
    pub last: GenStats,
}

impl LlamaLocutus {
    /// Info: (20261219 - Luphia) 載入 GGUF。`n_ctx` 是上下文長度（token）。
    pub fn load(id: impl Into<String>, path: &Path, n_ctx: u32) -> Result<LlamaLocutus, String> {
        Self::load_with(id, path, n_ctx, None)
    }

    /// Info: (20261219 - Luphia) 同 [`LlamaLocutus::load`]；`gpu_layers = Some(0)` 只用 CPU。
    pub fn load_with(
        id: impl Into<String>,
        path: &Path,
        n_ctx: u32,
        gpu_layers: Option<u32>,
    ) -> Result<LlamaLocutus, String> {
        let t = Instant::now();
        let model = LlamaModel::load_from_file(backend()?, path, &model_params(gpu_layers))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        Ok(LlamaLocutus {
            id: id.into(),
            model,
            n_ctx,
            last: GenStats {
                load_ms: t.elapsed().as_millis() as u64,
                ..GenStats::default()
            },
        })
    }

    fn prompt(&self, system: &str, user: &str) -> String {
        let chat = || -> Option<String> {
            let tmpl = self.model.chat_template(None).ok()?;
            let msgs = vec![
                LlamaChatMessage::new("system".into(), system.into()).ok()?,
                LlamaChatMessage::new("user".into(), user.into()).ok()?,
            ];
            self.model.apply_chat_template(&tmpl, &msgs, true).ok()
        };
        chat().unwrap_or_else(|| format!("{system}\n\n{user}\n\n"))
    }

    /// Info: (20261219 - Luphia) 生成；`grammar` 為真時以行動格式的文法約束。
    pub fn generate(
        &mut self,
        system: &str,
        user: &str,
        max_tokens: u32,
        grammar: bool,
        timeout: Duration,
    ) -> Result<String, String> {
        let start = Instant::now();
        let prompt = self.prompt(system, user);
        let vocab = self.model.vocab();
        let tokens = vocab.tokenize(prompt.as_bytes(), true, true);
        if tokens.len() + max_tokens as usize >= self.n_ctx as usize {
            return Err(format!(
                "prompt of {} tokens does not fit the {}-token context",
                tokens.len(),
                self.n_ctx
            ));
        }
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(self.n_ctx))
            .with_n_batch(self.n_ctx)
            .with_n_threads(threads())
            .with_n_threads_batch(threads());
        let mut ctx = self
            .model
            .new_context(backend()?, params)
            .map_err(|e| e.to_string())?;
        let mut batch = LlamaBatch::new(tokens.len().max(512), 1);
        let last = tokens.len() as i32 - 1;
        for (i, t) in tokens.iter().enumerate() {
            batch
                .add(*t, i as i32, &[0], i as i32 == last)
                .map_err(|e| e.to_string())?;
        }
        ctx.decode(&mut batch).map_err(|e| e.to_string())?;
        let prompt_ms = start.elapsed().as_millis() as u64;

        let mut sampler = if grammar {
            let g = LlamaSampler::grammar(&self.model, ACTION_GBNF, "root")
                .map_err(|e| format!("grammar: {e}"))?;
            LlamaSampler::chain_simple([g, LlamaSampler::greedy()])
        } else {
            LlamaSampler::greedy()
        };
        let gen_start = Instant::now();
        let mut out: Vec<u8> = Vec::new();
        let mut n_cur = tokens.len() as i32;
        let mut generated = 0usize;
        while generated < max_tokens as usize {
            if start.elapsed() > timeout {
                return Err("offline model timed out".into());
            }
            // Info: (20261219 - Luphia) sample() 內部已經 accept 這個 token（文法狀態隨之前進），不能再 accept 一次
            let tok: LlamaToken = sampler.sample(&ctx, batch.n_tokens() - 1);
            if vocab.is_eog(tok) {
                break;
            }
            out.extend_from_slice(&vocab.token_to_piece(tok, false, None));
            generated += 1;
            batch.clear();
            batch
                .add(tok, n_cur, &[0], true)
                .map_err(|e| e.to_string())?;
            n_cur += 1;
            ctx.decode(&mut batch).map_err(|e| e.to_string())?;
        }
        self.last = GenStats {
            load_ms: self.last.load_ms,
            prompt_tokens: tokens.len(),
            generated,
            prompt_ms,
            gen_ms: gen_start.elapsed().as_millis() as u64,
        };
        Ok(String::from_utf8_lossy(&out).trim().to_owned())
    }
}

fn join(sections: &[Section]) -> String {
    sections
        .iter()
        .map(|s| format!("## {}\n{}", s.name, s.text))
        .collect::<Vec<_>>()
        .join("\n\n")
}

impl Locutus for LlamaLocutus {
    fn id(&self) -> &str {
        &self.id
    }
    fn kind(&self) -> Route {
        Route::Offline
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, req: &LlmRequest, timeout: Duration) -> Result<LlmReply, LocutusError> {
        let system = join(req.prompt.prefix());
        let user = join(req.prompt.rest());
        // Info: (20261219 - Luphia) 離線模型比較慢：至少給它 120 秒
        let text = self
            .generate(
                &system,
                &user,
                req.max_tokens,
                req.schema.is_some(),
                timeout.max(Duration::from_secs(120)),
            )
            .map_err(LocutusError::Rejected)?;
        Ok(LlmReply {
            reasoning: String::new(),
            text,
            reported: Usage {
                tokens_in: self.last.prompt_tokens as u64,
                tokens_cached: 0,
                tokens_out: self.last.generated as u64,
            },
        })
    }
}

/// Info: (20261219 - Luphia) embedding 模型。
pub struct LlamaEmbedder {
    model: LlamaModel,
    pub dim: usize,
}

impl LlamaEmbedder {
    pub fn load(path: &Path) -> Result<LlamaEmbedder, String> {
        let model = LlamaModel::load_from_file(backend()?, path, &model_params(None))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let dim = model.n_embd() as usize;
        Ok(LlamaEmbedder { model, dim })
    }

    /// Info: (20261219 - Luphia) 每段文字一個 L2 正規化的向量。
    pub fn embed(&self, texts: &[&str]) -> Result<Vec<Vec<f32>>, String> {
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(512))
            .with_n_batch(512)
            .with_n_ubatch(512)
            .with_embeddings(true)
            .with_n_threads(threads())
            .with_n_threads_batch(threads());
        let mut ctx = self
            .model
            .new_context(backend()?, params)
            .map_err(|e| e.to_string())?;
        let vocab = self.model.vocab();
        let mut out = Vec::with_capacity(texts.len());
        for t in texts {
            let mut tokens = vocab.tokenize(t.as_bytes(), true, false);
            tokens.truncate(512);
            let mut batch = LlamaBatch::new(512, 1);
            batch
                .add_sequence(&tokens, 0, false)
                .map_err(|e| e.to_string())?;
            ctx.clear_kv_cache();
            ctx.decode(&mut batch).map_err(|e| e.to_string())?;
            let v = ctx.embeddings_seq_ith(0).map_err(|e| e.to_string())?;
            let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-12);
            out.push(v.iter().map(|x| x / norm).collect());
        }
        Ok(out)
    }
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Prompt;
    use borg_types::sha256;

    fn gguf(var: &str) -> Option<std::path::PathBuf> {
        match std::env::var(var) {
            Ok(p) if Path::new(&p).exists() => Some(p.into()),
            _ => {
                eprintln!("skipping: set {var} to a GGUF file");
                None
            }
        }
    }

    /// Info: (20261219 - Luphia) `BORG_TEST_GGUF=… cargo test -p borg-llm --features offline-llama -- --ignored`
    #[test]
    #[ignore]
    fn offline_model_produces_valid_actions() {
        let Some(p) = gguf("BORG_TEST_GGUF") else {
            return;
        };
        let mut l = LlamaLocutus::load("offline", &p, 4096).unwrap();
        let req = LlmRequest {
            model: "offline".into(),
            prompt: Prompt::new(
                vec![Section::public(
                    "format",
                    "每一步只輸出一個 JSON 物件，例如 {\"action\":\"run\",\"argv\":[\"ls\"]} 或 {\"action\":\"done\",\"summary\":\"…\"}",
                )],
                vec![Section::private("task", "列出工作目錄的檔案")],
            )
            .unwrap(),
            max_tokens: 96,
            schema: Some(serde_json::json!({})),
            idem_key: sha256(b"x"),
            images: vec![],
        };
        let r = l.complete(&req, Duration::from_secs(300)).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&r.text).unwrap_or_else(|e| panic!("{e}: {}", r.text));
        assert!(v["action"].is_string(), "{}", r.text);
        eprintln!(
            "reply {} | load {} ms, prompt {} tok in {} ms, {} tok in {} ms = {:.1} tok/s",
            r.text,
            l.last.load_ms,
            l.last.prompt_tokens,
            l.last.prompt_ms,
            l.last.generated,
            l.last.gen_ms,
            l.last.tokens_per_s()
        );
    }

    #[test]
    #[ignore]
    fn embeddings_rank_related_text_higher() {
        let Some(p) = gguf("BORG_TEST_EMBED_GGUF") else {
            return;
        };
        let e = LlamaEmbedder::load(&p).unwrap();
        let v = e
            .embed(&[
                "how to deploy with rsync",
                "rsync deployment steps",
                "banana bread recipe",
            ])
            .unwrap();
        assert_eq!(v[0].len(), e.dim);
        assert!(cosine(&v[0], &v[1]) > cosine(&v[0], &v[2]));
    }
}

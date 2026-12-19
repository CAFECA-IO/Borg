//! Info: (20261219 - Luphia)
//! Embedding（語意檢索）：OpenAI 相容的 `/v1/embeddings`（Ollama、llama.cpp 伺服器…）。PLAN §1 的 embedding
//! 留在身上：drone 的記憶與知識不必送出去；M0 選定模型後由 `borg-host` 或內嵌的模型提供同一個介面。

use crate::Page;

/// Info: (20261219 - Luphia) 一個 embedding 模型。
pub trait Embedder: Send {
    fn model(&self) -> &str;
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String>;
}

/// Info: (20261219 - Luphia) 頁面送去 embedding 的文字：標題、適用情境、問題，再加內文開頭。
pub fn page_text(p: &Page) -> String {
    let body: String = p.body.chars().take(1500).collect();
    format!(
        "{}\n{}\n{}\n{}",
        p.title,
        p.use_when,
        p.questions.join("\n"),
        body
    )
}

pub fn to_blob(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn from_blob(b: &[u8]) -> Vec<f32> {
    b.chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    let (mut d, mut na, mut nb) = (0f32, 0f32, 0f32);
    for (x, y) in a.iter().zip(b) {
        d += x * y;
        na += x * x;
        nb += y * y;
    }
    if na == 0.0 || nb == 0.0 {
        0.0
    } else {
        d / (na.sqrt() * nb.sqrt())
    }
}

/// Info: (20261219 - Luphia) OpenAI 相容的 embeddings 端點。
pub struct Http {
    url: String,
    model: String,
}

impl Http {
    /// Info: (20261219 - Luphia) `url` 例如 `http://127.0.0.1:11434/v1`。
    pub fn new(url: &str, model: &str) -> Http {
        Http {
            url: url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
        }
    }
}

impl Embedder for Http {
    fn model(&self) -> &str {
        &self.model
    }
    fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
        let body = serde_json::json!({"model": self.model, "input": texts});
        let mut r = ureq::post(&format!("{}/embeddings", self.url))
            .header("Content-Type", "application/json")
            .send(body.to_string().as_bytes())
            .map_err(|e| format!("embeddings: {e}"))?;
        let v: serde_json::Value =
            serde_json::from_str(&r.body_mut().read_to_string().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let data = v["data"]
            .as_array()
            .ok_or_else(|| format!("embeddings: {v}"))?;
        Ok(data
            .iter()
            .map(|d| {
                d["embedding"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_f64())
                            .map(|x| x as f32)
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Info: (20261219 - Luphia) 不需要網路的假模型：用字元二元組的雜湊當向量（只用來測試流程）。
    pub struct Fake;
    impl Embedder for Fake {
        fn model(&self) -> &str {
            "fake"
        }
        fn embed(&self, texts: &[String]) -> Result<Vec<Vec<f32>>, String> {
            Ok(texts
                .iter()
                .map(|t| {
                    let mut v = vec![0f32; 64];
                    let cs: Vec<char> = t.chars().collect();
                    for w in cs.windows(2) {
                        let h =
                            (w[0] as u32).wrapping_mul(31).wrapping_add(w[1] as u32) as usize % 64;
                        v[h] += 1.0;
                    }
                    v
                })
                .collect())
        }
    }

    #[test]
    fn hybrid_search_keeps_vectors_in_step_with_the_files() {
        let d = std::env::temp_dir().join(format!("borg-embed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("knowledge")).unwrap();
        std::fs::write(
            d.join("knowledge/a.md"),
            "# 資料庫備份\n每天備份 PostgreSQL。\n",
        )
        .unwrap();
        std::fs::write(d.join("knowledge/b.md"), "# 排程\n以 crontab 定時執行。\n").unwrap();
        let mut ix = crate::Index::in_memory(&d)
            .unwrap()
            .with_embedder(Box::new(Fake));
        ix.sync().unwrap();
        assert_eq!(
            ix.search_hybrid("資料庫備份", 2).unwrap()[0].path,
            "knowledge/a.md"
        );
        std::fs::remove_file(d.join("knowledge/a.md")).unwrap();
        ix.sync().unwrap();
        assert!(ix
            .search_hybrid("資料庫備份", 2)
            .unwrap()
            .iter()
            .all(|h| h.path != "knowledge/a.md"));
        assert_eq!(cosine(&[1.0, 0.0], &[1.0, 0.0]), 1.0);
        assert_eq!(from_blob(&to_blob(&[1.5, -2.0])), vec![1.5, -2.0]);
    }
}

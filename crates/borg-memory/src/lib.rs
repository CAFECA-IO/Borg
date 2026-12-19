//! Info: (20261219 - Luphia)
//! memory/ 與 knowledge/ 的檢索（PLAN §4.3，M3 第一部分）。
//!
//! - **檔案是唯一的真相**：每一頁是 Markdown，開頭可以有 frontmatter（`---` 之間的 `key: value`）：
//!   `title`、`use_when`、`questions`（以 `|` 分隔）、`triggers`（以 `|` 分隔的正規表示式，例如錯誤碼）、`tags`。
//! - **索引可以丟掉重建**：SQLite（FTS5，trigram 分詞，中文可以部分比對）放在 `state/`；`sync` 依內容雜湊
//!   只更新改過的頁，`rebuild` 從頭建；兩者結果相同（M3 驗收「刪除索引後由檔案重建一致」）。
//! - **檢索**：全文 bm25；`title`、`use_when`、`questions` 的權重高於內文。embedding 的語意檢索在 M0 選定模型後加入，
//!   與全文分數合併（混合檢索）。
//! - **觸發**：觀察到的文字（指令輸出、錯誤訊息）符合某頁的 `triggers` 時，那一頁應該出現在提示裡。

pub mod embed;
pub mod truth;
pub mod tw;

use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

/// Info: (20261219 - Luphia) 一頁的 frontmatter 與內文。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Page {
    /// Info: (20261219 - Luphia) 相對於基因組根目錄的路徑，例如 `knowledge/deploy.md`。
    pub path: String,
    pub title: String,
    pub use_when: String,
    pub questions: Vec<String>,
    pub triggers: Vec<String>,
    pub tags: Vec<String>,
    pub body: String,
    /// Info: (20261219 - Luphia) 真值維護（PLAN §9.7.2）：`verified`、`unverified`、`disputed`、`stale`、`retracted`；沒寫是空字串。
    pub status: String,
    /// Info: (20261219 - Luphia) 到期要重新驗證的時間（秒；frontmatter 寫 `YYYY-MM-DD` 或秒數；`valid_until` 同義）。
    pub reverify_after: Option<u64>,
    /// Info: (20261219 - Luphia) 這一頁根據哪些頁整理出來（以 `|` 或 `,` 分隔的路徑）。
    pub derived_from: Vec<String>,
}

/// Info: (20261219 - Luphia) 解析一頁：frontmatter（可省略）與內文。沒有 title 時用第一個 `#` 標題，再沒有就用檔名。
pub fn parse(path: &str, text: &str) -> Page {
    let mut p = Page {
        path: path.to_owned(),
        ..Page::default()
    };
    let mut body = text;
    // Info: (20261219 - Luphia) 工具的 TOOL.md（PLAN §4.3：工具與記憶、知識共用一個檢索索引）：name、purpose
    let (mut tool_name, mut purpose) = (String::new(), String::new());
    if let Some(rest) = text.strip_prefix("---\n") {
        if let Some(end) = rest.find("\n---") {
            for line in rest[..end].lines() {
                let Some((k, v)) = line.split_once(':') else {
                    continue;
                };
                let v = v.trim().trim_matches('"').to_owned();
                let list = || {
                    v.split('|')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect()
                };
                match k.trim() {
                    "title" => p.title = v.clone(),
                    "name" => tool_name = v.clone(),
                    "purpose" => purpose = v.clone(),
                    "use_when" => p.use_when = v.clone(),
                    "questions" => p.questions = list(),
                    "triggers" => p.triggers = list(),
                    "status" => p.status = v.clone(),
                    "reverify_after" | "valid_until" => p.reverify_after = truth::parse_time(&v),
                    "derived_from" => {
                        p.derived_from = v
                            .split([',', '|'])
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect()
                    }
                    "tags" => {
                        p.tags = v
                            .split([',', '|'])
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty())
                            .collect()
                    }
                    _ => {}
                }
            }
            body = rest[end + 4..].trim_start_matches(['-', '\n']);
        }
    }
    if path.ends_with("/TOOL.md") && !tool_name.is_empty() {
        if p.title.is_empty() {
            p.title = format!("工具 {tool_name}（tool {tool_name}）");
        }
        if p.use_when.is_empty() {
            p.use_when = purpose;
        }
    }
    if p.title.is_empty() {
        p.title = body
            .lines()
            .find_map(|l| l.strip_prefix("# "))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                Path::new(path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
    }
    p.body = body.to_owned();
    p
}

/// Info: (20261219 - Luphia) 一筆檢索結果。
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub title: String,
    pub snippet: String,
    pub score: f64,
}

/// Info: (20261219 - Luphia) 檔案的索引。
pub struct Index {
    db: Connection,
    root: PathBuf,
    embedder: Option<Box<dyn embed::Embedder>>,
}

const DIRS: [&str; 2] = ["memory", "knowledge"];

fn files(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    // Info: (20261219 - Luphia) 已安裝的工具：只收 `tool/<名稱>/TOOL.md`（`.versions`、`.disabled` 等以點開頭的不收）
    if let Ok(rd) = std::fs::read_dir(root.join("tool")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let p = e.path().join("TOOL.md");
            if !n.starts_with('.') && p.is_file() {
                out.push((format!("tool/{n}/TOOL.md"), p));
            }
        }
    }
    let mut stack: Vec<PathBuf> = DIRS.iter().map(|d| root.join(d)).collect();
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                if let Ok(rel) = p.strip_prefix(root) {
                    out.push((rel.to_string_lossy().replace('\\', "/"), p));
                }
            }
        }
    }
    out.sort();
    out
}

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

impl Index {
    /// Info: (20261219 - Luphia) 開啟（或建立）`db` 的索引，對應基因組根目錄 `root`（含 `memory/`、`knowledge/`）。
    pub fn open(db: &Path, root: &Path) -> Result<Index, String> {
        if let Some(p) = db.parent() {
            std::fs::create_dir_all(p).map_err(e)?;
        }
        let c = Connection::open(db).map_err(e)?;
        c.execute_batch(
            "CREATE TABLE IF NOT EXISTS pages(path TEXT PRIMARY KEY, hash TEXT NOT NULL, title TEXT, use_when TEXT, questions TEXT, triggers TEXT, tags TEXT);
             CREATE TABLE IF NOT EXISTS vecs(path TEXT NOT NULL, model TEXT NOT NULL, hash TEXT NOT NULL, v BLOB NOT NULL, PRIMARY KEY(path, model));
             CREATE VIRTUAL TABLE IF NOT EXISTS fts USING fts5(path UNINDEXED, title, use_when, questions, body, tokenize='trigram');",
        )
        .map_err(e)?;
        Ok(Index {
            db: c,
            root: root.to_owned(),
            embedder: None,
        })
    }

    /// Info: (20261219 - Luphia) 只在記憶體裡的索引（測試與一次性的查詢）。
    pub fn in_memory(root: &Path) -> Result<Index, String> {
        Index::open(Path::new(":memory:"), root)
    }

    /// Info: (20261219 - Luphia) 使用 embedding 模型（語意檢索）；`sync` 會替沒有向量或內容改過的頁補上向量。
    pub fn with_embedder(mut self, e: Box<dyn embed::Embedder>) -> Index {
        self.embedder = Some(e);
        self
    }

    /// Info: (20261219 - Luphia) 替缺向量的頁補上向量（每批最多 16 頁）。
    fn sync_vectors(&mut self) -> Result<(), String> {
        let Some(em) = &self.embedder else {
            return Ok(());
        };
        let model = em.model().to_owned();
        let todo: Vec<(String, String)> = {
            let mut st = self
                .db
                .prepare("SELECT p.path, p.hash FROM pages p LEFT JOIN vecs v ON v.path = p.path AND v.model = ?1 WHERE v.hash IS NULL OR v.hash != p.hash")
                .map_err(e)?;
            let rows = st
                .query_map(params![model], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        for chunk in todo.chunks(16) {
            let texts: Vec<String> = chunk
                .iter()
                .map(|(p, _)| {
                    self.page(p)
                        .map(|pg| embed::page_text(&pg))
                        .unwrap_or_default()
                })
                .collect();
            let vs = em.embed(&texts)?;
            for ((path, hash), v) in chunk.iter().zip(vs) {
                self.db
                    .execute(
                        "INSERT OR REPLACE INTO vecs(path, model, hash, v) VALUES (?1, ?2, ?3, ?4)",
                        params![path, model, hash, embed::to_blob(&v)],
                    )
                    .map_err(e)?;
            }
        }
        self.db
            .execute(
                "DELETE FROM vecs WHERE path NOT IN (SELECT path FROM pages)",
                [],
            )
            .map_err(e)?;
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// 混合檢索：全文（bm25）與語意（embedding 的餘弦相似度）兩份排名以 RRF（k = 60）合併。沒有 embedding 時
    /// 等於全文檢索。
    pub fn search_hybrid(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
        let text = self.search(query, limit * 3)?;
        let Some(em) = &self.embedder else {
            return Ok(self.annotate(text, limit));
        };
        let q = em
            .embed(&[query.to_owned()])?
            .pop()
            .ok_or("no query vector")?;
        let mut st = self
            .db
            .prepare("SELECT v.path, p.title, v.v FROM vecs v JOIN pages p ON p.path = v.path WHERE v.model = ?1")
            .map_err(e)?;
        let rows = st
            .query_map(params![em.model()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Vec<u8>>(2)?,
                ))
            })
            .map_err(e)?;
        let mut sem: Vec<(String, String, f32)> = Vec::new();
        for row in rows {
            let (p, t, b) = row.map_err(e)?;
            sem.push((p, t, embed::cosine(&q, &embed::from_blob(&b))));
        }
        sem.sort_by(|a, b| b.2.total_cmp(&a.2));
        let mut fused: std::collections::HashMap<String, (f64, String, String)> =
            std::collections::HashMap::new();
        for (i, h) in text.iter().enumerate() {
            let x =
                fused
                    .entry(h.path.clone())
                    .or_insert((0.0, h.title.clone(), h.snippet.clone()));
            x.0 += 1.0 / (60.0 + i as f64 + 1.0);
        }
        for (i, (p, t, _)) in sem.iter().take(limit * 3).enumerate() {
            let x = fused
                .entry(p.clone())
                .or_insert((0.0, t.clone(), String::new()));
            x.0 += 1.0 / (60.0 + i as f64 + 1.0);
        }
        let mut out: Vec<Hit> = fused
            .into_iter()
            .map(|(path, (score, title, snippet))| Hit {
                path,
                title,
                snippet,
                score,
            })
            .collect();
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.path.cmp(&b.path)));
        Ok(self.annotate(out, limit))
    }

    /// Info: (20261219 - Luphia) 真值維護（PLAN §9.7.2）：已撤回的頁不出現；過期、有爭議的排到後面並在摘要前註明。
    fn annotate(&self, hits: Vec<Hit>, limit: usize) -> Vec<Hit> {
        let (mut good, mut weak) = (Vec::new(), Vec::new());
        for mut h in hits {
            let status = self.page(&h.path).map(|p| p.status).unwrap_or_default();
            match status.as_str() {
                "retracted" => continue,
                "stale" => {
                    h.snippet = format!("（可能過期，待重新驗證）{}", h.snippet);
                    weak.push(h);
                }
                "disputed" => {
                    h.snippet = format!("（有爭議，待確認）{}", h.snippet);
                    weak.push(h);
                }
                _ => good.push(h),
            }
        }
        good.extend(weak);
        good.truncate(limit);
        good
    }

    /// Info: (20261219 - Luphia) 依檔案更新索引：新增、改過（內容雜湊不同）、刪除的頁。回傳更新了幾頁。
    pub fn sync(&mut self) -> Result<usize, String> {
        let present = files(&self.root);
        let tx = self.db.transaction().map_err(e)?;
        let mut changed = 0;
        let known: Vec<(String, String)> = {
            let mut st = tx.prepare("SELECT path, hash FROM pages").map_err(e)?;
            let rows = st
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(e)?;
            rows.collect::<Result<_, _>>().map_err(e)?
        };
        for (path, _) in &known {
            if !present.iter().any(|(p, _)| p == path) {
                tx.execute("DELETE FROM pages WHERE path = ?1", params![path])
                    .map_err(e)?;
                tx.execute("DELETE FROM fts WHERE path = ?1", params![path])
                    .map_err(e)?;
                changed += 1;
            }
        }
        for (path, full) in &present {
            let Ok(text) = std::fs::read_to_string(full) else {
                continue;
            };
            let hash = borg_types::sha256(text.as_bytes()).to_hex();
            if known.iter().any(|(p, h)| p == path && *h == hash) {
                continue;
            }
            let pg = parse(path, &text);
            tx.execute("DELETE FROM fts WHERE path = ?1", params![path])
                .map_err(e)?;
            tx.execute(
                "INSERT OR REPLACE INTO pages(path, hash, title, use_when, questions, triggers, tags) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![path, hash, pg.title, pg.use_when, pg.questions.join("|"), pg.triggers.join("|"), pg.tags.join(",")],
            )
            .map_err(e)?;
            tx.execute(
                "INSERT INTO fts(path, title, use_when, questions, body) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![path, pg.title, pg.use_when, pg.questions.join("\n"), pg.body],
            )
            .map_err(e)?;
            changed += 1;
        }
        tx.commit().map_err(e)?;
        self.sync_vectors()?;
        Ok(changed)
    }

    /// Info: (20261219 - Luphia) 清空後從檔案重建。
    pub fn rebuild(&mut self) -> Result<usize, String> {
        self.db
            .execute_batch("DELETE FROM pages; DELETE FROM fts;")
            .map_err(e)?;
        self.sync()
    }

    /// Info: (20261219 - Luphia)
    /// 全文檢索：查詢拆成詞（空白分隔；中文可以直接打一段），每個詞至少 3 個字元才用 trigram 比對，較短的
    /// 詞以 LIKE 補上。依 bm25（標題、use_when、questions 加權）排序。
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|t| t.replace('"', ""))
            .filter(|t| !t.is_empty())
            .collect();
        if terms.is_empty() {
            return Ok(Vec::new());
        }
        let long: Vec<&String> = terms.iter().filter(|t| t.chars().count() >= 3).collect();
        let mut hits = Vec::new();
        if !long.is_empty() {
            // Info: (20261219 - Luphia) 中文沒有空白分詞：長的詞拆成相鄰三字（trigram）再以 OR 合併，由 bm25 依命中多寡排序
            let mut parts: Vec<String> = Vec::new();
            for t in &long {
                let cs: Vec<char> = t.chars().collect();
                let cjk = cs
                    .iter()
                    .filter(|c| ('\u{3400}'..='\u{9fff}').contains(*c))
                    .count();
                if cjk * 2 >= cs.len() && cs.len() > 3 {
                    parts.extend(cs.windows(3).map(|w| w.iter().collect::<String>()));
                } else {
                    parts.push(t.to_string());
                }
            }
            parts.sort();
            parts.dedup();
            let q = parts
                .iter()
                .map(|t| format!("\"{t}\""))
                .collect::<Vec<_>>()
                .join(" OR ");
            let mut st = self
                .db
                .prepare(
                    "SELECT path, title, snippet(fts, 4, '', '', '…', 16), bm25(fts, 0.0, 8.0, 5.0, 5.0, 1.0)
                     FROM fts WHERE fts MATCH ?1 ORDER BY bm25(fts, 0.0, 8.0, 5.0, 5.0, 1.0) LIMIT ?2",
                )
                .map_err(e)?;
            let rows = st
                .query_map(params![q, limit as i64], |r| {
                    Ok(Hit {
                        path: r.get(0)?,
                        title: r.get(1)?,
                        snippet: r.get(2)?,
                        score: -r.get::<_, f64>(3)?,
                    })
                })
                .map_err(e)?;
            for h in rows {
                hits.push(h.map_err(e)?);
            }
        }
        // Info: (20261219 - Luphia) 一、兩個字的詞（例如「部署」）trigram 比不到：以 LIKE 找，排在後面。
        for t in terms.iter().filter(|t| t.chars().count() < 3) {
            let mut st = self
                .db
                .prepare("SELECT path, title, substr(body, 1, 80) FROM fts WHERE title LIKE ?1 OR use_when LIKE ?1 OR questions LIKE ?1 OR body LIKE ?1 LIMIT ?2")
                .map_err(e)?;
            let pat = format!("%{t}%");
            let rows = st
                .query_map(params![pat, limit as i64], |r| {
                    Ok(Hit {
                        path: r.get(0)?,
                        title: r.get(1)?,
                        snippet: r.get(2)?,
                        score: 0.0,
                    })
                })
                .map_err(e)?;
            for h in rows {
                let h = h.map_err(e)?;
                if !hits.iter().any(|x: &Hit| x.path == h.path) {
                    hits.push(h);
                }
            }
        }
        hits.truncate(limit);
        Ok(hits)
    }

    /// Info: (20261219 - Luphia) 觀察到的文字觸發了哪些頁（`triggers` 是正規表示式；寫錯的略過）。
    pub fn triggered(&self, text: &str) -> Result<Vec<Hit>, String> {
        let mut st = self
            .db
            .prepare("SELECT path, title, triggers FROM pages WHERE triggers != ''")
            .map_err(e)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
            .map_err(e)?;
        let mut out = Vec::new();
        for row in rows {
            let (path, title, trig) = row.map_err(e)?;
            for t in trig.split('|') {
                if let Ok(re) = regex::Regex::new(t) {
                    if let Some(m) = re.find(text) {
                        out.push(Hit {
                            path: path.clone(),
                            title: title.clone(),
                            snippet: m.as_str().to_owned(),
                            score: 1.0,
                        });
                        break;
                    }
                }
            }
        }
        Ok(out)
    }

    /// Info: (20261219 - Luphia) 讀一頁（從檔案）。
    pub fn page(&self, path: &str) -> Option<Page> {
        let text = std::fs::read_to_string(self.root.join(path)).ok()?;
        Some(parse(path, &text))
    }

    /// Info: (20261219 - Luphia)
    /// 和這段任務文字相關的頁：全文檢索的前幾筆中，標題、`use_when` 或 `questions` 與任務共用至少一段三字
    /// （或整個不到三字的標題）的頁。給 Kernel 在任務開始時附上可能用得到的知識（PLAN §4.3 的觸發提示）。
    pub fn relevant(&self, task: &str, limit: usize) -> Result<Vec<Page>, String> {
        let shares = |field: &str| {
            let cs: Vec<char> = field.chars().filter(|c| !c.is_whitespace()).collect();
            if cs.len() < 3 {
                return !cs.is_empty() && task.contains(&cs.iter().collect::<String>());
            }
            cs.windows(3).any(|w| {
                let t: String = w.iter().collect();
                w.iter().all(|c| ('\u{3400}'..='\u{9fff}').contains(c)) && task.contains(&t)
            })
        };
        let mut out = Vec::new();
        for h in self.search(task, limit * 3)? {
            let Some(p) = self.page(&h.path) else {
                continue;
            };
            if p.status == "retracted" {
                continue;
            }
            if shares(&p.title) || shares(&p.use_when) || p.questions.iter().any(|q| shares(q)) {
                out.push(p);
            }
            if out.len() >= limit {
                break;
            }
        }
        Ok(out)
    }

    /// Info: (20261219 - Luphia) 已索引的頁（路徑、雜湊），比對兩個索引是否一致用。
    pub fn pages(&self) -> Result<Vec<(String, String)>, String> {
        let mut st = self
            .db
            .prepare("SELECT path, hash FROM pages ORDER BY path")
            .map_err(e)?;
        let rows = st
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn genome(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("borg-memory-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("memory/notes")).unwrap();
        std::fs::create_dir_all(d.join("knowledge/ops")).unwrap();
        std::fs::write(
            d.join("knowledge/ops/deploy.md"),
            "---\ntitle: 部署到 staging\nuse_when: 要把網站部署到測試環境時\nquestions: 怎麼部署？|staging 在哪裡？\ntriggers: ECONNREFUSED|E-DEPLOY-\\d+\ntags: ops, deploy\n---\n# 部署\n用 rsync 把 dist/ 同步到 staging 主機，之後重啟 pm2。\n",
        )
        .unwrap();
        std::fs::write(
            d.join("knowledge/ops/backup.md"),
            "# 備份\n每天凌晨用 restic 備份資料庫到 S3。\n",
        )
        .unwrap();
        std::fs::write(
            d.join("memory/notes/2026-11-05.md"),
            "# 筆記\n發票的統一編號第七碼為 7 時有特例。\n",
        )
        .unwrap();
        d
    }

    #[test]
    fn installed_tools_are_searchable() {
        let root = std::env::temp_dir().join(format!("borg-mem-tool-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (n, purpose) in [("vat", "計算含稅金額（營業稅 5%）"), (".versions", "舊版")]
        {
            let d = root.join("tool").join(n);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("TOOL.md"), format!("---\nname: {n}\npurpose: {purpose}\nversion: 1.0.0\n---\n用法：`tool vat 1000`\n")).unwrap();
        }
        let mut ix = Index::open(&root.join("m.db"), &root).unwrap();
        ix.sync().unwrap();
        let hits = ix.search("含稅金額", 5).unwrap();
        assert_eq!(
            hits.first().map(|h| h.path.as_str()),
            Some("tool/vat/TOOL.md")
        );
        assert!(hits[0].title.contains("tool vat"));
        assert_eq!(ix.pages().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn frontmatter_is_parsed() {
        let p = parse(
            "knowledge/x.md",
            "---\ntitle: T\nquestions: a|b\ntriggers: E\\d+\n---\n# H\nbody\n",
        );
        assert_eq!(p.title, "T");
        assert_eq!(p.questions, vec!["a", "b"]);
        assert_eq!(p.triggers, vec!["E\\d+"]);
        assert_eq!(p.body.trim(), "# H\nbody");
        assert_eq!(parse("memory/n.md", "# 標題\nx").title, "標題");
    }

    #[test]
    fn search_finds_chinese_and_ranks_titles_first() {
        let d = genome("search");
        let mut ix = Index::in_memory(&d).unwrap();
        assert_eq!(ix.sync().unwrap(), 3);
        let hits = ix.search("部署到 staging", 5).unwrap();
        assert_eq!(hits[0].path, "knowledge/ops/deploy.md", "{hits:?}");
        let hits = ix.search("統一編號", 5).unwrap();
        assert_eq!(hits[0].path, "memory/notes/2026-11-05.md");
        // Info: (20261219 - Luphia) 兩個字的詞也找得到
        assert!(ix
            .search("備份", 5)
            .unwrap()
            .iter()
            .any(|h| h.path == "knowledge/ops/backup.md"));
        assert!(ix.search("不存在的東西", 5).unwrap().is_empty());
    }

    #[test]
    fn triggers_bring_up_the_right_page() {
        let d = genome("trig");
        let mut ix = Index::in_memory(&d).unwrap();
        ix.sync().unwrap();
        let t = ix
            .triggered("rsync: connect to host staging: ECONNREFUSED")
            .unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(t[0].path, "knowledge/ops/deploy.md");
        assert_eq!(
            ix.triggered("error E-DEPLOY-42 at step 3").unwrap()[0].snippet,
            "E-DEPLOY-42"
        );
        assert!(ix.triggered("all good").unwrap().is_empty());
    }

    #[test]
    fn a_deleted_index_rebuilds_the_same_from_the_files() {
        let d = genome("rebuild");
        let db = d.join("state/memory.db");
        let mut a = Index::open(&db, &d).unwrap();
        a.sync().unwrap();
        // Info: (20261219 - Luphia) 改一頁、刪一頁、加一頁，增量更新
        std::fs::write(
            d.join("knowledge/ops/backup.md"),
            "# 備份\n改用 borg backup。\n",
        )
        .unwrap();
        std::fs::remove_file(d.join("memory/notes/2026-11-05.md")).unwrap();
        std::fs::write(d.join("memory/MEMORY.md"), "# 記憶\n主人偏好繁體中文。\n").unwrap();
        assert_eq!(a.sync().unwrap(), 3);
        assert_eq!(a.sync().unwrap(), 0, "nothing changed");
        let incremental = (
            a.pages().unwrap(),
            a.search("borg backup", 5).unwrap(),
            a.search("繁體中文", 5).unwrap(),
        );
        drop(a);
        std::fs::remove_file(&db).unwrap();
        let mut b = Index::open(&db, &d).unwrap();
        b.rebuild().unwrap();
        let rebuilt = (
            b.pages().unwrap(),
            b.search("borg backup", 5).unwrap(),
            b.search("繁體中文", 5).unwrap(),
        );
        assert_eq!(incremental, rebuilt);
        assert!(
            b.search("統一編號", 5).unwrap().is_empty(),
            "the deleted page is gone"
        );
    }
}

#[cfg(test)]
mod recall_eval {
    use super::*;

    /// Info: (20261219 - Luphia) 檢索評估集（`eval/recall`）：前 5 筆召回率。全文檢索的基線記在這裡，embedding 混合檢索之後以同一份資料比較。
    #[test]
    fn recall_eval_baseline() {
        let root = std::env::var("BORG_RECALL_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../eval/recall")
            });
        let mut ix = Index::in_memory(&root).unwrap();
        // Info: (20261219 - Luphia) BORG_EMBED_URL=http://host:11434/v1#bge-m3：以混合檢索評估（沒有設定時只評估全文檢索）
        if let Ok(u) = std::env::var("BORG_EMBED_URL") {
            let (url, model) = u.split_once('#').expect("URL#MODEL");
            ix = ix.with_embedder(Box::new(embed::Http::new(url, model)));
        }
        ix.sync().unwrap();
        let hybrid = ix.embedder.is_some();
        let qs = std::fs::read_to_string(root.join("queries.tsv")).unwrap();
        let (mut hit, mut n, mut missed) = (0, 0, Vec::new());
        for l in qs.lines() {
            let (q, want) = l.split_once('\t').unwrap();
            n += 1;
            let hits = if hybrid {
                ix.search_hybrid(q, 5).unwrap()
            } else {
                ix.search(q, 5).unwrap()
            };
            if hits.iter().any(|h| h.path == want) {
                hit += 1;
            } else {
                missed.push(q);
            }
        }
        let recall = hit as f64 / n as f64;
        eprintln!(
            "recall@5 ({}) = {hit}/{n} = {recall:.2}; missed: {missed:?}",
            if hybrid { "hybrid" } else { "full text" }
        );
        assert!(
            recall >= BASELINE,
            "recall@5 {recall:.2} fell below the baseline {BASELINE}; missed {missed:?}"
        );
    }

    /// Info: (20261219 - Luphia)
    /// 2026-11-06 全文檢索（trigram FTS5，中文查詢拆成三字）的基線：30 題中 25 題。沒共用字詞的 6 題中漏 5 題，
    /// 這是 embedding 混合檢索要補的部分。
    const BASELINE: f64 = 25.0 / 30.0;
}

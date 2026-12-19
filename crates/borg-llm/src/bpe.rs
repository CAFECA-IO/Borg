//! Info: (20261219 - Luphia)
//! 模型自己的 tokenizer：byte-level BPE（GPT-2 系列，Qwen3.5 的 `qwen35` 前切分）。
//!
//! Kernel 用它重算 token 數（LOCUTUS §3），數的是伺服器實際送進模型的提示詞：對話模板（ChatML）、
//! 思考模式加在 system 開頭的說明、`response_format` 加在 system 結尾的格式要求與 JSON Schema。
//! 只數數量、不產生 id，所以只需要合併規則（`merges.txt`）與前切分的正規式（`tokenizer.json`）。
//!
//! 對照的實作是 Strata 的 `tools/strata_tokenizer.py`（`tests/fixtures/tokenizer-qwen35.json`
//! 是它算出的數字）。演算法的兩個要點照抄：合併一律先做排名最低的一對（同排名取最左邊），
//! 長的片段用堆積做同樣的順序；訊息內容裡的特殊 token 文字（`<think>`、`<|im_end|>`）當一般文字數。

use crate::pool::Tokenizer;
use serde::Deserialize;
use std::collections::{BinaryHeap, HashMap};
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

/// Info: (20261219 - Luphia) 記住的前切分片段數（drone 每一步都重送整段前綴，大部分片段重複）。
const PIECE_CACHE_MAX: usize = 200_000;
/// Info: (20261219 - Luphia) 超過這麼多符號的片段改用堆積（一大段中文或壓縮過的程式碼可能是單一片段）。
const HEAP_MIN: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum BpeError {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("{0}: {1}")]
    Format(String, String),
}

#[derive(Deserialize)]
struct Config {
    model: String,
    pre_pattern: String,
}

/// Info: (20261219 - Luphia) 伺服器怎麼把一個請求變成提示詞（`chat.json`）。
#[derive(Clone, Debug, Deserialize)]
pub struct ChatFormat {
    /// Info: (20261219 - Luphia) 目前只有 `chatml`。
    pub template: String,
    /// Info: (20261219 - Luphia) 思考模式加在 system 內容之前（有內容時以空行隔開）；空字串表示沒有。
    #[serde(default)]
    pub system_preamble: String,
    /// Info: (20261219 - Luphia) 有 JSON Schema 時，伺服器在 system 內容後加空行、這段文字，再加 Schema 的緊湊 JSON。
    #[serde(default)]
    pub schema_directive: String,
    /// Info: (20261219 - Luphia) `<|im_start|>assistant\n` 之後的生成提示（例如 `<think>\n`）。
    #[serde(default)]
    pub generation: String,
    /// Info: (20261219 - Luphia) 模板自己寫出、算一個 token 的特殊文字。
    pub specials: Vec<String>,
}

enum Seg {
    Special,
    Plain(String),
}

/// Info: (20261219 - Luphia) 從檔案載入的 BPE tokenizer。
pub struct BpeTokenizer {
    byte_sym: [u32; 256],
    /// Info: (20261219 - Luphia) (左, 右) → (排名, 合併後的符號)
    merges: HashMap<(u32, u32), (u32, u32)>,
    pre: fancy_regex::Regex,
    chat: ChatFormat,
    cache: Mutex<HashMap<String, u32>>,
}

/// Info: (20261219 - Luphia) GPT-2 的位元組 → 可列印字元對照：33..=126、161..=172、174..=255 對應自己，其他 68 個依序移到 256 之後。
fn bytes_to_unicode() -> [char; 256] {
    let mut out = ['\0'; 256];
    let mut n = 0u32;
    for b in 0..256u32 {
        let keep =
            (0x21..0x7F).contains(&b) || (0xA1..0xAD).contains(&b) || (0xAE..0x100).contains(&b);
        let c = if keep {
            b
        } else {
            n += 1;
            255 + n
        };
        out[b as usize] = char::from_u32(c).unwrap_or('\0');
    }
    out
}

fn read_text(path: &Path) -> Result<String, BpeError> {
    let name = path.display().to_string();
    let gz = path.with_extension(match path.extension().and_then(|e| e.to_str()) {
        Some(e) => format!("{e}.gz"),
        None => "gz".into(),
    });
    if path.exists() || !gz.exists() {
        return std::fs::read_to_string(path).map_err(|e| BpeError::Io(name, e));
    }
    let gname = gz.display().to_string();
    let f = std::fs::File::open(&gz).map_err(|e| BpeError::Io(gname.clone(), e))?;
    let mut s = String::new();
    flate2::read::GzDecoder::new(f)
        .read_to_string(&mut s)
        .map_err(|e| BpeError::Io(gname, e))?;
    Ok(s)
}

/// Info: (20261219 - Luphia) Jinja 的 `trim`（Python 的 `str.strip()`）：比 Rust 的空白多了 U+001C–U+001F。
fn py_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

impl BpeTokenizer {
    /// Info: (20261219 - Luphia) 載入 `dir` 裡的 `tokenizer.json`、`merges.txt`（或 `merges.txt.gz`）、`chat.json`。
    pub fn load(dir: &Path) -> Result<BpeTokenizer, BpeError> {
        let cfg_path = dir.join("tokenizer.json");
        let cfg: Config = serde_json::from_str(&read_text(&cfg_path)?)
            .map_err(|e| BpeError::Format(cfg_path.display().to_string(), e.to_string()))?;
        let fmt =
            |what: &str, why: String| BpeError::Format(dir.join(what).display().to_string(), why);
        if cfg.model != "gpt2" {
            return Err(fmt(
                "tokenizer.json",
                format!("model {:?} is not byte-level BPE (gpt2)", cfg.model),
            ));
        }
        let pre = fancy_regex::Regex::new(&cfg.pre_pattern)
            .map_err(|e| fmt("tokenizer.json", e.to_string()))?;
        let chat: ChatFormat = serde_json::from_str(&read_text(&dir.join("chat.json"))?)
            .map_err(|e| fmt("chat.json", e.to_string()))?;
        if chat.template != "chatml" {
            return Err(fmt(
                "chat.json",
                format!("unknown template {:?}", chat.template),
            ));
        }
        let text = read_text(&dir.join("merges.txt"))?;

        let b2u = bytes_to_unicode();
        let mut ids: HashMap<String, u32> = HashMap::with_capacity(300_000);
        let mut byte_sym = [0u32; 256];
        for (b, c) in b2u.iter().enumerate() {
            byte_sym[b] = b as u32;
            ids.insert(c.to_string(), b as u32);
        }
        // Info: (20261219 - Luphia) 合併規則不一定依形成的順序排：一條規則可以用到後面的規則才合出的符號（詞彙表本來就有它），
        // Info: (20261219 - Luphia) 所以先登記所有符號，再建規則。
        let mut pairs = Vec::with_capacity(250_000);
        for (rank, line) in text.split('\n').enumerate() {
            let (l, r) = line
                .split_once(' ')
                .filter(|(l, r)| !l.is_empty() && !r.is_empty() && !r.contains(' '))
                .ok_or_else(|| {
                    fmt(
                        "merges.txt",
                        format!("merge {rank} is not a pair: {line:?}"),
                    )
                })?;
            for t in [l.to_owned(), r.to_owned(), format!("{l}{r}")] {
                let next = ids.len() as u32;
                ids.entry(t).or_insert(next);
            }
            pairs.push((l, r));
        }
        let mut merges = HashMap::with_capacity(pairs.len());
        for (rank, (l, r)) in pairs.into_iter().enumerate() {
            let (a, b, m) = (ids[l], ids[r], ids[&format!("{l}{r}")]);
            // Info: (20261219 - Luphia) 同一對出現兩次時以後面的排名為準（與對照實作的 dict 相同）
            merges.insert((a, b), (rank as u32, m));
        }
        Ok(BpeTokenizer {
            byte_sym,
            merges,
            pre,
            chat,
            cache: Mutex::new(HashMap::new()),
        })
    }

    pub fn chat_format(&self) -> &ChatFormat {
        &self.chat
    }

    /// Info: (20261219 - Luphia) 一個片段合併完的符號數。
    fn bpe(&self, piece: &str) -> u32 {
        let syms: Vec<u32> = piece.bytes().map(|b| self.byte_sym[b as usize]).collect();
        if syms.len() > HEAP_MIN {
            return self.bpe_heap(syms);
        }
        let mut parts = syms;
        while parts.len() > 1 {
            let mut best: Option<(usize, u32, u32)> = None;
            for i in 0..parts.len() - 1 {
                if let Some(&(r, m)) = self.merges.get(&(parts[i], parts[i + 1])) {
                    if best.is_none_or(|(_, br, _)| r < br) {
                        best = Some((i, r, m));
                    }
                }
            }
            let Some((i, _, m)) = best else { break };
            parts[i] = m;
            parts.remove(i + 1);
        }
        parts.len() as u32
    }

    /// Info: (20261219 - Luphia) 同樣的合併順序：相鄰的每一對依（排名, 位置）放進堆積，取出時兩邊已經變了就略過。
    fn bpe_heap(&self, mut parts: Vec<u32>) -> u32 {
        let n = parts.len();
        let mut alive = vec![true; n];
        let mut nxt: Vec<isize> = (1..=n as isize).collect();
        nxt[n - 1] = -1;
        let mut prv: Vec<isize> = (-1..n as isize - 1).collect();
        let mut heap = BinaryHeap::new();
        let push = |heap: &mut BinaryHeap<std::cmp::Reverse<(u32, usize, u32, u32)>>,
                    i: usize,
                    l: u32,
                    r: u32| {
            if let Some(&(rank, _)) = self.merges.get(&(l, r)) {
                heap.push(std::cmp::Reverse((rank, i, l, r)));
            }
        };
        for i in 0..n - 1 {
            push(&mut heap, i, parts[i], parts[i + 1]);
        }
        let mut count = n as u32;
        while let Some(std::cmp::Reverse((_, i, l, r))) = heap.pop() {
            let j = nxt[i];
            if !alive[i] || parts[i] != l || j < 0 || parts[j as usize] != r {
                continue;
            }
            let j = j as usize;
            let (_, m) = self.merges[&(l, r)];
            parts[i] = m;
            alive[j] = false;
            count -= 1;
            let k = nxt[j];
            nxt[i] = k;
            if k >= 0 {
                prv[k as usize] = i as isize;
                push(&mut heap, i, parts[i], parts[k as usize]);
            }
            let p = prv[i];
            if p >= 0 {
                push(&mut heap, p as usize, parts[p as usize], parts[i]);
            }
        }
        count
    }

    /// Info: (20261219 - Luphia) 一般文字（不認特殊 token）的 token 數。
    pub fn count_plain(&self, text: &str) -> u64 {
        let mut total = 0u64;
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        for m in self.pre.find_iter(text) {
            // Info: (20261219 - Luphia) 回溯過深時 fancy-regex 回報錯誤：剩下的部分以每個位元組一個 token 計（只會多算）
            let Ok(m) = m else {
                return total + text.len() as u64;
            };
            let piece = m.as_str();
            let n = match cache.get(piece) {
                Some(&n) => n,
                None => {
                    let n = self.bpe(piece);
                    if cache.len() < PIECE_CACHE_MAX {
                        cache.insert(piece.to_owned(), n);
                    }
                    n
                }
            };
            total += n as u64;
        }
        total
    }

    /// Info: (20261219 - Luphia) 模板寫出的文字：其中的特殊文字算一個 token。
    fn template_text(&self, out: &mut Vec<Seg>, text: &str) {
        let mut rest = text;
        while !rest.is_empty() {
            let hit = self
                .chat
                .specials
                .iter()
                .filter_map(|s| rest.find(s.as_str()).map(|at| (at, s.len())))
                .min_by_key(|&(at, len)| (at, std::cmp::Reverse(len)));
            match hit {
                Some((at, len)) => {
                    plain(out, &rest[..at]);
                    out.push(Seg::Special);
                    rest = &rest[at + len..];
                }
                None => {
                    plain(out, rest);
                    rest = "";
                }
            }
        }
    }

    /// Info: (20261219 - Luphia) 伺服器端的提示詞，切成特殊 token 與一般文字；第二個值是 system 那一輪結束的位置（前綴到這裡為止）。
    fn render(
        &self,
        system: &str,
        user: &str,
        schema: Option<&serde_json::Value>,
    ) -> (Vec<Seg>, usize) {
        let c = &self.chat;
        let mut sys = system.to_owned();
        if let Some(s) = schema {
            sys = format!("{sys}\n\n{}{}", c.schema_directive, s);
        }
        let sys = py_trim(&sys);
        let body = match (sys.is_empty(), c.system_preamble.is_empty()) {
            (false, false) => Some(format!("{}\n\n{sys}", c.system_preamble)),
            (false, true) => Some(sys.to_owned()),
            (true, false) => Some(c.system_preamble.clone()),
            (true, true) => None,
        };
        let mut out = Vec::new();
        let mut prefix_end = 0;
        if let Some(body) = body {
            self.template_text(&mut out, "<|im_start|>system\n");
            plain(&mut out, &body);
            self.template_text(&mut out, "<|im_end|>");
            prefix_end = out.len();
            self.template_text(&mut out, "\n");
        }
        self.template_text(&mut out, "<|im_start|>user\n");
        plain(&mut out, py_trim(user));
        self.template_text(&mut out, "<|im_end|>\n<|im_start|>assistant\n");
        self.template_text(&mut out, &c.generation);
        (out, prefix_end)
    }

    fn count_segs(&self, segs: &[Seg]) -> u64 {
        segs.iter()
            .map(|s| match s {
                Seg::Special => 1,
                Seg::Plain(t) => self.count_plain(t),
            })
            .sum()
    }
}

/// Info: (20261219 - Luphia) 接在前一段一般文字之後（前切分要看到整段，不能在模板與內容的交界切開）。
fn plain(out: &mut Vec<Seg>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(Seg::Plain(t)) = out.last_mut() {
        t.push_str(text);
    } else {
        out.push(Seg::Plain(text.to_owned()));
    }
}

impl Tokenizer for BpeTokenizer {
    fn count(&self, text: &str) -> u64 {
        self.count_plain(text)
    }

    fn count_chat(
        &self,
        system: &str,
        user: &str,
        schema: Option<&serde_json::Value>,
    ) -> (u64, u64) {
        let (segs, at) = self.render(system, user, schema);
        let prefix = self.count_segs(&segs[..at]);
        (prefix, prefix + self.count_segs(&segs[at..]))
    }
}

//! Info: (20261219 - Luphia)
//! 離線後備模型的基準測試（PLAN §1：參考設備 ≥ 15 tokens/s、載入 ≤ 5 秒）。
//!
//! ```text
//! cargo run --release -p borg-llm --features offline-llama --example offline_bench -- model.gguf [tokens] [--cpu]
//! ```
//!
//! `--cpu` 不使用 GPU（macOS 上 llama.cpp 預設把模型放到 Metal；這個選項模擬沒有 GPU 的設備）。

use borg_llm::llama::LlamaLocutus;
use std::time::Duration;

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let cpu = args.iter().any(|a| a == "--cpu");
    args.retain(|a| a != "--cpu");
    let Some(path) = args.first() else {
        eprintln!("usage: offline_bench <model.gguf> [tokens] [--cpu]");
        std::process::exit(2);
    };
    let n: u32 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(128);
    let gpu_layers = if cpu { Some(0) } else { None };
    let mut l = LlamaLocutus::load_with("bench", std::path::Path::new(path), 4096, gpu_layers)
        .expect("load");
    let load = l.last.load_ms;
    let t = Duration::from_secs(600);
    // Info: (20261219 - Luphia) 自由生成（量速度）
    let _ = l
        .generate(
            "You are a helpful assistant.",
            "Write a long, detailed paragraph about the history of Taiwan's railways.",
            n,
            false,
            t,
        )
        .expect("generate");
    let free = l.last.clone();
    // Info: (20261219 - Luphia) 行動格式（文法約束）
    let action = l
        .generate(
            "每一步只輸出一個 JSON 物件，例如 {\"action\":\"run\",\"argv\":[\"ls\"]}",
            "建立 hello.txt，內容是 hi",
            96,
            true,
            t,
        )
        .expect("generate");
    let rss = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM"))
                .map(|l| l.to_owned())
        })
        .unwrap_or_default();
    println!("model        {path}");
    println!(
        "device       {}",
        if cpu {
            "CPU only"
        } else {
            "default (GPU if available)"
        }
    );
    println!("load         {load} ms");
    println!(
        "prompt       {} tokens in {} ms ({:.1} tok/s)",
        free.prompt_tokens,
        free.prompt_ms,
        free.prompt_tokens as f64 * 1000.0 / free.prompt_ms.max(1) as f64
    );
    println!(
        "generate     {} tokens in {} ms = {:.1} tok/s",
        free.generated,
        free.gen_ms,
        free.tokens_per_s()
    );
    println!("action       {action}");
    println!("peak memory  {rss}");
    println!(
        "threads      {}",
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    );
}

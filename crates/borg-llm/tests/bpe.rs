//! Info: (20261219 - Luphia) 模型 tokenizer 的數字與 Strata 的對照實作一致（`fixtures/tokenizer-qwen35.json`）。

use borg_llm::bpe::BpeTokenizer;
use borg_llm::pool::Tokenizer;
use std::path::Path;

fn load() -> BpeTokenizer {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/tokenizer/qwen35");
    BpeTokenizer::load(&dir).expect("tokenizer")
}

fn fixture() -> serde_json::Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tokenizer-qwen35.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

#[test]
fn plain_text_counts_match_the_reference() {
    let tok = load();
    let f = fixture();
    let mut bad = Vec::new();
    for c in f["texts"].as_array().unwrap() {
        let text = c["text"].as_str().unwrap();
        let want = c["tokens"].as_u64().unwrap();
        let got = tok.count(text);
        if got != want {
            bad.push(format!(
                "{:?}: {got} != {want}",
                text.chars().take(40).collect::<String>()
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn chat_prompts_match_the_server() {
    let tok = load();
    let f = fixture();
    let schema = &f["schema"];
    for c in f["chats"].as_array().unwrap() {
        let s = c["schema"].as_bool().unwrap().then_some(schema);
        let got = tok.count_chat(
            c["system"].as_str().unwrap(),
            c["user"].as_str().unwrap(),
            s,
        );
        let want = (c["prefix"].as_u64().unwrap(), c["total"].as_u64().unwrap());
        assert_eq!(
            got,
            want,
            "user {:?}",
            c["user"]
                .as_str()
                .unwrap()
                .chars()
                .take(40)
                .collect::<String>()
        );
    }
}

#[test]
fn a_long_run_is_counted_quickly() {
    let tok = load();
    let t = std::time::Instant::now();
    let n = tok.count(&"臺灣".repeat(5000));
    assert!(n > 0);
    assert!(t.elapsed().as_secs() < 5, "{:?}", t.elapsed());
}

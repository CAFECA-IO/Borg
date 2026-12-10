# 模型的 tokenizer

drone 以這裡的檔案重算付給 Locutus 的 token 數（`borg_llm::bpe`，`docs/decisions/2026-12-10-model-tokenizer.md`）。
`ModelRegistry` 上線後改從鏈上取得。

- `qwen35/`：Qwen3.8-Flash-Next（drone-lm）的 tokenizer，由 Strata 0.1.54 從 GGUF 匯出（`tools/strata_tokenizer.py extract`）。
  - `merges.txt.gz`：247,587 條合併規則；`tokenizer.json`：前切分正規式（`qwen35`）。
  - `chat.json`：伺服器（Strata）怎麼把請求變成提示詞：ChatML、思考模式的說明、`response_format` 的格式要求。
  - 授權隨模型（見 PROGRESS §4 的法務項目）。

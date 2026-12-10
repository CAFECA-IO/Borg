# drone 以模型自己的 tokenizer 重算 token 數（2026-12-10）

> 依據：LOCUTUS §3（Kernel 自己重算、依自己的數字簽憑證）；PROGRESS §4 的「drone 估的輸入約少一半」。

## 問題

drone 以 `ApproxTokenizer`（ASCII 約 4 字元一個 token、其他字元一個）數訊息文字，L1 依 Strata 回報的 `prompt_tokens` 記帳。
以 Strata 的對照實作（`tools/strata_tokenizer.py`）比對真實的 drone 請求：近似值對文字本身其實差不多（1,615 對 1,577），
少算的是伺服器加進提示詞、drone 沒數的部分：

| 伺服器加的 | 約多少 token |
|---|---|
| `response_format` 的 JSON Schema：`structured.py` 在 system 結尾加格式要求與 Schema（drone 的動作 Schema 6 KB） | 1,470 |
| 思考模式（沒有指定 `reasoning_effort` 時是 xhigh）在 system 開頭加的說明 | 40 |
| ChatML 的特殊 token 與角色行 | 約 12 |

所以一個帶 Schema 的請求，drone 數 1,533、實際 2,920。

## 決定

- `borg_llm::bpe::BpeTokenizer`：Rust 的 byte-level BPE，只數數量不產生 id，所以只需要合併規則與前切分正規式。
  - 前切分照 `tokenizer.json` 的 `pre_pattern`（llama.cpp 的 `LLAMA_VOCAB_PRE_TYPE_QWEN35`，含 `\p{M}`），以 `fancy-regex` 執行（`\s+(?!\S)` 要前瞻）。
  - 合併先做排名最低的一對、同排名取最左邊；超過 64 個符號的片段用堆積（與對照實作同順序）。合併規則不一定依形成的順序排，所以先登記所有符號再建規則。
  - 片段的結果有快取（每一步都重送整段前綴）。
- `Tokenizer::count_chat(system, user, schema)` 數伺服器的提示詞：`chat.json` 寫明模板（`chatml`）、system 開頭的說明、Schema 前的格式要求、生成提示（`<think>\n`）與模板的特殊文字。
  訊息內容依 Jinja 的 `trim` 去頭尾空白，裡面看起來像特殊 token 的文字（`<think>`、`<|im_end|>`）當一般文字（Strata #537 的規則）。
  回傳 system 那一輪為止的數字（快取前綴）與全部。`ApproxTokenizer` 用預設實作（只數兩段文字）。
- 檔案在 repo 的 `assets/tokenizer/qwen35/`：`merges.txt.gz`（1.3 MB，Strata 從 Qwen3.8-Flash-Next 的 GGUF 匯出）、`tokenizer.json`、`chat.json`。
  `ModelRegistry` 上線前隨 drone 映像發布（`/opt/borg/tokenizer`，`BORG_TOKENIZER`）；droned 的設定 `tokenizer = "<目錄>"`，環境變數優先。
  載入失敗時印出原因、退回近似值、照常啟動。
- 對照資料 `crates/borg-llm/tests/fixtures/tokenizer-qwen35.json`：33 段文字（中英文、程式碼、表情符號、組合字元、控制字元、各種空白、5,000 字的長片段）
  與 6 個請求（其中 4 個是真實的 drone 請求，3 個帶 Schema），數字由 .147 上的 Strata 模板＋`prepare_format`＋對照 tokenizer 算出；Rust 的結果完全一致。

## 沒有做的

- 圖片仍以固定的 `IMAGE_TOKENS` 計（視覺 Locutus 目前不在測試網上）。
- 輸出仍數 `推理 + "\n" + 答案` 的文字，不含 `<think>`／`</think>` 本身（差 2 個 token）。
- 模板是 Strata 的行為（Schema 以提示詞附加）；改用以文法限制輸出的伺服器時，換一份 `chat.json`（`schema_directive` 留空）。

## 之後

- Caloud 的 drone 換上 c058 後，L1 的 `payment_tolerance_pct` 可從 50 降回 20。

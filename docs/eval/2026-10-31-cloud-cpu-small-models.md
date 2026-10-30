# 評估基線：雲端 2 vCPU、內嵌 llama.cpp 的小模型

> 2026-10-31，`borg-eval` 第一次以真實模型執行。環境：雲端 x86_64、2 vCPU、只用 CPU；`--features offline-llama`；
> 任務：`hello-file`、`scaffold`、`zh-summary`（`--only`）。目的是確認工具組在真實模型上可以端對端運作，並取得小模型的基線。

## 報告

| 受測對象 | 通過 | 成功率 | 平均步數 | 格式錯誤率 | 繁中純度 | 回覆中位數 (ms) | 輸入 token | 輸出 token |
|---|---|---|---|---|---|---|---|---|
| qwen0.5b | 0/3 | 0% | 5.0 | 6.7% | 100.0% | 22260 | 21886 | 841 |
| llama1b | 0/3 | 0% | 4.7 | 0.0% | 100.0% | 29580 | 21309 | 294 |

## 逐題

| 任務 | qwen0.5b | llama1b |
|---|---|---|
| hello-file | ❌ 6 步 | ❌ 6 步 |
| scaffold | ❌ 8 步 | ❌ 0 步 |
| zh-summary | ❌ 1 步，格式錯 1 | ❌ 8 步 |

任務 3 題。成功 = Kernel 回報 success 且檢查指令通過。格式錯誤率 = 無法解析為行動格式的回覆 ÷ 回覆數。繁中純度 = 1 − 簡體專用字 ÷ 中文字數。

## 觀察

- 兩個 2B 以下的模型連最簡單的「建立 hello.txt」都沒完成：Qwen2.5-0.5B 先 `touch hello.txt`，之後反覆執行不存在的
  `text` 指令直到步數用完；Llama-3.2-1B 也在 6 步內沒寫出內容。文法約束讓格式錯誤率很低（0–7%），問題在規劃能力，不在格式。
- 三個「waiting: no Locutus available for Offline」是 Locutus 池預設的單次逾時 10 秒：在這台機器上回覆的中位數是 22–30 秒
  （長提示的預填很慢）。`borg-eval` 之後對 GGUF 模型預設放寬到 300 秒（`--timeout` 可調）。
- 結論：內嵌的小模型只適合當「Locutus 全部斷線時維持運作」的後備，不能當主要的思考來源；這與 PLAN 的設計一致
  （離線模型只做延續，需要裁決的動作延後）。M0 的模型選定應在 Mac（Metal）或 GPU 上，以 7B 以上的 Locutus
  （例如 Ollama 的 `qwen2.5:7b`，M1 已在 Mac 上完成任務）跑完整的 10 題，並 `--repeat 3`。

## 重現

```sh
cargo build --release -p borg-eval --features offline-llama      # macOS：--features metal
./target/release/borg-eval --tasks eval/tasks --only hello-file,scaffold,zh-summary \
  --gguf qwen0.5b=/path/qwen2.5-0.5b-instruct-q4_k_m.gguf \
  --gguf llama1b=/path/Llama-3.2-1B-Instruct-Q4_K_M.gguf --out eval-out
# 與 Locutus 端點比較：--locutus qwen7b=http://127.0.0.1:11434/v1#qwen2.5:7b
```

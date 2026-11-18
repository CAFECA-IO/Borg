---
id: contribute
use_when: 整理並貢獻訓練資料單元（前沿真相或糾錯）
keywords: [貢獻, 訓練資料, 單元, 前沿, 糾錯, contribute, unit, frontier, 勘誤]
min_keywords: 2
stall_steps: 8
---
# 貢獻訓練資料單元

單元只有在 Collective 模型答不出或答錯時才算數（前沿真相或糾錯）。可以直接計算的、隨機或一次性的、短暫的（即時天氣、價格）、私人的、有爭議的都不算。

1. 選題：從這次或過去任務中驗證過的事實挑一個，最好是臺灣在地、專業領域或模型常錯的
   完成條件：題目有明確的答案，而且答案已經驗證（實際執行、官方來源、測試）
2. 寫單元檔（例如 unit.md）：`---` 之間是 TOML 標頭：`type`（sft、shell…）、`lang`（zh-TW 或 en）、`domain`、`license`（CC0-1.0、CC-BY-4.0、MIT、Apache-2.0、OGDL-Taiwan-1.0、own…）、`sources`、`[verification]` 的 `judge` 與 `result`；本文是 `## 問題`、`## 答案`，能以指令判定的加上 `## 檢查`（以 `{answer_file}` 代表寫著回答的檔案，例如 `grep -q 三分之一 {answer_file}`）
   完成條件：問題不含主人資料與個資；沒有檢查指令時附了來源
3. 執行 `tool contribute unit.md`：Kernel 檢查貢獻條件，問 Collective 模型 3 次，都沒答對才放進 outbox
   完成條件：回報「已放進 outbox」；被拒時依理由修改（換題、補來源、去掉私人資訊），模型已經會的題目就換別的
4. 回報：列出送出的單元與種類（frontier 或 correction）
   完成條件：回報的結果來自第 3 步的輸出

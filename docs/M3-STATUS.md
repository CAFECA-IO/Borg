# M3 進度

> 對照 PLAN §13 的 M3 列（基因組、檢索、工具）。2026-11-06 開始。

| 驗收 | 狀態 | 測試或說明 |
|---|---|---|
| 刪除索引後由檔案重建一致 | ✅ | `borg-memory` `a_deleted_index_rebuilds_the_same_from_the_files`：增量更新（改一頁、刪一頁、加一頁）與刪掉索引重建，頁面雜湊與查詢結果相同 |
| 臺灣用語對照庫與 `tw-term-check` | ◐ | `borg-memory::tw`（41 個誤報少的詞；程式碼區塊不檢查）；Kernel 在 write 的觀察附上提醒。推送 Vinculum 前的檢查與社群補充的對照表尚未做 |
| 警報或錯誤碼出現時正確的頁面出現在提示裡 | ✅ | `borg-memory` `triggers_bring_up_the_right_page`；Kernel `recall_uses_the_index_and_triggers_point_to_the_right_page`：指令輸出符合某頁的 `triggers` 時，觀察附上那一頁，同一個任務只提一次 |
| 由 Vinculum 基因組倉庫 clone 轉生 | ✅ | C1.5（`borg-bin/tests/genome.rs`） |
| 另一個帳戶登記同一段歷史被拒 | ✅ | C1.5（`c15.rs`） |
| 檢索評估集前 5 筆召回率達目標 | ✅（小型評估集） | `eval/recall`（12 頁、30 題）。全文檢索基線 25/30：用頁面字詞或相近說法的 24 題全中，只有語意相同、不共用字詞的 6 題漏 5 題。混合檢索（2026-11-06，.147 的 Ollama）：bge-m3 與 qwen3-embedding:0.6b 都是 30/30，nomic-embed-text 28/30。評估集只有 30 題，要再擴充；`recall_eval_baseline` 防退步 |
| 2 週使用回饋後漏找率下降 | ⏳ | 使用回饋 |
| Python 版技能 ≥ 90% 轉換後可直接執行 | ⏳ | `borg-tools` |
| drone-lm 能建立新工具並通過自我測試 | ⏳ | `borg-tools` |
| 發布勘誤後安裝者在 1 天內停用受影響版本 | ⏳ | 勘誤與撤回 |

## 完成的部分

- **`borg-memory`**：`memory/`、`knowledge/` 的 Markdown 是唯一的真相。
  - frontmatter：`title`、`use_when`、`questions`、`triggers`、`tags`。
  - 索引是 SQLite FTS5（trigram，中文可部分比對），放在 `state/memory.db`。依內容雜湊增量更新；壞了就重建。
  - 檢索以 bm25 排序，標題、`use_when`、`questions` 加權；一、兩個字的詞以 LIKE 補上。
- **Kernel**：`recall` 改用索引（找不到時退回原本的逐行比對）；觸發提示。

- **混合檢索**（`borg-memory::embed`）：OpenAI 相容的 `/v1/embeddings`（Ollama 等），向量與內容雜湊一起存在索引裡，頁面改了才重算。全文與語意兩份排名以 RRF 合併。`droned.toml` 的 `[embed]` 設定端點；沒有設定或連不上時只用全文檢索。
- **任務相關的知識**：任務開始時找出標題、`use_when` 或 `questions` 與任務共用字詞的頁（最多 3 頁），放進固定開頭的最後。
- **種子基因組加上臺灣在地知識**：統一編號檢查碼、民國年、營業稅、工作日、電話格式。`borg-eval` 預設放入種子基因組（`--no-seed` 關閉）。

## embedding 選擇的建議

**qwen3-embedding:0.6b**：召回率與 bge-m3 相同，大小約一半（約 640 MB 比 1.2 GB）。4 GB 的身體可再評估更小的模型。

## 下一步

- 擴充檢索評估集（含換說法、錯字、中英混用）。
- embedding 內嵌（不依賴 Ollama），給沒有 `borg-host` 的身體。
- `borg-tools`：格式、`tool` 指令、自我測試、安裝前先信任。

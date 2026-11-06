# M3 進度

> 對照 PLAN §13 的 M3 列（基因組、檢索、工具）。2026-11-06 開始。

| 驗收 | 狀態 | 測試或說明 |
|---|---|---|
| 刪除索引後由檔案重建一致 | ✅ | `borg-memory` `a_deleted_index_rebuilds_the_same_from_the_files`：增量更新（改一頁、刪一頁、加一頁）與刪掉索引重建，頁面雜湊與查詢結果相同 |
| 警報或錯誤碼出現時正確的頁面出現在提示裡 | ✅ | `borg-memory` `triggers_bring_up_the_right_page`；Kernel `recall_uses_the_index_and_triggers_point_to_the_right_page`：指令輸出符合某頁的 `triggers` 時，觀察附上那一頁，同一個任務只提一次 |
| 由 Vinculum 基因組倉庫 clone 轉生 | ✅ | C1.5（`borg-bin/tests/genome.rs`） |
| 另一個帳戶登記同一段歷史被拒 | ✅ | C1.5（`c15.rs`） |
| 檢索評估集前 5 筆召回率達目標 | ⏳ | 需要 embedding（M0 選定）與檢索評估集 |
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

## 下一步

- embedding 混合檢索：等 M0 選定 embedding。候選已有 bge-small 的 GGUF，可以先接上離線推論做實驗。
- 檢索評估集。
- 臺灣用語對照庫與 `tw-term-check`。
- `borg-tools`：格式、`tool` 指令、自我測試、安裝前先信任。

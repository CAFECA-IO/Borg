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
| Python 版技能 ≥ 90% 轉換後可直接執行 | ✅ 27/28（96%） | `tool import-skill`＋`scripts/tools/import-sinobee.sh`：SinoBee 的 28 個內建技能全部轉成工具，27 個通過自我測試（腳本語法、宣告的 Python 套件、入口以 `--help` 啟動不崩潰、技能原本的 Python 單元測試）。唯一未過的 frontend-design 缺 `playwright` 套件（環境問題，不是轉換問題）。2026-11-06 在主人的 Mac（Linux VM、Python 3.10） |
| drone-lm 能建立新工具並通過自我測試 | ✅ | Kernel 測試 `a_drone_saves_a_tool_only_after_its_self_test_passes`；真模型題目 `eval/tasks-long/long-make-tool.toml`（民國日期轉換工具，檢查以沒看過的輸入執行存入的工具）。2026-11-06 .147 Qwen3.8（經 L1）3 次都建立工具、自我測試通過並經 Kernel 存入，各 14 步；2 次完全正確，1 次的正規式要求年份至少 2 位數，`1/1/1`（民國 1 年）轉不出來。模型一開始常把 `tool save` 和其他指令串在一起，看到提示後改為單獨執行。已加入夜間題組（`current` → v20） |
| 發布勘誤後安裝者在 1 天內停用受影響版本 | ✅ | `borg-bin/tests/toolpkg.rs`（開發鏈）：drone A 發布工具，drone B 安裝（先自我測試）；A 撤回那個版本（鏈上 `retract`，只有擁有者或維護者能撤回、必須寫理由）之後，B 的檢查把它移到 `tool/.disabled/` 並寫明原因，之後也不能再安裝那個版本。`droned run` 每小時檢查一次 |

## 完成的部分

- **`borg-memory`**：`memory/`、`knowledge/` 的 Markdown 是唯一的真相。
  - frontmatter：`title`、`use_when`、`questions`、`triggers`、`tags`。
  - 索引是 SQLite FTS5（trigram，中文可部分比對），放在 `state/memory.db`。依內容雜湊增量更新；壞了就重建。
  - 檢索以 bm25 排序，標題、`use_when`、`questions` 加權；一、兩個字的詞以 LIKE 補上。
- **Kernel**：`recall` 改用索引（找不到時退回原本的逐行比對）；觸發提示。

- **混合檢索**（`borg-memory::embed`）：OpenAI 相容的 `/v1/embeddings`（Ollama 等），向量與內容雜湊一起存在索引裡，頁面改了才重算。全文與語意兩份排名以 RRF 合併。`droned.toml` 的 `[embed]` 設定端點；沒有設定或連不上時只用全文檢索。
- **任務相關的知識**：任務開始時找出標題、`use_when` 或 `questions` 與任務共用字詞的頁（最多 3 頁），放進固定開頭的最後。
- **種子基因組加上臺灣在地知識**：統一編號檢查碼、民國年、營業稅、工作日、電話格式。`borg-eval` 預設放入種子基因組（`--no-seed` 關閉）。

- **`borg-tools`**（PLAN §4.1）：
  - 工具是 `tool/<名稱>/`：`TOOL.md`（frontmatter：`name`、`purpose` ≤ 200 字、`version`、`params`、`network`、`trigger`）、`run`、`tests/*.sh`。
  - `tool` 指令：`list`、`help`、`new`（骨架）、`test`（每個測試在獨立暫存目錄執行，`TOOL_DIR` 指向工具；至少一個測試）、`save`（格式正確且測試全過才存，舊版移到 `.versions/`，版本號必須改）、`rollback`、`import-skill`、`<名稱> <參數>`。
  - Kernel：`KernelConfig.tool_bin` 設定時，執行環境的 PATH 加上 `tool`、設定 `BORG_GENOME`；固定開頭加上工具清單（`trigger: drive_or_owner` 的不列；沒有工具時說明如何建立）。
  - 基因組的 `tool/` 在沙箱內唯讀，`tool save`／`tool rollback` 由 Kernel 代為執行：先在沙箱內以 `tool test` 跑自我測試，通過才存入，修改前記錄快照。和其他指令串在一起時 `tool` 自己拒絕（`BORG_TOOL_KERNEL`），提示單獨執行。
  - `droned`、`borg-eval` 在自己的執行檔旁邊找 `tool`。`borg-eval` 的檢查指令可以用 `BORG_GENOME`。
- **SinoBee 技能轉換**（`borg_tools::migrate`）：整個技能目錄照搬，`run` 依參數交給入口腳本、技能裡的某個腳本，或印出說明；說明前面加上 `skill_run` → `tool` 的對照。

## embedding 選擇的建議

**qwen3-embedding:0.6b**：召回率與 bge-m3 相同，大小約一半（約 640 MB 比 1.2 GB）。4 GB 的身體可再評估更小的模型。

- **工具的網路限制**（2026-11-08）：執行指令中出現 `tool <名稱>` 時，這次執行只能連那些工具在 TOOL.md `network` 宣告的網域，不帶主人的憑證；沒有宣告就完全不能連網（`RunSpec.egress`，沙箱的出口代理執行；Kernel 測試 `a_tool_run_may_reach_only_the_domains_its_tool_md_declares`）。本機執行（沒有沙箱）無法限制。
- **工具的發布、安裝與勘誤**（`borg_bin::toolpkg`、`droned tool publish|install|retract|errata`）：
  - 發布：`tool/<名稱>` 推到 `borg://<drone>/tool-<名稱>`（公開套件倉庫，SHA-256 git，commit id 就是鏈上的 id）；發布前做臺灣用語檢查，有問題時不發布（`--force` 才發布）。
  - 安裝：取回 → 撤回的版本拒絕 → 格式檢查 → 在 drone 的執行世界（沙箱、不能連網）執行自我測試 → 存入基因組並記下來源（`.origin`）。
  - 勘誤：鏈上 `retract(repo, commit, 理由)`、`retracted(repo, commit)`（`borg-protocol` 的 Vinculum 模組）；安裝者每小時檢查。
- **工具納入檢索**：`tool/<名稱>/TOOL.md` 進 `borg-memory` 索引，標題是「工具 名稱（tool 名稱）」、`use_when` 是 purpose（`installed_tools_are_searchable`）。
- **推送前的臺灣用語檢查**：`droned genome push` 前列出提醒（私人倉庫，不擋）；工具發布前要求修正。

## 下一步

- 擴充檢索評估集（含換說法、錯字、中英混用）。
- embedding 內嵌（不依賴 Ollama），給沒有 `borg-host` 的身體。
- 工具安裝時以指令檢驗 `network` 宣告的網域；drone 在任務中自己安裝別人的工具（目前是 `droned tool install`，由主人或管理者執行）。
- 推送前的隱私掃描與危險知識檢查。

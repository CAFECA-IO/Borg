# 評估：產生的題目 100 題、裁決者、think 與停滯訊號的修正

> 2026-10-31（晚上），伺服器 `cafeca-aich-001`（RTX A6000）。題目由 `borg-eval gen --seed 1 --count 100` 產生：
> 10 類（欄位加總、去重、日誌統計、前幾名、日期區間、JSON 合併、多檔改名、設定修改、找標記、計行數），每類 10 題，
> 每題的資料與說法不同。固定 20 題見 [2026-10-31-server-20-tasks.md](2026-10-31-server-20-tasks.md)。

## 結果

| 受測對象 | 版本 | 產生的 100 題 | 固定 20 題 | 平均步數（100 題） | 失敗：步數用盡／錯誤完成 |
|---|---|---|---|---|---|
| **Qwen3.8-Flash-Next IQ3_S** | 79fcbeb 之前（無裁決者） | **98/100** | 20/20 | 3.8 | 0／0（2 題卡在等待裁決） |
| Qwen3.8，加 `--judge` 重跑那 2 題 | 79fcbeb | 2/2 | | 3.0 | |
| gemma4:12b 關思考＋Qwen3.8 裁決 | v4＝79fcbeb | 80/100 | 17/20 | 7.3 | 16／4 |
| 同上 | v6：think 不計入步數、Python 提示 | 85/100 | 17/20 | 8.3 | 8／7 |
| 同上 | **v7＝2e01d45**：加上以進展判斷停滯 | **90/100** | 16/20 | 8.1 | 5／5 |

逐類（產生的題目，每類 10 題）：

| 類別 | Qwen3.8 | v4 | v6 | v7 |
|---|---|---|---|---|
| rename-symbol（多檔改名） | 10 | **0** | 2 | **8** |
| grep-marker（找標記） | 9 | 8 | 5 | 5 |
| column-sum | 10 | 8 | 9 | 9 |
| dedupe | 10 | 8 | 10 | 10 |
| log-count | 9 | 8 | 10 | 9 |
| top-n | 10 | 9 | 10 | 9 |
| date-span | 10 | 9 | 10 | 10 |
| json-join | 10 | 10 | 9 | 10 |
| config-edit、count-lines | 10、10 | 10、10 | 10、10 | 10、10 |

（gemma4:12b 使用 `gemma4:12b-c16k`：同一個模型，context 16k。Ollama 預設 262k context 時與 Strata 共用 GPU 放不下，大部分跑在 CPU 上。）

## 找到並修正的 Borg 問題

`borg-eval` 現在每次都寫出 `failed.md`（失敗執行的最後請求、整段經過、最後回覆、檢查輸出），以下都是從中看出來的。

| 問題 | 證據 | 修正 |
|---|---|---|
| **think 用掉步數預算** | gemma 10 步中常有 4 步是 think；「欄位加總」在第 10 步還在規劃 | 被接受的 think 不計入步數（進度取代步數）；連續 think 2 次後第 3 次被拒絕並計入；總步數上限為預算的 2 倍。v4 → v6：80 → 85 |
| **`python3 -c` 接區塊** | `import csv; total = 0; with open(...) as f: ...` 連續兩次 SyntaxError | 行動格式提示：有 for／with／if／def 的 Python 先 write 成 .py 再執行 |
| **停滯訊號誤報** | M1 還沒有 playbook 子目標，`completed_subgoal` 一直是 false，**每個任務到第 8 步都被標為停滯**；改名任務做到第 3 個檔案時收到「請依失敗處理劇本決定」，gemma 接著連續 think 評估要不要放棄，步數用盡 | 在有子目標之前，以「成功、且結果第一次出現的行動」當作進展；think 不算。v6 → v7：85 → 90，多檔改名 2 → 8 |
| 需要裁決的動作沒有裁決者 | Qwen3.8 有 2 題卡在「judge unavailable」 | `--judge`（79fcbeb）；重跑 2/2 |

## 仍存在的失敗：錯誤完成

v7 剩下的 10 個失敗，5 個是「宣告完成但結果不對」，集中在找標記：

- 題目說「每行寫成『檔名:行號』…例如 `code/x.py:3`」，gemma 把「檔名」理解成不含目錄（`b.py:1`），以 `sed 's|code/||'` 主動去掉目錄。
- 完成前驗證有作用：被提醒後它確實 `cat marks.txt` 讀出結果，但接著仍回報「經檢查已正確」，或在摘要裡寫出與檔案不同的內容。

只檢查「有沒有讀出結果」不夠；模型會讀，但不會和要求逐項比對。要處理需要**獨立審查**（PLAN §6.1 驗證品質的最後一關）：
`done` 時由另一個 Locutus（評估中就是裁決者 Qwen3.8）對照原始要求與最後讀出的內容判斷是否完成。這是下一步。

## 蒸餾資料

| 檔案（伺服器 `/home/borgeval/eval/`） | 來源 | 步數 |
|---|---|---|
| `traces-qwen38-gen-s1.jsonl` | Qwen3.8，產生的 100 題中通過的 98 題 | 375 |
| `traces-qwen38.jsonl` | Qwen3.8，固定 20 題 | 75 |
| `traces7-gemma12n-gen.jsonl` | gemma4:12b v7，通過的 90 題 | 696 |

Qwen3.8 平均 3.8 步、幾乎不 think，是較好的示範；gemma 的通過軌跡可作為對照或負例篩選。要做 drone-lm 的微調還需要更多 seed（每個 seed 100 題約 30 分鐘）。

## 伺服器

- Strata 已恢復正常設定（`/srv/strata/start.sh`，expert cache auto）。
- 新增：`/srv/strata/start-shared.sh`（expert cache 8000 MB，可與 Ollama 的 12b 模型共用 GPU）、Ollama `gemma4:12b-c16k`。

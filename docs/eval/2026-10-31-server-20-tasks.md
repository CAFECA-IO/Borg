# 評估：20 題，Qwen3.8-Flash-Next 對 Gemma 4（伺服器，思考開／關）

> 2026-10-31，伺服器 `cafeca-aich-001`（RTX A6000，Linux）。原本 10 題被 Qwen3.8-Flash-Next 全數通過、分不出高下，
> 新增 10 題較難的題目（多檔改名、JSON 合併、日誌統計、修壞掉的程式、篩選排序、翻譯保留程式碼區塊、tar 排除檔案、日期計算…），
> 每題都有參考解答測試。各跑 1 次（同一題重複幾乎得到相同結果）。

## 結果

| 受測對象 | 引擎 | 通過 | 成功率 | 平均步數 | 格式錯誤率 | 回覆中位數 (ms) |
|---|---|---|---|---|---|---|
| **Qwen3.8-Flash-Next IQ3_S** | Strata | **20/20** | **100%** | **3.8** | 0.0% | 2856 |
| gemma4:12b，關閉思考 | Ollama | 17/20 | 85% | 5.5 | 0.0% | **955** |
| gemma4:e4b，關閉思考 | Ollama | 16/20 | 80% | 6.3 | 0.0% | 1318 |
| gemma4:e4b，思考（預設） | Ollama | 10/20 | 50% | 5.2 | 1.9% | 3014 |
| gemma4:12b，思考（預設） | Ollama | 8/20 | 40% | 6.3 | 2.4% | 4495 |

（關閉思考：`--reasoning NAME=none`，送出 `reasoning_effort: "none"`。）

| 任務 | Qwen3.8 | 12b 關思考 | e4b 關思考 | e4b 思考 | 12b 思考 |
|---|---|---|---|---|---|
| backup | ✅ | ✅ | ✅ | ❌ | ❌ |
| config-update | ✅ | ✅ | ✅ | ✅ | ❌ |
| count-lines | ✅ | ✅ | ✅ | ❌ | ❌ |
| csv-sum | ✅ | ✅ | ✅ | ✅ | ❌ |
| date-span | ✅ | ✅ | ✅ | ❌ | ✅ |
| dedupe | ✅ | ❌ | ✅ | ✅ | ❌ |
| fix-script | ✅ | ✅ | ✅ | ✅ | ✅ |
| fix-typo | ✅ | ✅ | ✅ | ❌ | ✅ |
| grep-todo | ✅ | ✅ | ✅ | ❌ | ❌ |
| hello-file | ✅ | ✅ | ✅ | ✅ | ✅ |
| json-active | ✅ | ✅ | ✅ | ✅ | ✅ |
| json-join | ✅ | ✅ | ❌ | ❌ | ❌ |
| largest-file | ✅ | ✅ | ✅ | ❌ | ✅ |
| log-errors | ✅ | ✅ | ❌ | ❌ | ❌ |
| rename-ext | ✅ | ✅ | ✅ | ✅ | ❌ |
| rename-function | ✅ | ❌ | ❌ | ❌ | ❌ |
| scaffold | ✅ | ❌ | ✅ | ✅ | ❌ |
| top-salaries | ✅ | ✅ | ❌ | ❌ | ❌ |
| zh-summary | ✅ | ✅ | ✅ | ✅ | ✅ |
| zh-translate | ✅ | ✅ | ✅ | ✅ | ✅ |

12b 關思考的 dedupe：shell 引號沒有成對（見下）；scaffold：宣告完成但結果不對。

逐題結果在 `eval-out/server/out2-*/report.md`（不進版本控制）。

## 判斷

1. **Gemma 4 在 Borg 裡應關閉思考。** 思考模式下，思考與答案共用 1024 個輸出 token，經常沒有答案（12b 的 12 個失敗中 6 個是這個原因），
   回覆也慢 2–5 倍；關閉後 12b 從 40% 到 85%、e4b 從 50% 到 80%。Borg 的行動格式本來就是一步一個動作，思考可以放在 `think` 動作裡。
2. **Qwen3.8-Flash-Next 是品質上限**：20/20、步數最少；它也是目前唯一做對「多檔改名」的模型。
3. **drone-lm 候選：gemma4:12b（關閉思考）**：85%、回覆不到 1 秒、約 8 GB；與上限的差距集中在多步驟的程式修改與「完成前檢查」。
   gemma4:e4b（關閉思考）80%，適合當離線後備或小設備。
4. **蒸餾資料**：`borg-eval --export-traces` 已從通過的執行匯出逐步的對話（系統提示、使用者、回覆）。這次 Qwen3.8 有 75 步、
   gemma4:12b 關思考 94 步。要成為訓練集，需要更多題目與變化（同一題換資料、換說法），並以 Qwen3.8 產生。

## 這次修正的 Borg 問題

| 問題 | 修正 |
|---|---|
| gemma4:12b 送出引號沒有成對的 shell（`python3 -c "…"` 後面多一個 `"`）。tree-sitter 解析失敗，依設計要送裁決；評估只有一個 Locutus，裁決延後，任務卡住 | 先以 `sh -n`（只解析不執行）確認：`sh` 也解析不了的指令一定會失敗，直接拒絕並把語法錯誤告訴模型；只有 tree-sitter 不認得、`sh` 能解析的才照原設計送裁決 |

仍待處理：評估時只有一個 Locutus，需要裁決的動作一律延後。`borg-eval` 之後應能指定另一個 Locutus 當裁決者（例如以 Qwen3.8 裁決 Gemma 的動作）。

## Locutus 節點

Strata 服務已重新啟動（評估 Gemma 時曾停止以讓出 GPU）。伺服器上新增 `/srv/strata/start.sh` 與 `/srv/strata/stop.sh`。

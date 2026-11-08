# 第 3 階段計畫

> 2026-11-05 主人確認。前一階段：`docs/PHASE-2-PLAN.md`。
> 對照 `docs/design/PLAN.md` §13（M0–M7）與 `docs/design/CHAIN.md` §C1.5。

## 第 2 階段結果

| 工作 | 狀態 |
|---|---|
| M2 指令引擎 | ✅ 驗收 13/13 都有自動化測試（`docs/M2-STATUS.md`） |
| M0 模型決定 | ✅ drone-lm 採用 Qwen3.8-Flash-Next，不做第二輪蒸餾（`docs/decisions/2026-11-01-drone-lm-qwen3.8.md`） |
| Locutus L1 | ✅ libp2p、回覆簽章、計量、冪等重送、交叉比對、白名單、按需載入（`docs/L1-STATUS.md`） |
| 評估進 CI | ◐ build、clippy、參考解答測試已在 CI；真模型夜間評估在本階段完成 |
| 計畫外 | `look` 兩個視覺節點（.146 gemma4:12b、.149 gemma4:31b，端對端 84/87）；Locutus 經平台連線供應 sinobee.ai（.147 Strata 上線） |

本體約完成 40%。

## 結果（2026-11-08）

| 工作 | 狀態 |
|---|---|
| 鏈 C1.5 Vinculum | ✅ 驗收 6 項都有自動化測試，含 4 個 HotStuff 驗證者的網路（回執自動交換、檢舉、信標分片自動送出）與託管份額自動釋出；罰沒質押在 C2（`docs/C15-STATUS.md`） |
| M4 playbook 與子目標 | ✅ 本階段範圍：playbook、子目標、進度評估、轉向壓縮、交接包、從最早的錯誤重跑；成本精簡後長任務每次約 58k 輸入 token（`docs/M4-STATUS.md`） |
| M3 基因組、檢索、工具 | ✅ 除「2 週使用回饋後漏找率下降」（需要實際使用）外都有驗收；工具的網路限制、發布、安裝與勘誤（`docs/M3-STATUS.md`） |
| M0 收尾 | ✅ embedding 選定 qwen3-embedding:0.6b；離線後備模型的 4／8 GB 實測仍需實機 |
| 順手收尾 | ✅ look PDF 150 dpi、夜間評估、`reward.think`；⏳ 視覺節點 .146、.149 登記到 devnet `LocutusRegistry`：需要一條長期運作、各節點連得到的開發鏈 |

## 本階段：C1.5 與 M4 並行，之後 M3

| 順序 | 工作 | 內容 | 驗收 |
|---|---|---|---|
| 1（主線） | **鏈 C1.5 Vinculum**（3 週） | 物件與倉庫登記、refs、中繼資料、兩段式提交、私人倉庫（HMAC 物件 ID、整包加密、只登記 refs 雜湊）、基因組第一個 commit 的檢查、`git-remote-borg`、收錄保證、隨機信標 | 人類以一般 git 工具 clone、commit、push；drone 建私人基因組倉庫並由另一台機器 clone 轉生；另一個帳戶登記同一段歷史被拒；搶先提交被拒；4 個驗證者的測試網上，簽了回執卻不收錄的出塊者被罰沒；任一驗證者離線時信標仍能產生 |
| 1（並行） | **M4 playbook 與子目標** | 先建 20 步以上的長任務題組；`mind/playbooks/` 比對與待辦複製（含「失敗處理」）、子目標進度、預算與進度行、進度評估、轉向壓縮、判斷無法完成與交接包、從檢查點重跑 | PLAN §13 M4 中不依賴鏈的項目：規則監控在多餘步數達門檻時觸發、進度評估只在觸發或完成子目標時呼叫；playbook 步驟沒有未說明的遺漏；必須放棄時產生完整交接包；轉向後的上下文不含先前推理 |
| 1（背景） | **M0 收尾** | embedding 檢索評估與選定（含 4 GB 最小候選）；離線後備模型在 4／8 GB 實測 | 決定文件；M3 檢索可以開工 |
| 2 | **M3 基因組、檢索、工具**（C1.5 完成後，5 週） | Vinculum 用戶端、`borg-genome`、`borg-memory`（FTS5＋embedding）、臺灣用語庫、`borg-tools`、Python 版遷移 | PLAN §13 M3 |

### 順手收尾（主人選定）

- `look`：PDF 頁面改用較高解析度轉圖（12b 照抄 80 dpi 小字時的誤報）。
- 真模型夜間評估：GPU 空閒時跑固定題組，與上一次比較，退步時通報。
- 視覺節點 .146、.149 登記到 devnet `LocutusRegistry`。
- `reward.think`：量測 A6000 吞吐量，換算每 token 價格，依實測修正參數。

### 不在本階段

鏈 C2 以後、M5–M7、設備 D1–D3、Hive。

## 仍需主人處理

- 法務：Qwen3.8 授權能否用於商業服務；第三方 Locutus 營運者的隱私、分潤與稽核。
- 8 GB 參考設備實測（M1 最後一項）需要實機。
- GPU 伺服器的長時間評估仍排在夜間。

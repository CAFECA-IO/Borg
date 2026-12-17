# 計畫：供應 AIHub 的 Locutus 節點映像

> 2026-12-17，第 3 版：改以 Strata 官方的 Docker 映像為基底、填入 Qwen4 Ultra 的檔案與 sha256（§9）；主人決定不沿用之前的 `borg-locutus-strata` 映像。第 1 期完成；第 2 期完成：映像 `l001` 已推送並公開，`mock` 在 Docker 裡走通（2026-12-17）；**Strata 的預設檔還沒在有 GPU 的機器上執行過**（`deploy/locutus/README.md`）。§6 的五點都已決定。
> 需求：`docs/reference/REF-aihub-locutus-requirements-2026-12-16.md`（AIHub 提出，R1–R9）。
> 相關：`docs/spec/locutus-platform-link.md`、`docs/design/LOCUTUS.md` §13.1、`docs/design/PLAN.md` §11.5、`docs/decisions/2026-12-16-platform-link-hub-check.md`。
> Strata 的資料來自它公開的說明（<https://raw.githubusercontent.com/Niko1221/Strata/master/docs/DETAILS.md>，2026-12-15 的版本）；標「待實測」的都還沒有在機器上驗證。

## 1. 結論

- **可行，協定不用改。** AIHub 實作集線器，節點是 `locutusd` 加 Strata，只有 `[platform]`、不接 BorgChain。
- 要做三件事：`locutusd` 補 6 處（§3）、做一個新的映像（§4）、在 `cafeca-aihub-001` 實測後回覆數字（§5 第 3 期）。
- 有一項要先由主人決定才能動工：容器內 keystore 密碼的來源（§6 第 1 點）。它是 PLAN §11.5 的例外。
- 與 2026-12-15 的決定不衝突：當時不在 Caloud 架 Locutus 是因為最大的卡只有 16 GB；這次是 AIHub 自己的 48 GB 節點，drone 仍經 AIHub 推論。

## 2. 逐項對照

| 需求 | 現況 | 要做的 |
|---|---|---|
| R1 映像 | 倉庫裡沒有 Locutus 的映像（`deploy/caloud` 只有 node、drone）；計畫提過的 `borg-locutus-strata` 不在倉庫 | 新增 `deploy/locutus/`（§4） |
| R2 環境變數 | `locutusd` 只讀 `locutus.toml`；`ws://` 已支援；逾時取 `timeout_s` 與 600 的較大者 | 啟動腳本由變數產生設定；**多一個 `LOCUTUS_HUB_NAME`**（見下） |
| R3 預設檔 | 沒有；L1 的 `model_sha256` 是各分檔 sha256 以 `+` 連接 | 預設檔清單、下載與核對、sha256 的定義（§6 第 2 點） |
| R4 顯示記憶體 40 GB | 沒有做過上限 | Strata 沒有單一的上限參數，以 `--vram-reserve-mib` 加固定的 `--expert-cache` 達成（§4.3）；待實測 |
| R5 keystore | `borg-keystore` 的密碼只有 TPM 封存與終端機輸入；沒有 `chain_url` 時還接受明文金鑰 | 新的密碼來源、這個模式下拒絕明文（§3 第 1 點、§6 第 1 點） |
| R6 連線行為 | 重試、`formats`、不用 `[on_demand]` 已符合；**不等後端就緒就連線**；**沒有處理 SIGTERM** | §3 第 2、3 點；Strata 的設定見 §4.3 |
| R7 用量 | 節點原樣轉送，收據取最後一個 `usage`；**回應超過 8 MiB 時用量會變成 0** | §3 第 4 點；Strata 的欄位待實測 |
| R8 文件 | 規格與註解今天已改為通用 | 註明 AIHub 是第二個集線器實作、補澄清（§5 第 4 期） |
| R9 驗收 | — | 需要在 `cafeca-aihub-001` 上執行（§5 第 3 期） |

`LOCUTUS_HUB_NAME`：今天起節點只簽給自己設定的平台。AIHub 給的位址是 `ws://gateway:8080/locutus/link`，主機名稱是 `gateway`；集線器自稱的 `hub` 若不是 `gateway`（建議用 `aihub.caloud.tw` 這類公開名稱），compose 要設這個變數，否則節點不簽、連不上。要請 AIHub 把它加進 R2。

## 3. `locutusd` 要補的地方

1. **keystore 密碼的來源**（R5，等 §6 第 1 點）：`borg_keystore::Password` 加一種來源；用這種來源時不接受明文金鑰檔、啟動時印出「金鑰未受硬體保護」。
2. **後端就緒才連線**（R6）：`[platform]` 加就緒檢查（沿用 `ondemand` 的 `ready_match`：`GET {backend_url}/models` 含指定文字）。沒就緒不連集線器；連線中定期檢查，後端停了就斷線，就緒後再連。
3. **SIGTERM**（R6）：收到後不再接新的 `job`（回 `fail 503`），等進行中的請求最多 N 秒，逾時的送 `fail`，再關閉連線。要開 tokio 的 `signal`。
4. **大回應的用量**（R7，現有的錯誤）：`link.rs` 只累積前 8 MiB 來找 `usage`，串流的 `usage` 在最後一個事件。AIHub 的 `max_tokens` 上限是 65,536，一個 token 一個 SSE 事件時回應會超過 8 MiB，收據的 `prompt`／`output` 會是 0。改成邊讀邊解析，只留最後一個 `usage`。
5. **Anthropic 格式的預設思考等級**（R2 的 `LOCUTUS_REASONING`）：現在只對 `chat/completions` 補 `reasoning_effort`，`messages` 不補。照 Strata 的 Anthropic 欄位補上。
6. **取消之後不再送訊框**（需求 §5 的第 5 題）：現在取消後還可能送出一個已讀到的 `data`、`head` 或 `fail`。改成每次送出前檢查；已經排進佇列的仍可能送出，所以規格同時寫明集線器要丟掉不認得的 id。

已知限制，這一批不處理：取消要等後端的下一段資料到了才生效。串流請求很快；非串流請求要等整個回應算完，GPU 會白跑到結束。建議 AIHub 對節點一律用串流。

第 2–6 點已完成並附 `tests/link.rs` 的測試（2026-12-16；設定是 `[platform]` 的 `wait_ready`、`ready_match`、`stop_grace_s`，行為寫進規格 §2、§3）。第 1 點另外改 PLAN §11.5（提高版本、`CHANGELOG.md`）與決定紀錄。

## 4. 映像

### 4.1 內容

- 位置 `deploy/locutus/`：`Dockerfile`、`entry.sh`、`presets.toml`、`README.md`；`build-push.sh` 比照 `deploy/caloud`。
- 名稱 `ghcr.io/cafeca-io/borg-locutus:<標籤>`（標籤見 §6 第 3 點），linux/amd64，公開。
- 基底：NVIDIA 的 CUDA 13 runtime 映像（主機驅動 620.70.06 最高支援 13.5）。
- Strata：固定一個版本的 Linux／CUDA 13 套件。說明列出的編譯目標含 sm_86；套件是否就是預先編好的執行檔、要不要自己編，待確認。Strata 是 MIT 授權，Qwen4-35B-A3B 是 Apache 2.0。
- 非 root 使用者；狀態全在 `/data`（`key.json`、`models/`、`meter.json`、`locutus.toml`）。
- 建置階段不碰 GPU；下載與載入都在啟動時。

### 4.2 啟動腳本

1. 讀變數、找預設檔；`LOCUTUS_MODEL` 不在清單就失敗。
2. 算顯示記憶體上限（`LOCUTUS_VRAM_MB` → `CALOUD_GPU_MEMORY_MB` → 整張卡）；預設檔的最低需求超過上限就失敗，不降級。
3. 權重不在 `/data/models` 才下載，核對 sha256；不符就中止。Strata 自己的下載可續傳並核對固定的 sha256，優先用它。
4. `key.json` 不存在就 `locutusd init`。
5. 產生 `locutus.toml`：`listen = []`、沒有 `chain_url`、`[platform]`（`url`、`hub`、`slots`、`context`、`formats = ["openai", "anthropic"]`、就緒檢查）、`reasoning_effort`、`timeout_s`。
6. 啟動 Strata（只聽 127.0.0.1、不給密碼變數），再啟動 `locutusd`。Strata 結束時整個容器以非 0 結束，交給 Caloud 重啟；集線器連不上不會讓容器結束。
7. `HEALTHCHECK`：Strata 就緒而且 `locutusd` 還在。

### 4.3 Strata 的設定

| 目的 | 設定 | 狀態 |
|---|---|---|
| 模型 | `--family qwen4-35b-a3b --model ultra`、`--gguf-dir /data/models` | 說明與公開的實測文章有，待實測 |
| 槽位與上下文 | 設定鍵 `parallel`（不是命令列參數）、`--context` | `--context` 是每個槽位還是合計，待實測 |
| 顯示記憶體上限 | `--vram-reserve-mib` = 整張卡 − 上限；`--expert-cache` 固定為預設檔的值（不用 `auto`，它放不下時會自己縮小，等於默默降級） | 待實測 |
| 超出時 | 說明寫放不進顯示記憶體的專家改在 CPU 上算，變慢但不中斷 | 待實測；另備 `--kv-streaming`／`--kv-resident` |
| 常駐 | `engine_silence_s`（預設 300 秒沒動靜就結束引擎，下個請求再啟動）要關掉或調大 | 待實測 |
| 監看 | `api_monitor` 預設關閉，不開 | 符合 R6 |
| 記憶體 | 容器看不到自己的上限時用 `--memory-limit-mib` | gVisor 內待實測 |

守住上限的最後一道：啟動腳本定期讀 `nvidia-smi`，超過上限就在 log 警告。gVisor 內能不能執行 `nvidia-smi`，Caloud 上次回覆還沒驗證。

### 4.4 假後端（給 AIHub 測集線器）

預設檔加一項 `mock`：不需要 GPU、不下載，後端是映像內的小程式，回固定的串流、非串流、工具呼叫與 Anthropic 格式，帶 `usage`。AIHub 用同一個映像、同一組變數就能測握手、派單、取消與收據。`examples/link_probe.rs` 是反過來的用途（扮演集線器測節點），我們自己驗收時用。

## 5. 分期

| 期 | 內容 | 需要 | 估計 |
|---|---|---|---|
| 0 | 主人決定 §6；先回覆 AIHub 已經能答的（§7） | 主人 | — |
| 1 | §3 的 6 處與測試；PLAN §11.5、決定紀錄 | 第 0 期 | 完成（2026-12-16） |
| 2 | 映像、預設檔、啟動腳本、`mock`；以 `mock` 在沒有 GPU 的機器上走完握手到收據；推送映像 | 第 1 期 | `deploy/locutus/` 已寫好，`mock` 以啟動腳本走完（不經 Docker）；剩：填 Strata 的版本與檔案清單、建置、推送 |
| 3 | 在 `cafeca-aihub-001` 實測：R4 的用量與峰值、R7 的欄位、§4.3 的待實測、R9 的 1–5 | AIHub 把映像放進 compose；我們看得到 log 或拿得到輸出 | 1–2 天，看機器何時可用 |
| 4 | 回覆實測數字；規格補澄清、註明 AIHub 是第二個集線器實作；R9 的 72 小時 | 第 3 期 | 3 天以上 |

估計是工作量，不是日期；第 3 期取決於機器。實測只在 `cafeca-aihub-001` 做（主人決定），所以第 3 期要等映像推送、AIHub 把它放進 compose 之後才能開始。

## 6. 待主人決定

1. **keystore 密碼的來源**（R5）。**已決定：採用建議。**PLAN §11.5 規定密碼由硬體或作業系統封存，不放環境變數，也不提供寫進檔案的選項；gVisor 內這些都沒有，所以任何做法都是例外。
   - **建議：Caloud 的加密專案變數，以環境變數交給 `locutusd`，限制在沒有 `chain_url` 的節點。**
     - volume 裡只有加密的 keystore，密碼在 Caloud 的變數裡：單獨拿到 volume 或單獨拿到變數都解不開。
     - 這把金鑰不持有任何資產，只簽 hello 與收據；外洩的後果是有人能冒充這個節點，平台管理者移除登錄就失效。
     - 減輕：變數只給 `locutusd`，不給 Strata；`locutusd` 已關閉 core dump 與同使用者的除錯存取；有 `chain_url` 時拒絕這個來源。
   - 其他做法：密碼檔放在同一個 volume（等於沒加密，不建議）；遠端簽署者（正式網的方向，這一批太重）。
2. **hello 的 `sha256` 怎麼定義**（R3）。**已決定：清單的雜湊。**Ultra 由多個檔案組成。
   - 建議：清單的雜湊。每個檔案一行「檔名、空白、sha256」，依檔名排序，整份的 sha256。固定 64 個字元，寫進規格。
   - 另一個做法是沿用 L1 的「各檔 sha256 以 `+` 連接」，檔案多時很長。
3. **映像的名稱與標籤**（**已決定**）：建議 `ghcr.io/cafeca-io/borg-locutus`，標籤 `l001` 起（比照鏈映像的 `c0xx`）。
4. **實測在哪裡做**（**已決定：只在 `cafeca-aihub-001`**，2026-12-17）：只有 `cafeca-aihub-001`，或 .147 可以先用。
5. **之前的 `borg-locutus-strata` 映像**（**已決定：不沿用**）（`CALOUD-NET-PLAN.md` 提到）不在倉庫。如果還在，Dockerfile 可以沿用，省掉第 2 期的一部分。

## 7. 現在就能回覆 AIHub 的

對應需求 §5 的問題：

1. 映像：名稱與標籤等 §6 第 3 點；時間見 §5。
2. keystore 密碼：等 §6 第 1 點。
3. 顯示記憶體：Strata 沒有單一的上限參數，做法見 §4.3；超出時說明寫的是變慢、不中斷；數字等實測。另請 AIHub 確認 `CALOUD_GPU_MEMORY_MB` 在 `40g` 時是 40,000（十進位）還是 40,960。
4. 用量與思考：思考內容在 OpenAI 格式是 `reasoning_content`，Anthropic 格式是 `thinking` 區塊。`reasoning_effort` 的值是 `none`、`low`、`medium`、`high`，所以 AIHub 的 `off` 要轉成 `none`，沒有 `xhigh`。串流的 `usage`、思考 token 是否計入 `completion_tokens`，說明沒有寫，等實測。
5. 協定：
   - `job.body.model` 是節點宣告的 id；節點自己改成後端的名稱。不是宣告的 id 回 `fail 404`。
   - `cancel` 之後**目前不保證**不再送該 id 的訊框；我們會收緊（§3 第 6 點），集線器仍要丟掉不認得的 id。
   - `data.chunk` 不會切在 UTF-8 多位元組字元中間（有測試）；但可能切在一個 SSE 事件中間。
   - 另外要知道的：節點只在 `hub` 與設定相符時才簽（`LOCUTUS_HUB_NAME`）；進行中的請求超過 `slots + 3` 回 `fail 503`；請對節點用串流。
6. 測試用：§4.4 的 `mock` 預設檔，隨第一個標籤提供。

## 8. 風險

- gVisor 內的 `memlock`、`shm_size`、`nvidia-smi` 沒有驗證過；Strata 需要鎖定大量記憶體。不行的話要請 Caloud 處理。
- 40 GB 內 2 個槽位各 256K 放不放得下是 AIHub 的估算。放不下時的退路：1 個槽位，或把 KV 留在主機記憶體（變慢）。
- Strata 更新很快（12 月初三個版本）。映像固定版本，換版本就出新標籤並重跑驗收。
- volume 遺失等於換地址。keystore 檔本身是加密的，可以直接備份；Caloud 的 volume 備份功能還沒上線，README 要寫手動匯出的方式。

## 9. 第 3 版的變更（2026-12-17）

查了 Strata 的說明（`docs/DOCKER.md`、`docs/QWEN4_35B.md`、`docs/TERMINAL_LAUNCH.md`）、發行頁與 Hugging Face 的檔案清單之後，§4 改成這樣：

- **基底改用 Strata 官方的映像** `ghcr.io/niko1221/strata:0.2.33-cuda13`（以摘要固定），不自己裝引擎。它有自己的啟動流程：設定全是環境變數（`FAMILY`、`MODEL`、`MODEL_PATH`、`CONTEXT`、`PARALLEL`、`STRATA_SET`、`API_KEY`），SIGTERM 時卸載模型、釋出顯示記憶體。我們的啟動腳本把它當後端啟動。§4.3 表裡「模型」「槽位與上下文」兩列以這些變數為準。
- **不符合需求的兩點，要告訴 AIHub**：
  - R1「以非 root 執行」：Strata 的映像以 root 執行（GPU 裝置與鎖定記憶體）。我們的做法是容器以 root 啟動，`locutusd` 降為使用者 `locutus`。
  - R6「Strata 只聽 127.0.0.1」：官方的啟動流程在容器內聽所有位址，並強制要金鑰。我們每次啟動隨機產生金鑰，只有後端與 `locutusd` 知道。
- **compose 要多設**：`ulimits.memlock: -1`、`shm_size: 2g`、`stop_grace_period` 3 分鐘、不設記憶體上限；主機驅動 580 以上。
- **檔案**（Hugging Face `strata-engine/Qwen4-35B-A3B-Strata`，版本 `7075570a`）：`Ultra.strata` 28.08 GB、`PLE-Q8_0.gguf` 21.76 GB（放主機記憶體）、`MTP.strata` 0.38 GB，合計約 50.2 GB。sha256 取自 Hugging Face 的 LFS 紀錄，與模型頁公布的一致。節點宣告的模型 `sha256`（清單的雜湊）是 `8fad4007831dc25c77bdb328873213bee0217c2f0cf89ec2b79c6c75e327596e`。
- **顯示記憶體上限**：以 `STRATA_SET` 的 `vram-reserve-mib`（整張卡扣掉上限）傳給引擎。說明另有 `--vram-budget-gib`，但只列在別的引擎。哪個對 Qwen4 的引擎有效，要在機器上試。
- **`locutusd`**：就緒檢查帶後端的金鑰（後端要金鑰時原本會被當成沒就緒）。
- **仍然要在機器上確認**：`MODEL_PATH` 指到我們下載的資料夾時 Strata 是否還要另外下載東西、`CONTEXT` 是每個槽位還是合計、閒置時是否卸載模型、串流的 `usage` 與思考 token 的計法（說明裡查不到）。

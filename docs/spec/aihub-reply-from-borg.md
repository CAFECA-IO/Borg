# Borg 對 AIHub 需求的回覆：供應 AIHub 的 Locutus 節點映像

> 2026-12-17，草稿，待主人確認後交給 AIHub。回覆〈AIHub 對 Borg 的需求〉（`docs/reference/REF-aihub-locutus-requirements-2026-12-16.md`）。
> 我們這邊的計畫：`docs/AIHUB-LOCUTUS-PLAN.md` 第 3 版；映像的說明：`deploy/locutus/README.md`；協定：`docs/spec/locutus-platform-link.md`。
> **映像已推送並公開，`mock` 預設檔在 Docker 裡跑過（握手與三種格式的收據）；`qwen4-35b-a3b` 還沒有在有 GPU 的機器上執行過。** 標「待實測」的要等在 `cafeca-aihub-001` 跑過才有答案。

## 1. 映像

- `ghcr.io/cafeca-io/borg-locutus:l004`（linux/amd64；`l001` 的健康檢查要等模型載入完成，第一次下載時部署會逾時，請不要用）。以 Strata 官方的 `ghcr.io/niko1221/strata:0.2.33-cuda13` 為基底，加上 `locutusd`、啟動腳本與測試用的假後端。
- 協定不變。`locutusd` 這一版多了：後端就緒才連線、SIGTERM 收尾、取消後不再送訊框、集線器名稱的檢查（§3）。

## 2. 與需求不同的地方

1. **R1「以非 root 執行」只做到一半。** Strata 的映像以 root 執行（GPU 裝置與鎖定記憶體），所以容器以 root 啟動；`locutusd` 由啟動腳本降為一般使用者（uid 10001），後端拿不到節點金鑰的密碼。
2. **R6「Strata 只聽 127.0.0.1」改為金鑰保護。** Strata 官方的啟動流程在容器內聽所有位址（8080），並強制要金鑰。金鑰每次啟動隨機產生，只有後端與 `locutusd` 知道。請不要把 8080 對外開放。
3. **R2 多兩個變數**（下表的 `LOCUTUS_HUB_NAME`、`LOCUTUS_KEYSTORE_PASSWORD`），另有選用的 `LOCUTUS_STOP_GRACE_S`。
4. **compose 要多設**（Strata 的要求）：

   ```yaml
   ulimits: { memlock: -1 }
   shm_size: 2g
   stop_grace_period: 3m
   # 不要設記憶體上限
   ```

   gVisor 內 `memlock` 能不能用，Caloud 之前說還沒驗證。不行的話要請 Caloud 處理。
5. **`LOCUTUS_REASONING` 的值**是 `none`、`low`、`medium`、`high`（Strata 的寫法）。AIHub 的 `off` 請轉成 `none`；沒有 `xhigh`。

## 3. 環境變數

| 變數 | 必填 | 說明 |
|---|---|---|
| `LOCUTUS_HUB` | 是 | 集線器位址，支援 `ws://` |
| `LOCUTUS_HUB_NAME` | 視情況 | 集線器在 challenge 裡自稱的 `hub`。節點只在它與這個值相同時才簽 hello；不設的話用 `LOCUTUS_HUB` 的主機名稱（`ws://gateway:8080/…` 就是 `gateway`）。集線器自稱別的名稱而沒有設這個變數，節點不簽、連不上 |
| `LOCUTUS_MODEL` | 是 | `qwen4-35b-a3b` 或 `mock` |
| `LOCUTUS_KEYSTORE_PASSWORD` | 是 | 節點金鑰 keystore 的密碼，至少 16 個字元。請用 Caloud 的加密專案變數。換了密碼舊的金鑰就打不開 |
| `LOCUTUS_SLOTS`、`LOCUTUS_CONTEXT`、`LOCUTUS_VRAM_MB`、`LOCUTUS_REASONING`、`LOCUTUS_TIMEOUT_S` | 否 | 同需求的 R2，預設值相同 |
| `LOCUTUS_STOP_GRACE_S` | 否 | 收到 SIGTERM 後等進行中的請求幾秒，預設 30 |

集線器端請以自己的名稱驗證 hello 的簽章，不接受別的名稱。

## 4. 對需求 §5 六題的回覆

1. **映像名稱、標籤、時間**：`ghcr.io/cafeca-io/borg-locutus:l004`。
2. **keystore 密碼的來源**（R5）：環境變數 `LOCUTUS_KEYSTORE_PASSWORD`。這是 Borg PLAN §11.5 的例外，只給不接 BorgChain 的節點（`docs/decisions/2026-12-16-locutus-keystore-password-env.md`）。
   - 第一次啟動自動產生金鑰；每次啟動 log 有一行 `locutus: node 0x…`，把這個地址登錄到後臺。
   - 備份：volume 裡的 `node/key.json`。它是加密的，可以直接複製保存；還原時放回原位，並用同一個密碼。volume 遺失又沒有備份，就是換一個地址。
3. **顯示記憶體上限**（R4）：Strata 沒有單一的上限參數。映像把「整張卡扣掉上限」當成保留量交給引擎（`vram-reserve-mib`）。放不進顯示記憶體的專家，Strata 的說明寫改在 CPU 上算，變慢但不中斷。**是否生效、實際用量：待實測。** 請確認 `CALOUD_GPU_MEMORY_MB` 在 `40g` 時是 40,000 還是 40,960。
4. **usage 與思考**（R7）：思考內容在 OpenAI 格式是 `reasoning_content`，Anthropic 格式是 `thinking` 區塊。串流有沒有 `usage`、思考 token 是否計入 `completion_tokens`：Strata 的說明沒有寫，**待實測**。節點這邊：回應再長都會找到最後的 `usage`，收據與它同源。
5. **協定細節**：
   - `job.body.model` 是節點宣告的 id，節點自己改成後端的名稱。不是宣告的 id 回 `fail 404`。
   - `cancel` 之後節點不再送該 id 的訊框；但取消送達前已經交出的仍可能到，請集線器丟掉不認得的 id。
   - 取消要等後端的下一段資料到了才生效，非串流請求要等算完。**請對節點一律用串流。**
   - `data.chunk` 不會切在 UTF-8 多位元組字元中間，但可能切在一個 SSE 事件中間。
   - 節點收尾時（SIGTERM），超過寬限還沒結束的請求會收到 `fail 503`，這時可能已經送過 `head`。
   - 進行中的請求超過 `slots + 3` 時節點回 `fail 503`。
6. **測試用**：同一個映像設 `LOCUTUS_MODEL=mock`。不需要 GPU、不下載，後端回固定的內容（一般對話、串流、有 `tools` 時的工具呼叫、有 `response_format` 時的 JSON、Anthropic 格式，都帶 `usage`）。`MOCK_DELAY_MS` 調大可以測取消。

## 5. 模型 `qwen4-35b-a3b`

- 檔案來自 Hugging Face `strata-engine/Qwen4-35B-A3B-Strata`（版本 `7075570a`），第一次啟動下載到 volume，約 50.2 GB；之後每次啟動只核對 sha256，不符就不啟動。

  | 檔案 | 大小 | sha256 |
  |---|---|---|
  | `Qwen4-35B-A3B-Ultra.strata` | 28.08 GB | `63c6473c4e561457590e9b209ad6b0366011a60fdec12f6d74781e2bb2205438` |
  | `Qwen4-35B-A3B-PLE-Q8_0.gguf` | 21.76 GB | `d40e5a44c5859d1a9c215c219feb1108d212898f8f3b74565703e3147d7bbf56` |
  | `Qwen4-35B-A3B-MTP.strata` | 0.38 GB | `a88c15d27b271bb379ff03755c49bea761d5c17ec55ddb0b3ef36e1a3eebcbc2` |
  | tokenizer 的四個檔案（`tokenizer.json` 等） | 約 13 MB | 見 `deploy/locutus/README.md` |

- **hello 與收據裡的 `sha256` 是檔案清單的雜湊**：每個檔案一行 `<檔名> <sha256>`（一個空白、行尾換行），依檔名排序，整份文字的 sha256。這個模型是 `79878507444ed545b38fe628311e530db5e82fb0b63d0af75fec1a49fdd4457d`。
- 宣告 `vision: false`。Strata 有 Qwen4 的看圖檔，驗證後另出標籤。

## 6. 建議的啟動順序

1. 先以 `LOCUTUS_MODEL=mock` 啟動：確認集線器、`LOCUTUS_HUB_NAME`、後臺登錄的地址、派單與收據。
2. 換成 `qwen4-35b-a3b`（同一個 volume，地址不變）。第一次要下載約 50 GB。下載與載入期間健康檢查仍是 healthy（它只表示流程還活著），節點不連集線器；載入完成時 log 有一行 `locutus: backend ready`，節點才連上。就緒請看後臺的節點連線，不要看健康檢查。

## 7. 請 AIHub 在實測時回報

1. 啟動到就緒的 log（含 `locutus:` 開頭的幾行與 Strata 的輸出），特別是 Strata 有沒有另外下載東西、有沒有關於記憶體上限或 `memlock` 的警告。
2. `nvidia-smi`：載入後的用量；2 個槽位各 256K 滿載時的峰值。容器內能不能執行 `nvidia-smi`。
3. 一個串流請求（帶 `stream_options.include_usage`）與一個非串流請求的原始回應，各一個有思考、一個 `reasoning_effort: none`。我們要看 `usage` 與思考的欄位。
4. Anthropic 格式沒有指定思考時，預設等級（`low`）有沒有生效。
5. 閒置 10 分鐘以上之後的第一個請求要多久（Strata 會不會在閒置時卸載模型）。
6. 需求 §6 驗收的 2–5 項結果。

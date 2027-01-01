# Locutus 平台連線（`borg-locutus-link/1`）

> 2026-11-04；2026-12-16 改為通用（平台不再單指 sinobee.ai，協定不變；節點端加上集線器名稱的檢查，§2）。讓 Locutus 節點成為平台模型轉接的供應節點。
> 平台：任何執行這個協定的集線器、把模型轉接請求派給 Locutus 節點的服務。sinobee.ai 是第一個採用的平台；AIHub 正在實作第二個集線器（`docs/AIHUB-LOCUTUS-PLAN.md`）。
> 節點端：`crates/borg-locutus/src/link.rs`（`locutusd` 的 `[platform]`）。
> 平台端：各平台自己實作集線器。參考實作是 SinoBee.ai 的 `scripts/locutus-hub.ts` 與 `src/lib/locutus/`；§5、§6 寫的是參考實作，不屬於協定。

## 1. 為什麼這樣設計

- **節點主動連到平台**（主人決定）：
  - 節點以 WebSocket 連到平台並保持連線，平台把請求派給節點。
  - 節點不用開任何對外的埠，放在 NAT 後面或家用網路也能供應。
  - 派送、排隊、計費都在平台。
- **只限平台登錄的節點**（主人決定）：每個平台各自登錄。平台管理者在後台登錄節點地址（節點的 secp256k1 金鑰導出的以太坊地址）之後，節點才能接單。
  - 用戶的提示詞只會送到平台信任的機器。
  - 結算由平台內部記帳處理（不經鏈）。
- **原樣轉送**：
  - 平台的轉接 API 是 OpenAI／Anthropic 格式（含工具呼叫、串流、思考設定），與 drone 用的 `/borg/locutus/1`（分段提示、整段回覆）不同。
  - 所以這條連線轉送原始的 HTTP 請求與回應；節點只是把它交給自己的後端（例如 Strata），串流原樣送回。
- **轉接端不用改**：
  - 平台上的集線器（hub）對轉接程式而言就是一個本機的 OpenAI 相容上游（`http://127.0.0.1:<port>/openai`，以內部金鑰保護），供應商名稱 `locutus`。
  - 預扣、結算、串流續接、參數相容、斷路器都沿用既有的轉接程式。

```
用戶 ─HTTPS→ 平台的轉接 ─HTTP→ 集線器 127.0.0.1:<port>/openai ─WSS→ Locutus 節點 ─HTTP→ 後端（例如 Strata）
                                                              ▲ 節點主動連入：wss://<平台>/locutus/link
```

## 2. 連線與驗證

- 位址：
  - 節點連到 `[platform] url`，由平台公布，例如 `wss://<平台>/locutus/link`（sinobee.ai 是 `wss://sinobee.ai/locutus/link`）。節點原樣使用這個位址，路徑由平台決定。
  - 正式環境由反向代理把這個路徑轉到集線器的埠，要支援 WebSocket upgrade；開發時可直接連集線器，例如 `ws://127.0.0.1:10026/link`。
- 訊框：UTF-8 JSON 文字訊框，每個都有 `t`（類型）。

1. 集線器 → 節點：`{"t":"challenge","v":1,"nonce":"<32 bytes hex>","hub":"<集線器的公開名稱>"}`
   - `hub` 由平台自己定，通常是平台的網域（例如 `sinobee.ai`）；它會進到 hello 的簽章文字裡。
   - 節點只在 `hub` 與預期的名稱相同（不分大小寫）時才簽 hello。預期的名稱是 `[platform] hub`，沒設定時是 `[platform] url` 的主機名稱（不含埠）。
   - 名稱不符時節點不送 hello，直接斷線，之後照第 4 點重連。
   - 平台的 `hub` 若不是連線位址的主機名稱，要和連線位址一起公布，讓營運者設定 `[platform] hub`。
2. 節點 → 集線器：

   ```json
   {"t":"hello","v":1,"address":"0x…","ts":1793700000,"sig":"0x<65 bytes>",
    "agent":"locutusd/0.1.0","slots":1,
    "models":[{"id":"qwen3.8-flash-next-iq3_s","sha256":"…","vision":false,"formats":["openai","anthropic"],"context":65536}]}
   ```

   `sig` 是節點金鑰對下面這段文字的 EIP-191（`personal_sign`）簽章，集線器照 EIP-191 驗證（參考實作用 viem `verifyMessage`）：

   ```
   borg-locutus-link/1
   hub:<challenge.hub>
   nonce:<challenge.nonce>
   address:<小寫地址>
   ts:<ts>
   ```

   - `models[].sha256` 是節點對模型檔的宣告，同一個值簽進收據的 `model_sha256`。模型只有一個檔案時是那個檔案的 sha256；由多個檔案組成時是檔案清單的雜湊：每個檔案一行 `<檔名> <sha256>`（一個空白、小寫十六進位、行尾換行），依檔名的位元組順序排序，整份文字的 sha256。
   - `ts` 與集線器時間相差不得超過 120 秒。
   - nonce 只用一次（每條連線一個）。
   - TLS 連線在驗證後才信任，所以之後的訊框不再個別簽章，只有收據簽章（§4）。
3. 集線器 → 節點：
   - 通過時 `{"t":"welcome","label":"<後台登錄的名稱>"}`；
   - 不通過時 `{"t":"error","message":"…"}`，然後關閉。原因可能是：地址未登錄、簽章不符、時間差太大、同一地址已有連線（新連線取代舊連線）。
4. 存活：集線器每 20 秒送 WebSocket ping。節點 60 秒沒收到任何訊框就重連，間隔 1、2、4… 秒，最多 60 秒。
5. 就緒（`[platform] wait_ready`，選用）：未協商進度回報時，後端就緒才連線。連線中每 2 秒檢查一次，連續 3 次檢查不到就斷線，就緒後再連。集線器看到的只是連線與斷線。
6. 收尾（節點收到 SIGTERM 或 SIGINT）：
   - 不再接新的 `job`，回 `fail 503`（`node shutting down`）。
   - 進行中的請求照常送完 `end`。
   - 超過 `[platform] stop_grace_s`（預設 30 秒）還沒結束的，節點回 `fail 503`，這時可能已經送過 `head`；集線器把它當成那個請求中斷。
   - 然後節點關閉連線，不再重連。

## 3. 派單

- 集線器 → 節點：

  ```json
  {"t":"job","id":"<uuid>","path":"chat/completions","body":"<請求的 JSON 原文字串>"}
  ```

  - `path` 只會是 `chat/completions` 或 `messages`（Anthropic 格式）。
  - `body` 以**字串**傳送，收據的請求雜湊以這段原文計算，兩端不用重新序列化。
  - `body.model` 是節點在 hello 中宣告的模型 id；後端的名稱不同時由節點改寫。不是宣告的 id 時回 `fail 404`。
- 節點 → 集線器：
  - 開頭：`{"t":"head","id","status":200,"type":"text/event-stream"}`（後端的 HTTP 狀態與 content-type）。
  - 內容：`{"t":"data","id","chunk":"…"}`，依後端送來的順序，原樣、不重組 SSE。`chunk` 不會切在 UTF-8 多位元組字元中間，但可能切在一個 SSE 事件中間。
  - 結束：`{"t":"end","id","receipt":{…}}`。
  - 在送出 `head` 之前就失敗時（不支援的模型、忙碌、後端連不上）：`{"t":"fail","id","status":503,"message":"…"}`。
- 取消：集線器 → 節點 `{"t":"cancel","id"}`（轉接端的用戶斷線、逾時）。節點停止讀取後端並關閉那個請求，不再送 `end`。
  - 取消之後節點停止轉送該工作的內容與收據。l013 協商成功後，工作結束會回覆取消確認。先前已經交出的訊框仍可能到達，集線器要丟掉不認得的 id。
  - 取消要等後端的下一段資料到了才生效：串流請求很快，非串流請求要等後端算完。集線器對節點最好一律用串流。
- 容量：
  - 節點宣告 `slots`，但後端可能自己有佇列。
  - 集線器先找空槽。額外的 3 筆等待保留在集線器，槽位空出才送出下一筆工作。
  - 節點同時處理的請求超過 `slots + 3` 時回 `fail 503`。

## 4. 收據

```json
{"id":"<job id>","request":"<sha256(body 原文) hex>","model":"…","model_sha256":"…",
 "prompt":123,"output":45,"address":"0x…","sig":"0x…"}
```

`sig` 是對下面文字的 EIP-191 簽章：

```
borg-locutus-receipt/1
id:<id>
request:<request>
model:<model>
model_sha256:<model_sha256>
prompt:<prompt>
output:<output>
address:<小寫地址>
```

- `prompt`／`output` 取自後端回報的 usage：非串流回應的 `usage`，或串流最後一個帶 `usage` 的 chunk。沒有回報時是 0。串流的用量在最後一個事件，回應再長節點也會找到。
- 平台的計費仍然以轉接程式自己解析的 usage 為準。
- 收據的用途：
  - 稽核：節點簽署了它做過的計算；
  - 對帳：平台日後依收據付給節點營運者；
  - 爭議時的證據。
- 集線器驗證簽章後寫進日誌；簽章不符的收據標示為無效，那個節點會被記一次懷疑。

## 5. 集線器的內部上游（給轉接程式）

> 參考實作（sinobee.ai）。這是平台內部的介面，不屬於協定；其他平台可以用自己的方式把請求交給集線器。

- `GET /openai/models`：已連線節點宣告的模型（OpenAI `list` 格式）。後台「同步模型目錄」會列出 `locutus/<id>`。
- `POST /openai/chat/completions`、`POST /openai/messages`：派給節點，回應原樣串流。
- 驗證：`Authorization: Bearer <locutus.hubSecret>`，這是自動產生的密鑰，只有轉接程式知道。集線器只聽 127.0.0.1。
- 沒有可用節點：回 503 `{"error":{"message":"no Locutus node serving <model> is connected","type":"upstream_unavailable"}}`。轉接程式會退還預扣，並回給用戶 `upstream_unavailable`。

## 6. 平台後台

> 參考實作（sinobee.ai）。其他平台只要做到 §1 的「只限平台登錄的節點」，設定的名稱與畫面可以不同。

- **系統設定 → 模型轉接**：
  - `locutus.enabled`（開關）；
  - `locutus.nodes`（每行一個：`0x地址 名稱`）；
  - `locutus.publicUrl`（給節點營運者的連線位址，只是顯示用）；
  - `locutus.hubPort`（預設 10026）；
  - `locutus.hubSecret`（自動產生）。
- **模型與定價**：
  - 同步目錄後，`locutus/<模型>` 會和其他供應商的模型一起出現。
  - Locutus 模型沒有原廠價，加入時價格是 0，由管理者填入成本價後再開放。

## 7. 安全

- 節點只接受集線器派來的請求，只轉給自己設定的後端，`path` 有白名單。
- 節點只簽給自己設定的平台（§2 的名稱檢查）。否則節點連到的平台可以把別的平台的 challenge 轉給它簽，再拿簽章冒充它去那個平台接單、看到那裡用戶的提示詞。集線器也要以自己的名稱驗證 hello，不接受別的名稱。
- 節點不能讀平台的任何資料。
- 平台的密鑰（廠商金鑰、hubSecret）不會送到節點；節點收到的只有用戶請求的內容。
- 用戶的提示詞會被節點營運者看到，所以每個平台只開放自己登錄、自己信任的節點（§1）。
- 開放第三方營運者之前，需要隱私政策、收益分潤與稽核（LOCUTUS §6 的交叉比對、似然稽核）。

## 常駐模型即時回報（選用擴充）

集線器在 challenge 附帶 `reports: true`，常駐節點在 hello 回覆相同欄位。雙方都同意後，節點收到 welcome 隨即回報啟動階段或查詢後端，再每 8 秒查詢一次。待命時會停機的 on-demand 節點沿用原本連線宣告。舊版集線器不會收到額外訊框。

```json
{"t":"report","models":[{"id":"example","sha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","formats":["openai"],"context":8192,"vision":false,"state":"ready","maxOutputTokens":2048,"tools":true,"responseFormat":"json_object"}]}
```

每次全量取代上一份宣告。節點只回報設定中能派送的模型，以 `backend_model`（空白時用模型 ID）精確比對後端 `/models` 的 `data[].id`。狀態為 `ready`、`loading`、`unloaded` 或 `unhealthy`。收尾時清空陣列，已派出的工作沿用原本的收據雜湊。AIHub 在首次回報前、超過 25 秒未收到新回報或節點離線時停止派送。

輸出上限來自 `max_output_tokens`，上下文取節點設定與後端宣告的較小值。工具、平行工具、推理、指定工具及結構化輸出只採用後端明示的能力。欄位缺省代表未知。後端別名、金鑰及原始回應不送往集線器。

### l006 狀態診斷

Strata 讀取 `status.value`、`limit.context`、`limit.output`、`meta.llamaswap.max_output_tokens` 與 `architecture.input_modalities`。後端預期代號可直接符合模型 ID 或明列的 aliases。無法匹配時使用 `state=unhealthy` 和 `issue=id_mismatch`，明確卸載才使用 `unloaded`。可選欄位 `engine` 表示獨立的健康檢查結果（healthy 或 unhealthy），狀態逾時後失效。其他 issue 包含 probe_failed、empty_list、invalid_response、not_ready、model_failed。只在節點本機的狀態變更日誌輸出比對代號。

### l008 啟動階段

在雙方支援 reports 的常駐模式，啟動中的模型只回報 state=loading 與 startup。階段代碼為 weights_download、weights_verify、engine_check、engine_download、model_loading。階段可跳過或重複，無需逐一出現。啟動中不派送，節點對提早送達的 job 回覆 503。後端開始回應後改由健康與精確模型識別探測決定就緒。engineVersion 為已核對的引擎版本，與 hello.agent 的映像標籤及 Git 提交分開呈現。

### l013

常駐 Strata 節點與集線器在 `challenge` 和 `hello` 都提供 `reports: true` 與 `tokenize: true` 才啟用。節點需設定 `LOCUTUS_STRATA_TOKENIZE=1`。平台僅對已授權且回報就緒的模型使用。舊版的工作與收據格式保持不變。

```json
{"t":"tokenize","id":"<uuid>","path":"chat/completions","body":"<已套用思考、工具與結構化輸出設定的對話 JSON>"}
{"t":"tokenized","id":"<uuid>","count":260521,"context":262144}
```

- 分詞和正式派單使用不同的 id。節點經相同模型別名與思考預設處理後，僅呼叫後端 `POST /v1/tokenize`。以 Strata 回傳的 `count`、`max_model_len` 為準。每次最多等待 25 秒，限制同時兩筆 CPU 工作。不轉送 token ID，不執行推理，不產生用量與收據。
- 無效請求回 `fail 400`。忙碌、逾時、未就緒或後端異常回 `fail 503`。集線器不以估計值覆蓋錯誤，忽略逾時或取消後才到的結果。
- 集線器決定分流與等待上限，送往同一節點的工作不超過槽位。已派送的工作收到 `cancel` 後，節點在阻塞讀取退出時回覆 `{"t":"cancelled","id":"<uuid>"}`。已先收到 `end` 或 `fail` 可忽略後續通知。
- Strata 在該筆 SSE 的用量事件回傳 `timings.prompt_ms` 與 `timings.predicted_ms` 時，集線器可用來區分輸入處理與生成。這些操作統計不寫進簽章，也不使用全域最近一次推理來推估。

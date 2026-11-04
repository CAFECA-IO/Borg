# Locutus 平台連線（`borg-locutus-link/1`）

> 2026-11-04。讓 Locutus 節點成為平台（https://sinobee.ai）模型轉接的供應節點。
> 節點端：`crates/borg-locutus/src/link.rs`（`locutusd` 的 `[platform]`）。
> 平台端：SinoBee.ai 的 `scripts/locutus-hub.ts` 與 `src/lib/locutus/`。

## 1. 為什麼這樣設計

- **節點主動連到平台**（主人決定）：
  - 節點以 WebSocket 連到平台並保持連線，平台把請求派給節點。
  - 節點不用開任何對外的埠，放在 NAT 後面或家用網路也能供應。
  - 派送、排隊、計費都在平台。
- **只限平台登錄的節點**（主人決定）：平台管理者在後台登錄節點地址（節點的 secp256k1 金鑰導出的以太坊地址）之後，節點才能接單。
  - 用戶的提示詞只會送到平台信任的機器。
  - 結算由平台內部記帳處理（不經鏈）。
- **原樣轉送**：
  - 平台的轉接 API 是 OpenAI／Anthropic 格式（含工具呼叫、串流、思考設定），與 drone 用的 `/borg/locutus/1`（分段提示、整段回覆）不同。
  - 所以這條連線轉送原始的 HTTP 請求與回應；節點只是把它交給自己的後端（例如 Strata），串流原樣送回。
- **轉接端不用改**：
  - 平台上的集線器（hub）對轉接程式而言就是一個本機的 OpenAI 相容上游（`http://127.0.0.1:<port>/openai`，以內部金鑰保護），供應商名稱 `locutus`。
  - 預扣、結算、串流續接、參數相容、斷路器都沿用既有的轉接程式。

```
SinoBee（用戶）─HTTPS→ sinobee.ai 轉接（relay.ts）─HTTP→ 集線器 127.0.0.1:10026/openai ─WSS→ Locutus 節點 ─HTTP→ Strata
                                                          ▲ 節點主動連入：wss://<平台>/locutus/link
```

## 2. 連線與驗證

- 位址：
  - 節點連到 `[platform] url`，例如 `wss://sinobee.ai/locutus/link`。
  - 正式環境由反向代理把這個路徑轉到集線器的埠，要支援 WebSocket upgrade；開發時可直接 `ws://127.0.0.1:10026/link`。
- 訊框：UTF-8 JSON 文字訊框，每個都有 `t`（類型）。

1. 集線器 → 節點：`{"t":"challenge","v":1,"nonce":"<32 bytes hex>","hub":"<集線器的公開名稱>"}`
2. 節點 → 集線器：

   ```json
   {"t":"hello","v":1,"address":"0x…","ts":1793700000,"sig":"0x<65 bytes>",
    "agent":"locutusd/0.1.0","slots":1,
    "models":[{"id":"qwen3.8-flash-next-iq3_s","sha256":"…","vision":false,"formats":["openai","anthropic"],"context":65536}]}
   ```

   `sig` 是節點金鑰對下面這段文字的 EIP-191（`personal_sign`）簽章，集線器以 viem `verifyMessage` 驗證：

   ```
   borg-locutus-link/1
   hub:<challenge.hub>
   nonce:<challenge.nonce>
   address:<小寫地址>
   ts:<ts>
   ```

   - `ts` 與集線器時間相差不得超過 120 秒。
   - nonce 只用一次（每條連線一個）。
   - TLS 連線在驗證後才信任，所以之後的訊框不再個別簽章，只有收據簽章（§4）。
3. 集線器 → 節點：
   - 通過時 `{"t":"welcome","label":"<後台登錄的名稱>"}`；
   - 不通過時 `{"t":"error","message":"…"}`，然後關閉。原因可能是：地址未登錄、簽章不符、時間差太大、同一地址已有連線（新連線取代舊連線）。
4. 存活：集線器每 20 秒送 WebSocket ping。節點 60 秒沒收到任何訊框就重連，間隔 1、2、4… 秒，最多 60 秒。

## 3. 派單

- 集線器 → 節點：

  ```json
  {"t":"job","id":"<uuid>","path":"chat/completions","body":"<請求的 JSON 原文字串>"}
  ```

  - `path` 只會是 `chat/completions` 或 `messages`（Anthropic 格式）。
  - `body` 以**字串**傳送，收據的請求雜湊以這段原文計算，兩端不用重新序列化。
  - `body.model` 是節點在 hello 中宣告的模型 id。
- 節點 → 集線器：
  - 開頭：`{"t":"head","id","status":200,"type":"text/event-stream"}`（後端的 HTTP 狀態與 content-type）。
  - 內容：`{"t":"data","id","chunk":"…"}`，依後端送來的順序，原樣、不重組 SSE。
  - 結束：`{"t":"end","id","receipt":{…}}`。
  - 在送出 `head` 之前就失敗時（不支援的模型、忙碌、後端連不上）：`{"t":"fail","id","status":503,"message":"…"}`。
- 取消：集線器 → 節點 `{"t":"cancel","id"}`（轉接端的用戶斷線、逾時）。節點停止讀取後端並關閉那個請求，不再送 `end`。
- 容量：
  - 節點宣告 `slots`，但後端可能自己有佇列。
  - 集線器把請求派給進行中最少的節點；進行中的數量超過 `slots + 3` 時不派，直接回 503。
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

- `prompt`／`output` 取自後端回報的 usage：非串流回應的 `usage`，或串流最後一個帶 `usage` 的 chunk。沒有回報時是 0。
- 平台的計費仍然以轉接程式自己解析的 usage 為準。
- 收據的用途：
  - 稽核：節點簽署了它做過的計算；
  - 對帳：平台日後依收據付給節點營運者；
  - 爭議時的證據。
- 集線器驗證簽章後寫進日誌；簽章不符的收據標示為無效，那個節點會被記一次懷疑。

## 5. 集線器的內部上游（給轉接程式）

- `GET /openai/models`：已連線節點宣告的模型（OpenAI `list` 格式）。後台「同步模型目錄」會列出 `locutus/<id>`。
- `POST /openai/chat/completions`、`POST /openai/messages`：派給節點，回應原樣串流。
- 驗證：`Authorization: Bearer <locutus.hubSecret>`，這是自動產生的密鑰，只有轉接程式知道。集線器只聽 127.0.0.1。
- 沒有可用節點：回 503 `{"error":{"message":"no Locutus node serving <model> is connected","type":"upstream_unavailable"}}`。轉接程式會退還預扣，並回給用戶 `upstream_unavailable`。

## 6. 平台後台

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
- 節點不能讀平台的任何資料。
- 平台的密鑰（廠商金鑰、hubSecret）不會送到節點；節點收到的只有用戶請求的內容。
- 用戶的提示詞會被節點營運者看到，所以只開放平台登錄、平台信任的節點（§1）。
- 開放第三方營運者之前，需要隱私政策、收益分潤與稽核（LOCUTUS §6 的交叉比對、似然稽核）。

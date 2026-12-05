# 事件日誌格式（v1）

> 實作：`crates/borg-events`。設計依據：PLAN §3.2（行動管線）、§10.4（事件日誌與重播）。

## 檔案

- 一個 JSONL 檔（`~/.borg/state/events.jsonl`），每行一筆事件，只附加不改寫。
- 每筆寫入後 `fsync`（`sync_data`）才回傳；當機後最多遺失正在寫的那一行。
- 開啟時驗證整條鏈；任何一處不符都拒絕開啟（`LogError::Chain`）。

## 一筆事件

```json
{"v":1,"seq":7,"ts":1793318400,"task":"t-42","prev":"<64 hex>","hash":"<64 hex>",
 "body":{"type":"intent","key":"<64 hex>","class":"send_out","action_hash":"<64 hex>"}}
```

| 欄位 | 說明 |
|---|---|
| `v` | 格式版本。比這個版本新的事件不接受（`LogError::Version`） |
| `seq` | 從 0 起連續遞增 |
| `ts` | Unix 秒，由呼叫者提供（日誌本身不讀時鐘，方便測試與重播） |
| `task` | 任務 id，可省略 |
| `prev` | 前一筆的 `hash`；第一筆為 64 個 0 |
| `hash` | `H(prev, seq, ts, task, body_json)` |
| `body` | 事件內容，`type` 標記種類 |

`H(parts…)` 是 SHA-256，每一段前面加上 8 位元組 little-endian 的長度（`borg_types::sha256_parts`），避免不同切法得到相同的雜湊。`body_json` 是 `body` 以 serde_json 序列化的位元組。

## 事件種類（`body.type`）

| type | 欄位 | 用途 |
|---|---|---|
| `heartbeat` | — | 心跳（無指令停擺時停止） |
| `task_start` | `request_hash`, `max_steps`, `budget`, `from` | 任務開始；請求原文在 blob |
| `step` | `n` | 第 n 步（接在這一步的 `model_reply` 之後） |
| `model_request` | `input_hash`, `model`, `locutus?`, `sections[{name, private, blob}]` | 送進模型的請求；每段內容在 blob。裁決請求的 `model` 以 `judge:` 開頭 |
| `model_reply` | `input_hash`, `output`, `locutus?`, `signature?` | 模型的回覆（blob） |
| `infer` | `locutus`, `tokens_in`, `tokens_cached`, `tokens_out`, `cost` | 推論計費，用 Kernel 自己重算的 token 數 |
| `directive_check` | `action_hash`, `verdict`, `rule?` | 指令判定：`forbid` / `judge` / `allow` |
| `intent` | `key`, `class`, `action_hash` | 跨越邊界的動作送出前的意圖 |
| `outcome` | `key`, `ok`, `detail` | 意圖的結果 |
| `needs_confirmation` | `key` | 續跑時無法確認是否已送達，等主人或雇主確認 |
| `tool_result` | `step`, `key`, `report` | 執行報告（exit code、signal、逾時、截斷、記憶體不足、輸出）的 JSON，在 blob |
| `observation` | `step`, `content` | 這一步給模型看的結果（blob）；失敗以 `[error] ` 開頭 |
| `steer` | `content` | 交辦者補充的指示（blob） |
| `snapshot` | `path`, `before?` | Kernel 寫檔前的內容（blob）；`before` 為空表示原本不存在 |
| `directive_state` | `kind`, `valid`, `version?`, `reason` | 讀到新版指令、指令無效或被撤銷 |
| `anchor` | `head`, `events`, `block` | 日誌雜湊錨定到鏈上（每 12 次心跳） |
| `external` | `source`, `content` | 注入的外部內容（不可信） |
| `failure` | `step`, `reason` | 失敗（指令禁止、防禦規則、推論失敗、無法重建輸入…） |
| `attribution` | `layer`, `earliest_step?` | 失敗歸因（PLAN §9.7.1） |
| `self_check` | `signal`, `decision?` | 任務自檢的規則訊號（JSON）或決定 |
| `delegated` | `child` | 這一步派出 fresh 子任務（`<父任務>.d<n>`，只有一層，和父任務共用工作目錄） |
| `delegate_result` | `child`, `status`, `summary`, `spent` | 子任務結束：消毒後的摘要（blob）、PASS／ISSUES／BLOCKED、花費（計入父任務）；父任務之後的上下文視為不可信 |
| `experience_used` | `ids`, `content` | 任務開始時放進上下文的經驗條目與段落（blob） |
| `experience_draft` | `id` | 任務結束時萃取的經驗草稿（試用） |
| `sleep` | `report`, `adopted`, `rejected`, `todo`, `bad_citations` | 睡眠反思與成長報告（blob） |
| `lesson_routed` | `id`, `route` | 正式的經驗依強度路由（`tool:<名稱>`、`playbook:<id>`、`directive`、`knowledge`） |
| `escalated` | `key`, `route`, `events` | 同類錯誤 30 天內出現在 3 個任務，自動升級成修改建議 |
| `decision_log` | `content`, `rows` | 由日誌推導的決策紀錄（blob） |
| `stage` | `name`, `report` | 認知循環的一個階段（understand、strategize、feasibility、directive、decision、plan、reflect、reflect-ledger、innovate）、Kernel 保管的驗收清單（acceptance：JSON，含每項的驗證方法、最近的結果與修改理由；最新一筆有效），以及遠期想像的後果表（foresight）與對象摘要（peer）的結果（blob） |
| `practice` | `ability`, `exercise`, `passed` | 學習議程的一次練習（任務成功且題目的檢查通過才算 passed） |
| `interaction` | `peer`, `outcome`, `amount`, `paid` | 與某個對象的一次往來（success、failure、bad_faith、suspect；金額與對方實際付出的）；`cache/peers.db` 由這些事件重建 |
| `finance` | `report`, `epoch`, `net`, `funded`, `withdrawn`, `own_net`, `spent`, `tighten` | 財務反思（睡眠時）：報告全文（blob）、當時的餘額 − 負債與主人累計的撥款、提領（下一次的起點）、這段期間自己的盈虧與推論花費；`tighten` 時下一天的主動額度減半 |
| `survival` | `level`, `runway_days`, `reasons`, `hibernate`, `balance`, `epoch`, `funded`, `withdrawn` | 生存監視器：等級（green、yellow、red）、續航、理由、冬眠；等級、冬眠或期數改變時記一筆（red 即 `survival_alert`） |
| `contribution` | `unit`, `kind`, `template` | 通過貢獻條件與前沿檢查、放進 `state/outbox/` 的訓練資料單元 |
| `hire` | `id`, `action`, `detail` | 按天雇用（PLAN §7.6）：`accepting`（理由）、`declined`、`active`、`report`（每日工作報告）、`ended` |
| `commission` | `id`, `action`, `detail` | 委託（PLAN §7.6）：承接方 `declined`、`accepting`（理由與 EV）、`working`（工作任務）、`delivering`、`failed`、`disputing`、`conceded`；委託方 `posting`（發布前 `id` 是 0）、`posted`、`received`、`approving`、`rejecting`；雙方 `closed`（結果） |
| `jury` | `case`, `action`, `detail`, `findings` | 陪審（PLAN §9.6.4）：`assigned`（開了陪審任務，`detail` 是任務）、`recused`（迴避，`detail` 是原因）、`verdict`（交出結論，`detail` 是選項、`findings` 是結論檔 blob）、`closed`（結案：自己的票與最終結論是否一致） |
| `genome_change` | `id`, `path`, `before`, `after`, `scope`, `reason` | 經過修正閘門的基因組修改 |
| `genome_review` | `id`, `verdict`, `detail` | 修改後的判斷：`kept` 或 `reverted` |
| `task_end` | `outcome` | 結果類型（下表） |

`task_end.outcome`：`success`、`abandoned`（判斷無法完成）、`steps_exhausted`、`budget_exhausted`、`directive_stopped`、`sandbox_unavailable`、`execution_error`、`cancelled`。

## Blob 儲存與「輸入可重建」

- 大段內容存在 `state/blobs/<前 2 碼>/<sha256>`（內容定址；讀取時驗證雜湊；寫入先寫暫存檔再改名）。
- 每次送出模型請求前（`model::record_request`）：每段內容寫進 blob → 寫入 `model_request` → **從日誌重建一次並比對**；不符就寫 `failure` 並拒絕送出（PLAN §10.4 的不變式）。裁決請求同樣遵守。
- 寫進日誌的是遮蔽 secret 之後、實際送出的內容。
- `borg log verify <events.jsonl>`：驗證雜湊鏈；同目錄有 `blobs/` 時也逐一重建每個模型請求。

## 重播（`borg_replay`）

任務狀態完全由日誌推導（`TaskState::load`）。重播對每一步：

1. 取出當時錄下的輸入；
2. 只用「這個請求之前」的事件重新推導任務狀態，並組出輸入（固定開頭沿用當時錄下的段落），比對是否與當時送出的**完全相同**；
3. 以目前的指令對錄下的行動再檢驗一次（不執行），列出當時與現在的判定。

回傳每一步的結果與 `first_divergence`（第一個無法重現的步驟）。

## 冪等鍵與續跑

- 冪等鍵 = `H("borg-idem-v1", task, step, action_hash)`；`action_hash` 是正規化後動作的 SHA-256（`Action::normalized_hash`）。
- 跨越邊界的動作：先寫 `intent`，再送出，送出後寫 `outcome`。
- 同一個鍵已有 `outcome`：直接採用，不再送出。
- 續跑時「有 `intent`、沒有 `outcome` 也沒有 `needs_confirmation`」的動作：
  - 對方支援冪等鍵 → 用同一個鍵重送；
  - 不支援 → 寫 `needs_confirmation`，不盲目重送。
- 鏈上交易的重複鍵在 `tx.idem_ttl`（30 天）內由協定去重（CHAIN.md）。

## 工具

```
borg log verify <events.jsonl>
```

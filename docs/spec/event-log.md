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
| `heartbeat` | — | 心跳 |
| `task_start` | `request_hash` | 任務開始 |
| `step` | `n` | 第 n 步 |
| `model_request` | `input_hash`, `model`, `locutus?` | 送進模型的請求（記雜湊與去向） |
| `infer` | `locutus`, `tokens_in`, `tokens_cached`, `tokens_out`, `cost` | Locutus 推論的計費，Kernel 自己重算 |
| `directive_check` | `action_hash`, `verdict`, `rule?` | 指令判定：`forbid` / `judge` / `allow` |
| `intent` | `key`, `class`, `action_hash` | 跨越邊界的動作送出前的意圖 |
| `outcome` | `key`, `ok`, `detail` | 意圖的結果 |
| `needs_confirmation` | `key` | 續跑時無法確認是否已送達，等主人或雇主確認 |
| `failure` | `step`, `reason` | 失敗 |
| `attribution` | `layer`, `earliest_step?` | 失敗歸因（PLAN §9.7.1） |
| `self_check` | `signal`, `decision?` | 任務自檢的規則訊號或決定（PLAN §6.1） |
| `task_end` | `outcome` | 結果類型（下表） |

`task_end.outcome`：`success`、`abandoned`（判斷無法完成）、`steps_exhausted`、`budget_exhausted`、`directive_stopped`、`sandbox_unavailable`、`execution_error`、`cancelled`。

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

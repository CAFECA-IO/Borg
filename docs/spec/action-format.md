# 行動格式

> 實作：`crates/borg-mind/src/action.rs`（模型輸出）、`crates/borg-types`（交給管線的動作）。設計依據：PLAN §3.1、§3.2。

## 模型輸出（`ModelAction`）

Locutus 以文法約束解碼產生，每一步一個 JSON 物件；Kernel 解析後再驗證一次。

| action | 欄位 | 說明 |
|---|---|---|
| `think` | `text` | 推理（唯讀） |
| `run` | `argv` 或 `shell`（恰好一個） | 預設 argv；需要 shell 語法時才給 `shell` |
| `write` | `path`, `content` | 寫檔（≤ 1,000,000 位元組） |
| `look` | `paths`, `check` | 看圖片或畫面並檢查（唯讀） |
| `recall` | `query` | 檢索記憶、知識與事件日誌（唯讀） |
| `ask_remote` | `question` | 這一步改用 Collective 模型 |
| `delegate` | `brief`, `tools`, `max_steps ≥ 1`, `budget` | 委派子任務 |
| `done` | `summary` | 結束任務 |

自由文字欄位不得為空白，上限 8,000 字元。

```json
{"action":"run","argv":["cargo","test"]}
{"action":"delegate","brief":"整理清單","max_steps":10,"budget":5000000}
```

## 管線動作（`Action`）

Kernel 把模型的行動（以及工具內部的每次能力呼叫）轉成 `Action` 交給行動管線：

```json
{"class":"send_out","name":"net.request","host":"api.example.org","payload_hash":"<64 hex>"}
```

| 欄位 | 說明 |
|---|---|
| `class` | 動作類別（見 directive-format.md） |
| `name` | `sys.exec`、`fs.write`、`fs.delete`、`net.request`、`chain.transfer`、`vinculum.commit`… |
| `argv` | `sys.exec` 的實際指令（shell 已解析） |
| `path` | 檔案路徑 |
| `host` | 網路主機 |
| `amount` | 金額（micro-nanite；1 nanite = 1,000,000） |
| `payload_hash` | 其他內容（請求本文、提交內容）的雜湊；不放原文 |

`Action::normalized_hash` 是動作 JSON 的 SHA-256，用於冪等鍵與重複偵測。

## 行動管線（`borg-exec`）

```
Action → 指令判定（directive_check）
       → forbid：停止
       → judge：依裁決組合詢問裁決者；任一不允許或信心不足 → 停止（failure）
       → 跨越邊界：冪等鍵已有結果 → 直接回傳；否則寫 intent
       → Provider::execute → outcome
```

續跑（`Pipeline::resume`）見 event-log.md「冪等鍵與續跑」。

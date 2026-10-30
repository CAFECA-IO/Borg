# borg_* RPC

> 實作：`crates/borg-rpc`（M1 後段）。設計依據：PLAN §11。這份是要實作的介面約定；目前尚未實作。

## 通道

- **JSON-RPC**：掛在鏈節點原有的 JSON-RPC 上（`borg_*` 命名空間），預設只綁 127.0.0.1。
- **libp2p**：請求與回應協定 `/borg/rpc/1.0`，傳送同樣的 JSON-RPC 訊息（CBOR 編碼）。
- 第一階段鏈節點為子程序：節點把 `borg_*` 請求經本機 Unix socket 轉給 `droned`；socket 只接受 `droned` 系統使用者（`SO_PEERCRED`）。

## 簽章

每個 `borg_*` 請求附上呼叫者私鑰對 `(method, H(params), ts, nonce)` 的簽章（secp256k1，與鏈上帳戶相同）；本機的 `borg` CLI 也一樣。依簽章者的地址判斷角色。

| 角色 | 判斷方式 | 範圍 |
|---|---|---|
| platform | 編譯進 Kernel 的平台公鑰 | 升級、裁罰、暫停／恢復、調閱事件 |
| owner | 帳戶登錄上的主人 | 交辦任務、Hive、暫停／恢復、注資、記憶／知識／工具 |
| employer | 有效 `Hire` 的雇主 | 只限雇用範圍內的任務方法與其事件 |
| host | 無主 drone 的宿主 | `borg_status` 的公開欄位 |
| user / peer | 其他人與其他 drone | 請求任務或對話（drone 可拒絕）、協作 |

## M1 要實作的方法

| 方法 | 參數 | 回傳 |
|---|---|---|
| `borg_status` | — | 生命狀態、nanite、身體狀態、目前議程（host 只看公開欄位） |
| `borg_createTask` | `request`, `budget?`, `max_steps?` | `task` id |
| `borg_getTask` | `task` | 狀態、進度（已完成子目標／總數）、預算用量、結果類型 |
| `borg_steerTask` | `task`, `text` | 因指令停止的任務回錯誤 |
| `borg_cancelTask` | `task` | — |
| `borg_events` | `since?`, `types?`, `task?`, `wait?`（≤ 60 秒） | 事件（格式見 event-log.md）；完整內容限 owner、platform |
| `borg_directives` | — | 目前的指令、版本、區塊高度（唯讀） |
| `borg_pause` / `borg_resume` | — | platform、owner |

其他方法（`borg_file*`、`borg_hive*`、`borg_vinculum*`、`borg_commission*`、`borg_genome*`、`borg_memory*`…）依 PLAN §11.3，隨所屬里程碑實作。

## 錯誤碼

| code | 意義 |
|---|---|
| -32001 | 簽章無效或過期 |
| -32002 | 角色無權呼叫 |
| -32003 | 被指令停止 |
| -32004 | 任務不存在 |
| -32005 | nanite 不足 |

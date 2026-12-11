# borg_* RPC

> 實作：`crates/borg-rpc`。設計依據：PLAN §11。

## 傳輸

| 通道 | 狀態 | 說明 |
|---|---|---|
| 本機 Unix socket | **M1 已實作** | `<root>/run/droned.sock`，權限 0600；只接受與 `droned` 同一個使用者（或 root）的連線（`SO_PEERCRED`）。一行一個 JSON-RPC 2.0 請求，一行一個回應 |
| 鏈節點 JSON-RPC 轉接 | 待鏈 C1 | 鏈節點把 `borg_*` 命名空間經上面的 Unix socket 轉給 `droned` |
| libp2p `/borg/rpc/1.0` | **已實作**（TCP + Noise + Yamux） | 同一組方法；CBOR 訊息內以 JSON 文字攜帶參數與結果 |
| HTTP 入口 | **已實作**（2026-12-08） | 給跑在容器或雲端的 drone：主人的服務從外面交辦任務。`POST /` 的本文是一個簽章的 JSON-RPC 請求（與 Unix socket 相同），只接受設定的角色（預設只有主人） |

## libp2p

- 節點金鑰就是 drone 的帳戶金鑰（secp256k1，`state/keys/drone.key`），節點 ID 由它導出（`droned id`）。
- Noise 在連線建立時驗證對方的節點 ID，所以這個通道的請求**不另外簽章**：由節點 ID 取出公鑰、導出地址，依地址判斷角色。
  只接受 secp256k1 金鑰的節點。
- 訊息：`{method, params_json}` → `{result_json?, error?}`（CBOR）。JSON 以文字攜帶，因為 `serde_json::Value` 經 CBOR 往返不精確。
- `droned.toml` 的 `[p2p] listen = ["/ip4/0.0.0.0/tcp/4001"]`；`borg --peer /ip4/…/tcp/4001/p2p/<節點 ID> status`。

## HTTP 入口

- `droned.toml` 的 `[http] listen = "0.0.0.0:8570"`（環境變數 `BORG_RPC_HTTP` 優先，容器部署用）、`roles = ["owner"]`。
- `POST /`，`content-type: application/json`，本文一個請求（最多 1 MiB），回應一個 JSON-RPC 回應（HTTP 200）。
  簽章、時間窗與 nonce 的檢查和 Unix socket 相同；呼叫者的角色不在 `roles` 裡時回 -32002，不執行任何方法。
- `GET /` 回說明與接受的角色；其他路徑 404。同時最多 32 個連線、30 秒逾時。
- 入口本身是明文 HTTP；對外要放在 TLS 反向代理後面（測試網：Caloud 的網域綁定）。簽章防止冒充與竄改，
  但請求內容（任務說明）在 TLS 之外是公開的。
- 命令列：`borg --url https://… task create "…"`（以 `<root>/owner.key` 簽章）。

## 簽章（Unix socket 與 HTTP 入口）

每個請求都要有 `auth`：

```json
{"jsonrpc":"2.0","id":1,"method":"borg_getTask","params":{"task":"t1-ab12cd"},
 "auth":{"addr":"0x7e5f…","ts":1793318400,"nonce":"<24 hex>","sig":"<130 hex>"}}
```

- 簽章內容：`H("borg-rpc-v1", method, H(params_json), ts, nonce)`，`H` 同事件日誌的長度前綴 SHA-256。
- `sig` 是 secp256k1 的可回復簽章（r ‖ s ‖ v，65 位元組）。伺服器回復出公鑰、導出 Ethereum 形式的地址，必須等於 `addr`。
- `ts` 與伺服器時間相差不超過 300 秒；同一地址的 `nonce` 在時間窗內只能用一次（防重放）。
- `borg key new` 產生金鑰；`droned init` 在沒有指定主人時產生 `<root>/owner.key`。

### 合約帳戶（ERC-1271，2026-12-10）

- 呼叫者的地址可以是 BorgChain 上的智能合約（例如主人的合約帳戶，`docs/decisions/2026-12-10-owner-contract-erc1271.md`）。
- `sig` 不是 `addr` 的 secp256k1 簽章時：若 `addr` 有角色（platform、owner、employer、host），droned 經自己的鏈節點 `eth_call`
  `addr.isValidSignature(bytes32 訊息摘要, bytes sig)`；回傳 `0x1626ba7e` 才接受。`sig` 是十六進位、長度 1～4096 位元組，格式由合約決定
  （例如 Passkey 的 WebAuthn 斷言、工作階段金鑰的簽章）。
- 沒有角色的地址不查鏈，回 `signature does not match the claimed address`。合約回退視為不接受（`ERC-1271` 錯誤）；鏈節點連不上回 `could not ask the contract`。
- 時間窗與 nonce 的檢查不變。droned 沒有設定 `[chain] url` 時不支援合約帳戶。
- 命令列：`borg --as <合約地址> …`（以 `owner.key` 簽章；合約要接受這把金鑰）。參考合約：`chain/contracts/src/BorgOwnerAccount.sol`。

## 角色

| 角色 | 判斷方式 |
|---|---|
| platform | 設定的平台地址（正式版為編譯進 Kernel 的平台公鑰） |
| owner | 帳戶登錄上的主人地址（或設定檔 `roles.owner`） |
| employer | 有效 `Hire` 的雇主（M6） |
| host | 無主 drone 的宿主 |
| user | 其他簽章者 |

## 方法（M1）

| 方法 | 參數 | 允許的角色 | 回傳 |
|---|---|---|---|
| `borg_status` | — | 全部（host、user 只看公開欄位） | `{role, status}` |
| `borg_createTask` | `request`, `max_steps?`, `budget?` | owner | `{task}` |
| `borg_getTask` | `task` | owner、platform | 任務檢視：步數、花費、結果類型、最後的動作與觀察、自檢訊號 |
| `borg_steerTask` | `task`, `text` | owner | 已結束或因指令停止的任務回錯誤 |
| `borg_cancelTask` | `task` | owner | 立即終止正在執行的指令，記錄 `cancelled` |
| `borg_events` | `since?`, `types?`, `task?`, `limit?`（≤1000）, `wait?`（≤60 秒長輪詢） | owner、platform | `{events, next}` |
| `borg_directives` | — | owner、platform | 平台與主人指令的版本、鏈高度、停擺原因 |
| `borg_pause` / `borg_resume` | — | owner、platform | — |
| `borg_replay` | `task`, `from_step?` | owner、platform | 重播報告（見 event-log.md） |

其他方法（`borg_file*`、`borg_hive*`、`borg_vinculum*`、`borg_commission*`、`borg_genome*`、`borg_memory*`…）依 PLAN §11.3，隨所屬里程碑實作。

## 錯誤碼

| code | 意義 |
|---|---|
| -32700 | 請求不是有效的 JSON |
| -32601 | 方法不存在 |
| -32602 | 參數錯誤 |
| -32001 | 未簽章、簽章無效、過期或重放 |
| -32002 | 角色無權呼叫 |
| -32003 | 被指令停止（含無指令停擺） |
| -32004 | 任務不存在 |
| -32005 | nanite 不足 |
| -32000 | 其他內部錯誤 |

## 對外：經 CAFECA 與主人對話（2026-12-10）

drone 是用戶端：以 `drone.key` 簽章呼叫 CAFECA 的 `POST /api/borg/drone`（CAFECA `docs/borg-drone-inbox.md`），簽章格式同上，
網域字串換成 `cafeca-drone-v1`（`auth::message_in`、`Key::sign_in`）。方法：`cafeca_inbox`（`since`、`wait` ≤ 25）、
`cafeca_reply`（`text` ≤ 4,000 字、`kind` = `reply`／`alert`、`reply_to`）。droned 的處理方式見 `docs/decisions/2026-12-10-cafeca-inbox.md`；
設定 `[cafeca] url` 或 `BORG_CAFECA_URL`；命令列 `droned init … --cafeca URL`、`droned cafeca URL|off`。
新的 drone 加入主人的配對方法（`cafeca_pair_open`、`cafeca_pair_wait`、`cafeca_pair_cancel`）見 `docs/spec/pairing.md`。


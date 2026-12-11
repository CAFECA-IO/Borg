# 配對：新的 drone 經發行者加入主人（規格）

> 第 1 版，2026-12-11。計畫：`docs/PAIRING-PLAN.md`（第 2 版）；決定：`docs/decisions/2026-12-11-pairing.md`。
> Borg 端的實作：`crates/borg-bin/src/pair.rs`（`droned pair`），測試 `crates/borg-bin/tests/pair.rs`。
> 這份規格給發行者（CAFECA）實作 §2–§4；§5 是 drone 的行為。

## 1. 流程

```
drone                                  發行者                                    主人
pair_open {owner}       ──────────────▶ 通知這位主人（系統通知、Email）  ────────▶ 同意（Passkey 簽 §4.2 的摘要）
pair_open {code_hash}   ──────────────▶ 建立配對；drone 顯示 QR  ◀──── 掃描 ──── 登入，配對頁送出 code
pair_wait（長輪詢）      ◀────────────── approved：owner、nullifier、credential
驗證憑證 → 鏈上 register → [cafeca] url → cafeca_reply「已加入：<label>」
```

主人的同意以發行者簽的主人身分憑證表達（CHAIN §4.3）；drone 自己送出登記交易。鏈上不記待配對的請求。

## 2. 請求

- 端點、格式、簽章與收件匣相同（`docs/spec/rpc.md`「經 CAFECA 與主人對話」）：`POST https://cafeca.io/api/borg/drone`，
  JSON-RPC 2.0 加 `auth`，以 drone 金鑰簽、網域字串 `cafeca-drone-v1`。
- 配對方法**不要求 drone 已是會員**：簽章只證明呼叫者持有這個 drone 地址的金鑰。
- 同一個配對只有開啟它的 drone（簽章地址相同）能 `pair_wait`、`pair_cancel`；其他 drone 回 -32011。

## 3. 方法

### 3.1 `cafeca_pair_open`

| 參數 | 型別 | 說明 |
|---|---|---|
| `owner` | 地址字串 | 方式 A。只接受主人合約地址（不分大小寫），不接受代稱、Email |
| `code_hash` | `0x` ＋ 64 個十六進位字元 | 方式 B。`keccak256(code)`，`code` 是 drone 產生的 16 個隨機位元組 |
| `label` | 字串 | drone 提供的名稱（例如主機名稱）；drone 送出前已去掉控制字元、截到 64 字 |
| `chain_id` | 整數 | drone 連的鏈；發行者服務的鏈不同時回 -32012 |

`owner` 與 `code_hash` 恰好給一個。回傳：

| 欄位 | 說明 |
|---|---|
| `pair` | 配對編號，不透明字串，≤ 128 字元，只用 `[A-Za-z0-9_-]`（放在網址的 `#` 之後） |
| `expires_at` | 期限（Unix 秒）：方式 A 7 天、方式 B 10 分鐘 |
| `url` | 方式 B 的配對頁（HTTPS，不含 `#`），例如 `https://cafeca.io/borg/pair` |

- **冪等**：同一隻 drone 對同一位主人已有待處理的配對時，回傳原本那一筆（同一個 `pair`、原本的期限），不再通知主人。
- `label` 不可信：發行者另外去掉網址，顯示時標示「由 drone 提供的名稱」，不得作為身分依據。
- 限速與上限（超過回 -32005）：每隻 drone 每小時 5 次、每個來源 IP 每小時 20 次且同時 20 個待處理、
  每位主人同時 10 個待處理、全站待處理上限（CAFECA 5,000）。主人拒絕後，同一隻 drone 對同一位主人 7 天內不再通知
  （`pair_open` 仍回傳一筆配對，到期為止都是 `pending`）。

### 3.2 `cafeca_pair_wait`

參數：`pair`、`wait`（秒，0–25；有結果就立即回傳）。回傳：

| `status` | 其他欄位 |
|---|---|
| `pending` | `expires_at` |
| `approved` | `owner`（主人合約地址）、`nullifier`（`0x` ＋ 64 hex）、`credential`（`0x` ＋ 130 hex，65 位元組簽章）、`chain_id`；第 2 版憑證另附 `expires_at`（§6） |
| `declined` | — |
| `expired` | — |

`approved` 之後同一個配對再 `pair_wait` 仍回傳同樣的內容，直到期限（drone 可能在收到前斷線）。

### 3.3 `cafeca_pair_cancel`

參數：`pair`。回傳 `{"ok": true}`。已核准的配對取消後，發行者不撤回已簽的憑證（drone 不會再拿它登記）。

### 3.4 錯誤碼

| 代碼 | 意思 |
|---|---|
| -32001 | 簽章錯誤（與收件匣相同） |
| -32005 | 配額或上限 |
| -32010 | `owner` 不是這個發行者的主人合約（方式 A） |
| -32011 | 配對不存在、已過期或已取消，或不是這隻 drone 開的 |
| -32012 | `chain_id` 不是發行者服務的鏈 |

## 4. 發行者端

### 4.1 方式 B 的連結與配對頁

- drone 顯示的連結：`<url>#p=<pair>&c=<code>`，`code` 以 RFC 4648 base32 編碼（小寫、不補 `=`，26 個字元）。
  `#` 之後的內容不會送到伺服器；配對頁以 JavaScript 讀取。
- 未登入時，配對頁把 `p`、`c` 暫存在這個分頁的 sessionStorage，登入完成後回到配對頁再送出；不放進登入網址的參數。
- 配對頁把 `pair` 與 `code`（base32 字串）送給發行者；發行者把 `code` 解成 16 個位元組，比對 `keccak256(code) == code_hash`。
  比對成功後這個配對綁定這位會員，其他會員再送 code 一律拒絕。
- 會員還沒有主人合約時，在配對頁先以這台裝置的 Passkey 建立，再同意配對。
- 顯示：drone 地址（頭尾各 4 碼）、`label`（標示由 drone 提供）、期限；按鈕「同意加入」「拒絕」。

### 4.2 同意

主人以 Passkey 簽署（不能只看登入狀態）：

```
keccak256("cafeca-borg-pair-approve" ‖ uint256(chainId) ‖ keccak256(utf8(pair)) ‖ drone(20) ‖ owner(20))
```

驗證通過後，發行者以既有的 `issueOwnerCredential` 簽
`credential_digest = keccak256("borg-owner-credential" ‖ uint256(chainId) ‖ drone(20) ‖ owner(20) ‖ nullifier(32))`
（第 2 版見 §6），把配對標為 `approved`，並把這隻 drone 加為會員的 drone（收件匣立即可用）。
既有規則照舊：每位會員每天最多 5 個憑證；同一隻 drone 已由其他會員申請過時拒絕。

### 4.3 通知、稽核、保存

- 方式 A：系統通知（小鈴鐺）連到「設定 → 區塊鏈智能代理」的待處理清單；有登記 Email 時另寄。不放進聊天的「智能代理」區。
- 稽核紀錄：開啟、同意、拒絕、取消、過期。
- 過期的配對刪除；配對結束（同意、拒絕或過期）後 30 天刪除 `label` 與請求紀錄。隱私權告知說明這兩項，以及 -32010 可讓人查詢某個地址是否為會員的主人合約。

## 5. drone 端（`droned pair`）

```
droned pair --chain-url URL [--root DIR] [--owner 0x…] [--url URL] [--label NAME] [--no-qr] [--confirm]
```

- 沒給 `--owner` 且在終端機上時先問「主人地址（直接 Enter 顯示 QR code）：」；沒有終端機就用 QR。
- 端點：`--url`，否則環境變數 `BORG_PAIR_URL`，否則 `https://cafeca.io/api/borg/drone`；只接受 HTTPS。
- 配對存在 `<root>/state/pair.json`（0600，含 code）；重啟後以 `pair_wait` 接續，過期才重開。
- 長輪詢 25 秒；連線錯誤從 5 秒起倍增到 5 分鐘再試；-32005 至少等 1 分鐘。
- `approved` 後驗證：`chain_id`（有給時）等於自己的鏈；以自己的鏈 ID、自己的地址、`owner`、`nullifier` 重算摘要、還原簽章者，
  簽章者必須是協定的發行者（`roles()`）或 `isIssuer` 為真；方式 A 的 `owner` 必須是自己請求的地址。任一項不符就停止，不登記。
- 方式 B：在終端機上（或 `--confirm`）先問「主人 0x7F8B…80f6 已同意，加入？[Y/n]」，回答 n 時 `pair_cancel`。
  沒有終端機時直接加入，並印出：
  `==== 已加入主人 0x…（以 QR 配對）。如果不是你，請到主人的 CAFECA 停止對話，或請平台改派 ====`
- 方式 A 被拒絕時結束（`drone.sh` 10 分鐘後再試；發行者 7 天內不再通知）；方式 B 被拒絕或過期時重新產生 QR。
- 加入後：與 `droned init --credential … --nullifier … --owner … --cafeca <url>` 相同（登記、有餘額時啟用），
  再送 `cafeca_reply`「已加入：<label>」（失敗不影響加入）。
- 容器：`deploy/caloud/drone/drone.sh` 在沒有設定檔也沒有 `CREDENTIAL` 時執行 `droned pair`（`OWNER`、`PAIR_URL`、`PAIR_LABEL`）。

## 6. 第 2 步（協定升級後）

- 憑證第 2 版：`keccak256("borg-owner-credential-v2" ‖ uint256(chainId) ‖ drone ‖ owner ‖ nullifier ‖ uint64(expiresAt))`，
  有效期 24 小時；`pair_wait` 的 `approved` 附 `expires_at`。`register` 接受兩版；新的 `claimOwner` 只接受第 2 版。
- 已登記的無主 drone 以 `claimOwner(owner, nullifier, expiresAt, credential)` 綁定主人。
- 發行者在鏈上的協定支援第 2 版後才改簽（以 `eth_call` 查詢，詳見協定升級時的說明）。

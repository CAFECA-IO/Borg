# 配對：新的 drone 經發行者加入主人（規格）

> 第 2 版（定案），2026-12-11。計畫：`docs/PAIRING-PLAN.md`；決定：`docs/decisions/2026-12-11-pairing.md`。
> Borg 端已實作：`crates/borg-bin/src/pair.rs`（`droned pair`）、協定 `claimOwner` 與第 2 版憑證（驗證者升級後生效）。
> 發行者（CAFECA）實作 §2–§5；§6 是 drone 的行為；§7 是測試向量；§8 是 CAFECA 的工作清單。

## 1. 流程

```
drone                                  發行者                                    主人
pair_open {owner}       ──────────────▶ 通知這位主人（系統通知、Email）  ────────▶ 同意（Passkey 簽 §5.2 的摘要）
pair_open {code_hash}   ──────────────▶ 建立配對；drone 顯示 QR  ◀──── 掃描 ──── 登入，配對頁送出 code
pair_wait（長輪詢）      ◀────────────── approved：owner、nullifier、credential
驗證憑證 → 新 drone：register；已登記的無主 drone：claimOwner → [cafeca] url → cafeca_reply「已加入：<label>」
```

主人的同意以發行者簽的主人身分憑證表達（CHAIN §4.3）；drone 自己送出鏈上交易。鏈上不記待配對的請求。

| 方式 | drone | 主人 |
|---|---|---|
| A. 主人地址 | `droned pair --owner 0x…`、容器的 `OWNER=0x…`，或在終端機提示時輸入 | CAFECA 系統通知 → 待處理清單 → Passkey 同意 |
| B. QR code | 不給地址（或在提示時直接 Enter），console／`docker logs` 顯示 QR | 手機掃描 → 登入 → 對照地址 → Passkey 同意 |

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

`owner` 與 `code_hash` 恰好給一個（兩個都給或都沒給回 -32602）。回傳：

| 欄位 | 說明 |
|---|---|
| `pair` | 配對編號，不透明字串，≤ 128 字元，只用 `[A-Za-z0-9_-]`（放在網址的 `#` 之後） |
| `expires_at` | 期限（Unix 秒）：方式 A 7 天、方式 B 10 分鐘 |
| `url` | 方式 B 必填：配對頁（HTTPS，不含 `#`），例如 `https://cafeca.io/borg/pair`；drone 不接受非 HTTPS 的配對頁 |

- **冪等**：同一隻 drone 對同一位主人已有待處理的配對時，回傳原本那一筆（同一個 `pair`、原本的期限），不再通知主人。
- `label` 不可信：發行者另外去掉網址，顯示時標示「由 drone 提供的名稱」，不得作為身分依據。
- **限速與上限**（超過回 -32005）：每隻 drone 每小時 5 次、每個來源 IP 每小時 20 次且同時 20 個待處理、
  每位主人同時 10 個待處理、全站待處理上限（CAFECA 5,000）。
- 主人拒絕後，同一隻 drone 對同一位主人 7 天內不再通知：這段期間 `pair_open` 仍回傳一筆配對，到期為止都是 `pending`。

### 3.2 `cafeca_pair_wait`

參數：`pair`、`wait`（秒，0–25；有結果就立即回傳）。回傳：

| `status` | 其他欄位 |
|---|---|
| `pending` | `expires_at` |
| `approved` | `owner`（主人合約地址）、`nullifier`（`0x` ＋ 64 hex）、`credential`（§4）、`chain_id`；第 2 版憑證另附 `expires_block` |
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
| -32010 | `owner` 不是這個發行者的主人合約（方式 A）；drone 提示改用 QR 或手動憑證 |
| -32011 | 配對不存在、已過期或已取消，或不是這隻 drone 開的 |
| -32012 | `chain_id` 不是發行者服務的鏈 |
| -32602 | 參數錯誤 |

## 4. 主人身分憑證

發行者的 secp256k1 金鑰（鏈上 `roles()` 的發行者，或 `setIssuer` 加入、`isIssuer` 為真）簽以下摘要（不加 EIP-191 前綴），
簽章 65 個位元組 `r ‖ s ‖ v`（`v` = 27／28）。`uint256` 與 `uint64` 都是大端序，地址 20 個位元組。

| 版本 | 摘要 | `credential` 欄位 |
|---|---|---|
| 1 | `keccak256("borg-owner-credential" ‖ uint256(chainId) ‖ drone ‖ owner ‖ nullifier)` | 65 個位元組（`0x` ＋ 130 hex） |
| 2 | `keccak256("borg-owner-credential-v2" ‖ uint256(chainId) ‖ drone ‖ owner ‖ nullifier ‖ uint64(expiresBlock))` | 73 個位元組：簽章 ＋ `uint64(expiresBlock)`（`0x` ＋ 146 hex） |

- **第 2 版的到期以區塊高度計**：區塊高度 > `expiresBlock` 後無效。協定在 precompile 內執行、拿不到區塊時間，所以用高度；
  BorgChain 每 6 秒一個區塊，24 小時 = 14,400 個區塊。發行者以 `eth_blockNumber` 取目前高度，簽 `expiresBlock = 目前高度 + 14400`。
- **何時改簽第 2 版**：`eth_call` 協定（`0x…b046`）的 `credentialVersion()`（selector `0x0a800c40`）回傳 2 之後，一律簽第 2 版；
  呼叫失敗（舊版協定）時簽第 1 版。
- 協定接受的版本：

| 呼叫 | 第 1 版 | 第 2 版 |
|---|---|---|
| `register(owner, nullifier, credential, nodeId)`（新 drone） | ✅ | ✅（73 個位元組） |
| `reassignOwner(drone, newOwner, nullifier, credential)`（平台） | ✅ | ✅（73 個位元組） |
| `claimOwner(owner, nullifier, expiresBlock, credential)`（已登記的無主 drone，selector `0xb4aa9280`） | ❌ | ✅（`credential` 只放 65 個位元組的簽章，`expiresBlock` 是參數） |

- `claimOwner` 只限 drone 本身送出、目前無主、沒有進行中的雇用；檢查與登記相同（憑證、封禁、每位主人每天新 drone 的上限），
  綁定後清掉控制者，事件 `OwnerClaimed(drone, ownerId)`。它是 drone 的免費系統交易。已有主人的 drone 仍只有平台能改派。
- 只接受第 2 版的原因：drone 之後若又變成無主（例如平台撤銷），不能拿很久以前的舊憑證綁回原主人。

## 5. 發行者端

### 5.1 方式 B 的連結與配對頁

- drone 顯示的連結：`<url>#p=<pair>&c=<code>`，`code` 以 RFC 4648 base32 編碼（小寫、不補 `=`，26 個字元）。
  `#` 之後的內容不會送到伺服器；配對頁以 JavaScript 讀取。
- 未登入時，配對頁把 `p`、`c` 暫存在這個分頁的 sessionStorage，登入完成後回到配對頁再送出；不放進登入網址的參數。
- 配對頁把 `pair` 與 `code`（base32 字串）送給發行者；發行者把 `code` 解成 16 個位元組，比對 `keccak256(code) == code_hash`。
  比對成功後這個配對綁定這位會員，其他會員再送 code 一律拒絕；code 錯誤每個配對最多 5 次，超過就作廢。
- 會員還沒有主人合約時，在配對頁先以這台裝置的 Passkey 建立，再同意配對；盡量合成一次 Passkey 確認。
- 顯示：drone 地址（頭尾各 4 碼，例如 `0x58f1…95af`）、`label`（標示由 drone 提供）、期限；按鈕「同意加入」「拒絕」。

### 5.2 同意

主人以 Passkey 簽署（不能只看登入狀態）：

```
keccak256("cafeca-borg-pair-approve" ‖ uint256(chainId) ‖ keccak256(utf8(pair)) ‖ drone(20) ‖ owner(20))
```

驗證通過後，發行者依 §4 簽憑證，把配對標為 `approved`，並把這隻 drone 加為會員的 drone（收件匣立即可用）。
既有規則照舊：每位會員每天最多 5 個憑證；同一隻 drone 已由其他會員申請過時拒絕。

### 5.3 通知、稽核、保存

- 方式 A：系統通知（小鈴鐺）連到「設定 → 區塊鏈智能代理」的待處理清單；有登記 Email 時另寄。不放進聊天的「智能代理」區。
- 稽核紀錄：開啟、同意、拒絕、取消、過期。
- 過期的配對刪除；配對結束（同意、拒絕或過期）後 30 天刪除 `label` 與請求紀錄。
  隱私權告知說明這兩項，以及 -32010 可讓人查詢某個地址是否為會員的主人合約（服務條款第六條之二不需修改）。

## 6. drone 端（`droned pair`，已實作）

```
droned pair [--chain-url URL] [--root DIR] [--owner 0x…] [--url URL] [--label NAME] [--no-qr] [--confirm] [--if-ownerless]
```

- 新 drone 要 `--chain-url`；已初始化的 drone 用設定檔的鏈。
- 沒給 `--owner` 且在終端機上時先問「主人地址（直接 Enter 顯示 QR code）：」；沒有終端機就用 QR。
- 端點：`--url`，否則環境變數 `BORG_PAIR_URL`，否則 `https://cafeca.io/api/borg/drone`；只接受 HTTPS。
- 配對存在 `<root>/state/pair.json`（0600，含 code）；重啟後以 `pair_wait` 接續，過期才重開。
- 長輪詢 25 秒；連線錯誤從 5 秒起倍增到 5 分鐘再試；-32005 至少等 1 分鐘。
- `approved` 後驗證，任一項不符就停止、不送交易：
  1. `chain_id`（有給時）等於自己的鏈；
  2. 以自己的鏈 ID、自己的地址、`owner`、`nullifier`（第 2 版加 `expiresBlock`）重算摘要、還原簽章者，簽章者必須是發行者（`roles()` 或 `isIssuer`）；
  3. 方式 A 的 `owner` 是自己請求的地址；
  4. 第 2 版還沒過期。
- 方式 B：在終端機上（或 `--confirm`）先問「主人 0x7F8B…80f6 已同意，加入？[Y/n]」，回答 n 時 `pair_cancel`。
  沒有終端機時直接加入，並印出：
  `==== 已加入主人 0x…（以 QR 配對）。如果不是你，請到主人的 CAFECA 停止對話，或請平台改派 ====`
- 方式 A 被拒絕時結束（容器 10 分鐘後再試；發行者 7 天內不再通知）；方式 B 被拒絕或過期時重新產生 QR。
- 新 drone：與 `droned init --credential … --nullifier … --owner … --cafeca <url>` 相同（登記、有餘額時啟用）。
- 已登記的無主 drone：只接受第 2 版，送 `claimOwner`，設定檔加上 `[cafeca] url`。執行中的 `droned run` 每分鐘讀鏈上的主人，
  一分鐘內換上新主人的 RPC 角色並開啟收件匣，不必重啟。已有主人時結束（`--if-ownerless` 時安靜結束）。
- 加入後送 `cafeca_reply`「已加入：<label>」（失敗不影響加入）。
- 容器（`borg-drone` 映像，`drone.sh`）：沒有設定檔也沒有 `CREDENTIAL` 時執行 `droned pair`（`OWNER`、`PAIR_URL`、`PAIR_LABEL`）；
  已初始化而有 `OWNER` 時在背景執行 `droned pair --if-ownerless`。

## 7. 測試向量

以 Borg 實作算出，並以獨立的 Python（pycryptodome、coincurve）驗證。

| 項目 | 值 |
|---|---|
| `code`（16 個位元組） | `000102030405060708090a0b0c0d0e0f` |
| base32（連結的 `c`） | `aaaqeayeaudaocajbifqydiob4` |
| `code_hash` | `0x01aec967ba5d2a807edd3fd8942c6f72c0c62961bfeb10c1f79c756f7294b0e3` |

憑證：`drone` = `0x58f1f31b2aced3c6934fafcb68980cf7563895af`、`owner` = `0x7f8b12baeb21702d3cab6cb271641f8252a180f6`、
`nullifier` = `0x050903daadd59a6433b58873efb158d676cfb2f0dc3088c88e5bbf10d3207a95`、`chainId` = 28221（開發鏈）。
簽章者是開發鏈的發行者 `0x70997970C51812dc3A010C7d01b50e0d17dc79C8`（公開的測試金鑰 `0x59c6995e998f97a5a0044966f0945389dc9e86dae88c7a8412f4603b6b78690d`，只能用於開發鏈）。

| 項目 | 值 |
|---|---|
| 第 1 版摘要 | `0x988dbb94487f8926bb30717e77bfb0bab7d6ad255f1711234864c378e2e697b9` |
| 第 1 版 `credential` | `0xdabf43ff026e7d0c25ed41c0f465fc873b723fbaf52f3037a753d8ae02758e3875e1c58f097e1f6c7e88090a78c626645b9055b207dbca764a99e6c5b2d1703a1b` |
| 第 2 版摘要（`expiresBlock` = 70000） | `0x2d2d4adfbf4b37cca023ff39eed651163a528498e257bf4f6c556650fd4a3ada` |
| 第 2 版 `credential` | `0x4deda639fdc644b02eb9867eed8d91ca54526eacbd7a040a3f2894ae29b672db755ef923e1be336c04c98da51be0c24e7a4c1bb0fc5796db776c648dfbbb55fc1b0000000000011170` |

同意摘要（§5.2；`chainId` = 28222 測試網、`pair` = `Zx81kQ2mP4`，drone、owner 同上）：
`0x390eaf02a40c6e72c6cbb8753b67bb91d2af87e1fae397ff4cc119fa27cc5936`。

產生方式：`borg-chain credential --drone … --owner … --nullifier … --chain-id 28221 [--expires-block 70000]`。

## 8. CAFECA 的工作清單

1. `cafeca_pair_open`、`cafeca_pair_wait`、`cafeca_pair_cancel`（§3），含冪等、四層限速、到期刪除與錯誤碼。
2. 配對頁 `/borg/pair`（§5.1）：讀 `#` 之後的 `p`、`c`，登入時以 sessionStorage 保留，必要時先建立主人合約。
3. Passkey 簽署同意摘要（§5.2）後簽憑證；把 drone 加為會員的 drone。
4. 方式 A 的系統通知、Email 與待處理清單（同意／拒絕）；拒絕後 7 天不再通知。
5. 依 `credentialVersion()` 切換第 1、2 版憑證（§4）；第 2 版 `expiresBlock = 目前高度 + 14400`，`pair_wait` 回傳 `expires_block`。
6. 稽核紀錄、資料保存與隱私權告知（§5.3）。
7. 以 §7 的測試向量驗證雜湊、base32 與簽章。

## 9. 待討論

- 測試網的協定升級（`claimOwner`、第 2 版憑證）時間：升級前 CAFECA 簽第 1 版即可，新 drone 的配對不受影響。
- 配對頁的網址與 deep link（App 內開啟）是否需要另外的路徑。
- -32010 的隱私權告知文字。

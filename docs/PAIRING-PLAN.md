# 配對：啟動 drone 時加入主人（計畫）

> 第 2 版，2026-12-11。依 CAFECA 的評估修訂（修訂摘要見文末）。主人 2026-12-11 指示依計畫執行，§7 五項採用建議
> （`docs/decisions/2026-12-11-pairing.md`）。規格：`docs/spec/pairing.md`。
> 相關：CHAIN §4.3（身份憑證、登記）、`docs/decisions/2026-12-10-cafeca-inbox.md`、
> `docs/decisions/2026-12-10-owner-contract-erc1271.md`、`deploy/caloud/drone/drone.sh`。

## 1. 目標

啟動一隻新的 drone 時，有兩種加入主人的方式：

| 方式 | drone 這邊 | 主人這邊 |
|---|---|---|
| A. 輸入主人地址 | 啟動時輸入（或 `OWNER=0x…`）主人合約地址 | 收到通知「drone 0x58f1…95af（客廳電腦）要加入」，以 Passkey 同意 |
| B. 掃 QR code | console 顯示 QR code（與網址、地址） | 手機掃描、登入、確認裝置、以 Passkey 同意 |

兩種方式完成後，drone 自動在鏈上登記為這位主人的 drone，並開啟與主人的對話（CAFECA 收件匣）。
不必再手動複製 `CREDENTIAL`、`NULLIFIER`、`OWNER` 重啟。

## 2. 現況

- 新 drone 要在鏈上登記，必須帶發行者簽的身分憑證：`credential_digest(chainId, drone, owner, nullifier)`（無主時 owner = 0）。
- CAFECA 是發行者：會員在「設定 → 區塊鏈智能代理」貼上 drone 地址，CAFECA 以會員的主人合約與 nullifier 簽憑證，給出 `docker run -e OWNER=… -e CREDENTIAL=… -e NULLIFIER=…` 指令。
  會員必須先以這台裝置的 Passkey 建立主人合約，才能申請憑證。
- `drone.sh` 沒有憑證時印出地址後 `sleep infinity`，等人帶著憑證重啟（P1 起改為配對）。
- 已登記的無主 drone（例如 Caloud 的 `drone`）只能由平台 `reassignOwner` 指定主人（CHAIN §4.3）。
- 憑證沒有到期時間：簽出後永遠可以拿來登記。

**主人的同意本來就是「發行者簽憑證」**：發行者驗過主人身分，憑證寫明 (drone, 主人)。drone 送出登記交易就是 drone 的同意。
所以配對不需要新的鏈上狀態，缺的是「drone 怎麼請求、主人在哪裡同意、憑證怎麼回到 drone」這段傳遞。

## 3. 設計：發行者當配對的中繼

```
drone                         發行者（CAFECA）                          主人（手機／瀏覽器）
  │ pair_open(owner=0x7F8B…)  ──▶ 找到主人合約對應的會員，發系統通知 ──▶  「drone 0x58f1…95af 要加入」
  │ pair_open(code_hash)      ──▶ 建立配對；QR 指向配對頁 ◀── 掃描 ──  登入（保留 code）、需要時先建立主人合約
  │                                                                  ◀── Passkey 簽署 (pair, drone, owner)
  │ pair_wait（長輪詢） ◀────── approved：owner、nullifier、credential（發行者簽）
  │ 自己驗證憑證 → 在鏈上 register(owner, nullifier, credential) → 開啟收件匣、送一則「已加入」
```

### 3.1 drone 對發行者的 API（`docs/spec/pairing.md`）

與收件匣同一個端點（`POST https://cafeca.io/api/borg/drone`）、同一種 drone 簽章（`auth`，網域字串 `cafeca-drone-v1`）。
差別是配對方法**不要求 drone 已是會員**（簽章只證明 drone 持有這把金鑰）。CAFECA 的端點目前已經是這樣：驗簽不檢查登記，登記檢查在收件匣方法內。

| 方法 | 參數 | 回傳 |
|---|---|---|
| `cafeca_pair_open` | `owner`（方式 A，**只接受主人合約地址**，不接受代稱）或 `code_hash`（方式 B，`keccak256(code)`）；`label`（≤ 64 字）；`chain_id` | `pair`（配對編號）、`expires_at`、方式 B 的 `url` |
| `cafeca_pair_wait` | `pair`、`wait`（≤ 25 秒） | `status`：`pending`／`approved`／`declined`／`expired`；`approved` 時附 `owner`、`nullifier`、`credential`（第二步起另附 `expires_at`，見 §3.5） |
| `cafeca_pair_cancel` | `pair` | — |

- **冪等**：同一隻 drone 對同一位主人（方式 A）已有待處理的配對時，`pair_open` 回傳原本那一筆，不再通知主人。drone 重啟後不會重複打擾主人。
- **錯誤碼**：-32010 這個地址不是發行者的主人（方式 A）、-32011 配對已過期或已取消、-32012 `chain_id` 不符、-32005 配額。
- **期限**：方式 A 7 天，方式 B 10 分鐘（逾期重開一個新的 QR）。過期的配對由發行者刪除，不留存。
- **限速**（drone 地址可以任意產生，不能只靠「每隻 drone」）：
  - 每隻 drone 每小時 5 次 `pair_open`；
  - 每個來源 IP 每小時 20 次 `pair_open`、同時最多 20 個待處理的配對；
  - 每位主人同時最多 10 個待處理的請求；主人拒絕後，同一隻 drone 7 天內不再通知；
  - 發行者全站待處理配對設上限（CAFECA 預設 5,000），超過時回 -32005。
- **`label` 是 drone 自己提供的文字，不可信任**：發行者限制 64 字、去掉控制字元與網址，顯示時標示「由 drone 提供的名稱」，不得作為身分依據。

#### 方式 A 與隱私

方式 A 讓任何人都能查詢「這個地址是不是發行者會員的主人合約」（-32010 與成功的差別）。
主人合約地址在第一隻 drone 登記後本來就會公開在鏈上（`accountOf` 回傳主人），所以額外洩漏的只有「已部署、還沒有 drone」的這段期間。
保留 -32010（drone 能立即改用 QR，體驗較好），並在發行者的隱私權告知說明。
發行者不得接受代稱或其他帳號識別作為 `owner`，否則會把代稱與主人合約連起來。

### 3.2 方式 B 的 QR code

- drone 產生 128 位元的一次性 `code`，只把 `keccak256(code)` 交給發行者。
- QR 內容：`https://cafeca.io/borg/pair#p=<pair>&c=<code 的 base32>`。code 放在 `#` 之後，不會出現在伺服器的存取紀錄；
  配對頁在使用者登入後才把 code 送出，發行者比對雜湊。一般手機相機掃了就會開啟 CAFECA。
- **登入時保留 code**：手機尚未登入時，配對頁先把 `p`、`c` 暫存在這個分頁（sessionStorage），登入完成後回到配對頁再送出；不放進登入網址的參數。
- console 以 Unicode 半格字元畫 QR（約 20 行，`qrcode` crate；亮色方塊印在深色終端機上），下方印網址、drone 地址與期限：

```
  █▀▀▀▀▀█ ▄▀ ▄█ █▀▀▀▀▀█
  █ ███ █ ▀█▄▀▄ █ ███ █      用手機掃描，把這隻 drone 加入你的帳號
  █ ▀▀▀ █ ▄▀█ ▀ █ ▀▀▀ █      或開啟 https://cafeca.io/borg/pair#p=…&c=…
  ▀▀▀▀▀▀▀ ▀ █ ▀ ▀▀▀▀▀▀▀      drone 0x58f1…95af（living-room-pc），10 分鐘內有效
  ...
```

- 配對頁顯示 drone 地址（頭尾各 4 碼）與 `label`，主人對照 console 上印的地址，避免掃到別人換上去的 QR。

### 3.3 drone 端（`borg-bin::pair`）

- 指令：`droned pair --chain-url URL [--owner 0x…] [--url URL] [--label NAME] [--no-qr] [--confirm]`，完成後等同帶憑證的 `droned init`。
  互動式終端機（TTY）且沒給 `--owner` 時，先問「主人地址（直接 Enter 顯示 QR code）：」。
- 配對編號寫入狀態檔；重啟後先以 `pair_wait` 接續原本的配對，過期才重開。
- 收到 `approved` 後**不直接相信發行者**：重算 `credential_digest`、還原簽章者、確認簽章者在鏈上的發行者清單裡（`roles()` 的發行者或 `isIssuer`）；
  方式 A 還要確認 `owner` 是自己請求的那位；`chain_id` 與自己連的鏈一致。通過才送 `register`。
- 方式 B：TTY 時先問「主人 0x7F8B…80f6 已同意，加入？[Y/n]」；沒有 TTY（容器）時直接加入（§7 第 3 項），並在紀錄中以醒目的區塊印出主人合約地址：
  ```
  ==== 已加入主人 0x7F8B…80f6（以 QR 配對）。如果不是你，請到主人的 CAFECA 停止對話，或請平台改派 ====
  ```
  `--confirm` 可強制詢問。
- 加入後：設定檔寫入 `[cafeca] url`（發行者就是 CAFECA 時），收件匣立即啟動，送一則 `cafeca_reply`「已加入：<label>」。
- `drone.sh`：沒有設定檔也沒有 `CREDENTIAL` 時，不再 `sleep infinity`，改成：
  有 `OWNER` → `droned pair --owner "$OWNER"`；否則 → `droned pair`（QR 印在 `docker logs`）。`PAIR_URL` 可換發行者。
- 測試：以假的發行者伺服器（同 `tests/cafeca.rs`）跑兩種方式、過期、拒絕、重啟後接續、偽造憑證（簽章者不在清單、主人不符、chain id 不符）。

### 3.4 發行者端（CAFECA 實作）

- `cafeca_pair_*` 三個方法與 §3.1 的限速、冪等、到期清理。
- **配對頁 `/borg/pair`**：
  - 未登入時保留 code、登入後回到配對頁（§3.2）。
  - 會員還沒有主人合約時，同一頁先以這台裝置的 Passkey 建立主人合約，再同意配對；盡量合成一次 Passkey 確認。
  - 顯示 drone 地址、`label`（標示由 drone 提供）、期限；按鈕「同意加入」「拒絕」。
- **同意＝主人以 Passkey 簽署**摘要 `keccak256("cafeca-borg-pair-approve" ‖ chainId ‖ pair ‖ drone ‖ owner)`，不能只靠登入狀態（編碼見規格 §4.2）。
  通過後 CAFECA 以既有的 `issueOwnerCredential` 簽 (drone, 主人合約, nullifier)，並把這隻 drone 加為會員的 drone（收件匣立即可用）。
  既有的規則照舊：每位會員每天最多 5 個憑證；同一隻 drone 已由其他會員申請過時拒絕。
- **方式 A 的通知**：放在 CAFECA 的系統通知（小鈴鐺），點進去到「設定 → 區塊鏈智能代理」的待處理清單同意或拒絕；有登記 Email 時另寄 Email。
  不放進聊天的「智能代理」區（那裡只放已經在對話的對象）。
- 主人不是會員時（方式 A 的地址找不到）回 -32010；droned 提示改用 QR，或向其他發行者取得憑證後用 `--credential`。
- 稽核紀錄：配對開啟、同意、拒絕、取消、過期。
- 隱私權告知：新增「drone 自行提供的名稱與配對請求；配對結束（同意、拒絕或過期）後 30 天刪除」。服務條款第六條之二不需修改。

### 3.5 已登記的無主 drone（第二步，要改協定）

Caloud 的 `drone` 這類已登記、無主的 drone，憑證到手後不能再 `register`。新增協定呼叫：

- `claimOwner(address owner, bytes32 nullifier, uint64 expiresAt, bytes credential)`：只限 drone 本身送出、目前無主、沒有進行中的雇用（`Hire`）；
  檢查與登記相同（憑證、封禁、每日新 drone 上限），寫入主人編號、清掉控制者，事件 `OwnerClaimed`。
- **憑證第 2 版，加上到期時間**（實作：到期以**區塊高度**計，因為協定在 precompile 內拿不到區塊時間；24 小時＝14,400 個區塊。定案的格式見規格 §4）：
  `credential_digest_v2 = keccak256("borg-owner-credential-v2" ‖ chainId ‖ drone ‖ owner ‖ nullifier ‖ uint64 expiresAt)`。
  - `claimOwner` 只接受第 2 版、且 `block.timestamp ≤ expiresAt`。否則 drone 之後若又變成無主（例如平台撤銷），可以拿很久以前的舊憑證綁回原主人，即使那位會員已經刪除帳號。
  - `register` 同時接受第 1 版（相容）與第 2 版；發行者在協定升級後改簽第 2 版，有效期 24 小時（配對核准後 drone 會立即登記）。
  - CAFECA 的 `issueOwnerCredential` 依鏈上版本切換，`cafeca_pair_wait` 回傳 `expires_at`。
- 已有主人的 drone 仍只有平台能改派（CHAIN §4.3 不變）。
- droned 每次心跳重讀主人：主人改變時，RPC 角色、收件匣跟著換，不必重啟。

## 4. 安全

| 風險 | 處理 |
|---|---|
| 別人把 drone 綁到自己名下 | 綁定需要發行者對 (drone, 主人) 的簽章＋drone 自己送出；drone 驗證簽章者、主人與 chain id |
| 主人的登入被盜用來同意配對 | 同意要以 Passkey 簽署這筆配對，不只看登入狀態 |
| QR 外流（截圖、容器紀錄） | code 一次性、10 分鐘；能看到 console 或容器紀錄的人，本來就能控制這台機器；TTY 時加入前要確認；容器內加入後醒目印出主人，主人可立即停止對話或請平台改派 |
| 掃到別人的 QR（被換掉） | 配對頁顯示 drone 地址與名稱，和 console 對照 |
| 大量產生 drone 金鑰灌爆配對 | 除了每隻 drone 的次數，另限每個 IP、每位主人、全站的待處理數量；過期即刪除 |
| 方式 A 騷擾主人 | `pair_open` 冪等；每位主人最多 10 個待處理；拒絕後同一隻 drone 7 天內不再通知 |
| 方式 A 被用來查詢會員身分 | 只接受主人合約地址，不接受代稱；-32010 的影響與說明見 §3.1 |
| `label` 冒充官方或夾帶連結 | 限長、去掉網址與控制字元、標示「由 drone 提供」 |
| 舊憑證被重複使用 | 第 2 版憑證有到期時間；`claimOwner` 只接受第 2 版 |
| 發行者被冒充 | drone 只接受鏈上發行者清單裡的簽章；端點固定 HTTPS |

## 5. 不做的

- 不在鏈上記錄「待配對」的請求（傳遞交給發行者；鏈上只有結果）。
- 主人之間轉移 drone、同時屬於多位主人。
- 非 CAFECA 發行者的配對頁（API 是公開規格，其他發行者可以照做）。
- 以代稱或 Email 指定主人。

## 6. 工作與時程

| 步驟 | 內容 | 估計 | 依賴 | 狀態 |
|---|---|---|---|---|
| P1 | `docs/spec/pairing.md`；`borg-bin::pair`（兩種方式、QR、狀態檔接續、憑證驗證、登記、收件匣）；`drone.sh`；測試 | 2.5 天 | — | ✅ 2026-12-11 |
| P1' | CAFECA：三個方法與限速、配對頁（登入保留 code、建立主人合約、Passkey 同意）、系統通知與待處理清單、稽核、隱私權告知、測試 | 2 天 | P1 的規格 | 待 CAFECA |
| P2 | 協定 `claimOwner`、憑證第 2 版、droned 執行中換主人；CHAIN 版本、驗證者升級；CAFECA 改簽第 2 版 | 2.5 天 | 主人同意改協定（已同意） | ◐ 驗證者已升級（0011f44，2026-12-11）；待 Caloud 節點 c061、CAFECA |
| P3 | 測試網：新映像、Caloud 的 `drone` 改用 `claimOwner`、以實機跑兩種方式 | 0.5 天 | P1'、P2 | ⏳ |

## 7. 主人的決定（2026-12-11，採用建議）

| # | 項目 | 決定 |
|---|---|---|
| 1 | 配對的中繼用發行者（CAFECA），鏈上不記待配對的請求 | 同意 |
| 2 | 第二步的協定修改：無主的 drone 可以自己以憑證綁定主人（目前只有平台能改派） | 同意，條件是 `claimOwner` 只接受有到期時間的第 2 版憑證（§3.5）；驗證者升級前另行確認 |
| 3 | 容器（沒有 TTY）裡以 QR 配對時，主人同意後直接加入，不在 drone 端再確認 | 同意；加入後醒目印出主人合約，主人可立即停止對話或請平台改派 |
| 4 | 方式 A 只支援 CAFECA 的主人；其他主人用 QR 或手動憑證 | 同意，且只接受主人合約地址，不接受代稱 |
| 5 | 方式 A 對非會員地址回 -32010（會讓人能查詢地址是否為會員的主人合約） | 保留 -32010，並在隱私權告知說明 |

## 修訂摘要（第 2 版）

- §3.1：限速改為 drone、IP、主人、全站四層；`pair_open` 冪等；過期即刪除；新增 -32012；`owner` 只接受主人合約地址；`label` 視為不可信。
- §3.2：未登入時以 sessionStorage 保留 code。
- §3.3：狀態檔接續配對、驗證 chain id、容器內加入後醒目印出主人。
- §3.4：同意需以 Passkey 簽署配對摘要；沒有主人合約時在配對頁先建立；方式 A 的通知走系統通知；稽核與隱私權告知。
- §3.5：憑證第 2 版加入到期時間，`claimOwner` 只接受第 2 版。
- §4、§6、§7：補上對應的風險、時程（P1' 2 天、P2 2.5 天）與第 5 項決定。

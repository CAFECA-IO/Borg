# 配對：啟動 drone 時加入主人（規劃）

> 草案，2026-12-11，待主人決定 §7。相關：CHAIN §4.3（身份憑證、登記）、`docs/decisions/2026-12-10-cafeca-inbox.md`、
> `docs/decisions/2026-12-10-owner-contract-erc1271.md`、`deploy/caloud/drone/drone.sh`。

## 1. 目標

啟動一隻新的 drone 時，有兩種加入主人的方式：

| 方式 | drone 這邊 | 主人這邊 |
|---|---|---|
| A. 輸入主人地址 | 啟動時輸入（或 `OWNER=0x…`）主人地址 | 收到通知「drone 0x58f1…95af（客廳電腦）要加入」，按同意 |
| B. 掃 QR code | console 顯示 QR code（與網址、地址） | 手機掃描、登入、確認裝置、同意 |

兩種方式完成後，drone 自動在鏈上登記為這位主人的 drone，並開啟與主人的對話（CAFECA 收件匣）。
不必再手動複製 `CREDENTIAL`、`NULLIFIER`、`OWNER` 重啟。

## 2. 現況

- 新 drone 要在鏈上登記，必須帶發行者簽的身分憑證：`credential_digest(chainId, drone, owner, nullifier)`（無主時 owner = 0）。
- CAFECA 是發行者：會員在「設定 → Borg drone」貼上 drone 地址，CAFECA 以會員的主人合約與 nullifier 簽憑證，給出 `docker run -e OWNER=… -e CREDENTIAL=… -e NULLIFIER=…` 指令。
- `drone.sh` 沒有憑證時印出地址後 `sleep infinity`，等人帶著憑證重啟。
- 已登記的無主 drone（例如 Caloud 的 `drone`）只能由平台 `reassignOwner` 指定主人（CHAIN §4.3）。

**主人的同意本來就是「發行者簽憑證」**：發行者驗過主人身分，憑證寫明 (drone, 主人)。drone 送出登記交易就是 drone 的同意。
所以配對不需要新的鏈上狀態，缺的是「drone 怎麼請求、主人在哪裡同意、憑證怎麼回到 drone」這段傳遞。

## 3. 設計：發行者當配對的中繼

```
drone                         發行者（CAFECA）                          主人（手機／瀏覽器）
  │ pair_open(owner=0x7F8B…)  ──▶ 找到主人合約對應的會員，發通知 ──────▶  「drone 0x58f1…95af 要加入」
  │ pair_open(code_hash)      ──▶ 建立配對；QR 指向配對頁 ◀── 掃描 ──  登入、送出 QR 裡的 code
  │                                                                  ◀── Passkey 同意
  │ pair_wait（長輪詢） ◀────── approved：owner、nullifier、credential（發行者簽）
  │ 自己驗證憑證 → 在鏈上 register(owner, nullifier, credential) → 開啟收件匣、送一則「已加入」
```

### 3.1 drone 對發行者的 API（新增 `docs/spec/pairing.md`）

與收件匣同一個端點（`POST https://cafeca.io/api/borg/drone`）、同一種 drone 簽章（`auth`，網域字串 `cafeca-drone-v1`）。
差別是配對方法**不要求 drone 已是會員**（簽章只證明 drone 持有這把金鑰）。

| 方法 | 參數 | 回傳 |
|---|---|---|
| `cafeca_pair_open` | `owner`（方式 A）或 `code_hash`（方式 B，`keccak256(code)`）；`label`（≤ 64 字，例如主機名稱）；`chain_id` | `pair`（配對編號）、`expires_at`、方式 B 的 `url` |
| `cafeca_pair_wait` | `pair`、`wait`（≤ 25 秒） | `status`：`pending`／`approved`／`declined`／`expired`；`approved` 時附 `owner`、`nullifier`、`credential` |
| `cafeca_pair_cancel` | `pair` | — |

錯誤碼：-32010 這個地址不是發行者的主人（方式 A）、-32011 配對已過期或已取消、-32005 配額。
期限：方式 A 7 天，方式 B 10 分鐘（逾期重開一個新的 QR）。限速：每隻 drone 每小時 5 次 `pair_open`；每位主人同時最多 10 個待處理的請求。

### 3.2 方式 B 的 QR code

- drone 產生 128 位元的一次性 `code`，只把 `keccak256(code)` 交給發行者。
- QR 內容：`https://cafeca.io/borg/pair#p=<pair>&c=<code 的 base32>`。code 放在 `#` 之後，不會出現在伺服器的存取紀錄；
  配對頁在使用者登入後才把 code 送出，發行者比對雜湊。一般手機相機掃了就會開啟 CAFECA。
- console 以 Unicode 半格字元畫 QR（約 20 行，`qrcode` crate），下方印網址、drone 地址與期限：

```
  █▀▀▀▀▀█ ▄▀ ▄█ █▀▀▀▀▀█
  █ ███ █ ▀█▄▀▄ █ ███ █      用手機掃描，把這隻 drone 加入你的帳號
  █ ▀▀▀ █ ▄▀█ ▀ █ ▀▀▀ █      或開啟 https://cafeca.io/borg/pair#p=…&c=…
  ▀▀▀▀▀▀▀ ▀ █ ▀ ▀▀▀▀▀▀▀      drone 0x58f1…95af（living-room-pc），10 分鐘內有效
  ...
```

- 配對頁顯示 drone 地址（頭尾各 4 碼）與 `label`，主人對照 console 上印的地址，避免掃到別人換上去的 QR。

### 3.3 drone 端（`borg-bin::pair`）

- 指令：`droned pair [--owner 0x…] [--url URL] [--label NAME] [--no-qr] [--confirm]`，完成後等同帶憑證的 `droned init`。
  互動式終端機（TTY）且沒給 `--owner` 時，先問「主人地址（直接 Enter 顯示 QR code）：」。
- 收到 `approved` 後**不直接相信發行者**：重算 `credential_digest`、還原簽章者、確認簽章者在鏈上的發行者清單裡（`roles()` 的發行者或 `isIssuer`）；
  方式 A 還要確認 `owner` 是自己請求的那位。通過才送 `register`。
- 方式 B：TTY 時先問「主人 0x7F8B…80f6 已同意，加入？[Y/n]」；沒有 TTY（容器）時直接加入並印在紀錄裡（`--confirm` 可強制詢問）。
- 加入後：設定檔寫入 `[cafeca] url`（發行者就是 CAFECA 時），收件匣立即啟動，送一則 `cafeca_reply`「已加入：<label>」。
- `drone.sh`：沒有設定檔也沒有 `CREDENTIAL` 時，不再 `sleep infinity`，改成：
  有 `OWNER` → `droned pair --owner "$OWNER"`；否則 → `droned pair`（QR 印在 `docker logs`）。`PAIR_URL` 可換發行者。
- 測試：以假的發行者伺服器（同 `tests/cafeca.rs`）跑兩種方式、過期、拒絕、偽造憑證（簽章者不在清單、主人不符）。

### 3.4 發行者端（CAFECA 實作）

- `cafeca_pair_*` 三個方法；配對頁 `/borg/pair`；方式 A 的通知（站內、Email／推播）與待處理清單（同意／拒絕）。
- 同意＝主人以 Passkey 確認，CAFECA 用既有的 `issueOwnerCredential` 簽 (drone, 主人合約, nullifier)，並把這隻 drone 加為會員的 drone（收件匣立即可用）。
- 主人不是會員時（方式 A 的地址找不到）回 -32010；droned 提示改用 QR，或向其他發行者取得憑證後用 `--credential`。

### 3.5 已登記的無主 drone（第二步，要改協定）

Caloud 的 `drone` 這類已登記、無主的 drone，憑證到手後不能再 `register`。新增協定呼叫：

- `claimOwner(address owner, bytes32 nullifier, bytes credential)`：只限 drone 本身送出、目前無主、沒有進行中的雇用（`Hire`）；
  檢查與登記相同（憑證、封禁、每日新 drone 上限），寫入主人編號、清掉控制者，事件 `OwnerClaimed`。
- 已有主人的 drone 仍只有平台能改派（CHAIN §4.3 不變）。
- droned 每次心跳重讀主人：主人改變時，RPC 角色、收件匣跟著換，不必重啟。

## 4. 安全

| 風險 | 處理 |
|---|---|
| 別人把 drone 綁到自己名下 | 綁定需要發行者對 (drone, 主人) 的簽章＋drone 自己送出；drone 驗證簽章者與主人 |
| QR 外流（截圖、容器紀錄） | code 一次性、10 分鐘；能看到 console 或容器紀錄的人，本來就能控制這台機器；TTY 時加入前要確認；主人隨時可以要求平台改派 |
| 掃到別人的 QR（被換掉） | 配對頁顯示 drone 地址與名稱，和 console 對照 |
| 方式 A 被大量請求騷擾 | 每位主人最多 10 個待處理、每隻 drone 每小時 5 次；拒絕後同一隻 drone 7 天內不再通知 |
| 發行者被冒充 | drone 只接受鏈上發行者清單裡的簽章；端點固定 HTTPS |

## 5. 不做的

- 不在鏈上記錄「待配對」的請求（傳遞交給發行者；鏈上只有結果）。
- 主人之間轉移 drone、同時屬於多位主人。
- 非 CAFECA 發行者的配對頁（API 是公開規格，其他發行者可以照做）。

## 6. 工作與時程

| 步驟 | 內容 | 估計 | 依賴 |
|---|---|---|---|
| P1 | `docs/spec/pairing.md`；`borg-bin::pair`（兩種方式、QR、憑證驗證、登記、收件匣）；`drone.sh`；測試 | 2.5 天 | — |
| P1' | CAFECA：三個方法、配對頁、通知、待處理清單 | CAFECA | P1 的規格 |
| P2 | 協定 `claimOwner`、droned 執行中換主人；CHAIN 版本、驗證者升級 | 2 天 | 主人同意改協定 |
| P3 | 測試網：新映像、Caloud 的 `drone` 改用 `claimOwner`、以實機跑兩種方式 | 0.5 天 | P1'、P2 |

## 7. 待主人決定

1. 配對的中繼用發行者（CAFECA），鏈上不記待配對的請求（建議）。
2. 第二步的協定修改：無主的 drone 可以自己以憑證綁定主人（目前只有平台能改派）。
3. 容器（沒有 TTY）裡以 QR 配對時，主人同意後直接加入，不在 drone 端再確認（建議；TTY 時會確認）。
4. 方式 A 只支援 CAFECA 的主人；其他主人用 QR 或手動憑證。

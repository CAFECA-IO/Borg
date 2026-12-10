# 主人可以是 BorgChain 上的智能合約（ERC-1271）（2026-12-10）

> 背景：CAFECA App 要讓主人與自己的 drone 對話（https://github.com/CAFECA-IO/cafeca 的分析，2026-12-10）。
> CAFECA 的使用者只有 Passkey（P-256），沒有 secp256k1 私鑰；drone 的 RPC 原本只認主人地址的 secp256k1 簽章。
> 評估了兩個做法：A. drone 直接驗 Passkey（加工作階段權杖）；B. 主人地址是合約，drone 以 ERC-1271 問合約。

**決定：採用 B。** 主人登錄的地址可以是 BorgChain 上的智能合約；合約自己決定接受哪些簽章（Passkey、工作階段金鑰…）。

## 內容

1. **RPC 驗簽**（`borg-rpc`，`docs/spec/rpc.md`）：簽章不是 `addr` 的 secp256k1 簽章時，若 `addr` 有角色（主人、平台、雇主、宿主），
   droned 經自己連的鏈節點 `eth_call` `addr.isValidSignature(訊息摘要, sig)`，回傳 `0x1626ba7e` 才接受。`sig` 長度不限（上限 4 KiB）。
   沒有角色的地址不查鏈（不讓任何人都能讓 drone 去查鏈）。合約回退（revert）視為不接受；鏈節點連不上時回錯誤、下次重連。
2. **`borg` CLI**：`--as <合約地址>`，以 `owner.key`（合約接受的工作階段金鑰）簽、宣稱合約的地址。
3. **協定**（共識修改，CHAIN §4.3）：
   - `fund(address drone) payable`：把附帶的 nanite 轉給 drone；呼叫者（`msg.sender`）是現任主人或平台時計入 `fundingOf` 的撥款。
     原本撥款只認交易的送出者轉帳，合約錢包轉的不算。
   - 協定只有 `fund` 收 nanite。檢查改到 view 之前：原本附帶 nanite 呼叫 view 會成功，nanite 留在協定帳戶裡。
   - 其他主人操作（主人指令、花費上限、作為控制者 `transferFrom`、`setController`）本來就以直接呼叫者判斷，合約呼叫就能用，不必改。
4. **參考合約** `chain/contracts/src/BorgOwnerAccount.sol`：
   - Passkey（WebAuthn，以 P256VERIFY precompile 0x100 驗；BorgChain 自 Osaka 起啟用）控制帳戶，簽 RPC 請求與 `execute`；
   - 工作階段金鑰（secp256k1，有到期時間）只簽 RPC 請求、不能 `execute`；主人在合約撤銷，所有 drone 立即生效；
   - `execute` 由 Passkey 簽、任何人代送（代送者付手續費），nonce 防重放；新增或移除 Passkey、工作階段金鑰都經 `execute` 呼叫自己。
   CAFECA 可以照用或依它改寫；drone 只依賴 ERC-1271。

## 理由

- 一次撤銷、全部 drone 生效：遺失裝置、換 Passkey、撤銷 CAFECA 持有的工作階段金鑰都在合約裡做。
- 不限 CAFECA：任何智能錢包都能當主人。
- 鏈上的主人操作也能做（方案 A 只解決 RPC）。
- BorgChain 已有 P-256 precompile，鏈上驗 Passkey 的成本低。

## 代價與待辦

- **與 CAFECA v2 計畫（`docs/borgchain-caloud-plan.md` I-1「鏈只承載證明、不承載身分」）衝突**：CAFECA 要為主人在 BorgChain 建合約帳戶。由 CAFECA 決定範圍（例如只為 drone 主人建）。
- 合約錢包的交易需要代送者（BorgChain 沒有 ERC-4337）：CAFECA 的伺服器代送、付 nanite。
- 協定修改（`fund`、附帶 nanite 的檢查）要換驗證者的執行檔才生效：**換測試網前需主人同意**。
- 對話本身（訊息對應到任務與事件、通知）在 CAFECA 端做；drone 端不變（`borg_createTask`、`borg_steerTask`、`borg_events`）。

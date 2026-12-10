# 經 CAFECA 登記主人、與主人對話（2026-12-10）

> 依據：CAFECA `docs/borg-drone-inbox.md`、`docs/architecture.md` §6.1（ADR-15）；Borg 端的主人合約帳戶：`2026-12-10-owner-contract-erc1271.md`。

## 登記主人

1. 主人在 drone 上執行 `droned key`，取得 drone 地址。
2. 在 CAFECA 申請主人身分憑證（限完成實名 L2 的會員）：CAFECA 為會員建主人合約（ERC-1271，Passkey 控制），
   以發行者金鑰簽 `credential_digest(chainId, drone, 主人合約, nullifier)`，給出 `droned init` 指令。
3. `droned init --owner <主人合約> --chain devnet --chain-url <RPC> --credential … --nullifier … --cafeca https://cafeca.io/api/borg/drone`：
   drone 以憑證在鏈上登記（主人＝主人合約），並開啟 CAFECA 對話。
   已初始化的 drone 用 `droned cafeca <URL>`（`off` 停用）；換主人仍要平台的 `reassignOwner`。
   容器（`borg-drone` 映像 c057 起）：`-e OWNER=… -e CREDENTIAL=… -e NULLIFIER=… -e BORG_CAFECA_URL=…`，第一次啟動自動做以上的事（`deploy/caloud/README.md`）。
4. **前提**：平台以 `borg-chain admin issuer <CAFECA 的發行者地址>` 把 CAFECA 加進發行者清單，憑證才有效。

## 與主人對話（`borg-bin::cafeca`）

- CAFECA 不連到 drone：droned 以 `drone.key` 簽章（與 `borg_*` 請求同格式，網域字串 `cafeca-drone-v1`），
  長輪詢 `cafeca_inbox`（25 秒），以 `cafeca_reply` 回覆。drone 不必對外開放網址。簽章訊息與 CAFECA 的實作以測試向量對過。
- 每則主人訊息是一個主人任務（`from = "owner"`，`owner_private` 規則照舊）；上一則的任務還在跑時，新訊息改為補充指示（steer），
  任務結束時回覆最後那則訊息。回覆是任務 `done` 的摘要，沒有摘要時是結果與最後的觀察（最多 4,000 字）。
- 生存警戒轉為紅色時送一則 `kind = "alert"`（CAFECA 每小時最多 2 則；超過就略過，等下次變化）。
- 進度（游標、進行中的任務、警戒狀態）存在 `<state>/cafeca.json`，重啟不重複、不遺漏。
- 設定：`[cafeca] url`，環境變數 `BORG_CAFECA_URL` 優先（容器）。CAFECA 回 -32002（不是會員的 drone 或已停止對話）時每 10 分鐘再試；其他錯誤指數退避（最長 5 分鐘）。

## 給 CAFECA 的建議

- `issueOwnerCredential` 產生的指令加上 `--cafeca https://<CAFECA 網域>/api/borg/drone`，drone 才會來取訊息。
- 主人合約地址是 Borg 的主人角色：主人也能以 Passkey 或工作階段金鑰直接呼叫 drone 的 RPC（ERC-1271），不經 CAFECA。

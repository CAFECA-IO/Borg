# 測試網上的完整貢獻流程（2026-11-20）

> M5。主人同意後在測試網執行：平台指令 v1、主人憑證、撥款、.147 上的 drone（`/home/borgeval/drone-t`，borgeval 帳號）。

## 設定

- 平台：以 .147 的平台金鑰簽署並發布平台指令 v1（`docs/spec/examples/platform.toml`）；以發行者金鑰簽主人憑證；撥 200 nanite。
- drone `0xeb8f…134c`（主人 `0x257f…9a44`），`droned init --credential --nullifier` 登記並啟動；Kernel 依鏈 id 28222 採用測試網的平台根地址，平台指令 v1 驗證通過。
- Locutus：.147 的 L1（libp2p，營運者 `0xb0af…e9d7`，Qwen3.8，也是鏈上登記的 Collective 模型）做行動與前沿檢查；同一台 Strata 的 HTTP 端點只當裁決者（`judge_only`）。

## 結果

| 步驟 | 結果 |
|---|---|
| 任務（模型自己寫單元、`tool contribute`） | 第 5 次任務通過：單元 `611923c2…`，問題「Borg 測試網的鏈編號換成十進位後是多少？」，答案 28222，檢查 `grep -F 28222` |
| 前沿檢查（真模型） | 6 次詢問都答不出（信心 0–0.35）→ `frontier`；本機問了 2 個 Collective Locutus（L1 與同一個 Strata 的 HTTP），只有 L1 有營運者地址 |
| `droned unit submit` | 承諾 → 鏈上指定的 Locutus 只有 `0xb0af…`（服務 Collective 模型的只有 1 個，降級）→ 與問過的相同 → 推送到 `borg://0xeb8f…/dataset` → `claimFrontier` 成功 |
| 鏈上 | `unitClaim`：貢獻者 `0xeb8f…`、提交 `17da9947…`；`unitFrontier`：模板與紀錄雜湊、`asked = 1`、補助 0（測試網的推論免費）；第 11 期得分 2 個半分（1 分） |

## 過程中發現並修正

- **droned 等 Locutus 回覆只等 10 秒**（Pool 的預設），Strata 按需啟動約 60 秒、長上下文也要幾十秒，前幾步都逾時並進入冷卻。新增 `locutus_timeout_s`（預設 300）。
- **droned 的設定不能直接寫 libp2p 的 Locutus**（只能從鏈上探索，而測試網沒有免費模式）。`[[locutus]]` 的 `url` 可以是 `/ip4/…/p2p/…`，加上 `operator`。
- **裁決需要另一個 Locutus**：新增 `judge_only`（只裁決、不產生行動）。

## 待處理

- **主人交辦的貢獻被隱私掃描擋下**：主人把單元內容寫在請求裡時（第 1、5 次），請求本身被當成主人資料，照抄的問題無法提交。PLAN §9.6.6 的「主人在帳戶登錄上登記貢獻同意」還沒做；目前只能請 drone 用自己的話寫。
- **裁決者拒絕對本機節點 RPC 的 curl**（第 3 次，依 P-1）：查本機鏈的狀態應該有內建工具（例如 `chain status`），不經網路請求。
- 單元的訓練價值：這個例子是測試網的事實，作為流程測試；實際貢獻要找真正的前沿知識。

# 測試網換創世、drone 改用 Caloud、公開瀏覽器與 RPC（2026-12-07）

> 主人決定（2026-12-07）：drone 改用 Caloud MCP 部署，並提供區塊鏈瀏覽器與 RPC 的位址。相關：`docs/TESTNET.md`、`deploy/caloud/`、`docs/decisions/2026-12-05-borgchain.md`。

## 決定

1. **現在換創世**，不等舊的測試網 drone 照設計餓死（原訂 12-11 前後）：三台換 CHAIN 0.45 與新創世。換的時候發現 .146、.149 已經重灌，舊網路本來就停了；這兩台重新產生驗證者金鑰，信標重新發牌（`docs/TESTNET.md`「換創世」）。
2. **映像放在 GHCR**：Borg 的 GitHub 倉庫是私有的，Caloud 只能拉公開映像或從公開倉庫建置，所以由主人在自己的電腦建置、推到 `ghcr.io/cafeca-io/borg-node`、`borg-drone` 並設成公開（`deploy/caloud/build-push.sh`）。映像只含 Linux 執行檔，不含原始碼。
3. **網域用 `*.caloud.tw`**：`borg-explorer.caloud.tw`（瀏覽器，節點的 8556）、`borg-rpc.caloud.tw`（JSON-RPC，節點的 8555），由 Caloud 終止 TLS。
4. **L1 對外開放**：.147 的 L1 改聽 `0.0.0.0:4710`，Caloud 上的 drone 才連得到。L1 目前是免費模式，所以加上送出者白名單（Caloud 的 drone 與 .147 評估用的金鑰）；以後改成付費模式（付款通道）時再拿掉白名單。

## 做法

- Caloud App `borg-testnet` 有兩個 service：`node`（跟隨節點，沒有 BLS 金鑰、只主動連出 bootnodes，不需要對外的 p2p 埠）與 `drone`（無主；容器就是邊界，`exec.sandbox = false`）。
- 創世檔與 bootnodes 以 App 的環境變數（`GENESIS_GZ_B64`、`BOOTNODES`）給，換創世或換驗證者時更新環境變數即可，不必重建映像。
- drone 第一次啟動時產生金鑰並等待；平台在 .147 以發行者金鑰簽憑證（隨機 nullifier）、撥款 200 nanite 後，把 `CREDENTIAL`、`NULLIFIER` 放進環境變數重新部署，drone 在鏈上登記並啟用。drone 金鑰是 volume 裡的明文檔（測試網適用 PLAN §11.5 的開發鏈例外）。
- 公開的 RPC 沒有帳戶或管理方法（交易要自己簽好再送）。
- **公開網址前面加過濾**（主人決定）：RPC 的 `borgchain_hostBlocks` 與瀏覽器的 `POST /api/compute/host` 不需認證就能把資料塊存進節點，任何人都能塞滿磁碟。App 加上 `rpc-filter`（JSON-RPC 方法白名單：`eth_*`、`net_*`、`web3_*`、`borgchain_getBlocks`、`borgchain_verifierKeys`）與 `explorer-filter`（只轉送 GET），兩個網址綁在過濾上；drone 在 App 內直接用節點。

## 補充：拿掉公開的開發帳戶（同日）

瀏覽器顯示已發行 1,000,036,999 nanite：平台的 10 億、創世範本內建的 3 個開發帳戶（Hardhat 預設的測試金鑰，私鑰公開）各 10,000、驗證者帳戶與質押。RPC 公開後，任何人都能用那 3 個帳戶的 30,000 nanite 送交易。主人決定再換一次創世：`borg-chain genesis` 加上 `--no-dev-accounts`（不放範本的開發帳戶）與 `--platform-nanite`；平台初始 10,000 nanite。評估：平台的管理交易每筆約 0.0000016 nanite，引導 Locutus 每個撥 10，drone 的登記與啟動是免費的系統交易、成熟期預支 144 足以開始推論，所以不撥款給 drone；平台沒有收入，用完只能再換創世。

## 還沒做

- 節點對外的 RPC 本身不開物件保存（目前以公開網址前面的過濾處理，見下）。

- .146、.149 的視覺 Locutus 隨重灌消失，尚未重建。
- L1 改成付費模式（通道兌付）後拿掉白名單。
- 映像的下一個版本內建 `GENESIS_GZ_B64`、`BOOTNODES` 的處理（`node.sh` 已改），之後 compose 不必覆寫 entrypoint。

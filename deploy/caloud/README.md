# Caloud 部署（BorgChain 測試網的跟隨節點＋一隻 drone）

> 2026-12-07 建立。主人決定：drone 改由 Caloud（Cafeca 的容器托管）部署；區塊瀏覽器與 RPC 對外公開。

| 服務 | 映像 | 容器內 | 對外 |
|---|---|---|---|
| `node` | `ghcr.io/cafeca-io/borg-node:<標籤>` | RPC 8555、瀏覽器 8556 | 只在 App 內（對外經過下面的過濾） |
| `rpc-filter`、`explorer-filter` | `python:3.12-slim`＋`rpc-filter/filter.py` | 8560、8561 | 兩個網址綁在這裡：RPC 方法白名單、瀏覽器只轉送 GET（擋下會把資料塊存進節點的入口） |
| `drone` | `ghcr.io/cafeca-io/borg-drone:<標籤>` | 經 `http://node:8555` 用鏈 | 無 |

- 節點沒有 BLS 金鑰，只跟隨三台驗證者（`deploy/testnet/bootnodes.txt`），主動連出 p2p，不需要對外的埠。
- RPC 只有讀取與 `eth_sendRawTransaction` 等公開方法（沒有帳戶或管理方法）。
- drone 是無主的；Locutus 用 .147 的 L1（`LOCUTUS_URL`），L1 以白名單只服務這隻 drone 與 .147 的評估金鑰。
- drone 的金鑰是 volume 裡的明文檔（測試網適用開發鏈例外，PLAN §11.5）。

## 建映像

Caloud 只能拉公開的映像，倉庫是私有的，所以由主人在自己的電腦建置並推到 GHCR：

```sh
cd deploy/caloud
# 放入執行檔（linux x86_64，cargo zigbuild --target x86_64-unknown-linux-gnu.2.31）與測試網的創世檔、bootnodes。
# 不在 git 工作目錄裡建置時，以 BORGCHAIN_COMMIT=<commit> 指定版本號裡的 commit（否則瀏覽器顯示 unknown）。
cp …/borg-chain …/genesis.json ../testnet/bootnodes.txt node/
# 瀏覽器節點地圖的國家（DB-IP IP to Country Lite，CC BY 4.0，每月更新）
curl -o node/dbip-country-lite.csv.gz https://download.db-ip.com/free/dbip-country-lite-$(date +%Y-%m).csv.gz
cp …/droned …/borg …/tool …/git-remote-borg drone/
docker login ghcr.io
./build-push.sh c045
```

推送後到 GitHub 的 Packages 把 `borg-node`、`borg-drone` 設成 Public。

## 部署

`compose.yml` 是給 Caloud `create_app` 的內容（只能用 image 與具名 volume）。App 的環境變數：`GENESIS_GZ_B64`（`gzip -9n -c genesis.json | base64 -w0`）、`BOOTNODES`（逗號分隔）、`LOCUTUS_URL`、`LOCUTUS_OPERATOR`、之後的 `CREDENTIAL`、`NULLIFIER`。目前的 App 是 `borg-testnet`（`docs/TESTNET.md`「Caloud」）。drone 第一次啟動時印出地址後等待；平台在 .147 以發行者金鑰簽憑證、撥款後，把 `CREDENTIAL`、`NULLIFIER` 放進 App 的環境變數重新部署，drone 就在鏈上登記並開始運作。

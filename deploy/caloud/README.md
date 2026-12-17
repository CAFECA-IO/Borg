# Caloud 部署（BorgChain 測試網的節點＋drone）

> **2026-12-13 起 `node` 是驗證者**，持有全部 4 個席位（`docs/decisions/2026-12-13-caloud-validators.md`）。換創世的步驟：
> 1. 主人的電腦：`(cd chain && cargo build --release -p borg-node) && deploy/caloud/platform-keys.sh`，產生平台與發行者金鑰（keystore，自己備份），印出 `PLATFORM=`、`ISSUER=`。
> 2. Caloud：App `borg-testnet` 換上這個目錄的 `compose.yml`（平台與發行者的地址已寫在裡面；`GENESIS_GZ_B64`、`BOOTNODES` 不再使用），重新部署。
> 3. `node` 第一次啟動在 volume `chain3` 產生驗證者金鑰與創世檔後開始出塊；log 有創世檔的 sha256 與 `GENESIS_GZ_B64`。
>
> 下面「跟隨節點」的說明是 12-13 之前的做法；`node.sh` 沒有 `VALIDATOR_SEATS` 時仍是跟隨模式。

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

`compose.yml` 是給 Caloud `create_app` 的內容（只能用 image 與具名 volume）。App 的環境變數：`GENESIS_GZ_B64`（`gzip -9n -c genesis.json | base64 -w0`）、`BOOTNODES`（逗號分隔）、`LOCUTUS_URL`、`LOCUTUS_OPERATOR`、之後的 `CREDENTIAL`、`NULLIFIER`。目前的 App 是 `borg-testnet`（`docs/TESTNET.md`「Caloud」）。drone 第一次啟動時，有 `CREDENTIAL`、`NULLIFIER` 就直接在鏈上登記；沒有就進入配對（c059 起，有 `OWNER` 時請主人同意，否則在紀錄印 QR code）。

## 在自己的電腦上跑 drone，配對加入主人（2026-12-11，c059 起）

不必複製憑證：啟動時請主人同意，或讓主人掃 QR code（`docs/spec/pairing.md`）。主人要先在 CAFECA「設定 → 區塊鏈智能代理」建立主人合約。

```sh
# 輸入主人地址：主人在 CAFECA 的通知裡同意
docker run -d --name my-drone --restart unless-stopped -v my-drone:/data \
  -e CHAIN_URL=https://borg-rpc.caloud.tw -e OWNER=<主人合約> -e PAIR_LABEL=<名稱> \
  ghcr.io/cafeca-io/borg-drone:<標籤>

# 掃 QR code：不給 OWNER，QR code 印在 docker logs（或用 -it 在終端機看，也可以在提示時輸入主人地址）
docker run -it --name my-drone --restart unless-stopped -v my-drone:/data \
  -e CHAIN_URL=https://borg-rpc.caloud.tw ghcr.io/cafeca-io/borg-drone:<標籤>
```

主人同意後，drone 驗證憑證（簽章者在鏈上的發行者清單、主人與鏈都對）、在鏈上登記、開啟與主人的對話，並送一則「已加入」。
以 QR 配對、沒有終端機時，加入後在紀錄中醒目印出主人；不是你的話請在 CAFECA 停止對話，或請平台改派。

## 在自己的電腦上跑 drone，以發行者簽好的憑證登記（2026-12-10）

1. CAFECA「設定 → Borg drone」建立主人合約（需完成實名 L2，Passkey 確認）。
2. 取得 drone 地址（第一次啟動產生金鑰後等待憑證）：
   ```sh
   docker volume create my-drone
   docker run --rm -v my-drone:/data --entrypoint droned ghcr.io/cafeca-io/borg-drone:<標籤> key --root /data/drone
   ```
3. 在 CAFECA 貼上地址申請主人身分憑證，取得主人合約（`--owner`）、`--credential`、`--nullifier`。
4. 啟動（第一次啟動時在鏈上登記並啟用，之後直接執行）：
   ```sh
   docker run -d --name my-drone --restart unless-stopped -v my-drone:/data \
     -e CHAIN_URL=https://borg-rpc.caloud.tw \
     -e OWNER=<主人合約> -e CREDENTIAL=<憑證> -e NULLIFIER=<nullifier> \
     -e BORG_CAFECA_URL=https://cafeca.io/api/borg/drone \
     ghcr.io/cafeca-io/borg-drone:<標籤>
   ```
   drone 以自己的金鑰到 CAFECA 取主人的訊息、回覆（`docs/decisions/2026-12-10-cafeca-inbox.md`），不必對外開放網址。
   經公開 RPC 時，RPC 前的過濾擋掉少數節點功能（例如代管資料塊）；要完整功能請自己跑 `borg-node` 並把 `CHAIN_URL` 指向它。

## 一批節點與加入網路（2026-12-15）

- `net.sh`：產生一次架起一批節點的 compose（`VALIDATORS`、`FOLLOWERS`、`PLATFORM`、`ISSUER`…，說明在檔頭）。節點用 `node/node.sh` 的「一批節點」模式：每個節點在自己的 volume 產生金鑰（BLS、帳戶、p2p 身分；主人決定 2026-12-15 各節點獨立建立金鑰），把公開的部分寫到共用 volume `net` 的 `pub/<i>`；`node1`（`NET_INIT=1`）等全部到齊後產生創世檔與 bootnodes（`/dns4/node<i>/udp/4720/quic-v1/p2p/<ID>`），其他節點等 `net/ready` 出現後啟動。
- `join.sh`：產生加入指定網路的跟隨節點的 compose（`GENESIS_GZ_B64`、`BOOTNODES`）。
- 兩者都把這個目錄的 `node/node.sh` 與 `rpc-filter/filter.py` 帶進 compose（映像裡的腳本可能比較舊），所以公開的 `c054` 映像就能用。
- **還沒實機驗證**：腳本只以假的 `borg-chain` 測過流程與參數。多個驗證者容器之間以服務名稱（`/dns4/…`）互連、4 個節點各持一席的共識，要第一次實際啟動才知道。
- 限制：一批節點靠共用的 volume 交換公開資料，所以在同一個 App、同一台主機；Caloud 的一般 App 不能開 p2p 的埠，所以架在 Caloud 的網路目前無法從外面加入（需要平台提供開埠或跨主機網路，或節點改用能經 HTTPS 入口的 WebSocket 傳輸）。驗證者以質押加入既有網路的流程還沒有命令列。

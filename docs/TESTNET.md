# Borg 測試網（.146、.147、.149）

> 2026-11-09 建立。三台實體機器組成的輕量 BorgChain，給 Locutus 節點登記、drone 與 Vinculum 的實機測試用。開發用，不放有價值的東西。2026-11-09 起金鑰都是 keystore、密碼封存在各機器的 TPM（PLAN §11.5，見「金鑰」一節），命令列上沒有任何祕密。

> **2026-12-13：以下三台實體機器的測試網已經停止。** .147 與 .149 重灌，3 個驗證者席位、平台、發行者與 L1 的金鑰遺失，鏈停在區塊 88,185。主人決定驗證者全部改放 Caloud 並換創世（`docs/decisions/2026-12-13-caloud-validators.md`）：Caloud App `borg-testnet` 的 `node` 持有全部 4 個席位，第一次啟動自己產生驗證者金鑰與創世檔；平台與發行者金鑰重新產生、放在主人的電腦（`deploy/caloud/platform-keys.sh`）：平台 `0xD587908cD9D72EB33C1A81F701ADB55f12a53854`、發行者 `0x17F9eFB6778abf0CE77aA733bF0AFb5216b72dc3`。這次只恢復鏈、瀏覽器與 RPC；信標、平台設定、drone 與 Locutus 尚未重建。下面的內容是 12-13 之前的紀錄。

## 組成

| 項目 | 值 |
|---|---|
| chain id | 28222 |
| 共識 | HotStuff，4 個驗證者席位：n146、n147a、n147b、n149（.147 持有 2 席），容錯 1 席 |
| p2p | UDP 4720（QUIC），bootnodes 見 `deploy/testnet/bootnodes.txt` |
| RPC | 各機器 `127.0.0.1:8555`（只聽本機） |
| 平台 | `0x333aC7C4cf17f67AD6fd1bE6F8CACc15f9abC62b`（金鑰只在 .147 `~/borgnet/keys`） |
| 發行者 | `0x876B21bc5Ee17d2c1ec9d27761363D8Ac9d2C566`（同上） |
| 驗證者帳戶 | .146 `0xcDbb5D…676E`、.147 `0x049D21…BD18`（兩席共用）、.149 `0xf739F7…C13F`；也是收錄驗證者與手續費收款人（.146、.149 在 2026-12-07 重灌後重新產生） |
| 隨機信標 | 3 個成員、門檻 2；分片 .146＝1、.147＝2、.149＝3（`keys/beacon.json`），驗證者自動送出。2026-12-07 重新發牌（.147 `regen/deal.json` 只有公開部分） |
| 金鑰託管 | 平台與 3 個驗證者帳戶的公鑰（`admin escrow-keys`） |

公開的瀏覽器與 RPC（2026-12-07 起，Caloud 上的跟隨節點，見下面「Caloud」）：`https://borg-explorer.caloud.tw/borg`、`https://borg-rpc.caloud.tw`。

.147 本機的瀏覽器：`127.0.0.1:8556`（只聽本機；`~/borgnet/extra-args`：`--explorer --gateway 127.0.0.1:8556`，8080 是 Strata）。Borg 的頁面在 `/borg`、`/borg/drone/<地址>`；從自己的電腦看：`ssh -L 8556:127.0.0.1:8556 borg@211.22.118.147` 後開 `http://127.0.0.1:8556/borg`。

埠選 4720／8555 是為了避開同機的其他鏈：.146 的 isuncoin（30303／8545）、.149 的 twaicloud boltchain（8545）。

## 檔案

每台機器的 `~/borgnet/`：

- `bin/borg-chain`：`cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31` 建出（mdbx 需要 `-Wno-date-time`、空的 `asm/cachectl.h`、連結 libgcc.a，見下）。
- `genesis.json`：`deploy/testnet/genesis.sh` 產生，sha256 `aab26c91573e5dc9…`，三台相同。
- `keys/`：`password.seal`（封存在本機 TPM 的 keystore 密碼）、`bls-*.ks.json`（EIP-2335）、`account.json`（v3）、`beacon.json`（v3，含 `beaconIndex`）、.147 另有 `platform.json`、`issuer.json`；`node.key`（libp2p 身分，明文、0600）。
- `data/`、`node.log`、`node.pid`。
- `locutus-reg/locutus.toml`：Locutus 設定加上 `key_file` 與 `chain_url = "http://127.0.0.1:8555"`。

## 操作

```sh
~/borgnet/start.sh                  # 啟動（已在跑就不動）
kill $(cat ~/borgnet/node.pid)      # 停止
tail -f ~/borgnet/node.log
curl -s -XPOST -H content-type:application/json \
  --data '{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}' http://127.0.0.1:8555
```

平台操作在 .147（`borg-chain --seal keys/password.seal admin --key keys/platform.json --rpc http://127.0.0.1:8555 …`）：`beacon-committee --deal FILE`、`escrow-keys HEX…`、`param NAME VALUE`、`fund ADDRESS NANITE`、`collective-model NAME`（M5）。每個指令等到收據才回來。

- 行程以 `nohup` 啟動，**機器重開後不會自己起來**，要再執行 `start.sh`。要長期運作需改成 systemd 服務（尚未做，需主人同意）。
- 同時重啟三台時共識會因 round 退避停約 3 分鐘再恢復；逐台重啟較快，但 .147 一停就少 2 席、整條鏈停住，直到它回來。
- 換創世要清掉三台的 `data/` 並重新登記 Locutus。

## 測試網的 drone（M5，2026-11-20 起）

測試網的平台根地址（.147 `keys/platform.json`，`0x333a…c62b`）與鏈 id 28222 編譯進 Kernel（`sig::platform_root`）；drone 不用開發金鑰。建立一個 drone：

```sh
# 1. drone 金鑰與地址（測試網允許明文金鑰檔，PLAN §11.5 的開發鏈例外）
droned key --root ~/drone-t                       # 印出 0xDRONE
borg key new --out ~/drone-t/owner.key            # 主人金鑰（印出 0xOWNER）
# 2. 平台（.147 的 ~/borgnet）：主人憑證、平台指令（只需一次）、撥款
bin/borg-chain --seal keys/password.seal credential --issuer-key keys/issuer.json --chain-id 28222 \
  --drone 0xDRONE --owner 0xOWNER --nullifier 0x<32 位元組>
borg directive sign platform.toml --version 1 --chain-id 28222 --key keys/platform.json --seal keys/password.seal --out platform-v1.toml
bin/borg-chain --seal keys/password.seal admin --key keys/platform.json --rpc http://127.0.0.1:8555 platform-directive --file platform-v1.toml --version 1
bin/borg-chain --seal keys/password.seal admin --key keys/platform.json --rpc http://127.0.0.1:8555 fund 0xDRONE 200
# 3. drone 登記並啟動
droned init --root ~/drone-t --owner 0xOWNER --chain devnet --chain-url http://127.0.0.1:8555 \
  --credential 0xSIG --nullifier 0x<同上>
```

目前的 drone（2026-11-20）：`0xeb8f5df7…134c`（主人 `0x257f…9a44`），在 .147 的 `/home/borgeval/drone-t`（borgeval）；Locutus 用 L1（libp2p，`operator`）與 Strata 的 HTTP（`judge_only`）。平台指令 v1 已發布。不常駐：需要時 `bin/droned run --config droned.toml`，用完停掉。

## 換創世（2026-12-07，CHAIN 0.45）

主人決定提前換創世（不等舊 drone 餓死），同時把 drone 改到 Caloud、公開瀏覽器與 RPC（`docs/decisions/2026-12-07-caloud-testnet.md`）。換的時候 .146、.149 已經重灌（Ubuntu 26.04，SSH 主機金鑰改變，主人確認指紋），`~/borgnet` 與 TPM 封存的金鑰都不在了，舊網路只剩 .147 的 2 席而停在 391,772：

1. .146、.149：安裝 `tpm-udev`、`borg` 加入 `tss`，重新產生 `password.seal`、BLS 金鑰、帳戶金鑰與 `node.key`（新的 peer id 寫進 `bootnodes.txt`），明文以 `migrate-keys.sh --remove-plain` 刪除。
2. 信標：舊的分片 1、3 隨重灌消失，平台在 .147 重新發牌（3 個成員、門檻 2），分片經 SSH 直接送到各機器加密成 keystore，明文與完整的發牌檔 `shred`。
3. `genesis.sh` 換上新的 n146、n149；三台的 `genesis.json` sha256 `c4b583a8…`，創世區塊 `0x5146fd9d…`。.147 的舊資料留在 `data.c040`、舊執行檔 `bin/borg-chain.c040`、舊分片 `keys/beacon.c040.json`。
   同日再換一次（主人決定）：創世範本內建 3 個私鑰公開的開發帳戶（`0xf39F…`、`0x7099…`、`0x3C44…`，各 10,000 nanite），RPC 公開後任何人都能動用；`genesis` 加上 `--no-dev-accounts` 與 `--platform-nanite`，平台初始改為 10,000 nanite（原本是開發預設的 10 億）。新的 `genesis.json` sha256 `7b4b608b…`；創世總量 17,000 nanite（平台 10,000、3 個驗證者帳戶各 1,000、4 個席位的質押各 1,000）。第一次換創世的資料留在 `data.c045-a`。
4. 平台：`beacon-committee`、`escrow-keys`（平台、.146、.147、.149 的帳戶公鑰）、`collective-model qwen3.8-flash-next-iq3_s`、平台指令 v1（`new/platform.toml` 以新執行檔重新簽，`regen/platform-v1.toml`）、撥 10 nanite 給 L1 並重新登記。

.146、.149 的視覺 Locutus（gemma4-12b、gemma4-31b）隨重灌消失，尚未重建；鏈上目前只有 L1 一個 Locutus。

## Caloud（2026-12-07 起）

Caloud App `borg-testnet`（`deploy/caloud/`）：

- `node`：跟隨節點（沒有 BLS 金鑰），只主動連出三台 bootnodes。對外：`https://borg-rpc.caloud.tw`（JSON-RPC，chain id 28222）、`https://borg-explorer.caloud.tw`（瀏覽器，Borg 頁面在 `/borg`）。創世檔與 bootnodes 以 App 的環境變數 `GENESIS_GZ_B64`、`BOOTNODES` 給，換創世不必重建映像。瀏覽器節點地圖的國家用 DB-IP 的 IP to Country Lite（映像內 `/opt/borg/dbip-country-lite.csv.gz`，`--geoip`，c050 起）；版本號的 commit 由建置時的 `BORGCHAIN_COMMIT` 指定（在雲端的非 git 目錄建置時，之前沒指定所以顯示 `unknown`）。
- `drone`：無主的 drone `0x58f1f31b2aced3c6934fafcb68980cf7563895af`（第二次換創世後換了 volume，之前的 `0x56f5…99ad` 隨舊鏈作廢），發行者憑證的 nullifier 是隨機值；平台不撥款，以成熟期預支（144 nanite）起步（主人決定）；Locutus 用 L1。
- `cafeca-a`、`cafeca-b`、`cafeca-c`：CAFECA 的 drone（主人 `0xd9e80F947A56F2bcF434C7A70aebDdfDC9911393`，2026-12-07 主人決定），`0x4dd4a1728110f3060f955b7c5ea3a30a29bf346c`、`0x6f484a7f76215c0b3afac157508ec7f859540998`、`0xf2ec1f9f8eba6c323c0a1c497687b044dc92a686`；推論通道 2、3、4（各押 1 nanite 的成熟期預支）。主人憑證由發行者在 .147 簽，三隻共用一個 nullifier（nullifier 是主人的身分：同一個主人換 nullifier 會被拒絕「owner address already has another identity」）。compose 的啟動腳本以 `--owner` 登記後交給 `drone.sh`。第一次 b、c 用了各自的 nullifier 而登記失敗，失敗的登記交易又被冪等鍵擋住重送（c047 的鍵只有 drone 地址；已改成包含憑證，下一版映像生效），所以換了 volume 與金鑰（舊的 `0x94fb…70d0`、`0x4566…293c` 沒有登記，作廢）。
- `cafeca-entry`（2026-12-08，網域已驗證並綁定）：CAFECA 的任務入口 `https://borg-cafeca.caloud.tw/a`、`/b`、`/c`（`filter.py` 的 `MODE=route`），轉給三隻 drone 的 HTTP 入口（`BORG_RPC_HTTP=0.0.0.0:8570`，c049 起，2026-12-08 已上線，非主人的簽章回 -32002；c049 的 droned 在設定檔沒有 `[http]` 時角色清單是空的，compose 的啟動腳本補上 `[http] roles = ["owner"]`，下一版改成預設主人；c048 的執行檔在 Ubuntu 24.04 建置、需要 glibc 2.39，bookworm 映像跑不起來，退回 c047，Dockerfile 改用 trixie）；drone 只收主人 `0xd9e8…1393` 簽章的 JSON-RPC。
- `rpc-filter`、`explorer-filter`（`python:3.12-slim` 跑 `deploy/caloud/rpc-filter/filter.py`）：兩個網址實際綁在這裡。節點有不需認證就能把資料塊存進節點的入口（RPC 的 `borgchain_hostBlocks`、瀏覽器的 `POST /api/compute/host`），任何人都能塞滿磁碟；RPC 只放行 `eth_*`、`net_*`、`web3_*`、`borgchain_getBlocks`、`borgchain_verifierKeys`（擋下簽章類的 `eth_sign*`、`eth_sendTransaction`），瀏覽器只轉送 GET。Caloud 的 drone 在 App 內直接連 `http://node:8555`，不經過過濾。
- 映像：`ghcr.io/cafeca-io/borg-node:c047`、`ghcr.io/cafeca-io/borg-drone:c047`（之前的 c045、c046 重啟時讀不回事件日誌的 i128 欄位而無法啟動，c047 修正；node 的 c047 換上 BORGCHAIN logo）（公開；主人以 `deploy/caloud/build-push.sh` 建置推送）。

平台撥款紀錄：2026-12-07 給 CAFECA 服務 `0xd9e80F947A56F2bcF434C7A70aebDdfDC9911393`、`0x476b0D5Bda16ad0F910075DFE8Edf67FaE08dd29` 各 500 nanite，再給 `0x476b…dd29`（operator，付上鏈手續費）10 nanite（主人要求）。

Locutus 付費模式（2026-12-07 主人決定）：鏈上 `locutus.free = 0`；L1 登記參考價（每百萬 token：輸入 0.91、快取 0.46、輸出 3.65 nanite）並兌付 drone 的憑證，白名單只放測試網的 drone。.147 的評估改用 `/srv/locutus-eval`（`127.0.0.1:4712`，peer `16Uiu2HAmQjVYMh2hiZyt1mxrnr2vvZppKJ1jrhw1Pbzz83WNGBYs`，operator `0x9c83…7d24`；免費、不登記、只服務評估金鑰）。

L1（.147 `/srv/locutus`）改聽 `0.0.0.0:4710`、登記 `/ip4/211.22.118.147/tcp/4710/p2p/16Uiu2HAm5enG1…`，以 `allow` 白名單只服務 Caloud 的 drone（換 drone 時要更新）與 .147 評估用的 3 把金鑰（免費模式，沒有白名單就等於對外免費提供 GPU）；執行檔換成 CHAIN 0.45 同一版（舊的留在 `locutusd.prev-c040`，設定留在 `locutus.toml.prev-public`）。

2026-12-07 起 L1 不再用白名單：`locutusd` 的付款檢查只服務對 L1 開著推論通道的送出者，欠款超過 `unpaid_limit`（0.2 nanite）就拒絕（`payment_tolerance_pct` 先 50，2026-12-10 drone c058 起以模型的 tokenizer 計價後調回 20；舊設定 `locutus.toml.prev-tol50`）。L1 是平台的引導 Locutus（`borg-chain admin bootstrap-locutus`），不必質押就能收付費通道；價格以修正後的 `locutusd register` 重新登記（之前鏈上的價格一直是 0）。設定的舊版留在 `locutus.toml.prev-allowlist`，執行檔 `locutusd.prev-c047`。L1 同一個行程也供應 sinobee.ai（`[platform]`），平台的請求不經付款檢查。

## 升級紀錄

- 2026-12-10（第二次）：Caloud 的 4 隻 drone（`drone`、`cafeca-a/b/c`）換上 c055（`0f326ee` 的 droned：合約帳戶的主人以 ERC-1271 驗簽）；volume 不變，地址、通道照舊，重啟後都 ready，CAFECA 的 HTTP 入口仍只收主人。
- 2026-12-10（第三次）：Caloud 的 4 隻 drone 換上 c058（`36ca22d`：以模型的 tokenizer 重算 token 數）；L1 的 `payment_tolerance_pct` 從 50 調回 20、重啟 `locutusd`（sinobee.ai 的連線恢復）。主人決定：`drone`（0x58f1…95af，原本無主）的主人設為 0x7F8B…80f6（BorgChain 上的合約帳戶）：平台以發行者金鑰簽憑證（nullifier 存在 .147 `~/borgnet/reassign-0x58f1-20261210.txt`），以新的 `borg-chain admin reassign-owner` 送出（tx `0x6640…136c`），drone 重啟後從鏈上讀到新主人。`drone` 沒有對外的 HTTP 入口，也沒有開 CAFECA 對話。
- 2026-12-11：三個驗證者（.146、.149、.147，依序）換上 `borgchain/v0.1.0-0011f44`（配對第二步：`claimOwner`、第 2 版主人身分憑證、`credentialVersion()` = 2）；舊版留 `bin/borg-chain.prev-0f326ee`，腳本 `~/borgnet/upgrade-c061.sh`。重啟後照常每 6 秒定案；.147 的 `bin/borg-chain.admin` 也換成同一版（`credential --expires-block`）。Caloud 的跟隨節點待 c061 映像（在它換版前不要送 `claimOwner` 或第 2 版憑證，否則它會與驗證者分歧）。
- 2026-12-10：主人可以是合約（ERC-1271）的協定部分（主人同意）：`fund(drone)`、協定只有 `fund` 收 nanite（含 view）。三台驗證者依 .149 → .146 → .147 逐台換上 `borgchain/v0.1.0-0f326ee`（sha256 `905679d2…`，`upgrade-c054.sh`）；舊執行檔留在 `bin/borg-chain.prev-c053`。.149 重啟後停了幾個區塊再跟上。Caloud 的跟隨節點換上 c054；瀏覽器列出的節點都是 `v0.1.0-0f326ee`；公開 RPC 對附帶 nanite 的 view 回 `the protocol does not accept value`。drone 的映像還是 c049（drone 端的 ERC-1271 驗簽要等下一次 drone 映像）。
- 2026-12-09（第二次）：瀏覽器 Borg 頁面第三期（Vinculum）。三台驗證者依 .149 → .146 → .147 逐台換上 `borgchain/v0.1.0-47b7162`（sha256 `1f157047…`，`upgrade-c053.sh`）；舊執行檔留在 `bin/borg-chain.prev-c052`。Caloud 的跟隨節點換上 c053；瀏覽器列出的節點都是 `v0.1.0-47b7162`。上線時測試網還沒有任何 Vinculum 倉庫或認領的單元（第 2 期）。
- 2026-12-09：瀏覽器 Borg 頁面第二期。三台驗證者依 .149 → .146 → .147 逐台換上 `borgchain/v0.1.0-e5b09ca`（sha256 `9c1dd21c…`，`upgrade-c052.sh`）；舊執行檔留在 `bin/borg-chain.prev-c051`。Caloud 的跟隨節點換上 c052；瀏覽器列出的節點都是 `v0.1.0-e5b09ca`。
- 2026-12-08（第二次）：瀏覽器 Borg 頁面第一期。三台驗證者依 .149 → .146 → .147 逐台換上 `borgchain/v0.1.0-9a3389d`（sha256 `e627248f…`，機器上的 `upgrade-c051.sh` 以 `setsid` 執行，不受連線中斷影響）；舊執行檔留在 `bin/borg-chain.prev-c050`。每台重啟後鏈停約 1 分鐘再恢復（區塊約 22,300）。Caloud 的跟隨節點換上 c051；`/borg`、`/ext.js`、`/api/borg/*` 都可用，瀏覽器列出的節點都是 `v0.1.0-9a3389d`。
- 2026-12-08：三台驗證者逐台換上 `borgchain/v0.1.0-4d69803`（之前在雲端的非 git 目錄建置、沒有指定 `BORGCHAIN_COMMIT`，版本顯示 `unknown`）；舊執行檔留在 `bin/borg-chain.prev-c047`。每台重啟後鏈停約 1–2 分鐘再恢復。Caloud 的跟隨節點換上 c050（同一個執行檔加上 DB-IP 國家資料庫）；瀏覽器的 4 個節點都顯示 `v0.1.0-4d69803`，國家 TW 3、JP 1。

| 日期 | 版本 | 方式 |
|---|---|---|
| 2026-12-07 | CHAIN 0.45：換創世（BorgChain 改名後無法接續），執行檔 sha256 `5fd5f63e…`（`cargo zigbuild`，GLIBC 2.31） | 見「換創世」；.146、.149 重灌後重建金鑰 |
| 2026-12-05 | CHAIN 0.40：`openChannel` 免費配額、`fundingOf`（主人撥款與提領）、內建瀏覽器的 Borg 頁面；執行檔 sha256 `5800308b…`（`cargo zigbuild`，GLIBC 2.30） | 原地輪流重啟：.149（12-04，區塊約 370,519）→ .146（12-04，Mac 斷線中途完成）→ .147（12-05，約 383,008，以機器上的 `upgrade.sh` 執行，不受連線中斷影響）；三台在 383,024 的區塊雜湊相同。`fundingOf` 從升級後開始累計，之前的撥款（例如測試網 drone 的 200）不在裡面。.147 的 `extra-args` 開啟瀏覽器 |
| 2026-11-19 | 11-14 之後的鏈修改與 M5（雇用爭議修正、主人驗證期限、引導 Locutus 上限、仲裁費、前沿檢查、`redeemSplit`、`admin collective-model`），執行檔 sha256 `2506ea6c…` | 原地輪流重啟：.149（區塊約 153,109）→ .146、.147（主人同意，約 154,269–154,276）；第 10 期、下一次結算之前換完，三台在 154,279 的區塊雜湊相同。舊執行檔留在 `bin/borg-chain.prev`。之後平台以 `admin collective-model qwen3.8-flash-next-iq3_s` 指定 Collective 模型（主人同意；`collectiveModel()` 已確認） |
| 2026-11-09 | C2（`a082f35` 之後：結算、陪審、委託、推論通道、設備、雇用、主人登錄） | 原地輪流重啟（.149 → .146 → .147），區塊約 8,660；舊執行檔留在 `bin/borg-chain.prev`。當時還在第 0 期（每期 14,400 個區塊），還沒有任何結算，舊區塊在新規則下的結果相同，所以不換創世；Locutus 登記、信標委員會與託管金鑰都保留 |

## 金鑰

- 每台機器一個隨機密碼，以 `borg-chain seal-password` 封存在本機 TPM（`keys/password.seal`）；所有 keystore 都用它加密。封存檔複製到別台機器解不開（TPM 的 Load 會失敗）。
- `borg` 使用者在 `tss` 群組（能讀寫 `/dev/tpmrm0`），2026-11-09 主人同意後加入。
- 轉換：`deploy/testnet/migrate-keys.sh` 建立 keystore（保留明文），節點以 keystore 正常運作後 `migrate-keys.sh --remove-plain` 以 `shred` 刪除明文。三台都已完成；.147 的 `beacon-deal.json`（所有分片）也已刪除。
- `start.sh` 以 `--seal keys/password.seal` 啟動，信標分片用 `--beacon-share-file`。
- 三台的 Locutus 金鑰都是 v3 keystore，設定加上 `password_seal`：.146、.149 是 `/srv/locutus-vision/locutus.json`（.146 為 systemd 的 `borg-locutus-vision`，.149 以 `/srv/locutus-vision/start.sh` 啟動）；.147（供應 sinobee.ai）是 `/srv/locutus/locutus.json`，以 `/srv/locutus/start.sh` 啟動。
- **TPM 被清除或主機板更換時金鑰無法還原**（測試網沒有離線備份）。
- 尚未處理：各機器的 libp2p `node.key` 仍是明文（身分金鑰，不涉及資金，0600）。

## Locutus 登記

各機器的 Locutus 帳戶由平台撥 10 nanite，`locutusd register --config ~/borgnet/locutus-reg/locutus.toml` 登記。鏈上 `locutusCount() = 3`：

| 機器 | operator | endpoint | 模型 | vision |
|---|---|---|---|---|
| .146 | `0x5f3d…712d` | `/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV…` | gemma4-12b | ✅ |
| .149 | `0x11d1…6c2f` | `/ip4/211.22.118.149/tcp/4711/p2p/16Uiu2HAmGev5…` | gemma4-31b | ✅ |
| .147 | `0xb0af…e9d7` | `/ip4/211.22.118.147/tcp/4710/p2p/16Uiu2HAm5enG1…` | qwen3.8-flash-next-iq3_s | — |

上表是 2026-12-07 換創世前的紀錄；換創世後只有 .147 的 L1 重新登記（對外開放、白名單，見「Caloud」）。

## 建置備忘

```sh
cd chain
CFLAGS_x86_64_unknown_linux_gnu="-I$FAKEINC -Wno-date-time" \
CXXFLAGS_x86_64_unknown_linux_gnu="-Wno-date-time" \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=$(gcc -print-libgcc-file-name)" \
cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31 -p borg-node
```

`$FAKEINC` 放一個空的 `asm/cachectl.h`。musl 目標不行（randomx 要 C++ 執行環境）。

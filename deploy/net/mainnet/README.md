# BorgChain 引導網部署手冊

2026-12-20 · 本機演練版。正式發布仍受 [P0 至 P4 放行條件](../../../docs/CALOUD-MAINNET-PLAN.md) 約束。[驗收紀錄](../../../docs/MAINNET-ACCEPTANCE.md) 列出已驗證的範圍。此目錄不包含已核准的映像、正式創世、網域、密碼或主網帳戶。以下指令預設從 Borg 儲存庫根目錄執行。

## 本機重現

```sh
(cd chain && cargo build --locked -p borg-node --bin borg-chain)
(cd deploy/net/mainnet && python3 -m unittest -v)
python3 deploy/net/mainnet/rehearse.py --binary chain/target/debug/borg-chain
```

前兩步需要 Rust 工具鏈、Python 3.9 以上和 Docker Compose v2。演練用 Unix 虛擬終端機、互不共用的臨時資料夾與回環連接埠，產生一次性的加密身分及鏈 99432002。程序內輸入密碼，無須 TPM。腳本測試四席與兩閘道、拒絕重複簽署者、創世前待命、第一筆零費用平台指令、門檻信標、讀寫隔離、兩個閘道的節點普查、算力缺值及 4 → 3 → 2 → 4 席。結束會停止所啟動的節點、清除暫存資料。僅供沒有正式金鑰的開發環境使用。

只重建公開樣本時，用下列指令。範例鏈 99432001 採文件用 IP，沒有可用的私鑰，不用它啟動任何網路。

```sh
BIN=chain/target/debug/borg-chain
PUBLIC=$(mktemp -d)
"$BIN" mainnet build --chain-id 99432001 --manifest chain/genesis/borg-rehearsal.manifest.json \
  --out "$PUBLIC/genesis.json" > "$PUBLIC/pin.json"
"$BIN" mainnet verify --manifest chain/genesis/borg-rehearsal.manifest.json \
  --genesis "$PUBLIC/genesis.json" --pin chain/genesis/borg-rehearsal.pin.json
cmp "$PUBLIC/pin.json" chain/genesis/borg-rehearsal.pin.json
```

## NET-2 資源清單

用 `python3 deploy/net/mainnet/resources.py --template` 輸出空白 JSON 至管制區。填寫後用 `python3 deploy/net/mainnet/resources.py --check "$REVIEW/resources.json"` 離線核對。缺項回傳 1，格式不符回傳 2。不得在 Git 中提交實際聯絡人、機器或專案資料。

- `nodes` 包含 `v1` 至 `v4`、`gw-a`、`gw-b`。分別記錄專案、卷、Runner、主機、故障範圍、復原聯絡人、起始與日增量、容量（MiB）。驗證席另填網段及直連 IP，核對四席的放置限制、四個專屬 IPv4 和 UDP 4720 轉發。閘道分兩台主機及兩個 HTTPS 網域。`observer` 應在 Caloud 外。
- `cost` 同一幣別，以最小貨幣單位整數填入六項月費與演練重疊費。檢查尖峰月是否超過上限。以 90 天增量和 30% 剩餘磁碟作為容量警示。
- `evidenceSha256` 填入儲存庫存取權、隔離演練配額、放置、解鎖、舊簽署者隔離、備份復原、外部同步與輪值等證據的 SHA-256。工具只查表格一致性。覆核人須查驗原始證據、實際主機與核准預算。

**目前阻礙**　對照 Caloud `074bc22` 的 `crates/caloud-orchestrator/src/policy.rs`，一般專案不允許自行轉接 `devices` 或設定 `ports`。由平台提供 UDP 直連，另由平台與安全人員實測在隔離環境中使用 TPM 2.0 封存與解鎖。現有 `borg-keystore` 需要主機 TPM。尚無平台實證前停止於本機演練。不得用明文檔、環境變數、共用密碼或提高容器權限繞過。

## NET-1、NET-3 身分與公開創世

以下為受控環境的操作順序。先由保管人核對獨立的四台機器、鏈 ID、UTC 啟動時間、保管人、提案比例、首筆費用政策與信標門檻。演練範例採等權四席、3/4 信標、`proposalBps=2000`、`firstDirective="quota-v1"`。這些值仍需正式決議。單一發牌機可接觸所有信標分片，須獨立稽核其記憶體與銷毀流程。

1. 各席使用空白專用卷，預先讓容器 UID/GID 65532 能讀寫自己的 `/data`。建立 `/data/keys` 及 `/data/public` 並設私密權限。`/data/node` 交由 `arm` 初始化。分別建立帳戶、BLS、P2P 金鑰，保留 `seat` 的公開輸出。閘道只做密碼封存與 `node-key`，不得存放其他金鑰。
2. 平台和發行者分由獨立保管人離線建立，僅提供公開地址。依席位順序將四個 `seat` 輸出組成 JSON 陣列。離線發牌，核對公開輸出，分別傳送加密信封。用[公開範本](../../../chain/genesis/borg-rehearsal.manifest.json)的欄位組成 `manifest.json`，依序填入帳戶綁定、PoP、Peer ID、`/ip4/…/udp/4720/quic-v1/p2p/…` 與 `deal` 的公開輸出。核對每席公開紀錄及完整清單的簽核，不可只核對帳戶。
3. 在兩台獨立機器從相同清單和候選版本重建，逐一比對檔案 SHA-256、創世雜湊、初始狀態根。各席以獨立核准的 `pin.json` 重驗，匯入自己的分片，創世時間前將角色綁定至空白資料夾。平台保管人另外簽署首筆指令，文字為 1 至 4,096 個位元組。簽署指令只輸出交易，核准後由獨立管道送出。

指令分別由各保管人執行。`ID`、`ROLE`、`REVIEW`、`PUBLIC` 是已覆核的公開值或檔案路徑。下列範例中的 `borg-chain` 指同一份已驗證的執行檔。

```sh
umask 077
K=/data/keys
P=/data/public
borg-chain seal-password --out "$K/password.seal"
borg-chain --seal "$K/password.seal" bootstrap node-key --out "$K/peer.json"

borg-chain --seal "$K/password.seal" account-new --out "$K/account.json"
borg-chain --seal "$K/password.seal" keys new --out "$K/bls.json"
borg-chain --seal "$K/password.seal" bootstrap seat --chain-id "$ID" \
  --node-key "$K/peer.json" --account-key "$K/account.json" --key "$K/bls.json" > "$REVIEW/$ROLE.json"
```

離線發牌與獨立重建各自使用未佔用的輸出路徑。

```sh
borg-chain bootstrap deal --chain-id "$ID" --seats "$REVIEW/seats.json" \
  --out "$REVIEW/envelopes.json" > "$REVIEW/beacon-public.json"
borg-chain mainnet build --chain-id "$ID" --manifest "$PUBLIC/manifest.json" \
  --out "$PUBLIC/genesis.json" > "$PUBLIC/pin.json"
```

公開檔案經覆核移交到每席 `/data/public` 後，先驗證再啟用。第一筆指令由平台保管人於另一台離線機器操作，`--platform-key` 指向該機器的加密帳戶檔。

```sh
borg-chain mainnet verify --manifest "$P/manifest.json" --genesis "$P/genesis.json" --pin "$P/pin.json"
borg-chain --seal "$K/password.seal" bootstrap import-share --role "$ROLE" \
  --manifest "$P/manifest.json" --genesis "$P/genesis.json" --release-pin "$P/pin.json" \
  --deal "$REVIEW/envelopes.json" --account-key "$K/account.json" --out "$K/beacon.json"
borg-chain bootstrap arm --role "$ROLE" --datadir /data/node \
  --manifest "$P/manifest.json" --genesis "$P/genesis.json" --release-pin "$P/pin.json"
```

```sh
borg-chain bootstrap first-directive --manifest "$PUBLIC/manifest.json" \
  --genesis "$PUBLIC/genesis.json" --release-pin "$PUBLIC/pin.json" \
  --platform-key "$PLATFORM_KEYSTORE" --text-file "$REVIEW/directive.txt"
```

## NET-4 版本與驗證

使用已驗證、符合目標架構的 Linux 執行檔。`BINARY_DIR` 只含 `borg-chain`。`PINNED_RUNTIME` 是已核准且以 `@sha256:…` 鎖定、可執行該檔的 Python 基底。建置需要支援具名內容來源的 BuildKit。建置會以公開樣本重建和驗證，不含正式卷。

```sh
docker buildx build --build-arg BORG_RUNTIME="$PINNED_RUNTIME" \
  --build-context binary="$BINARY_DIR" --build-context genesis=./chain/genesis \
  --file deploy/net/mainnet/Dockerfile deploy/net/mainnet
```

在管制區建立 `release.json`。六個專案的 `/data/public` 都須有相同的 `manifest.json`、`genesis.json`、`pin.json`、`network.json` 和 `release.json`。`network.json` 含 `name`、`chainId`、`genesisHash` 以及選填的 `observer`，設定詳見[全球節點與算力](../../../docs/spec/explorer-network.md)。若有量測，先在獨立環境依[觀測流程](../../../docs/spec/explorer-network.md#從逐次測試紀錄重算)用 `observation.py` 彙整逐次紀錄及核對資料，再簽名。只有兩個閘道更新同層的 `network.benchmarks.json`。觀測私鑰留在獨立環境。

| 發行欄位 | 核對內容 |
|---|---|
| `version`、`network`、`releaseTag` | 整數 1、`rehearsal` 或 `mainnet`、對應 `borg-rehearsal-*` 或 `borg-mainnet-*` 受保護標籤 |
| `sourceCommit`、`image` | 建置來源完整 40 碼 SHA，`ghcr.io/cafeca-io/borg-mainnet@sha256:` 加 64 碼小寫雜湊。由發布人員核對來源、合約編譯結果、映像清單和實際拉取的 digest |
| `binarySha256`、`manifestSha256`、`networkSha256` | 逐位元組計算 SHA-256，64 碼小寫十六進位，無前綴 |
| `pin` | 與獨立覆核的 `pin.json` 內容一致，內含 `chainId`，以及帶 `0x` 的 `sha256`、`genesisHash`、`stateRoot` |
| `reviewers`、`approvalRecordSha256` | 兩位不同覆核人的識別碼陣列及外部核准紀錄的雜湊。工具只檢查格式，須在外部驗真並保存簽核、版本與發行清單摘要 |
| `txEnabled` | 布林值。初始唯讀用 `false`，公開寫入必須另核准並重新鎖定 |

```sh
python3 deploy/net/mainnet/release.py --binary "$BINARY_DIR/borg-chain" \
  --public-dir "$PUBLIC" --lock-sha256 "$APPROVED_RELEASE_SHA256" --out "$NEW_RENDER_DIR"
```

- `release.py` 重新驗證雜湊與創世，再建立新目錄。六個專案各取對應角色目錄為根。Git 內的範本缺少核准值會拒絕展開。部署前以另一份受控 commit 固定已產生的設定，保存建置與部署兩種 SHA。各卷 `/data/approved.json` 只含 `role`、`commit`、`lockSha256`。三者分別對應角色、Caloud 注入的完整部署 SHA 和核准的 `release.json` 原始位元組 SHA-256。
- 透過平台設定各自的專案、獨立卷、先停後啟、禁止自動搬移及逐席人工晉升。`verify` 只做公開樣本的 `/live`、`/preflight`，不啟動節點。必須另核對平台的驗證卷與正式卷確實隔離。節點模式只接受 `CALOUD_ENV=production`，因此隔離演練使用獨立專案、鏈、網路、卷和身分，加上 `network=rehearsal`。一般 staging 不啟動。
- 對外僅開放驗證席的 QUIC 及兩個閘道的 HTTPS。內部健康服務在 8080，原始 RPC、Explorer、監控分別只聽回環位址 8555、8556、9017。驗證席不接公開 HTTP 路由。`/live` 供程序存活檢查，流量切換用 `/ready`。待創世、未見最終性推進、落後超過兩個區塊、無同儕、資料過舊或發生事故時就緒檢查回 503。
- 閘道提供 `/genesis/{manifest,genesis,pin}.json`、Explorer、`POST /rpc` 唯讀白名單。每批最多 16 筆。`POST /submit` 只受理單筆 `eth_sendRawTransaction`。請求上限 256 KiB、回應上限 12 MiB、每個閘道每 10 秒至多 120 次讀取和 10 次寫入，另由外層限流。設定見 [gateway.py](gateway.py)。

## 觀測、停寫與復原

```sh
python3 deploy/net/mainnet/watch.py --pin "$PUBLIC/pin.json" --gw-a "$GW_A_HTTPS" --gw-b "$GW_B_HTTPS"
```

外部獨立觀測機在本機運作一個已同步的跟隨節點，使用回環 RPC 與監控。每次執行回傳一份含 UTC 的 JSON，在共同已確定高度核對區塊、狀態根、供給和鑄造。退出碼 0 表示本次一致、1 表示缺資料或落後、2 表示重大事故。值班系統需另接通知並保存證據。連續 60 秒無進展警告，180 秒升級。未實際接通告警前不得視為完成值班驗收。

1. 一席離線即凍結其他席更新。分歧、疑似雙簽或異常發行時，在兩個入口撤下寫入路由並建立各自的 `/data/stop-transactions`。執行期間約 5 秒內停寫，移除檔案不會自動恢復。保留日誌與證據。P2P 仍可傳播交易。
2. 恢復簽署前先隔離舊簽署端。核對最後簽署高度、輪次、鎖定狀態、`signer.lock`、`signer.active`、`consensus/consensus-state.json` 與 `mdbx.dat`。程序鎖只保護同一檔案，複製卷須另有跨機隔離證據。無法排除更新簽署紀錄時，保持離線，交由安全與協定團隊處理。
3. 備份還原先在無簽署權的環境重建索引及同步，逐一核對已確定狀態。禁止以舊卷直接簽署、刪除啟用標記、重設創世或強行換鏈。更新時先備援閘道，再主閘道。驗證席一次只動一席，恢復同步且觀察至少 10 分鐘後才能更新下一席。只有版本與資料格式相容才可退回先前映像。

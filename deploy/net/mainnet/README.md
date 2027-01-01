# BorgChain 引導網部署手冊

2026-12-31 · 本機演練版。跨機測試與平台責任見[給 Caloud 的主網需求](../../../docs/spec/caloud-mainnet-requirements.md)。正式發布仍受 [P0 至 P4 放行條件](../../../docs/CALOUD-MAINNET-PLAN.md) 約束。[驗收紀錄](../../../docs/MAINNET-ACCEPTANCE.md) 列出已驗證的範圍。此目錄不包含已核准的映像、正式創世、網域、密碼或主網帳戶。以下指令預設從 Borg 儲存庫根目錄執行。

部署前確認控制面支援 FR-OPS-44 與 FR-OPS-45。以受控 JSON 檔 RUNNERS 記錄 v1 至 v4、gw-a 和 gw-b 對應的 Runner UUID，四席須分散，兩閘道須分開。對照 NET-2 的主機與故障範圍，禁止將實機配置提交到公開庫。準備環境與驗證席使用私有 `/live`，只有主網與明確指定測試網域的隔離閘道，在執行版通過 `/ready` 後才可公開。舊版控制面可能忽略這些欄位，禁止直接部署。

## 本機重現

```sh
(cd chain && cargo build --locked -p borg-node --bin borg-chain)
(cd deploy/net/mainnet && python3 -m unittest -v)
python3 deploy/net/mainnet/rehearse.py --binary chain/target/debug/borg-chain
```

前兩步需要 Rust 工具鏈、Python 3.9 以上和 Docker Compose 外掛（`docker compose`）。演練用 Unix 虛擬終端機、互不共用的臨時資料夾與回環連接埠，產生一次性的加密身分及鏈 99432002。程序內輸入密碼，無須 TPM。腳本測試四席與兩閘道、拒絕重複簽署者、創世前待命、第一筆零費用平台指令、門檻信標、讀寫隔離、兩個閘道的節點普查、算力缺值及 4 → 3 → 2 → 4 席。復原時將第二閘道的資料目錄離線移開，僅以原 P2P 身分和公開創世重新同步，在相同已確定高度核對區塊雜湊和狀態根，再次測試同席重複啟動遭拒。兩閘道另以一次性地址核對存證設定及公開路由，未部署發證合約。結束會停止所啟動的節點、清除暫存資料。僅供沒有正式金鑰的開發環境使用。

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

以 `python3 deploy/net/mainnet/resources.py --template` 產生受管制的資源清單。勿將真實聯絡資訊、IP 或專案資料提交 Git。缺項回傳 1，格式錯誤回傳 2。

- 六個角色各填專案、卷、Runner UUID、主機、故障範圍、實體裝置、TPM 與維運聯絡人。四席各需直連網段、獨立公網 IPv4 及 UDP 4720。兩閘道分屬不同主機及故障範圍並各有獨立的 HTTPS 網域。獨立觀測站須在 Caloud 外。兩個見證站分區部署，獨立於六角色主機，使用東京、首爾、大阪三區同一強一致儲存。
- `cpuCores`、`memoryBytes` 填實體數值，平台採可分配 90%。`otherCpuMillis`、`otherMemoryBytes` 填所有其他租戶及備份等已分配量，含暫停及待回收項目。同機各列數值要一致。每席 750m、每閘道 500m 和各 1024 MiB。常駐合計再加一份該機最大驗證額度。只有平台可保證逐機序列驗證才能填 `serialVerification=true`。
- `disk` 填唯一實體裝置 ID，同碟的 `capacityMiB` 與 `otherMiB` 一致。既有使用量加各角色的 `initialMiB`、90 倍 `dailyMiB`、`scratchMiB` 不得超過 70%。九項月費和額外重疊費按同幣別最小單位計算。兩網併行時須合計費用並使用共同預算，勿重複計同一費用。不得共用專案、卷、直連 IPv4、HTTPS 主機或見證權威分區。
- 正式準備時 `release.py --prepare mainnet` 加入 `--resources "$SHEET"`。先核對容量、放置、成本和見證站。正式執行版另填 `releaseSha256`，用下列命令取得清單摘要。十五項證據各存一份 `<項目名稱>.json`，包含 `check`（同項目名稱）、`status`（通過為 `passed`）、`contextSha256`（清單摘要）及受管制的驗收資料。清單的 `evidenceSha256` 填每份原始檔 SHA-256。禁止符號連結及重複證據。每份至多 16 MiB。清單摘要涵蓋除 `evidenceSha256` 外所有值。異動後須重新覆核。工具只查格式、關聯及摘要，覆核人仍須核實身分、時間及原始量測。
- 正式版 `release.py` 須另帶 `--resources "$SHEET" --evidence-dir "$EVIDENCE"`，核對發行鎖、六筆固定 Runner 與四個有效啟動位址，含換席後的新端點。隔離演練不能替代正式核准。

```sh
python3 -B deploy/net/mainnet/resources.py --context "$SHEET"
python3 -B deploy/net/mainnet/resources.py --check "$SHEET" --evidence-dir "$EVIDENCE"
python3 -B deploy/net/mainnet/resources.py --check "$SHEET" --evidence-dir "$EVIDENCE" \
  --concurrent "$OTHER_SHEET" --concurrent-evidence "$OTHER_EVIDENCE"
```

在兩閘道都關閉時以 `rehearse.py --binary "$BINARY" --no-transactions --direct-only` 測試四席、三席、兩席及恢復四席，再讓全部四席停機。沿用各自的原始資料和身分重啟，驗證停機前最後共同區塊的雜湊與狀態根未變，且在 180 秒內超過停機前最高確定高度至少兩塊。另在隔離機驗收實際 UDP 4720 轉送。就緒須同時符合原有鏈身分、同儕進度及至少兩個合格的直連同儕。見[決策及驗收目標](../../../docs/decisions/2027-01-01-caloud-direct-recovery.md)。

**部署限制**　一般專案不可自行轉接 `devices` 或設定 `ports`。由平台管理 UDP 轉送，透過各機的受控代理使用 TPM 2.0 封存與解鎖。正式環境必須另行核對版本、部署路徑與發行核准。四區隔離演練的範圍見[驗收紀錄](../../../docs/MAINNET-ACCEPTANCE.md)。不得以明文檔、環境變數、共用密碼或提高容器權限繞過。

## 首次建立空白卷

先在受控環境建置下文的映像，審核後取出映像摘要中的 64 碼小寫十六進位數字，填入 `IMAGE_SHA256`。以下以隔離演練為例。正式網須另行核准並使用 `--prepare mainnet` 及全新專案和卷。

```sh
python3 -B deploy/net/mainnet/release.py --runners "$RUNNERS" --prepare rehearsal \
  --image-sha256 "$IMAGE_SHA256" --out "$NEW_PREP_DIR"
```

若要預驗正式配額，在上述指令加 `--full-rehearsal`。這個選項只適用於 `--prepare rehearsal`，不會公開入口，也不會核准後續執行版。使用獨立見證的簽署環境要先在見證登記、在主機設定 `witness`，再給包含準備版在內的首次 `grant`。不得以既有環境重新初始化。容量與授權順序見[平台需求](../../../docs/spec/caloud-mainnet-capacity-witness.md)。

1. 六個角色各有一份準備版。單機試驗只取一個角色，以獨立 production 測試專案確認同名卷可跨版本保留。核對網路、角色、映像、部署 commit 和實際掛載點。驗證環境只重建公開樣本。
2. 準備版要求 `/data` 屬於執行帳戶（映像中為 UID/GID 65532），其他帳戶無權存取。只在空卷建立私有的 `keys/`、`public/` 與 `prepared.json`。後者記錄角色、網路、準備版的 commit 和映像摘要。相同準備版可在尚未填入資料時重啟。`/live` 與 `/preflight` 供平台檢查，`/ready` 保持 503。此階段不啟動節點、不開啟 UDP、不產生金鑰，也不提供上傳功能。直連測試須使用另一個已核准的無簽署權測試服務。
3. **先停止準備版並確認不再自動重啟**，再經平台受控作業交由各保管人建立金鑰及匯入公開資料。保留 `prepared.json`，不得換網或換席。部署鎖定版時仍須獨立核對 `approved.json` 與實際卷。準備版的 commit 與後續受核准的部署 commit 分開記錄。舊版已由保管人建立的卷可沿用原本的核准程序。

## NET-1、NET-3 身分與公開創世

以下為受控環境的操作順序。先由保管人核對獨立的四台機器、鏈 ID、UTC 啟動時間、保管人、提案比例、首筆費用政策與信標門檻。演練範例採等權四席、3/4 信標、`proposalBps=2000`、`firstDirective="quota-v1"`。這些值仍需正式決議。單一發牌機可接觸所有信標分片，須獨立稽核其記憶體與銷毀流程。

1. 各席使用空白專用卷，預先讓容器 UID/GID 65532 能讀寫自己的 `/data`。確認 `/data/keys` 及 `/data/public` 為專屬私有目錄。`/data/node` 交由 `arm` 初始化。分別建立帳戶、BLS、P2P 金鑰，保留 `seat` 的公開輸出。閘道只做密碼封存與 `node-key`，不得存放其他金鑰。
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
| `txEnabled` | 布林值。初始唯讀用 `false`，公開寫入必須另核准並重新鎖定。一般情況只控制閘道收單，空塊演練另見下文 |
| `rehearsalOrigins` | 選填。僅限新隔離鏈，兩個核准 HTTPS 來源啟用正式資源規格和閘道路由。省略時演練維持私有 |
| `rotationSha256` | 換席起每版都保留。`rotation.json` 原始位元組的 64 碼小寫 SHA-256，不含 `0x`。首次套用必須關閉提交 |
| `resumeAfterRotation` | 有 `rotationSha256` 且 `txEnabled=true` 時必填，其他情況禁止。包含停寫鎖摘要、換席後的已確定高度、區塊雜湊和狀態根，詳見下文 |
| `certificates`、`certificatesCodeSha256` | 啟用存證查驗時成對提供，未啟用時兩者都省略。前者為 `0x` 加 40 碼十六進位的非零合約地址。後者為核准合約執行碼的 SHA-256，64 碼小寫十六進位。僅兩個閘道接收 `--certificates`。任一值改變須重新核准並鎖定 |

發證合約須先完成部署及獨立查驗，再以新的發行鎖啟用查詢。以下指令從同一候選版本已覆核的建置結果計算 `certificatesCodeSha256`。雜湊輸入取 `deployedBytecode` 解碼後的位元組。不得使用建立合約的 `bytecode` 或整份 JSON 的摘要。

```sh
(cd chain/contracts && npm run check)
python3 -B - <<'PY'
from hashlib import sha256
from pathlib import Path
import json
code = json.loads(Path("chain/contracts/out/Certificates.json").read_bytes())["deployedBytecode"]
assert code.startswith("0x") and len(code) > 2
print(sha256(bytes.fromhex(code[2:])).hexdigest())
PY
```

確認所有欄位與外部簽核後產生六份部署設定。

```sh
python3 deploy/net/mainnet/release.py --runners "$RUNNERS" --binary "$BINARY_DIR/borg-chain" \
  --public-dir "$PUBLIC" --lock-sha256 "$APPROVED_RELEASE_SHA256" --out "$NEW_RENDER_DIR"
```

- `release.py` 重新驗證雜湊與創世，再建立新目錄。六個專案各取對應角色目錄為根。Git 內的範本缺少核准值會拒絕展開。部署前以另一份受控 commit 固定已產生的設定，保存建置與部署兩種 SHA。各卷 `/data/approved.json` 只含 `role`、`commit`、`lockSha256`。三者分別對應角色、Caloud 注入的完整部署 SHA 和核准的 `release.json` 原始位元組 SHA-256。
- 產生後的準備版與鎖定版在缺少 `CALOUD_ENV` 或 `CALOUD_COMMIT` 時仍可由 Compose 解析，供 Runner 查詢及停止既有容器。新節點在啟動時核對兩個變數、角色、映像摘要、發行鎖及卷內核准檔，缺值即拒絕。`start` 可能沿用容器建立時的環境，仍須核對舊環境是否已隔離。
- 透過平台設定各自的專案、獨立卷、先停後啟、禁止自動搬移及逐席人工晉升。`verify` 只做公開樣本的 `/live`、`/preflight`，不啟動節點。必須另核對平台的驗證卷與正式卷確實隔離。節點模式只接受 `CALOUD_ENV=production`，因此隔離演練使用獨立專案、鏈、網路、卷和身分，加上 `network=rehearsal`。一般 staging 不啟動。
- 對外僅開放驗證席的 QUIC 及兩個閘道的 HTTPS。內部健康服務在 8080，原始 RPC、Explorer、監控分別只聽回環位址 8555、8556、9017。驗證席不接公開 HTTP 路由。`/live` 供程序存活檢查，流量切換用 `/ready`。待創世、未見最終性推進、落後超過兩個區塊、無同儕、資料過舊或發生事故時就緒檢查回 503。
- 閘道提供 `/genesis/{manifest,genesis,pin}.json`、Explorer、`POST /rpc` 唯讀白名單。每批最多 16 筆。`POST /submit` 只受理單筆 `eth_sendRawTransaction`。請求上限 256 KiB、回應上限 12 MiB、每個閘道每 10 秒至多 120 次讀取和 10 次寫入，另由外層限流。設定見 [gateway.py](gateway.py)。存證合約設定只啟用查詢，公開入口不提供發證上傳或訂單索引。閘道核對已確定高度的合約執行碼，不符或未部署時 `/ready` 回 503。連線異常亦保持未就緒。

## 觀測、停寫與復原

```sh
python3 -B deploy/net/mainnet/watch.py --pin "$PUBLIC/pin.json" \
  --release "$PUBLIC/release.json" --lock-sha256 "$APPROVED_RELEASE_SHA256" \
  --gw-a "$GW_A_HTTPS" --gw-b "$GW_B_HTTPS"
```

外部獨立觀測機在本機運作一個已同步的跟隨節點，使用回環 RPC 與監控。每次執行回傳一份含 UTC 的 JSON，在共同已確定高度核對區塊、狀態根、供給和鑄造。`--release` 與 `--lock-sha256` 成對使用，核對兩個 Explorer 的鏈號、創世及存證啟用狀態。有核准鎖時，報告另列發行及換席摘要、兩端提交狀態與各自就緒區塊，並回查兩端 RPC 排除錯接。若有存證地址，三端各自對照發行鎖中的合約執行碼 SHA-256，缺碼或不一致視為事故。覆核人須確認發行鎖採用通過稽核的版本。兩個選項均省略時只做原有鏈上觀測。退出碼 0 表示本次一致、1 表示缺資料或落後、2 表示重大事故。值班系統需另接通知並保存證據。連續 60 秒無進展警告，180 秒升級。未實際接通告警前不得視為完成值班驗收。

`observerHealth` 記錄跟隨者的已確定高度、同儕數與鏈頭距今秒數。重啟後即使區塊相同，仍須等到跟隨者連上同儕、鏈頭未滿 60 秒且三端重新比對無警告，才可進行下一步。發生事故時先停寫調查，禁止只靠重試取得成功報告。

1. 一席離線即凍結其他席更新。分歧、疑似雙簽或異常發行時，在兩個入口撤下寫入路由並建立各自的 `/data/stop-transactions`。閘道在啟動時、每輪監控、查詢就緒狀態及轉交寫入前檢查此路徑。檔案、失效連結或無法檢查都會鎖住寫入。移除檔案不會讓同一程序自動恢復寫入。停寫檔須保留至受控交接，因為程序重啟會重新讀取當時的授權與檔案。停寫期間維持外部路由封鎖，保留日誌與證據。P2P 仍可傳播交易。
2. 恢復簽署前先隔離舊簽署端。核對最後簽署高度、輪次、鎖定狀態、`signer.lock`、`signer.active`、`consensus/consensus-state.json` 與 `mdbx.dat`。程序鎖只保護同一檔案，複製卷須另有跨機隔離證據。無法排除更新簽署紀錄時，保持離線，交由安全與協定團隊處理。
3. 備份還原先在無簽署權的環境重建索引及同步，逐一核對已確定狀態。禁止以舊卷直接簽署、刪除啟用標記、重設創世或強行換鏈。更新時先備援閘道，再主閘道。驗證席一次只動一席，恢復同步且觀察至少 10 分鐘後才能更新下一席。只有版本與資料格式相容才可退回先前映像。

### CM-05 Caloud 封存

六份 Compose 均要求 x-caloud-tpm: required。部署前須由管理員核對已核准的卷、服務、提交、映像與完整 Compose。主機需安裝 tpm-seal-v1 代理並為此環境核准掛載，驗證環境只做公開資料檢查。執行鎖定版的子程序只接受 caloud-tpm-v1 的密碼檔。

在同一授權環境、同一持久卷內，由保管人為既有金鑰庫建立指令設定 BORG_CALOUD_SEAL=1。這是後端選擇開關，不含密碼。代理固定為 /run/caloud-tpm/broker.sock。無此通道、授權遭撤銷、密文遭竄改或主機不符時必須停止。不可覆蓋既存的 password.seal。原生 TPM 的封存檔不自動轉換。

驗收可用 cargo build -p borg-keystore --example caloud_check 編譯獨立程式，在空白測試卷對應 /data 時依序執行 create 及 open。驗收程式不會建立鏈節點或簽署任何交易。不得使用正式卷。必須另外實測同機重啟、跨機拒絕及撤銷。已解封的程序仍須獨立隔離並停止。

### Caloud 發布與隔離驗收（CM-05）

六個角色目錄中的 `*.yml.example` 僅供審閱，請勿直接匯入或改名。使用上述 release.py 指令輸出到新目錄，核對六份映像、鎖定摘要與驗證計畫，再將輸出提交至受控版本。產生中途失敗會清除本次輸出。既有目錄一律保留。正式卷只可由該角色使用。

單席驗收使用獨立臨時專案、固定摘要的官方映像與空卷，無主網程式、簽章金鑰、公開主機埠或自動搬移。驗證階段只提供 /live 和 /preflight 並確認沒有 broker。核對未授權拒絕的 Runner 日誌時間及環境 ID，勿用殘存的驗證目錄推測授權對象。主機管理員只核准該環境、完整提交與控制面保存的 Compose 原始位元組摘要。

確認 runsc-tpm、UID 65532 及專案卷標籤後，在不監聽的容器執行已核對摘要的 borg-keystore 範例 caloud_check create，再用獨立程序執行 open。撤銷授權後，同一密封檔必須回報 Caloud TPM unavailable。停止程序，刪除驗收專案並核對容器、卷、網路、工作目錄與測試授權檔。禁止刪除既有角色的金鑰或資料。此測試不代表 HTTP 就緒或主網放行。

## 隔離演練與故障恢復

每個角色預留 1 GiB。簽署席 0.75 核，閘道 0.5 核，同機需另留驗證容器的容量。以固定 QUIC 位址重連，失敗間隔上限 4 秒。固定委員會預設輪次逾時為 1.5 個時槽，不改法定人數或出塊時槽。

正式容器啟動及運作期間以拋棄式挑戰測試原機 TPM 授權，約每 10 秒重驗。代理撤銷或不符會停止子程序，並非即時硬體封鎖。先隔離原程序並確認已退出，再對原環境、原身分、同一完整卷及核准提交重新授權。不得在新主機複製金鑰、重建 signer.active 或從過期狀態恢復簽署。永久遺失時維持停簽，交由鏈治理更換身分。唯讀閘道可保留身分及公開資料再同步。

### CM-01、CM-07 四區演練

| 模式 | 啟用方式 | 驗證席 CPU | 閘道 |
|---|---|---|---|
| 私有短測 | `network=rehearsal`，省略 `rehearsalOrigins` | 與閘道同一 Runner 的席位 0.5 核，其餘 0.75 核 | 私有 |
| 正式規格準備版 | `--prepare rehearsal --full-rehearsal` | 全部 0.75 核 | 私有，只準備空卷 |
| 正式規格隔離演練 | `network=rehearsal`，鎖定兩個 `rehearsalOrigins` | 全部 0.75 核 | 僅兩個核准測試網域，就緒後由 Caloud 轉送 HTTPS |
| 正式網 | `network=mainnet`，禁止演練選項 | 全部 0.75 核 | 另經正式覆核配置 HTTPS |

六個角色各 1 GiB，兩個閘道各 0.5 核。全部驗證席均為 `x-caloud-http: private`，準備版也全部私有。正式規格的驗證席與閘道共機時，連同一份驗證席副本至少要能配置 2 核、3 GiB，另加原租戶與餘裕。產生設定不代表已確認主機容量。

在已核准的 `release.json` 增加下列欄位即可採用正式規格隔離演練。網域僅為語法示例，須換成實際核准、已隔離的兩個測試網域。執行版只讀取發行鎖，無命令列開關可單獨公開路由。

```json
{
  "rehearsalOrigins": {
    "gw-a": "https://a.drill.example.org",
    "gw-b": "https://b.drill.example.org"
  }
}
```

- 兩個來源須不同，限小寫 DNS 名稱，不帶帳密、埠號、路徑、尾斜線或查詢參數。必須另核定鏈號，禁止 `99432001`、`99432002`。初始及換席後的四個 bootnode 都須使用不同的公開 IPv4 與 UDP 4720。各自的 `network.json` 維持 `name=rehearsal`，不可與主網共用卷、金鑰、網域或授權。
- Caloud 終止 TLS，對該角色覆寫 `X-Forwarded-Host` 和 `X-Forwarded-Proto=https`，並傳送相符的 `Host`。缺少或重複標頭、錯誤別名與跨閘道路由會遭拒。只允許無轉送標頭的內部 `GET /live`、`/preflight` 和 `/ready` 探測。仍須由平台限制直連及可信代理來源，禁止公開 8080 或原始 RPC。
- `txEnabled=false` 先測唯讀及切換。除下方空塊演練外，簽署端仍會交換信標交易，P2P 仍可傳播交易。待獨立核准再分階段測試 `/submit`。不可用舊空塊鏈解除限制。

Caloud 簽署席必須在首次授權前部署獨立見證及逐席憑證。核對 L、W、J、R、見證序號、鏈號、創世、席號、世代及 BLS 公鑰。只支援 H 的舊代理無法啟動新版簽署席。參閱 [Caloud 操作手冊](https://github.com/CAFECA-IO/Caloud/blob/main/docs/signing-witness.md) 與[互斥決策](../../../docs/decisions/2026-12-31-caloud-fence.md)。

本機隔離回歸使用 `python3 -B deploy/net/mainnet/rehearse.py --binary chain/target/debug/borg-chain --no-transactions`。此模式在全部六個程序都傳入 `validator --no-transactions`。僅限核對發行資料的演練鏈 99432002，第一次使用時需從空鏈開始。各節點將模式鎖定在資料目錄，重啟時仍須指定。不產生平台指令和信標份額交易，停用交易池，拒絕帶交易的提案及同步區塊。此模式不測試信標交易流程。Caloud 的發行鎖同時滿足 `network=rehearsal`、`pin.chainId=99432002` 和 `txEnabled=false` 才會帶入此參數。其他情況的閘道提交流程不變。逐塊檢查交易清單，僅以空資料確認閘道拒絕提交，量測退出兩席後恢復至兩個新確定區塊的時間。只使用回環介面和臨時目錄，不代表跨區、主機代理或 NitroTPM 驗收。

### CM-07 首次永久換席

限第一次更換引導驗證席。換席需要協調停機。原創世、發行釘選檔與歷史區塊保持不變。首次換席版先關閉兩個閘道提交。後續依下節恢復。Caloud 角色執行 CLI 必須設定 `BORG_CALOUD_SEAL=1`，以同一沙箱的代理授權及 `--seal` 開啟原機金鑰。

1. 先隔離原席網路與排程，立即在獨立見證以原環境代號及身分摘要執行 `retire`，保存傳回的退役證據。原機可達時也停止容器並退役原授權，無法連線時保持隔離。不要用原席金鑰核准換席。在可用的三個驗證席及兩個閘道停機設定 `node/consensus/halt-after`，內容為未來期末高度的十進位整數。標準期長為 14,400。重啟後等待到達該高度。
2. 新席在另一台 TPM 主機，以新憑證、新卷和新授權登記同席號的世代 1，在本地產生全新帳戶、BLS 與同儕金鑰，透過 `bootstrap seat` 匯出公開身分。依原順序替換一席後執行 `bootstrap deal` 產生全新信標群組和四份加密分享。不得傳送未加密金鑰。
3. 比對兩地閘道的最終高度、雜湊及狀態根。停機保留各席原始安全狀態和 `consensus/epoch-proofs/<期號>.cbor`。提案欄位為 height、finalized、retirement、seat（自 1 起）、replacement、endpoint、group、shares。獨立審查退役證據及其摘要，不能只採信提案內的值。
4. 三席各自在原卷執行 `bootstrap approve-rotation`，提供原發布檔案、角色、金鑰、資料目錄、提案及獨立見證的高度、區塊雜湊、退役摘要與期末證明。依原席號遞增順序組成三個簽名的 JSON 陣列，用 `bootstrap verify-rotation --out rotation.json` 產生憑證。核對三席見證狀態的提案摘要一致後，以該摘要及新公鑰在見證端執行 `activate`。任何不同意或寫入失敗均停止。
5. 新席只從已停機、從未簽署的閘道拷貝已核對的區塊資料，不使用其引擎狀態、金鑰或身分。執行 `bootstrap arm-replacement`。四席分別用 `bootstrap import-share` 匯入新分享。以上兩步和後續每次啟動均要附上 `--rotation` 和 `--rotation-sha256`（含 0x 前綴）。
6. 六個角色的公開檔案加入同一份 `rotation.json`，鎖定 `rotationSha256`（不含 0x 前綴）及 `txEnabled=false`。重啟後跨區比對首個生效區塊和後續狀態根，記下新席投票筆數，重新啟動新席後確認見證新增不同輪的投票，六端在更高區塊一致且原席紀錄未變。只見到 RPC 就緒或其他三席持續出塊，不能判定新席恢復投票。缺少憑證、資料庫不符或主機高水位不符時，保留證據並停簽，禁止清空鎖檔重試。

### CM-07、CM-08 換席後恢復提交

1. **取得停寫鎖和公開憑證。** 保留原版 `release.json` 的逐位元組副本 `rotation-closed.json`，不要重新排版。兩版鎖和 `rotation.json` 放在同一公開資料目錄，該目錄只供受控交付。現有 `/genesis/` 僅提供創世三檔。另經可驗真的管道向外部觀測者交付原始換席憑證（含期末證明）、發行鎖與獨立核准的摘要。新跟隨者要先依換席邊界設定 `consensus/halt-after` 並同步至期末，再附憑證重啟。不得複製簽署卷。
2. **獨立驗證。** 在不使用金鑰和資料卷的環境執行下列命令。`ROTATION_SHA256` 是核准的檔案摘要，不帶 `0x`。輸出 `height`、`digest` 與新委員會的 `bootnodes`。`digest` 是換席提案挑戰的 Keccak-256，須與各機 `node/rotation.pin` 的 32 位元組一致。另須人工核對退役與見證紀錄。工具僅能驗證公開憑證、原委員會的期末證明與三席授權。

```sh
"$BINARY_DIR/borg-chain" bootstrap inspect-rotation \
  --manifest "$PUBLIC/manifest.json" --genesis "$PUBLIC/genesis.json" \
  --release-pin "$PUBLIC/pin.json" --rotation "$PUBLIC/rotation.json" \
  --rotation-sha256 "0x$ROTATION_SHA256"
```

3. **保留共同檢查點。** 依「觀測、停寫與復原」執行 `watch.py`，指定停寫鎖與其已核准摘要。確認外部跟隨者及兩閘道在換席後同一高度具備一致的區塊、狀態根、供給和合約證據。兩端 `/ready` 的 `releaseSha256`、`rotationSha256` 須相符且 `submitEnabled=false`。只有三端皆齊全、共同高度嚴格大於換席高度、沒有警告或事故，才可取得 `resumeCandidate`。沒有該欄位即不得推進，即使退出碼是 0。觀測不會發行、簽核或開放交易。
4. **另做雙人覆核。** 確認新席已重啟並在其參與下推進、舊席已退役、兩個閘道都拒絕寫入。將 `resumeCandidate` 原樣置入新鎖的 `resumeAfterRotation`。保留所有其他部署輸入，包括同一 `rotationSha256`、鏈號、創世、來源、映像、合約及網域。只改 `txEnabled=true`、新的受保護 `releaseTag`、`reviewers` 與新的 `approvalRecordSha256`，並新增上述欄位。新舊鎖各需兩位不同覆核人。工具核對格式和摘要，外部簽核身分與退役證據須另行驗真。

| `resumeAfterRotation` 欄位 | 約束 |
|---|---|
| `closedLockSha256` | 原始 `rotation-closed.json` 的 SHA-256，不含 `0x` |
| `height` | 正整數，嚴格晚於憑證的 `proposal.height` |
| `blockHash`、`stateRoot` | 該已確定區塊的雜湊及狀態根，皆為 `0x` 加 64 碼小寫十六進位 |

5. **逐一發布。** 以新鎖摘要重新產生六份設定，核對每一部署提交、Compose、平台授權及各卷 `approved.json`。先在上游維持兩端停寫，逐台停止舊程序，交接檔案與授權，再以新鎖重新啟動。先備援閘道、再主閘道，驗證席一次一席。不得讓新舊程序同時持有同一席位。原有 `stop-transactions` 只能在經核准的停機交接期間解除。新程序若仍看到該路徑，會繼續停寫直至再次覆核重啟。
6. **逐端驗證後開放。** 節點必須帶同一份換席憑證。每輪健康檢查都在本機複驗核准區塊，已超過該高度則回查歷史區塊。若曾通過但本輪缺少該區塊，仍會停止收單並回報未就緒。高度、雜湊或狀態根不符會鎖定 `finality_conflict`。先對受控入口以新鎖觀測，確認兩端 `submitEnabled=true` 且三端均可複驗檢查點，再開放上游。送一筆獲准的測試交易，等三端確定高度皆到達收據區塊，再依交易雜湊逐端比對完整收據、執行結果及共同高度的狀態根。遇到發行鎖不一致、簽署疑慮或收據分歧，立即關閉兩端提交並保全證據，禁止重送或刪除換席紀錄。跨版本交接時不要把新舊鎖混合的觀測報告當作放行證據。

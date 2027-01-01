# Borg 對 Boltchain 的修改

協定修改都標註 `Borg patch`，沒有安裝協定掛鉤時（上游的 `boltchain` 執行檔）行為完全不變。規格見
`../docs/design/CHAIN-C0.md` §4。協定補丁：`patches/borg.diff`（可對上游 `patch -p1` 重新套用）。

| 檔案 | 修改 | 原因 |
|---|---|---|
| `crates/consensus/src/{engine,tests}.rs`、`node/src/validator.rs`、`sim/src/lib.rs` | CM-03 [加權委員會逾時](../docs/decisions/2027-01-02-weighted-timeouts.md) | 已有當輪逾時證書的換輪與同輪無回覆分開計時。固定席、無 Borg 掛鉤與等權席保留原計時 |
| `crates/sim/src/{lib,main}.rs` | CM-03 固定四席集體重啟及僅三席復原的可重現測試模式 | 以保存的檢查點重建引擎，保留通用情境與驗收標準 |
| `crates/consensus/src/{engine,tests}.rs`、`node/src/validator.rs` | CM-03、CM-07 固定四席重啟時在未取得證書的最後一輪只等待或送出逾時。超過三分之一有效權重的同輪逾時可讓落後者加入逾時 | 防止兩兩停在不同輪。重新驗證已保存的前輪逾時證書，以免三席重啟時失去證明。提案、投票、見證與三票證明規則不變 |
| `crates/net/src/direct.rs`、`net/src/lib.rs`、`node/src/{p2p,validator,metrics}.rs`、`primitives/src/metrics.rs` | CM-03 固定同儕錯開重撥、更新 NAT 來源埠、逐連線身分與訂閱檢查，另報健康直連數 | 四席在閘道關閉時自行組網，不改變一般節點的撥號及共識規則 |
| `crates/net/src/tests.rs` | macOS 用 `lsof` 統計測試行程已建立的 TCP 連線，並確認有監聽中的通訊端 | macOS 沒有 Linux 的 `/proc/self/fd` |
| `crates/node/tests/m46_finality.rs` | 檢查整段私有分支的重組次數、深度與最終鏈頭 | 同難度時，雜湊排序可能讓重組提早發生，最後一塊只延長新鏈 |
| 上游程式、合約、腳本與設定的註解（2026-12-19） | 依 `../docs/DESIGN-LANGUAGE.md` §3.3 補上類型、日期與作者，保留 CLI 說明與工具指令 | 同步上游時另行套用註解格式，避免把純排版變更混入協定補丁 |
| `crates/exec/src/hooks.rs`（新檔） | `ProtocolHooks` 介面、`install()`、`StateAccess`、precompile provider `BoltPrecompiles`、唯讀狀態 `ReadOnly`；`TxInfo.nonce`、`begin_block` 的 `BlockInfo`（出塊者、gas 上限、base fee） | 協定模組的唯一掛載點；Vinculum 收錄保證要知道每個區塊的出塊者與空間、每個 nonce 用在哪裡（C1.5） |
| `crates/exec/src/lib.rs` | `pub mod hooks`；`transact()` 使用 `BoltPrecompiles` | 所有 EVM 都看得到協定 precompile |
| `crates/exec/src/block.rs` | 三個 EVM 建構點使用 `BoltPrecompiles`；`add()` 在 EVM 前呼叫 `validate_tx`、之後呼叫 `after_tx`，免費交易的 gas price 與 base fee 為 0；新增 `TxRejection::Protocol`、`protocol_begin_block()`（帶 `BlockInfo`）、區塊狀態的 `StateAccess` 實作；`TxInfo` 帶 nonce | 交易進入 EVM 前的帳戶規則、免費系統交易、交易冪等鍵 |
| `crates/chain/src/lib.rs` | 系統呼叫之後呼叫 `protocol_begin_block(epoch_slots)`；`TxRejection::Protocol` 視為永久無效 | 每期結算（再生費） |
| `crates/rpc/src/call.rs` | `eth_call`／`eth_estimateGas` 的 EVM 使用 `BoltPrecompiles` | 以 `eth_call` 讀取協定狀態 |
| `crates/rpc/src/lib.rs` | `HeadState` 實作 `protocol_check`（對最新狀態執行 `validate_tx`） | 交易池收單時就套用帳戶規則 |
| `crates/txpool/src/lib.rs` | `AccountState::protocol_check`（預設不檢查）、`AddError::Protocol`、`PooledTx::free`（免費交易的 tip 視為 0、成本只有 value） | 收單時拒絕違規交易；免費系統交易能排進區塊 |
| `crates/exec/src/hooks.rs`、`crates/exec/src/block.rs`（C2） | `StateAccess::mint`（只有區塊開頭的狀態支援）；`ProtocolHooks::resolve_sender`（預設回傳簽署者）、`TxInfo.signer`；`BlockBuilder::add` 先以 `resolve_sender` 把簽署者換成它代表的帳戶，再建 EVM 環境與 `TxInfo` | 結算時鑄造身份獎勵與分配（CHAIN.md §5.3）；換金鑰不換地址（§4.3，`docs/decisions/2026-11-09-key-rotation.md`） |
| `crates/exec/src/hooks.rs`（C2 第三段） | `JournalAccess` 實作 `mint`（`balance_incr`，隨呼叫框架回滾） | 成熟期預支在鎖進推論通道時才鑄造（CHAIN.md §4.8、§4.11） |
| `crates/txpool/src/lib.rs`（C2） | `AccountState::resolve_sender`、`protocol_check` 多一個 `signer` 參數；`PooledTx.signer`；交易池依帳戶排 nonce，`best()` 交出簽署者讓區塊執行時再解析 | 同上：換過金鑰的帳戶以新金鑰送交易 |
| `crates/rpc/src/lib.rs`（C2） | `HeadState` 實作 `resolve_sender`（對最新狀態），`protocol_check` 的 `TxInfo` 帶 `signer` | 同上 |
| `crates/node/src/keystore.rs` | `set_password()`：預先設定這個行程開啟 keystore 用的密碼，優先於 `BOLT_PASSWORD_FILE`、`BOLT_PASSWORD` 與終端機 | 金鑰保存（PLAN §11.5）：密碼由 TPM 解封，不放在檔案或環境變數 |
| `crates/node/src/devnet.rs` | `DevnetArgs.host`（`#[arg(skip)]`），交給 RPC 的 `bolt_hostBlocks`／`bolt_getBlocks` | Vinculum 物件（C1.5）：`borg-chain devnet` 以 `<datadir>/objects/` 保存 git 物件區塊 |
| `crates/node/src/validator.rs` | `Extension` 介面（`on_tx`、`on_message`、`on_tick`）、`Validator::run_with`（`run` 不變）、`ValidatorArgs.ext`／`.host`（`#[arg(skip)]`）；交易池收單（本機與 gossip）時交給擴充、共識主題上解不出共識訊息的交給擴充並可回送、約每秒一次加入擴充的交易 | 多驗證者節點的 Borg 擴充（C1.5）：收錄回執的交換與檢舉、信標分片自動送出；`borg-chain validator` 的 Vinculum 物件保存 |
| `crates/node/src/follow.rs` | `ValidatorArgs` 加上兩個新欄位 | 同上 |
| `crates/node/src/explorer.rs` | `Extension` 型別、`set_extension()`；`respond()` 對 GET 先問擴充，沒有安裝或回 `None` 時照原本的路由。2026-12-08：`OnIndex` 型別、`set_on_index()`，`spawn_address_index()` 開地址索引時一起呼叫；`index_html()` 改成 `pub` | 內建瀏覽器的 Borg 頁面（CHAIN.md §3A.1）：`borg-node` 提供 `/borg…`、`/api/borg/…` 與 `/ext.js`；Borg 事件索引跟地址索引同一個開關（`docs/decisions/2026-12-08-explorer-borg.md`） |
| `crates/node/src/explorer/index.html`（2026-12-08） | 擴充頁面的入口：`window.EXT = { pages, nav }` 與 `<script src="/ext.js">`（沒有擴充時 404，不影響頁面）；`route()` 先找 `EXT.pages[page]`，站內連結與導覽列的選取也認得擴充頁面；導覽列加上 `EXT.nav` 的圖示。第二期：`EXT.search`，`doSearch()` 先問它（回傳路徑就導過去，`null` 照原本的搜尋） | Borg 頁面用瀏覽器主體的樣式、導覽與中英切換（`docs/spec/explorer-borg.md`）；全域搜尋認得 drone、持有者、Locutus 與委託、案件、雇用編號。合併上游時保留這五處 |
| `contracts/src/BorgOwnerAccount.sol`、`contracts/build.mjs`、`contracts/out/BorgOwnerAccount.json`（2026-12-10） | 新增 Borg 主人的參考合約帳戶（Passkey 以 P256VERIFY 驗、工作階段金鑰、代送的 `execute`、ERC-1271）；`build.mjs` 的 `WANT` 加一行 | 主人可以是智能合約（`docs/decisions/2026-12-10-owner-contract-erc1271.md`）；合併上游時保留 |
| `Cargo.lock` | 加入 `borg-protocol`、`borg-node` | 新 crate |
| 全部（`scripts/rename-borgchain.py`） | 套件與 Rust 路徑改名：`boltchain` → `borgchain`、`bolt-*` → `borgchain-*`；節點執行檔 `borgchain`；註解、訊息、瀏覽器畫面與文件的 Boltchain → BorgChain；版本字串 `borgchain/v…`。第二步（同日）：網域標籤、p2p 主題、RPC 方法、指標、環境變數、原生代幣 BOLT → nanite、合約（重新編譯）也改；`third_party/`、上游的連結不改；瀏覽器頁首的 logo 圖在 2026-12-07 另外換掉（下一列） | 鏈的正式名稱 BorgChain（`docs/decisions/2026-12-05-borgchain.md`）。合併上游時先在上游副本上跑這支腳本，再套 `patches/borg.diff` |
| `crates/node/src/explorer/index.html`（2026-12-07） | 頁首 logo（PNG，329×72）的文字由 BOLTCHAIN 改成 BORGCHAIN：閃電與字型不變，B、O、C、H、A、I、N 取自原圖，R、G 依原字型的筆畫補上；圖檔另存 `assets/borgchain-logo.png`，合併上游時以它替換 `alt="BORGCHAIN"` 那張圖的 base64 | 主人要求瀏覽器的 logo 顯示 BORGCHAIN |
| `crates/node/src/explorer/index.html`、`README.md`、`genesis/README.md`、`deploy/testnet/README.md`、`docs/images/borgchain-overview.svg`（2026-12-14） | 畫面與說明裡的單位由 nanite 改回 BOLT（只改顯示文字；`nanite()`、`stakeNanite`、`WEI_NANITE` 等名稱與 API 欄位不變）。`scripts/rename-borgchain.py` 仍會把文字裡的 BOLT 改成 nanite，同步上游前要先調整 | 主人決定（Borg `docs/decisions/2026-12-14-bolt-unit.md`） |
| `Cargo.lock`（2026-12-20） | `borg-node` 使用 `rusqlite` 建立唯讀查詢用的獨立索引 | 節點從正式區塊與收據重建 Explorer |
| `contracts/src/StakingManager.sol`、`contracts/src/BorgBootstrapStaking.sol`、`contracts/build.mjs`、`contracts/out/BorgBootstrapStaking.json` | 父合約開放覆寫，既有產物保持一致。另編譯固定四席的引導合約，拒絕登記、入金、退出、提款與修改收款人 | 引導席不需質押，不提前開放競選或凍結使用者資金 |
| `crates/primitives/src/genesis.rs`、`crates/system/src/{artifacts,genesis,hooks,tests,deal_tests}.rs` | 增加 Borg 引導設定，安裝固定席位，保存當期委員會及抽查成績，改以已預付的歷史預算結算。涵蓋引導限制、三副本租金與保證金 | [主網及收益驗收](../docs/MAINNET-ACCEPTANCE.md)。既有測試網保留上游獎勵 |
| `crates/exec/src/{block,hooks}.rs`、`crates/chain/src/lib.rs` | 接入委員會與逐塊供給掛鉤。按實付 gas 計列基本費與小費，核對餘額變化、發行及銷毀。引導設定重播時驗提案者、隨機數揭露、父區塊證書與交易鏈 ID | 協定重算使用一致的工作證據，阻止重複發行和跨鏈交易 |
| `crates/node/src/{validator,p2p,devnet}.rs` | 注入已解密的 P2P、簽署身分，核對固定收款人，等待創世後留下啟用記號。一般入口拒絕啟動專用引導設定 | 區分驗證席及無簽署權的閘道，限制簽署與重啟路徑 |
| `crates/node/src/explorer.rs`、`crates/node/src/explorer/{index.html,globe.js,verify.js}` | 提供 v2 擴充入口、共用方法名稱、原路由與內嵌地球。修正免費交易銷毀顯示與存證事件、標頭驗證。Borg 頁面與新 API 位於 `crates/borg-node` | [Explorer v2](../docs/spec/explorer-v2.md) 及[全球節點與算力](../docs/spec/explorer-network.md)。主體仍可單獨運作 |

- 2026-12-31 CM-02 · net 已知 QUIC 端點重撥最長等待改為 4 秒，每 5 秒檢查超過 20 秒未訂閱的同儕，未修改共識門檻。
- 2026-12-31 CM-07 · node 的 Caloud 簽署席將持久化狀態摘要同步到卷外，啟動與送出前檢查。未修改線上訊息格式。

CM-07　borg-node 的 ceremony 與 bootstrap 提供首次換席離線授權核對，不變更創世。

CM-07 首次換席使用已核對的期末最終確認證明和三席授權。chain 的歷史重播以父區塊所屬期別核對憑證，生效區塊以新名單核對提案並寫入協定狀態。node 依期別查詢名單並拒絕資料目錄撤回換席紀錄。exec 的選用掛鉤提供已生效換席摘要的位置。僅供已核對的 Borg 啟動流程使用。

CM-07（2026-12-31）在 `crates/consensus/src/{engine,tests,types}.rs` 增加可拒絕簽署的授權介面，於 `crates/node/src/{lib,validator,witness}.rs` 接上 Caloud 獨立見證及共識檢查點。未安裝授權介面時沿用原簽署流程。

CM-07 的 `validator --no-transactions` 限定演練鏈 99432002 與已核對的發行資料。驗證者和閘道的資料目錄都鎖定此模式。停用信標交易和其他自動送單，將交易池容量設為零，建置、檢查及同步區塊時拒絕非空交易清單。一般啟動的交易規則不變。

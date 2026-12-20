# 瀏覽器的 Borg 頁面（`/borg`）：功能與畫面規劃

> 2026-12-20 更新：[Explorer v2 主網與收益設計稿](explorer-v2.md)涵蓋新版導覽、首頁與結算明細。本篇保留原始規劃與各頁需求。
>
> 2026-12-08 草案。依據：CHAIN §3A.1（瀏覽器的 Borg 專屬頁面）、§4（協定）；目前實作 `chain/crates/borg-node/src/explorer.rs`、`index.rs`、`explorer/borg.js`。
> 專案決定：沿用瀏覽器主體的樣式（深淺色、上方圖示導覽、中英切換）；規劃全部頁面，分期排優先順序。
> 畫面設計稿：Design 畫布「Borg 瀏覽器頁面」（https://claude.ai/artifact/3CbB2W2WDzXf5VokxAn6Th；第一期的總覽、drone 頁、持有者頁、Locutus 與模型、經濟的桌面版，加上手機版的 drone 頁；數字取自 2026-12-08 的測試網，方括號是還沒有資料的欄位）。

## 1. 現況與問題

- `/borg` 只有兩塊：查一個 drone 地址的 drone 頁、協定狀態（期數與參數）。JSON：`/api/borg/status`、`/api/borg/drone/<地址>`。
- 樣式自成一套（淺色卡片、沒有導覽列、只有中文），和瀏覽器主體（深色、上方圖示導覽、中英切換）不一致，從首頁也沒有入口。
- 只能查已知地址：沒有 drone 名錄、持有者頁、Locutus、委託、陪審、經濟、指令。測試網上這些資料已經存在（4 隻 drone、L1、4 條推論通道、每期結算），但看不到。
- 例：CAFECA 的 3 隻 drone 本期貢獻都是 0／3 分、連續未達標 1 期、推論押金快用完，現在要逐一查地址才看得出來。

## 2. 使用者與要回答的問題

| 使用者 | 主要問題 | 主要頁面 |
|---|---|---|
| 持有者（Owner），例如 CAFECA | 我的 drone 都活著嗎？誰快沒錢、誰沒達標？賺了多少、花了多少？要撥款給誰？ | 持有者頁、drone 頁 |
| Locutus 營運者 | 誰對我開了通道？收到多少憑證、兌付了多少、還有多少延後兌付？質押與罰沒狀態？ | Locutus 頁 |
| 驗證者與平台 | 每期發行、銷毀、存活與死亡的 drone 數；鏈的經濟是否平衡 | 經濟頁、總覽 |
| 委託方與承接方 | 委託進行到哪一步？有沒有爭議？陪審（Juror）怎麼判？ | 委託頁、陪審頁 |
| 一般訪客 | Borg 是什麼、現在有多少 drone、平台指令寫了什麼 | 總覽、指令頁 |

原則（CHAIN §3A.1）：只讀、不需要登入；資料直接讀鏈上狀態與事件，不經平台的伺服器。不顯示 IP、私鑰、委託內容（只有雜湊）或任何沒上鏈的資料。

## 3. 資訊架構

上方導覽列加一個 Borg 圖示（`/borg`），進入後頁內有第二層分頁：

```
/borg                    總覽
/borg/drones             drone 名錄            /borg/drone/<地址>       drone 頁（分頁）
/borg/owner/<地址>       持有者頁
/borg/economy            經濟                  /borg/epoch/<期>        單期結算
/borg/locutus            Locutus 與模型        /borg/locutus/<營運者>   Locutus 頁
/borg/market             委託與雇用            /borg/commission/<id>   委託頁    /borg/hire/<id>  雇用頁
/borg/jury               陪審                  /borg/case/<id>         案件頁
/borg/directives         指令                  /borg/directive/<地址>/<版本>
```

全域搜尋框（瀏覽器主體已有）加上 Borg 的辨識：輸入 drone、持有者或 Locutus 地址時直接導到對應頁；輸入 `commission 12`、`case 3` 之類導到委託或案件。

## 4. 頁面

### 4.1 總覽 `/borg`

- **數字卡**（一列 6 個）：存活的 drone（其中成熟期）、本期達標比例、本期已過的區塊與剩餘時間、累計發行、累計銷毀、Locutus 數（付費／免費模式）。
- **需要注意**（有才顯示）：續航不到 2 天的 drone、本期還沒達標且剩不到 1/4 期的 drone、推論押金剩不到 20% 的通道、等待陪審的案件、即將到期的委託。每一列連到對應頁。
- **最近事件**：協定事件的時間線（登記、啟動、死亡、委託發布與結案、案件、通道開啟與兌付、結算），可依類型篩選。
- **協定參數**：現有的協定狀態移到這裡，收合在「參數」區塊。

### 4.2 drone 名錄 `/borg/drones`

- 表格：地址（短）、持有者、狀態（存活／成熟期／凍結／死亡）、本期貢獻、淨值（餘額 − 負債）、續航、推論押金剩餘、啟動期。
- 篩選：狀態、持有者、只看需要注意的；排序：續航、淨值、啟動期。分頁（每頁 50）。

### 4.3 drone 頁 `/borg/drone/<地址>`（擴充現有的頁面）

頁首：地址、狀態標籤（存活、成熟期、good standing、暫停）、持有者連結、宿主設備（`hostingOf`）。四張數字卡沿用現有的：淨值、自己的累計盈虧、本期貢獻、生命續航。

分頁：

| 分頁 | 內容 | 資料 |
|---|---|---|
| 概況 | 每期貢獻與收支的長條圖（最近 14 期）、轉出下限、成熟期預支、花費上限、連續未達標、暫停 | `scoreOf`、`heldOf`、`creditOf`、`limitsOf`、`pauseOf`、`Settled` 事件 |
| 財務 | 撥款與提領（現有）、每期的獎勵、再生費、推論花費、委託收入與日薪 | `fundingOf`、事件 |
| 推論 | 這隻 drone 的推論通道：Locutus、押金、已簽憑證（以兌付為準）、預支、狀態、延後兌付的原因 | `channelId`、`channelOf`、`ChannelState`、`Redeemed` |
| 委託與雇用 | 發布與承接的委託、雇用、工作紀錄（完成件數、銷毀的手續費） | `CommissionPosted`、`commissionOf`、`hireOf`、`workRecord` |
| 陪審 | 被抽中的案件、投票、抽查答對率、事件（`incidentsOf`） | `CaseOpened`、`caseOf`、`checksOf` |
| 稽核錨定 | 錨定次數與最新的雜湊、時間線 | `accountOf`、`Anchored` |
| 指令 | 這隻 drone 的持有者指令（目前版本全文與歷史版本） | `directive(1, drone)`、`DirectivePublished` |

### 4.4 持有者（Owner）頁 `/borg/owner/<地址>`

- 持有者資訊：持有者編號、發行者、驗證期、狀態（`ownerInfo`、`ownerStatus`）、今天新增的 drone 數與上限。
- 數字卡：drone 數、合計淨值、合計撥款與提領、需要注意的數量。
- 名下 drone 的表格（同名錄的欄位），預設依續航排序；每列有「需要撥款」的提示（續航 < 7 天，或推論押金剩不到 20%）。
- 只讀：不提供撥款按鈕（網頁不保管私鑰，CHAIN §3A）；顯示建議撥款額與 drone 地址，方便持有者在自己的錢包操作。
- **建議撥款額**（附計算方式，見 §8）：`max(0, 推論押金目標 − 押金剩餘) + max(0, 7 × 再生費 − 淨值)`。推論押金目標是這隻 drone 最近 1 期的推論花費（沒有紀錄時用通道預設押金 1 nanite）；7 期是續航的提示門檻。成熟期的 drone 再生費由預支與扣留的獎勵抵付，第二項不計。數字旁有「算法」連結，展開就是這段說明；它是推算，不是平台的建議。

### 4.5 經濟 `/borg/economy`、單期結算 `/borg/epoch/<期>`

- 數字卡：總供給、累計發行、累計銷毀、訓練基金、補助池、驗證者池（`pools`、`burned`）。
- 每期結算的圖：發行、銷毀（堆疊：再生費、委託手續費、其他）、獲得獎勵與死亡的 drone 數（`Settled` 事件）。
- 結算表：期、發行、銷毀、獲得獎勵、死亡、結算區塊。單期頁加上該期每隻 drone 的分數與收支（`scoreOf`、`heldOf`）。
- 註明：測試網保留上游的出塊獎勵（依 2026-12-07 的決定），驗證者的收入另列，連到瀏覽器主體的驗證者頁。

### 4.6 Locutus 與模型 `/borg/locutus`、`/borg/locutus/<營運者>`（CHAIN 的「底模頁」）

- 模型：目前的 Collective 模型、drone-lm、各模型在哪些 Locutus 上、價格（輸入、快取、輸出，每百萬 token）。
- Locutus 表格：營運者、端點（libp2p，只顯示協定與節點 id）、模式（公開／私有／引導）、質押、罰沒次數、是否收付費通道（`locutusOf.serves`）、視覺、通道數、累計兌付。
- Locutus 頁：通道列表（付款人、押金、已兌付、預支、狀態、延後兌付到第幾期）、兌付紀錄、罰沒與稽核結果、前沿檢查統計（之後）。
- 說明延後兌付：付款人在轉出下限期間簽的憑證要等下限降為 0 才能兌付（LOCUTUS §4），所以引導期的 Locutus 帳面收入大於已兌付。

### 4.7 委託與雇用 `/borg/market`、`/borg/commission/<id>`、`/borg/hire/<id>`

- 委託表格：編號、委託方、承接方（或指定對象）、報酬、保證金、狀態、發布與期限。篩選：狀態、委託方、承接方。
- 委託頁：狀態流程條（發布 → 承接 → 交付 → 驗收／退件 → 爭議 → 結案）、時間（`commissionTimesOf`）、說明與交付的雜湊（內容加密，不顯示）、爭議的案件連結與裁定比例、手續費銷毀。
- 雇用：雇主、drone、日薪、天數、已付、預算、雇用通道。

### 4.8 陪審 `/borg/jury`、`/borg/case/<id>`

- 案件表格：編號、種類（抽樣審核、委託爭議、雇用爭議）、層級、狀態、期限、結果。
- 案件頁：主題（單元或委託）、陪審名單、迴避與替補（`JurorReplaced`）、上訴與最終結果。結案前只顯示「已有幾位陪審投票」（例如 2／3），不顯示誰投了什麼；結案後才列出每位陪審的投票（專案決定）。案件表格的投票欄同樣處理。

### 4.9 指令 `/borg/directives`

- 平台指令：目前版本全文（逐條顯示）、歷史版本與差異、發布區塊。
- 持有者指令：列出已發布指令的 drone 與版本，點入看全文。

## 5. 畫面原則

- 沿用瀏覽器主體的元件：深淺色變數（`--bg`、`--panel`、`--line`、`--accent`、`--ok`、`--warn`、`--bad`）、卡片、數字卡、表格、標籤（badge）、等寬字的地址與雜湊、複製按鈕。
- 狀態色一致：存活／達標 = ok、成熟期／注意 = warn、死亡／未達標過久 = bad；成熟期另用 teal 標籤。
- 金額一律 nanite，小數最多 4 位；micro-nanite 只在 Locutus 價格用（每百萬 token）。
- 地址顯示短版（`0x4dd4…346c`），滑過顯示全文，旁邊有複製；連到 Borg 頁，旁邊小圖示連到一般的地址頁。
- 中英切換沿用瀏覽器主體的 `tr()`；所有字串放進同一份翻譯表。
- 手機：數字卡改兩欄，表格只留 3 欄（地址、狀態、主要數字），其他欄放進展開列。

## 6. 技術做法

- **整合進瀏覽器主體**：上游的 `index.html` 加一個擴充入口（導覽列多一個圖示、`/borg*` 的路由交給 `/borg/app.js`），Borg 的頁面改成在同一個 SPA 裡畫，不再是獨立的 HTML。對上游的修改登記在 `chain/PATCHES.md`。
- **Borg 事件索引**：名錄、委託、案件、結算、通道都要「列出」，協定只有逐筆查詢的 view。`borg-node` 的擴充在節點同步時掃 `0x…b046` 的事件，寫進自己的表（mdbx，與地址索引同一個資料庫，依開關啟用），提供分頁查詢；舊區塊在背景補齊。
- **新的 JSON API**（都是 GET、只讀）：

| API | 內容 |
|---|---|
| `/api/borg/overview` | 數字卡、需要注意的清單、最近事件 |
| `/api/borg/drones?status=&owner=&sort=&page=` | 名錄 |
| `/api/borg/drone/<地址>`（擴充） | 加上宿主、通道、委託與雇用的摘要、最近 14 期的分數與收支 |
| `/api/borg/drone/<地址>/events?type=&page=` | 這隻 drone 的事件 |
| `/api/borg/owner/<地址>` | 持有者資訊與名下 drone |
| `/api/borg/economy?from=&to=`、`/api/borg/epoch/<期>` | 結算 |
| `/api/borg/locutus`、`/api/borg/locutus/<營運者>` | 模型、Locutus、通道 |
| `/api/borg/commissions?…`、`/api/borg/commission/<id>`、`/api/borg/hire/<id>` | 委託與雇用 |
| `/api/borg/cases?…`、`/api/borg/case/<id>` | 陪審 |
| `/api/borg/directives`、`/api/borg/directive/<地址>/<版本>` | 指令 |

- 快取：每個 API 以區塊高度為鍵快取（同一個區塊內重複請求不重算）；名錄與經濟的彙總每個新區塊更新一次。
- 公開的瀏覽器前面已有只轉送 GET 的過濾（`borg-explorer.caloud.tw`），新的 API 都是 GET，不必改過濾。

## 7. 分期

| 期 | 內容 | 理由 |
|---|---|---|
| **第一期** | 整合進瀏覽器主體（導覽、樣式、中英）；Borg 事件索引；總覽；drone 名錄；drone 頁的概況、財務、推論分頁；持有者頁；Locutus 與模型；經濟 | 測試網現在就有這些資料；CAFECA 需要看自己的 drone 與撥款，L1 需要看通道與兌付 |
| 第二期 | 委託與雇用、陪審、指令頁；drone 頁的委託、陪審、稽核錨定、指令分頁；全域搜尋的 Borg 辨識 | 委託市場開始有交易後才有內容 |
| 第三期（C2.5 之後） | Vinculum 倉庫與 commit、Hive 打賞、訓練基金與每一輪訓練、前沿檢查統計 | 對應的協定功能還在後面的里程碑；倉庫、單元與前沿檢查統計已先做（2026-12-09） |

第一期的驗收：從瀏覽器首頁一鍵進入 Borg；CAFECA 的持有者頁一眼看出哪隻 drone 需要撥款、撥多少；L1 的 Locutus 頁看得到 4 條通道的押金、已簽憑證與延後兌付；經濟頁的每期發行與銷毀和鏈上 `Settled` 事件一致；手機寬度沒有水平捲動。

## 8. 專案決定（2026-12-08）

1. **Borg 事件索引跟地址索引同一個開關**：開了地址索引（`--explorer` 的地址索引）就一起建 Borg 事件索引，不另設開關。
2. **持有者頁顯示建議撥款額**，旁邊附上算法說明（見 §4.4）。
3. **陪審投票在結案前只顯示「已有幾位陪審投票」**，不顯示誰投了什麼；結案後才列出每位陪審的投票，避免影響還沒投票的陪審。

決定紀錄：`docs/decisions/2026-12-08-explorer-borg.md`。

## 9. 實作狀態

**第一期（2026-12-08）**

- `borg-node/src/index.rs`：Borg 事件索引。開地址索引時由瀏覽器呼叫（上游 `set_on_index`），掃區塊收據裡協定的事件，記在記憶體（drone、持有者、通道、委託、案件、雇用的編號與最近 10 萬個事件；`Anchored` 只計數）；重組時清掉重掃。每期的協定累計值記在 `<datadir>/borg-index/epochs.json`。
- `borg-node/src/explorer.rs`：`/api/borg/overview`、`drones`、`drone/<地址>`（擴充）、`drone/<地址>/events`、`owner/<地址>`、`economy`、`locutus`、`locutus/<營運者>`、`events`；`/borg…` 回瀏覽器主體的頁面，`/ext.js` 是 Borg 頁面的程式（`explorer/borg.js`）。
- 上游的 `index.html` 加擴充頁面的入口（`chain/PATCHES.md`）；導覽列多一個 Borg 圖示。
- 驗收：`borg-node/tests/explorer_borg.rs`（開發鏈：沒開索引時列表回 503；開了以後名錄、持有者、事件、經濟、Locutus 都對）；本機 devnet 以 Playwright 看過 1280 與 390 寬度的每一頁，沒有錯誤、沒有水平捲動。

**第二期（2026-12-08）**

- 索引（`index.rs`）：委託與雇用記下雙方（事件後以 `commissionOf`、`hireOf` 補上承接方、指定對象、雇主與 drone），案件記下陪審名單（`CaseOpened` 的 `jurors`，`JurorReplaced` 換人）與開啟的區塊；每隻 drone 記下自己的委託、雇用、坐過的案件（陪審或事件紀錄裡的案件）與最近 30 次稽核錨定；指令記下每一版，全文取自發布交易的輸入（`publishDirective`）。
- API：`commissions?status=&party=`、`commission/<id>`、`hires`、`hire/<id>`、`cases?kind=&status=`、`case/<id>`、`directives`、`directive/<platform|drone>/<版本>`（附上一版的全文，給差異用）、`search?q=`；`drone/<地址>` 加上委託、雇用、案件、事件紀錄、錨定與持有者指令。
- **陪審投票**：案件狀態是「結案」（3）之前，`jurors[].vote` 一律是 `null`，只給 `voted`（已投票人數）；結案後才列出每位陪審的投票（§8 第 3 點，`juror_rows` 有單元測試）。鏈上的 `caseOf` 本來就公開，瀏覽器只是不顯示。
- 頁面：委託與雇用（`/borg/market`、`/borg/commission/<id>` 有狀態流程條、`/borg/hire/<id>`）、陪審（`/borg/jury`、`/borg/case/<id>`）、指令（`/borg/directives`、`/borg/directive/…/<版本>` 逐條顯示與逐行差異）；drone 頁改成分頁：概況、委託與雇用、陪審、稽核錨定、指令。
- 全域搜尋：上游 `index.html` 加 `EXT.search`（`chain/PATCHES.md`）。drone、持有者、Locutus 的地址與「委託 3」「case 7」「hire 2」導到 Borg 頁面，其他照原本的搜尋。
- 驗收：`explorer_borg.rs` 加上委託（含指定對象）、兩版持有者指令與差異基準、案件列表、搜尋；本機以陪審情境（抽查案件結案、委託爭議 2／3 已投票）跑過 Playwright，1280 與 390 寬度的每一頁沒有錯誤、沒有水平捲動。

**第三期，現有的部分（2026-12-09，專案決定先做協定已有的）**

- 索引：Vinculum 倉庫（`RepoCreated`；`RefsUpdated` 只計數並留每個倉庫最近 30 次推送）、認領的單元（`UnitClaimed`，同一筆交易的 `FrontierClaimed` 附在單元上；最近 20 萬筆；以較早承諾取代別人的認領會記下被取代者）、撤回（`Retracted`）。推送與認領不列進事件列表（每次貢獻都有一筆）。
- API：`vinculum`（倉庫數、單元數、貢獻者、前沿檢查數、已付補助與補助池、實際詢問的 Locutus 數分布、最常用的模板、每期的單元數；每期以認領區塊換算）、`repos?owner=&kind=`、`repo/<id>`、`units?contributor=&repo=&frontier=1`、`unit/<雜湊>`；drone 頁加上 Vinculum（倉庫、單元數、最近的單元）；搜尋認得倉庫編號與單元雜湊。
- 頁面：`/borg/vinculum`、`/borg/repo/<id>`、`/borg/unit/<雜湊>`；drone 頁多一個 Vinculum 分頁。
- 平台指令以條文表格顯示：Kernel 的 TOML 格式（`[[article]]` 的編號、效力、內容、適用範圍，其他欄位附在內容下），原文收在「原文」裡；不是這個格式的照第二期的方式顯示。
- **還沒做**：Hive 打賞、訓練基金的每一輪訓練（協定在 C2.5 之後才有）；前沿檢查的 Locutus 稽核結果（`locutus.audit` 的紀錄還不在鏈上）。
- 驗收：`explorer_borg.rs` 加上建倉庫、推送、兩個認領的單元與搜尋；索引的單元測試涵蓋推送上限、前沿檢查與取代；本機以 12 隻 drone 九期的貢獻跑過 Playwright，1280 與 390 寬度沒有錯誤、沒有水平捲動。

**和規劃不同的地方**

- **推論押金剩餘**：鏈上只看得到押金與已兌付；drone 已簽、Locutus 還沒兌付的憑證只有雙方知道。所以頁面顯示「押金（未兌付）」，建議撥款的「押金剩餘」用「押金 − 已兌付」（上限），押金目標用 drone 預設的 1 nanite；「推論押金快用完」的提醒先不做。要做到規劃的樣子，需要 Locutus 公開每個通道最新的憑證（付款人簽章，可以驗證）。
- **每期結算**：結算在區塊開頭執行，記錄的 `Settled` 事件不會進任何收據，所以經濟頁的每期數字是索引第一次看到該期時記下的累計值相減；索引開始之前的期數沒有資料。要完整的歷史，協定需要把每期的結算記在狀態裡（例如 `settlementOf(epoch)`），那是共識的修改，留到下一次換協定時。
- **案件的當事人**：協定把當事人存在狀態裡，但 `caseOf` 不回傳；委託爭議以委託連過去，其他種類先只顯示主題的雜湊。
- **指令的舊版全文**：只有直接呼叫 `publishDirective` 的交易讀得到；經過其他合約發布的版本只顯示版本號（測試網目前都是直接呼叫）。撤回（`revokeDirective`）沒有事件，看得出來的是目前版本變成 0。
- **持有者名下的 drone** 以 `Registered` 事件的持有者編號為準；換過持有者（`reassignOwner`）的 drone 要等加上改派事件後才會跟著移動。

# BorgChain Explorer v2 設計規格 v1.1

> 2026-12-20 · [已採納](../decisions/2026-12-20-explorer-v2.md) · [執行計畫](../MAINNET-EXECUTION-PLAN.md) · 以 Borg `ca2992c` 為設計基準。本機節點整合與驗收見[測試紀錄](../MAINNET-ACCEPTANCE.md)。延續[原版規格](explorer-borg.md)與[既有決定](../decisions/2026-12-08-explorer-borg.md)，配合[主網計畫](../CALOUD-MAINNET-PLAN.md)和[四類收益方案](../BOLT-REWARDS-PLAN.md)。區塊、交易、收益與範例證書使用模擬資料。只有按下鏈上查驗或重新查驗最近證書時，才向指定的 Explorer 節點讀取證據。

[全球節點與 1 BOLT](explorer-network.md) · [算力預覽](../design/explorer-v2.html#/network?tab=compute) · [開啟互動稿](../design/explorer-v2.html) · [生態系與持有者](../images/explorer-v2-owner.png) · [淺色英文版](../images/explorer-v2-light.png) · [淺色手機版](../images/explorer-v2-light-mobile.png) · [算力明細](../images/explorer-v2-income.png)

在本機瀏覽器開啟設計稿。按 `/` 聚焦搜尋，輸入 `18248316`、`V-02`、`L-12` 或 `持有者`。點選交易可再查地址、區塊與交易雜湊。點選四類收益的任一列，從結算明細追到事件雜湊。按 Esc 關閉。右上角切換主題與語言。

![深色桌機總覽](../images/explorer-v2-desktop.png)

## 1. 頁面與查詢路徑

**角色名稱**　中文介面顯示「持有者（Owner）」與「陪審（Juror）」，英文介面分別顯示「Owner」與「Juror」。兩種介面均可用中英文名稱或範例編號搜尋持有者（`O-01`）與陪審（`J-17`）。複合詞使用「持有者地址」、「持有者指令」與「持有者帳戶」。未綁定時顯示「無持有者」。控制者、宿主和雇主各自保留原名。

| 導覽 | 第一個問題 | 互動稿涵蓋 | 正式版銜接 |
|---|---|---|---|
| 總覽 | 鏈正常出塊嗎？ | 最新與已確定高度、平均出塊時間、TPS、驗證者、交易趨勢、最近結算與最新活動 | 以鏈的已確定高度為結算依據，交易趨勢提供 24 小時、7 天、30 天三種時間窗 |
| 區塊 | 這個區塊確定了嗎？ | 獨立區塊頁、確認狀態、提案者、手續費合計及完整交易列表 | 保留 `/blocks`、`/block/:height`、`/epoch/:id` 及原始資料驗證 |
| 交易 | 誰付給誰、何時入塊？ | 全站交易、地址收發紀錄、交易明細與區塊互連，支援組合篩選及分頁 | 保留 `/tx/:hash`、`/address/:address`，區分執行成功與最終確定 |
| 收益 | BOLT 是發行還是買方付款？ | 四類金額、計算基礎、結算對象、事件雜湊與當期發行 | 使用 `/income?kind=validator&epoch=…`。跳至來源交易、事件序號與受益地址，保留 `/borg/economy` |
| 生態系 | 怎麼找到參與者與工作紀錄？ | drone、持有者（Owner）、Locutus、Vinculum、委託、陪審（Juror）及指令摘要 | 新增[全球節點與算力](explorer-network.md)。保留既有 `/borg/*`、驗證者、ComputeMarket、TEE、證明驗證與工具頁深連結。原型未重畫所有次頁 |
| 存證 | 手中的檔案與證書紀錄一致嗎？ | 證書代碼查詢、最近查驗、證據明細、拖放與多檔比對、PDF 下載與 QR Code 查驗 | 沿用 `/verify`、`/cert/:code` 與 [ADR 0016](../../chain/docs/adr/0016-evidence-certificates.md) |

### 存證證書與檔案驗證

[瀏覽證書](../design/explorer-v2.html#/verify) · [單檔範例](../design/explorer-v2.html#/sample-cert/4FV6-ZX46-CZXD-Q52B) · [多檔範例](../design/explorer-v2.html#/sample-cert/BM3E-HZJE-GP3X-THZJ) · [查詢畫面](../images/explorer-v2-certs.png) · [比對畫面](../images/explorer-v2-cert.png) · [手機預覽](../images/explorer-v2-cert-mobile.png)

1. 從導覽列「存證」進入，或在全站搜尋輸入 16 碼證書代碼。範例頁標示「模擬證據」，可下載範例再拖回驗證區。修改檔案後再次拖入可測試不符合的結果。
2. 查詢實際證書時，輸入可信任的 Explorer 節點來源與代碼。節點需啟用 Certificates 合約，提供同源 API 或允許跨來源讀取。使用 HTTPS 或本機回環網址。既有 API 按代碼查詢，未提供全鏈證書名錄。最近查驗清單僅在本頁記憶體保留最近 10 筆，點選時重新查驗。
3. 讀取 `/api/status`、`/api/cert/:code`、`/api/raw/block/:height`，沿用 [verify.js](../../chain/crates/node/src/explorer/verify.js) 核對區塊標頭、收據根、成功交易的 Issued 事件、檔案 Merkle 根與建立者。另核對代碼、合約地址、區塊高度、時間、公開狀態與檔案數。節點提供鏈 ID、區塊雜湊及最終確定高度，使用者仍須信任所選節點的鏈。證據不符或無法取得時，停用檔案比對。
4. 選擇或拖入一至多個檔案。瀏覽器在本機逐檔比對大小、SHA-256 及 Keccak-256，檔名不影響結果。顯示各檔符合的序號或失敗原因，按已符合的證書項目去重計數。原始檔案、檔名與本機雜湊不送往節點。

#### 認證標章

![三種標章狀態示意](../images/explorer-v2-seal-states.png)

證書右上角以雙環盾牌、圖示與文字標示查驗狀態。[深色版](../images/explorer-v2-cert.png)與[淺色版](../images/explorer-v2-cert-light.png)沿用相同圖形。

- 金色閃電 SAMPLE 僅用於離線範例。
- 藍色時鐘 PENDING 代表存證證據與所選節點的區塊一致，仍待節點回報區塊已確定。
- 綠色勾號 VERIFIED 代表證據核對通過，且節點回報的已確定高度涵蓋該區塊。

證據不符或無法查驗時不顯示認證標章。標章只表示證書查驗狀態。每個本機檔案是否符合證書，另見「驗證檔案」的逐檔結果。

#### 證書 PDF 與第三方查驗

在證書詳情頁選擇「下載證書 PDF」。[A4 範例證書](../design/explorer-certificate-sample.pdf)呈現證書代碼、查驗當時的標章、建立時間、區塊與雜湊、建立者、檔案數和 Merkle 根。實際查驗的證書另列鏈 ID 和合約。單檔的大小和雙雜湊列於首頁，多檔以每頁七筆附列。PDF 不包含本機比對檔案、檔名或比對結果。

- **公開 HTTPS 節點**　掃描 QR Code 或點選 PDF 的查驗區，開啟原 Explorer 的 `/cert/:code`。收件人應先確認網域與鏈別，再比對證書代碼、建立者、區塊雜湊與 Merkle 根，並在該頁選擇原檔驗證。網址須能由收件人的網路存取。
- **範例與本機節點**　QR Code 提供可讀的證書代碼、Merkle 根與範例標記或鏈 ID。實際證書可在同一條鏈的可信任 Explorer 手動輸入代碼查驗。範例只能在互動稿中試用。
- **查驗範圍**　標章呈現下載前取得的狀態，PDF 本身沒有數位簽章。請以重新取得的鏈上證據及檔案比對結果為準。查驗失敗時不提供下載。
- **本機產生**　[輸出模組](../design/certificate-pdf.js)使用隨附的 [pdf-lib 1.17.1](../design/vendor/pdf-lib.LICENSE.md) 和 [qrcode 1.5.4](../design/vendor/qrcode.LICENSE.md)，無須外部 QR Code 服務。

### 區塊與地址查詢

[區塊詳情](../design/explorer-v2.html#/block/18248316) · [範例地址](../design/explorer-v2.html#/address/0x30636e5de8b4f1a9a6bcb7c938f4728b620c72f9) · [所有交易](../design/explorer-v2.html#/transactions)

- 在首頁點選最新區塊，或搜尋高度再點選結果。區塊頁依區塊內序號從 0 排列。範例區塊 #18,248,316 有 90 筆交易，每頁 10 筆時共 9 頁。
- 點選發送方、接收方或搜尋完整地址，可查看該地址跨區塊的交易。範例地址有 47 筆發送與 50 筆接收。收發紀錄按交易的發送方和接收方歸類，包含執行失敗的交易，不含合約內部轉帳與事件。
- 點選交易雜湊可查看執行結果、區塊確認狀態、序號、雙方地址、金額和手續費。失敗交易列出原交易金額，並在明細說明款項未轉入。
- 列表先依地址、雜湊或區塊高度比對關鍵字，再套用方法、執行狀態及地址頁的收發方向。標題旁顯示符合筆數，摘要保留未篩選的統計。可清除篩選、跳頁或選擇每頁 10、25、50 筆。變更條件會回到第一頁。
- 本機互動稿使用網址片段保存查詢條件和頁碼。資料涵蓋 24 個模擬區塊、54 個地址與 2,580 筆交易。正式版需依地址索引的實際涵蓋範圍標示完整度。

[桌機區塊預覽](../images/explorer-v2-block.png) · [地址篩選預覽](../images/explorer-v2-account.png) · [手機地址預覽](../images/explorer-v2-address.png)

**標誌**　[淺色標誌](../images/borgchain-light.svg)內嵌[深色版原圖](../../chain/assets/borgchain-logo.png)，只以色彩矩陣將白字改為深海軍藍、閃電調為飽和藍。兩版的字形、字距、閃電輪廓與透明度完全一致。兩者共用同一欄寬，桌機 150 px、中型螢幕 135 px、手機 116 px。

**首頁主視覺**　[算力網路橫幅](../images/explorer-network.webp)以大量不同形態的晶片、堆疊模組與細小節點組成不規則網路。連線在各群落之間交織，沒有主節點。桌機與手機沿用同一張示意圖，左側淡出以保留搜尋與標題對比。圖中節點不對應實際網路資料。

**版面**　桌機以搜尋為第一操作，固定四欄摘要，雙欄並排交易趨勢和收益來源。870 px 以下改為雙欄指標、單欄內容與底部六項導覽。580 px 以下收益切換採 2 × 2 排列。藍、青綠、紫、琥珀各配不同圖示和文字，避免只能靠顏色辨識。手機直接點底部「收益」即可略過首頁圖表。

| 手機總覽 | 手機收益 |
|---|---|
| ![手機總覽](../images/explorer-v2-mobile.png) | ![手機算力明細](../images/explorer-v2-phone-income.png) |

## 2. 收益的顯示與驗收

四列使用同一已結算期，每列註明口徑。不設「總挖礦收益」合計，避免把毛額、可提領款和發行混在一起。未來若加入地址篩選，地址持有人的個別收入和全網金額必須分開。

| 類型 | 預覽數字與口徑 | 正式資料需求 |
|---|---|---|
| 驗證節點 | 引導席 4 × 60 = 240 BOLT | 區分身份放款再生費基數、預算、實付、未分配額和手續費。當期席位快照對照共識投票與提案，不能從當前名單推算史料 |
| 儲存服務 | 租金毛額 138，提列保證金 27.6，可提領 110.4 | 逐筆關聯訂單、供應者、租金及實際提列。保證金達上限後不再固定扣 20%。歷史保存補貼另列 |
| 算力服務 | 新增兌付 500，Collective 部分 140，訓練池收 14，供應者實收 486 | 只計通道累計憑證的實際新增兌付，拆出基金分成。以鏈上可驗證的資金轉移為準，AIHub 外部帳單不計入 |
| 資料貢獻 | 資料委託 100，費用 2，實收 98 | 只納入有明確資料類型的委託。無法識別類型時保留在一般委託。貢獻分數、暫留身份獎勵與尚未啟用的模型分潤分欄顯示 |

## 3. 節點整合與驗收

1. **先換導覽與首頁**。對照[主體 API](../../chain/crates/node/src/explorer.rs) 的 status、block、tx、address、validators、search 與 [Borg API](../../chain/crates/borg-node/src/explorer.rs) 的 overview、economy、locutus、vinculum。逐欄核對資料，另做交易分桶與狀態快照。保留無登入、雙語、深淺色和原網址。網路標示須用 chain ID 與創世雜湊核對，無法識別時標示未知網路。
2. **再補收益索引**。沿用地址索引開關。按鏈、區塊雜湊、交易與事件序號去重，系統結算用期數與協定事件識別。處理重組回退、索引重建、分頁及最後同步高度。金額使用整數 wei 計算，顯示時轉 BOLT。四類分別與實際資金移動對帳。缺少受益人或分成證據時顯示「尚無明細」。
3. **最後驗證正式狀態**。涵蓋同步中、索引未啟用、資料延遲、空結果、超時、重新整理、鍵盤與手機操作。索引未開時仍允許查單筆；不可用欄位顯示原因，禁止補零或套用模擬資料。前一時段不足時隱藏趨勢百分比。陪審結案前只顯示票數。禁止顯示 IP、私鑰、未公開委託內容。

節點正式路由已串接。生態系沿用各工具和 Borg 的細節頁。實機手機、公開網域、外部節點、紙本 QR Code 與發布回復程序仍需在隔離演練驗收。

## 4. 節點路由與欄位對照

[節點版](../../chain/crates/borg-node/src/explorer/) 與互動稿共用地球、算力頁、PDF 輸出以及本機依賴。靜態頁僅供設計檢視。節點使用一般路徑與查詢字串，舊連結沿用主體路由。

| 頁面與欄位 | GET 資料與來源 | 缺值處理 |
|---|---|---|
| 全站標頭、鏈別 | `/api/status` 的高度、已確定高度、chain ID 及創世雜湊，交叉比對 `/api/borg/identity` 與啟動時的 `--explorer-network` | 未認得的網路顯示未知，斷線明示離線，設定和創世不符拒絕啟動 |
| `/` 趨勢、TPS、近期項目 | `/api/borg/activity?hours=24` 支援 24、168、720，分別 24、42、30 桶，TPS 取最近 60 秒。`/api/blocks`、`/api/borg/transactions?size=10`、`/api/borg/income` 與 `/api/nodes` | 歷史有缺口保留斷點，結算未完成不顯示全期實收 |
| `/block/:height`、`/address/:address`、`/transactions` | `/api/block/:height` 與地址既有查詢，另讀 `/api/borg/transactions` 的 `total`、`txs`、`methods`、`page`、`pages`、`size`、`blockHash`、`blockComplete` 及 `coverage` | 交易列表與區塊雜湊不一致時重新取快照。無法查全量時提示原因，單筆交易和原有證明工具仍可用 |
| `/income?kind=validator` 與其餘分頁 | `/api/borg/income?epoch=0&page=1`，省略期數取最近結算。`amounts`、`seats`、`history`、`totals` 與每頁 25 筆 `records`。市場類型用 `kind=storage`、`inference`、`data` | `unsettled`、`indexing`、`partial`、`settled` 依序辨識。`missing` 指出缺少證據的欄位，舊鏈沒有分帳事件時不得猜測實收 |
| `/ecosystem`、`/network` | 既有 `/borg/*`、`/validators`、`/compute` 等。普查、已交付速率、1 BOLT 試算詳見[算力規格](explorer-network.md) | 未定位仍計數。缺報價、量測過期、用量資料未同步分別呈現 |
| `/verify`、`/cert/:code` | 節點版固定使用同源查詢。依 §1 核對證據，另比對 `/api/borg/identity` 與 `/api/block/:height`。`/verify?mode=new` 建立，`/verify?mode=proof` 進階證明驗證 | 每次重新查驗先清除舊結果。列印與 PDF 下載前重驗。證據不足時撤下標章並停用比對及下載 |

**交易快照**　`/api/borg/transactions?block=123&size=25&page=1` 可改以 `address=0x…` 限定地址。`direction=sent|received|self`、`status=success|failed`、`method`、`q` 先在全資料範圍求交集，再計數與分頁。舊地址 API 的 `before` 保留給既有查詢。新交易列表依高度遞減、區塊內序號遞增。自轉帳在「全部」只算一次，發送與接收各可找到。

首查保存 `coverage.at` 和 `coverage.anchor`，往後成對回傳 `at` 與 `anchor`。快照可跨新區塊維持。回覆 400 代表條件無效，409 代表鏈已改變，503 代表索引未就緒、無法取得或查詢超時。`head`、`indexed`、`finalized`、`synced` 區分鏈頭、索引、確定性和進度。`hasGaps` 與 `from` 說明是否有缺口以及連續區間的起點。

**索引復原**　[SQLite 索引](../../chain/crates/borg-node/src/catalog/mod.rs)依創世雜湊分檔，與地址索引一起啟用。首輪從區塊 1 開始，逐區塊關聯交易及收據。以高度、交易序號與日誌序號去重。重組時回退至共同祖先，一併移除孤塊明細。歷史區塊本體缺漏時記錄缺口並分批重試。需要重建時，先停用該跟隨節點，保留 `borg-index/v2-<創世雜湊>.sqlite` 和附屬檔的備份，將該組衍生檔移出索引目錄，重啟後核對索引高度與帳本。不可動到鏈資料庫或簽署狀態。

# Explorer 全球節點、算力與 1 BOLT

> v1.0 · 2026-12-20 · [Explorer v2](explorer-v2.md) · [執行與驗收](../MAINNET-ACCEPTANCE.md) · [開啟互動設計稿](../design/explorer-v2.html#/network)

從首頁「全球節點」、生態系或 `/network` 進入。按「全網算力與 1 BOLT」開啟 `/network?tab=compute`。兩頁沿用六項主導覽、繁中與英文、深色與淺色。原有 `/compute` 市場仍可使用。以下截圖使用[獨立範例資料](../design/explorer-network-demo.js)，不代表主網效能或正式報價。

[節點分布](../images/explorer-v2-network.png) · [手機地圖](../images/explorer-v2-network-mobile.png) · [桌機試算](../images/explorer-v2-compute.png) · [淺色英文版](../images/explorer-v2-compute-light.png) · [手機試算](../images/explorer-v2-compute-mobile.png) · [量測依據](../images/explorer-v2-compute-evidence.png)

## 1. 先看節點在哪裡

![全球節點分布模擬畫面](../images/explorer-v2-network.png)

- 地球可拖曳、暫停與聚焦地區。選取地區後，按 Peer ID、連線方式和版本交集篩選，每頁 20 筆，可複製 Peer ID。地區清單與表格也可獨立使用。未知地區保留在總數，沒有可靠座標時不落點。
- `GET /api/nodes` 給出此觀測點可見的本機、直連同儕及簽名心跳。以 [Peer ID](../../chain/crates/net/src/nodes.rs) 合併，每 10 分鐘公告，離線且 35 分鐘未觀測者移除。記憶上限 10,000。前端每 30 秒自動更新。未加入 P2P、查詢失敗時明示狀態。
- 在節點本機以 `--geoip` 指定國家級對照檔。查無、未設或無公開位址時 `country=null`。API 只回傳 `peer`、`country`、`version`、`seen`、`direct`、`local`，不公布 IP 或城市。位置來自網路位址推估，VPN、轉送與節點自行公告都可能造成偏差。
- 一台機器可有多個 Peer ID，一個 Locutus 也可能管理多台機器。地區分布顯示網路能見度。所有算力統計另取可驗證的工作或報價，不以節點、出塊、質押、GPU 型號或交易筆數推算。

## 2. 分開閱讀三種數字

| 使用者的問題 | 來源與單位 | 可解讀範圍 |
|---|---|---|
| 同時服務時每秒能完成多少輸出 | 指定觀測者簽名的 60 秒測試，輸出 token／秒 | 固定負載下所有納入資源的合計，以及模型、版本雜湊、分詞器雜湊完全相同的分組結果。不同分詞器的 token 數只能描述這批請求 |
| 最近交付多少已付款工作 | `ComputeMarket` 已確定的交付與結算事件，輸出 token／秒 | 依交付時間回算 1 小時、24 小時或 7 天平均，另列完整分鐘峰值、筆數及供應者。實際使用量受需求影響 |
| 1 BOLT 能購買多少 | 公開 Locutus 的鏈上報價及指定請求組合 | 每家各用同一筆預算比較，可買整次請求、輸入加輸出、輸出量和餘額。同步量測另列按比例換算的整組等效秒數 |

`GET /api/borg/capacity?input=1000&cached=500&output=250&seconds=86400` 合併三者。`height`、`hash` 指報價時鏈頭。`benchmark.height` 是觀測錨定的已確定區塊。`usage.coverage` 描述本機索引與鏈的差距。三種時間各自保留。鏈頭在讀取中改變時回 409，重新查詢。沒有付費紀錄或合格量測時顯示「—」，報價仍可單獨使用。

[已結算用量](../../chain/crates/borg-node/src/catalog/capacity.rs) 也可由 `GET /api/borg/throughput?seconds=3600` 單獨取得。同一工作編號須有 `JobPosted`、`JobAccepted`、`JobDelivered` 與 `JobSettled`。在已確定高度內只計一次，按交付所屬的 `(start,end]` 視窗計算。以實際涵蓋秒數作分母。缺少前段事件、可見歷史較短時標示 `partial`。未結算、遭取消或只記載金額的推論通道憑證不補估 token。工作回報值受合約結算約束，無法證明硬體峰值或答案品質。

## 3. 1 BOLT 自訂試算

![1 BOLT 報價試算模擬畫面](../images/explorer-v2-compute.png)

以 1 BOLT = 1,000,000 micro-BOLT = 10¹⁸ wei 顯示。分帳 API 用整數 wei 字串。試算的三個報價是每百萬 token 的 micro-BOLT，對照 [Price::cost](../../crates/borg-llm/src/lib.rs) 逐次無條件進位。

```text
一般輸入 = 全部輸入 − 已快取輸入
每次費用 = ceil((一般輸入 × 一般價 + 已快取輸入 × 快取價 + 輸出 × 輸出價) / 1,000,000)
完整次數 = floor(1,000,000 / 每次費用)
剩餘 micro-BOLT = 1,000,000 − 完整次數 × 每次費用
可買輸出 token = 完整次數 × 每次輸出
```

輸入和輸出各 0 至 10,000,000，合計須大於零，快取為輸入子集。只比較公開、可服務且未下架的項目。快取價至多為一般價一半，保留時間至少 300 秒。沒有有效單價或費用為零時不顯示可買次數。查詢上限為 512 個登記項目、每家 128 個模型、合計 4,096 筆。截斷時標示範圍，隱藏整體涵蓋百分比。同名報價未保證模型權重、品質與執行環境一致。

**試算範例**　每次輸入 1,000，其中 500 已快取，輸出 250。三種單價每百萬 token 分別為 1、0.1、2 BOLT。每次花 1,050 micro-BOLT，可完成 **952 次**，共 1,190,000 個輸入加輸出 token，其中 **238,000 個輸出 token**，餘 0.0004 BOLT。實際費用受快取命中、模型可用性、排隊、配額及交易費影響。

## 4. 量測全體服務與等效秒數

固定負載 `borg-decode-1024-128-c1-v1`。在同一個 60 秒 UTC 視窗，對每家納入的公開供應者選一個互不重疊的服務資源，併發 1，每次 1,024 個未快取輸入、128 個輸出。觀測者只記錄視窗內完成且符合規格的次數，不含失敗、重送或跨窗殘餘工作。每家與每個資源只計一次，整份簽名紀錄若重複，或含未登記、非公開、已下架或超出可核對範圍的供應者或模型，整份拒絕，亦不提供該紀錄下載。零完成量可列為已測且貢獻零。

```text
Q = Σ (各家完成次數 × 128)
吞吐量 = Q / 60
C = Σ (各家完成次數 × 各家固定負載每次費用) 〔micro-BOLT〕
1 BOLT 等效服務秒數 = 60 × 1,000,000 / C
1 BOLT 等效輸出 token = Q × 1,000,000 / C
```

- 每家固定負載按同一報價區塊逐次進位。`C=0` 或任一有完成量的樣本缺少有效正報價時，保留吞吐量，停止換算受影響的合計。分組仍各自判定。等效值是照該比例持續運作的估算，使用者實際仍購買整次請求。
- 分母是目前查到、公開、可服務、未下架且有登記模型的供應者數。分子為其中有符合模型紀錄的不同供應者數。涵蓋完整只代表每家各一個工作負載。單一供應者管理的其他設備、私有算力、未登記服務和鏈外計費不在此範圍。未完整時展示「量測樣本合計」，不將樣本乘上全網節點數，也不換算 FLOPS。
- **設計稿模擬**　6 家中 5 家有樣本，涵蓋 83.3%。完成 144 次，輸出 18,432 個 token，合計 307.2 token／秒。60 秒費用 315,729 micro-BOLT，1 BOLT 等效約 190.036 秒或 58,379.18 個輸出 token。此處同時使用三組模型，和單家自訂試算的 238,000 個 token 條件不同。
- **節點回歸測試**　[測試鏈](../../chain/crates/borg-node/tests/explorer_v2.rs)寫入兩筆同名模型報價，第二家單價是第一家的兩倍。只有第一家簽名樣本時，15 次完整請求、涵蓋率 50%，每秒 32 個輸出 token、每分鐘 19,200 micro-BOLT、每 BOLT 3,125 秒與 100,000 個輸出 token。兩家各完成 15 次時，合計 64 個輸出 token／秒，每分鐘共 57,600 micro-BOLT。版本相同時併為一組，版本不同時分為兩組。變更自訂請求不影響固定量測成本。測試未使用真實 GPU 推論。

## 5. 觀測者及獨立查驗

節點啟動時以 `--explorer-network /data/public/network.json` 鎖定網路，讀入 `name`、`chainId`、`genesisHash` 與選填的 `observer`（獨立觀測者的非零帳戶地址）。鏈 ID 和創世雜湊必須同時相符。未設定觀測者時 `benchmark.state=disabled`。未取得、過期、簽名不符或沒有合格樣本時為 `unavailable`。只提供部分供應者時為 `partial`，涵蓋所列全部公開供應者時為 `covered`。

[簽名格式](../../chain/crates/borg-node/src/benchmark.rs) 僅接受下表欄位。上限 2 MiB，1 至 4,096 列。時間用 UTC Unix 秒。公開雜湊是帶 `0x` 的 32 位元組十六進位字串。不得夾帶 IP、硬體序號、使用者提示、答案、存取權杖或私鑰。

| 未簽名 JSON | 型別及來源 |
|---|---|
| `chainId`、`genesis` | 整數鏈 ID 與創世區塊雜湊 |
| `height`、`blockHash` | 已確定區塊高度與雜湊。高度大於零，區塊時間不晚於結束時刻，差距至多 300 秒 |
| `profile`、`start`、`end` | 固定負載代號、起訖時刻，間隔恰好 60 秒 |
| `rows[].operator`、`rows[].resource` | 供應者帳戶地址與觀測者核對後給予的匿名資源識別雜湊。不直接雜湊可猜測的設備識別碼 |
| `rows[].model`、`rows[].revision`、`rows[].tokenizer` | 已登記的模型名稱、模型版本雜湊及分詞器雜湊 |
| `rows[].completed` | 非負 32 位元整數，固定工作負載完整次數 |

### 從逐次測試紀錄重算

經授權的觀測者可用[離線彙整工具](../../deploy/net/mainnet/observation.py)重算各家完成次數。只讀受控的本機檔案，沒有網路呼叫。輸入的外層欄位與上表相同，每列以 `attempts` 陣列取代 `completed`。逐次紀錄檔上限 64 MiB。每次嘗試只保留下列欄位，禁止夾帶使用者內容。

| 欄位 | 檢查方式 |
|---|---|
| `id` | 每次嘗試獨立的非零 32 位元組隨機識別碼，整次量測不得重複 |
| `startMs`、`endMs` | Unix 毫秒，依同一資源的執行順序排列，不可重疊。每家至少有一次在視窗內開始。起訖都在視窗內才計數 |
| `ok`、`retry` | 布林值。完成且未重試才計數 |
| `input`、`cached`、`output` | 非負整數，以實際分詞器回報為準。只納入 1,024、0、128 的組合 |

工具以標準錯誤輸出各種排除原因及次數，標準輸出只保留可供簽名的彙整報告。每家確實有嘗試、但全部失敗時，保留零次。輸出不含逐次識別碼及時間。獨立取另一個可信節點在同高度的已確定區塊雜湊，傳入 `FINALIZED_HASH`，並用受信任的網路檔核對鏈別。

### 簽署及發布

觀測者使用獨立加密金鑰在管制環境簽署。簽名對象為 `BORG-EXPLORER-BENCHMARK-V1`、一個零位元組及依 Rust 結構順序緊密序列化的報告，取 Keccak-256 後簽名。公開檔只有 `report` 及 `signature`。完成核對後由發布端將檔案原子替換到 `network.json` 同目錄的 `network.benchmarks.json`。兩閘道使用同一份內容。觀測金鑰不進入閘道。

```sh
set -e
python3 deploy/net/mainnet/observation.py --trace "$RUN/attempts.json" \
  --network "$TRUSTED_NETWORK" --finalized-hash "$FINALIZED_HASH" > "$RUN/observation.json"
borg-chain sign-benchmark --report "$RUN/observation.json" \
  --observer-key "$OBSERVER_KEYSTORE" > "$RUN/network.benchmarks.json"
borg-chain verify-benchmark --network "$TRUSTED_NETWORK" \
  --report "$RUN/network.benchmarks.json" --finalized-hash "$FINALIZED_HASH"
```

第三方可在「查看簽名量測證據」下載同格式紀錄，以自行取得的網路檔及另一個可信節點在相同高度的已確定雜湊核對。下載後須在量測結束 300 秒內執行，過期需取新樣本。CLI 檢查身分、雜湊、簽名與有效時間。Explorer 額外核對本機最終性、高度和時間。簽名不包含鏈頭報價，核算費用時請另記報價區塊雜湊。

**信任限制**　簽名證明資料來源及內容完整。實體資源是否共用、模型雜湊、工作負載與實際完成數仍由觀測者負責查核。節點不會自動向供應者送出付費推論。此功能只供瀏覽和試算，不改變共識、算力派工、獎勵或實際收費。

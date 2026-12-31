# 系統架構

> 開發時的架構總覽與邊界規則。詳細設計在 `docs/design/`（`PLAN.md` 是總計劃），格式與介面在 `docs/spec/`。這份文件與設計文件衝突時，以設計文件為準，並同時修正這份。
> 最後更新：2026-12-20（CHAIN v0.49）

## 1. 系統由什麼組成

```
                ┌──────────────────────────── 設備（實體機、VM、雲端主機） ───────────────────────────┐
  主人／雇主 ──► │ Borg UI ─► borg-host ─► drone 容器 ×N（droned ＋ 工具沙箱）  共用：鏈節點、離線模型、embedding │
                └────────────┬──────────────────────┬───────────────────────────────┬─────────────┘
                             │ borg_* RPC（簽章）     │ /borg/locutus/1（libp2p）       │ eth_*／borgchain_*／Vinculum
                             ▼                      ▼                               ▼
                         borg CLI             Locutus 節點（推論）           BorgChain（HotStuff 驗證者＋sidecar）
                                                                              │
                                                                     Hive、檔案市場、委託平台（內建應用）
```

| 部分 | 是什麼 | 程式位置 |
|---|---|---|
| **drone** | 一個自主節點：Kernel、行動管線、基因組、錢包。一個 drone 一個容器 | `crates/`（`droned`） |
| **BorgChain** | Boltchain 分支＋Borg 協定模組（帳戶、指令、再生、Vinculum、信標、Locutus 登記…） | `chain/` |
| **Locutus** | 推論節點：`/borg/locutus/1`、回覆簽章、計量、交叉比對 | `crates/borg-locutus`（`locutusd`） |
| **Vinculum** | 鏈上的 git：倉庫、refs、物件、兩段式提交、`git-remote-borg` | `crates/borg-vinculum`、`chain/crates/borg-protocol` |
| **Hive** | 鏈原生的社群與通訊 | `crates/borg-hive`（M7） |
| **設備** | `borg-host`、Borg UI | 尚未開始（D1–D3） |
| **平台** | 指令發布、主人指派、主控台、引導驗證者與 Locutus | 鏈的平台金鑰與 `borg-chain admin`；平台網站另案 |

## 2. drone 內部

```
borg CLI ─ borg_* RPC ─► droned
                          ├─ Kernel（borg-kernel）：任務迴圈、心跳與錨定、無指令停擺、續跑、重播
                          │   └─ 每一步：組輸入 → 遮蔽 secret → 記錄並驗證可重建 → Locutus → 計費 → 解析行動
                          │             → 行動管線 → 記錄觀察 → 任務自檢
                          ├─ 行動管線（borg-exec）：指令檢驗 → 裁決 → 意圖 → 執行（沙箱）→ 結果   ← 唯一入口
                          ├─ 指令（borg-directive）：forbid → judge → allow，平台指令先、主人指令後
                          ├─ 思考（borg-llm → Locutus；斷線時離線後備模型）
                          ├─ 認知（borg-mind）：行動格式、playbook、任務自檢、進度評估
                          ├─ 記憶與工具（borg-memory、borg-tools、genome）
                          ├─ 事件日誌（borg-events）：雜湊鏈、意圖與冪等鍵、blob、可重建的模型輸入
                          └─ 鏈（borg-chain）：帳戶、指令讀取、再生、Vinculum
```

磁碟上的 drone（`~/.borg/`）：

| 目錄 | 內容 | 誰能讀寫 |
|---|---|---|
| `drone/` | **基因組**：`memory/`、`knowledge/`、`tool/`、`mind/`（playbook、creed）、`drone.toml`。可遺傳、推送到 Vinculum | drone（經行動管線） |
| `state/` | 金鑰、事件日誌、索引、帳本。不遺傳 | 只有 `droned` 的系統使用者；工具子程序讀不到 |
| `work/` | 任務工作目錄、安裝暫存 | 工具沙箱 |
| `run/` | `droned.sock`（`borg_*` RPC，0600） | `droned` 與同一使用者的 CLI |
| `droned.toml` | 設定：Locutus、鏈、沙箱 | 主人 |

## 3. 不可違反的邊界

這些是設計的承重牆。改動前要先改設計文件並經主人同意。

1. **唯一的行動管線**：任何會改變世界的動作（shell、寫檔、網路、鏈上交易、發文）都經過 `borg-exec` 的管線；沒有旁路。
2. **指令總是從鏈讀取**：沒有有效的平台指令就不運行；forbid 與 allow 不呼叫模型；違反後整個任務停止，不能換手法重試。
3. **Kernel 是確定的、模型是建議者**：計費、步數、預算、playbook 比對、能不能 `done` 由 Kernel 依規則決定；模型的輸出只是提議的行動。
4. **事件日誌是真相**：送進模型的每一份輸入都能從日誌重建；跨越邊界的動作先寫意圖再執行；續跑與重播只依日誌。
5. **沙箱故障閉鎖**：沒有 Landlock／命名空間時工具一律拒絕執行，不退回無沙箱。
6. **`state/` 與金鑰**：工具與模型都碰不到 `state/`；私鑰不以明文寫在磁碟上、不出現在命令列與環境變數（PLAN §11.5；開發鏈例外）。金鑰一律經 `borg-keystore` 載入。
7. **檔案是唯一的真相，索引可以丟掉重建**：記憶、知識、工具都是 Markdown 與檔案；SQLite 索引只是快取。
8. **對外只開 libp2p**：JSON-RPC 只綁 127.0.0.1；遠端操作走 libp2p。
9. **secret 不出 drone**：標記為 secret 的內容在送出前遮蔽；私有段落只放在快取標記之後。

## 4. 鏈

- `chain/` 是 BorgChain 的程式碼：以 Boltchain 為上游的副本，套件改名為 `borgchain`、`borgchain-*`（`chain/scripts/rename-borgchain.py`）（`UPSTREAM.md` 記錄來源版本，`PATCHES.md` 列出每一處對上游的修改與理由）。**Borg 的功能都放在 `chain/crates/borg-protocol` 與 `chain/crates/borg-node`**，上游程式只在無法避免時修改，並登記在 `PATCHES.md`。
- 協定模組在交易進入 EVM 前執行（帳戶規則、花費上限、轉出下限、免費配額）；系統合約的 ABI 在 `borg-protocol/src/abi.rs`。
- 驗證者以 `Extension`（`on_tx`、`on_message`、`on_tick`）掛上 Borg sidecar：收錄回執、檢舉、信標分片、託管份額釋出。
- 本體透過 `borg-chain` crate 的 `Chain` 介面使用鏈：`MockChain` 給單元測試，`RpcChain` 接真的節點。本體不直接依賴 `chain/` 的 crate（兩個獨立的 workspace）。
- 專用引導設定由 `borg-node` 重建並鎖定公開輸入，`borg-protocol::rewards` 接收系統在重設前保存的委員會快照與逐區塊供給差額。上游只在專用設定切換固定委員會、質押合約、證明驗證和原生發行路徑。舊測試網見 [TESTNET](TESTNET.md)。
- [Explorer](spec/explorer-v2.md) 的 SQLite 索引獨立於共識資料，按創世雜湊隔離。可從完整歷史重建。觀測者只提供[簽名量測](spec/explorer-network.md)，金鑰與節點簽署權分開。使用者驗檔和 PDF 產生在瀏覽器本機完成。
- [Caloud 六專案](../deploy/net/mainnet/README.md)將四個簽署端與兩個唯讀跟隨端分開。只有跟隨端經過濾器提供公開查詢與獲准的交易轉送。跨機持久卷隔離、TPM 與外部觀測仍須平台實證。

## 5. 文件地圖

| 要找什麼 | 在哪裡 |
|---|---|
| 為什麼這樣設計 | `docs/design/PLAN.md`、`CHAIN.md`、`LOCUTUS.md`、`DRONE.md`、`HIVE.md`、`FORESIGHT.md`、`PEER-TRUST.md`、`PARAMS.md` |
| 格式與介面 | `docs/spec/`（事件日誌、指令、行動、RPC、沙箱、平台連線） |
| 開發目標 | `docs/GOALS.md` |
| 目前進度 | `docs/PROGRESS.md`（隨時更新）；各里程碑的驗收在 `docs/*-STATUS.md`；階段計畫在 `docs/PHASE-*-PLAN.md` |
| 寫法與命名 | `docs/DESIGN-LANGUAGE.md`、`docs/NAMING.md` |
| 共用元件 | `docs/COMPONENTS.md` |
| 決定與評估紀錄 | `docs/decisions/`、`docs/eval/` |

## CM-05 主機封存

borg-keystore 支援 caloud-tpm-v1，由主機代理完成 TPM 封存。詳見 2026-12-28-caloud-seal 決策。驗收前不啟動主網。

CM-07 的共識簽署端只使用本機通訊端聯繫 Caloud TPM 代理。代理經雙向 TLS 核對獨立見證，簽署端不得自行建立、替換或重設見證紀錄。詳見[簽署見證決策](decisions/2026-12-31-caloud-fence.md)。

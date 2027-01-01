# 開發進度

> **這份文件隨時更新**：完成一項工作、改變計畫、遇到阻礙或做了決定時，在同一個 commit 裡更新這裡。
> 里程碑的驗收細節在 `docs/*-STATUS.md`，階段計畫在 `docs/PHASE-*-PLAN.md`。
> 最後更新：2027-01-01

## 1. 總覽

| 工作 | 計畫 | 狀態 | 剩下什麼 |
|---|---|---|---|
| M0 規格、鷹架與模型 | 5 週 | ✅ | 離線後備模型的 4／8 GB 實機測試、法務 |
| M1 Kernel、管線、沙箱、日誌、RPC | 8 週 | ✅ | 8 GB 參考設備實測 |
| M2 指令引擎與裁決者 | 3.5 週 | ✅ | — |
| M3 基因組、檢索、工具 | 5 週 | ✅ | 「2 週使用回饋後漏找率下降」需要實際使用 |
| M4 認知循環、playbook、delegate | 6.5 週 | ◐ 約 90% | 驗收的 core pass@3 已通過；不依賴 Hive／M6 的部分完成，剩下的接線（鏈上紅旗、委託結算、發問的送出）隨 M5、M6 |
| M5 前沿檢查 | 2 週 | ◐ | 四項驗收都通過：測試網上 drone 自己寫單元、前沿檢查、送出、鏈上計分（11-20）；剩主動稽核、主人的貢獻同意（`docs/M5-STATUS.md`） |
| M6 生命、獎勵、陪審、委託、雇用 | 6.5 週 | ◐ | 四段（生命、陪審、委託、雇用）與長時間驗收都在開發鏈加速通過（`docs/M6-STATUS.md`）；真模型評估完成（陪審 91%、誤判惡意 0%；可行性問法已修正，`docs/eval/2026-12-07-m6-real-model.md`）；剩測試網抽驗（Caloud 的 drone） |
| M7 Hive、檔案市場、部署、金鑰保存 | 6 週 | ⏳ | 金鑰保存提前到第 4 階段 |
| 鏈 C0／C1／C1.5 | 10 週 | ✅ | — |
| 鏈 C2 發行與經濟 | 9 週 | ✅ | 使用分潤延到 M7 |
| 鏈 C2.5、C3、C4 | | ⏳ | |
| Locutus L1 | 4.5 週 | ✅ | L2（質押、稽核）併入 C2 |
| 設備 D1–D3、Hive H0–H4 | 約 23 週 | ⏳ | |
| 測試網（.146／.147／.149） | | ✅ 運作中（CHAIN 0.40，2026-12-05） | `docs/TESTNET.md` |

本體約完成 42.5 週中的 27 週（約 64%）。

## 2. 目前階段：第 4 階段（2026-11-09 起）

CM-03 [加權委員會的逾時計時](decisions/2027-01-02-weighted-timeouts.md)分開計算收到證明的輪次與同輪重試。固定四席不使用此選項。

CM-01、CM-03、CM-07 已加入[固定四席無閘道復原與 NET-2 准入](decisions/2027-01-01-caloud-direct-recovery.md)。持續保留[自動化復原測試](C2-STATUS.md)。正式創世仍需另案放行，四席零交易演練不替代六角色的容量、完整週期與對外觀測驗收。

CM-07 已採用獨立簽署見證。首次永久換席要求舊席在見證端退役、三席授權、核對期末證明及啟用新世代。

四區隔離鏈已確認異機換席、舊機回線拒絕、新席重啟後取得新投票授權、簽署主機紀錄與資料卷共同回滾拒絕，以及見證失聯時四席停簽。適用條件見 [驗收紀錄](MAINNET-ACCEPTANCE.md)。


CM-05 東京 NitroTPM 重啟與異機拒絕、四區 gVisor 容器驗收通過，見 [驗收紀錄](MAINNET-ACCEPTANCE.md)。

計畫：`docs/PHASE-4-PLAN.md`（主人確認：C2 為主線、M4 其餘並行、金鑰保存提前）。

| 工作 | 狀態 | 備註 |
|---|---|---|
| Locutus l012 | ◐ 實機驗收中 | [引擎版本核對](L1-STATUS.md#locutus-l012)已重現 l011 錯誤，修正 dsv41 代號判斷。 |
| 主網、收益與 Explorer v2 | ◐ 四區短測與恢復提交工具完成，待 P0 核准 | [驗收紀錄](MAINNET-ACCEPTANCE.md)。六程序引導、分帳、索引、證書及[全球節點與 1 BOLT](spec/explorer-network.md)已測。依[部署計畫](CALOUD-MAINNET-PLAN.md)核對版本、排程、容量與交易恢復，正式創世仍暫緩 |
| 金鑰保存（`borg-keystore`，PLAN §11.5） | ◐ 測試網完成 | `borg-keystore`：TPM 2.0 封存（直接對 `/dev/tpmrm0`，不需 libtss2）、v3 keystore、行程保護；`borg-chain` 與 `locutusd` 改用，正式鏈拒絕明文與命令列金鑰。三台測試網機器與三台的 Locutus（含供應 sinobee.ai 的 .147）已轉換並刪除明文。剩：libp2p `node.key`、`droned`／`borg-host` 整合（M7） |
| 鏈 C2 ① 結算、再生、發行、花費上限、換金鑰、社交復原、成熟期預支、冪等鍵 | ✅ | `docs/C2-STATUS.md`。換金鑰採簽署者對應（`docs/decisions/2026-11-09-key-rotation.md`）。成熟期預支鎖進推論通道留到 ③；測試網尚未升級到這個版本 |
| 鏈 C2 ② `Commission`、陪審、good standing、`ask`／`bad_faith`、`incidents` | ✅ | 含抽樣審核與推估扣減（`docs/C2-STATUS.md`）；使用分潤、仲裁費、停權申訴尚未做 |
| 鏈 C2 ③ `InferChannel`、Locutus 質押與稽核、`DeviceRegistry`、`Hire`、`OwnerRegistry` | ✅ | `docs/C2-STATUS.md`；整體模擬（100 個身份 14 天、垃圾單元）通過 |
| 鏈 C2 剩餘細項：bootstrap 分成上限、憑證有效期與寬限期、使用分潤、仲裁費、雇用爭議測試 | ✅ | 穿插在 M4 各項之間（2026-11-14 主人決定）。雇用爭議（測試時找到並修正一個暫扣不放的錯誤）、憑證期限與發行者移除的寬限期、引導 Locutus 的收入上限與退場完成；仲裁費（爭議金額的比例）完成；使用分潤延到 M7 |
| M4 其餘：8 階段與心跳、驅力與議程、上下文預算、`delegate`、唯讀平行、決策紀錄、睡眠反思、經驗試用區、失敗管線其餘 | ◐ | `delegate`、經驗試用區、睡眠反思、上下文預算與壓縮、教訓路由與自動升級、決策紀錄、唯讀平行、主張分級、knowledge 真值維護、修正閘門、工具層的重現與替換、8 階段、維護與成長驅力完成（`docs/M4-STATUS.md`；範圍與順序見 `docs/decisions/2026-11-14-m4-scope.md`）。M4 驗收：core pass@3 在步數條件相近時 Borg 30/31、Python 版 29/31（通過）；8 階段改為有 playbook 才走全部（`docs/decisions/2026-11-17-stage-variant.md`）。學習議程、互動記憶與姿態、遠期想像、卡關階梯與發問的隱私掃描完成（鏈上紅旗、委託結算、Hive 搜尋與發問的送出隨 M5、M6）。之後：M5 |
| M5 前沿檢查 | ◐ | 範圍與順序：`docs/decisions/2026-11-18-m5-scope.md`（Kernel → 鏈 → Locutus）。Kernel 完成：單元格式、排除規則、模板鍵、前沿檢查、`tool contribute`、`ask_remote`。鏈完成：Collective 模型、信標指定、`claimFrontier`（模板限量、補助）、`redeemSplit`（`docs/M5-STATUS.md`，CHAIN.md 0.38）；`droned unit submit`。似然稽核：稽核者以 llama.cpp 計分（主人決定），.147 實測冒充 8–24%、照實 1.5%，驗收通過（`docs/eval/2026-11-19-likelihood-audit.md`）。測試網（升級到 M5、指定 Collective 模型、平台指令 v1、一個 drone）跑通完整的貢獻流程（`docs/eval/2026-11-20-testnet-contribution.md`）。之後：主動稽核、主人的貢獻同意、M6 |

## 3. 最近的變更

2027-01-01 · [Locutus l012](../deploy/locutus/README.md#l012) 核對簽章、執行檔版本與提交，區分 dsv41 執行中代號和套件版本。實際模型、模板、健康與啟動自檢仍逐一核對。

2027-01-01 · [Locutus l011](../deploy/locutus/README.md#l011) 固定 DeepSeek 引擎與驗證器。啟動時檢查整卡預留、驗證 JSON Schema 反例及指定工具，回報時比對實際模板、載入狀態與版本。[資源與相容性決定](decisions/2027-01-01-locutus-l011.md)

2026-12-31 · [換席後恢復提交的本機驗收](MAINNET-ACCEPTANCE.md#2026-12-31-換席後恢復提交與正式規格隔離設定)通過。短週期七節點複測含空目錄跟隨者，第 24 塊的完整收據一致。標準期長雙資料庫重播在第 14,404 塊確認首筆指令。[Caloud 資源與見證復原需求](spec/caloud-mainnet-capacity-witness.md)已整理，仍待四區同版驗收。

2026-12-31 · 依四區隔離演練重評 [Caloud 主網計畫](CALOUD-MAINNET-PLAN.md)，更新 [CM-01 至 CM-08](spec/caloud-mainnet-requirements.md) 及[執行順序](MAINNET-EXECUTION-PLAN.md)。[換席後恢復提交及正式規格演練設定](../deploy/net/mainnet/README.md)已加入發行工具。停寫鎖、公開換席憑證、兩閘道及獨立跟隨者的共同檢查點須另經雙人覆核。私有演練仍為預設。

2026-12-31 · CM-07 新增獨立見證。Caloud 簽署席在投票、提案、逾時與隨機揭露前先取得見證確認，含本機聚合的投票。首次換席另核對退役證據和三份一致的提案。見證失聯或狀態不符即停簽。

2026-12-31 · CM-02 縮短已知 QUIC 同儕重連退避與無訂閱連線巡檢間隔，保留拒絕重複撥號。


2026-12-28 新增 Caloud 封存協定及正式角色的 TPM 必要宣告。

| 日期 | 內容 | commit |
|---|---|---|
| 2026-12-28 | [CI #51](https://github.com/CAFECA-IO/Borg/actions/runs/52249440248) 在 Compose 5.1.3 的 `--dry-run start` 回報無可啟動的容器。修正生命週期測試，僅此命令接受該回報，缺少部署變數仍須拒絕啟動節點 | 本次 |
| 2026-12-28 | 修復嚴格 Clippy 檢查與 Compose 缺少平台變數時的解析。新增未知鏈拒用、空卷準備、雙網資源核對與兩閘道存證合約檢查。更新[操作及測試](MAINNET-ACCEPTANCE.md)，整理[給 Caloud 的八項需求](spec/caloud-mainnet-requirements.md)。尚未在平台部署 | `c04efad` |
| 2026-12-20 | 完成 [CHAIN v0.49](design/CHAIN.md) 的本機引導設定、零供給創世重建、六程序演練、當期帳本和市場收據。Explorer 整合交易分頁、證書查驗與 PDF、四類收益、[全球節點和 1 BOLT 試算](decisions/2026-12-20-explorer-network.md)。[驗收與放行條件](MAINNET-ACCEPTANCE.md) | `7269eae` |
| 2026-12-20 | 採納 [Caloud 主網](decisions/2026-12-20-caloud-mainnet.md)、[BOLT 四類收益](decisions/2026-12-20-bolt-rewards.md)與 [Explorer v2](decisions/2026-12-20-explorer-v2.md)。建立執行順序及驗收條件。區塊、地址、存證、標章與 PDF 已有互動稿，尚未部署 | `d56137d` |
| 2026-12-19 | CAFECA 測試停用排程反思，鏈模擬重用 RPC 連線。驗證整段分支的重組深度與鏈頭，macOS 以 `lsof` 計數 TCP 連線。整理 `borg-bin` 的 Rust 排版。 | 本次 |
| 2026-12-19 | 採用 iSunFA 的 PR 範本與註解格式，既有註解統一署名 Luphia。多行文件與工具指令的寫法見 `DESIGN-LANGUAGE.md` §3.3。 | `3d2f54a` |
| 2026-12-19 | 節點映像 `l003` 在 `cafeca-aihub-001` 下載完權重後，Strata 停在「could not be prepared for the engine」並讓容器重啟。查 Strata 0.2.33 的原始碼：以 `MODEL_PATH` 指定自己的檔案時它不下載 tokenizer，而 `tokenizer.json` 沒有內附的副本。`qwen4-35b-a3b` 預設檔加上 tokenizer 的四個檔案（sha256 與 Strata 固定的值相同），模型的 `sha256` 改為 `79878507…457d`；後端結束時把 Strata 安裝紀錄的結尾印到 log。`build-push.sh` 預設標籤 `l004`。**`l004` 還沒建置** | 本次 |
| 2026-12-19 | 修正節點映像：`l002` 以 `qwen4-35b-a3b` 在 `cafeca-aihub-001` 啟動失敗（`locutus.toml` 第 19 行 `ready_match = ""id""`，啟動腳本沒有處理值裡的雙引號；`mock` 沒有這個設定所以沒測到）。`entry.sh` 改寫成 TOML 的單引號字串，並以真實預設檔的設定搭配假後端重跑通過；`build-push.sh` 預設標籤 `l003`。**`l003` 還沒建置** | 本次 |
| 2026-12-18 | 節點映像的健康檢查改為存活檢查（主人要求）：下載權重與載入模型期間也回報 healthy，避免部署等待逾時；後端或 `locutusd` 結束才 unhealthy；就緒改看 log 的 `locutus: backend ready` 與節點是否連上集線器。`entry.sh`、`healthcheck.sh`、`Dockerfile`（start-period 30 秒）、`build-push.sh` 預設標籤 `l002`。以啟動腳本測過各階段（下載中、載入中、就緒、後端被殺）；**`l002` 還沒建置** | 本次 |
| 2026-12-17 | 映像 `l001` 已設成 Public（匿名拉得到，摘要 `sha256:8ab3587b…99f9`）。主人在自己的 Mac 以 Docker 跑 `mock`（amd64 模擬）：`link_probe` 收到 hello、簽章正確，OpenAI 串流與非串流、Anthropic 串流三個請求的收據都正確。健康檢查與 `docker stop` 還沒回報 | 本次 |
| 2026-12-17 | 主人建置並推送 `ghcr.io/cafeca-io/borg-locutus:l001`（推送當下匿名還拉不到，要在 GitHub 的 Packages 設成 Public）；給 AIHub 的回覆草稿 `docs/spec/aihub-reply-from-borg.md`（待主人確認） | 本次 |
| 2026-12-17 | AIHub 計畫第 3 版（`docs/AIHUB-LOCUTUS-PLAN.md` §9）：節點映像改以 Strata 官方的 `ghcr.io/niko1221/strata:0.2.33-cuda13` 為基底；`qwen4-35b-a3b` 預設檔填入 Ultra、PLE-Q8_0、MTP 的檔案與 sha256（模型的 `sha256` 是 `8fad4007…596e`）；`locutusd` 降為使用者 `locutus`、後端以每次啟動的隨機金鑰保護、就緒檢查帶金鑰；`mock` 以啟動腳本重跑通過。主人決定不沿用之前的 `borg-locutus-strata`。**映像沒有建置過，Strata 的預設檔沒有在有 GPU 的機器上執行過** | 本次 |
| 2026-12-16 | AIHub 計畫（主人決定三項，`docs/decisions/2026-12-16-locutus-keystore-password-env.md`；PLAN 0.74）：`borg-keystore` 的密碼來源加上環境變數，`locutusd` 的 `password_env` 只給沒有 `chain_url` 的節點、不接受明文金鑰；節點映像的檔案 `deploy/locutus/`（Dockerfile、啟動腳本、預設檔 `mock` 與 `qwen4-35b-a3b`、`examples/mock_backend.rs`）；規格寫入模型 `sha256` 的定義。`mock` 以啟動腳本在本機走完握手、三種格式、收據與 SIGTERM；**映像沒有建置過，Strata 的預設檔沒有執行過、檔案清單與 sha256 未填** | 本次 |
| 2026-12-16 | AIHub 計畫第 1 期（§3 第 2–6 點）：`locutusd` 的平台連線加上 `wait_ready`（後端就緒才連線、停了就斷線）、SIGTERM 收尾（`stop_grace_s`）、取消後不再送訊框、Anthropic 格式的預設思考等級；修正回應超過 8 MiB 時收據的用量是 0。tokio 開 `signal`（`Cargo.lock` 多一個 `signal-hook-registry`）。`borg-locutus` 的 fmt、clippy、測試通過，其他 crate 未重跑；keystore 密碼來源等主人決定 | 本次 |
| 2026-12-16 | 計畫：供應 AIHub 的 Locutus 節點映像（`docs/AIHUB-LOCUTUS-PLAN.md`，分 5 期，待主人決定 §6）；AIHub 的需求存在 `docs/reference/REF-aihub-locutus-requirements-2026-12-16.md`。可行、協定不用改；`locutusd` 要補 6 處（含現有的錯誤：回應超過 8 MiB 時收據的用量是 0）。只有計畫，尚未實作 | 本次 |
| 2026-12-16 | 平台連線改為通用（主人決定，`docs/decisions/2026-12-16-platform-link-hub-check.md`）：規格、`LOCUTUS.md` §13.1、`L1-STATUS.md` 與 `borg-locutus` 的註解不再單指 sinobee.ai，規格 §5、§6 標為參考實作；協定 `borg-locutus-link/1` 的訊框不變。`locutusd` 只簽給自己設定的平台（`[platform] hub`，沒設定時是連線位址的主機名稱；名稱不符不簽）。`borg-locutus` 的 fmt、clippy、測試通過，其他 crate 未重跑 | 本次 |
| 2026-12-15 | AIHub 自助開通的程式（`borg-bin::aihub`、`[[locutus]] provision = "aihub"`、`droned aihub`、`tests/aihub.rs`）；`HttpLocutus` 對不能放進標頭的 API 金鑰給明確的錯誤（評估時遇到）。**尚未編譯與測試**；儲值由主人代為處理 | 本次 |
| 2026-12-15 | 主人決定：採用質押輪替、回覆 Caloud（`docs/spec/caloud-reply-from-borg.md`）、AIHub 自助開通。新增規格草稿 `docs/spec/aihub.md`、模型評估腳本 `scripts/eval/aihub-models.sh`（都還沒執行或實作）。發現 AIHub 的儲值在新鏈上不能用、最低儲值約 1,000 BOLT | 本次 |
| 2026-12-15 | 計畫第 3 版（主人決定：接受一個驗證者一個專案、專屬 IP 共 4 個、Locutus 改用 AIHub 不架節點）：測試網分散席位建議以質押輪替、4 個 IP 先演練後正式；drone 的推論接 AIHub（`https://aihub.caloud.tw/v1`，現有的 HTTP Locutus 設定即可）；對協定的影響待主人確認（計畫 §6、§8） | 本次 |
| 2026-12-15 | Caloud 回覆需求（`docs/reference/REF-caloud-reply-2026-12-15.md`）：不做跨 Runner 的內網、一個環境在同一台 Runner、專屬 IP 尚未啟用、最大的 GPU 16 GB。計畫改為第 2 版（`docs/CALOUD-NET-PLAN.md`）：一個節點一個專案、以專屬 IP 互連、創世檔提交進倉庫、`/healthz`、先停後啟；待主人決定 §8 | 本次 |
| 2026-12-15 | 主人決定四項（`docs/decisions/2026-12-15-caloud-project.md`）：專案放 `deploy/net/<網路>`、測試網等 volume 搬遷、各節點獨立建立金鑰、p2p 對外走 Caloud 開埠。`node.sh` 的「一批節點」模式改成各節點在自己的 volume 產生金鑰、只交換公開資料；計畫與需求文件（第 2 版）同步修訂 | 本次 |
| 2026-12-15 | 計畫：以 Caloud 的專案（不是 App）部署 BorgChain 網路（`docs/CALOUD-NET-PLAN.md`，分 5 期，待主人決定 §6）；給 Caloud 的需求文件（`docs/spec/caloud-requirements.md`，R1–R13） | 本次 |
| 2026-12-15 | 架設網路的腳本與 README：`deploy/caloud/net.sh`（一次部署一批節點成為新網路；`node.sh` 的「一批節點」模式）、`deploy/caloud/join.sh`（一個節點加入指定網路）；`compose.yml` 的 `node` 帶入同一份 `node.sh`。只以假的執行檔測過，尚未實機驗證；分散到不同主機與從外部加入 Caloud 上的網路還做不到 | 本次 |
| 2026-12-14 | 原生幣種的單位改為 BOLT（主人決定，`docs/decisions/2026-12-14-bolt-unit.md`）：README、總覽圖與瀏覽器畫面改寫；程式、參數、合約與命令列的名稱不變；設計文件與節點輸出尚未改，瀏覽器要下一版節點映像才生效 | 本次 |
| 2026-12-13 | 測試網停止：.147、.149 重灌，3 個驗證者席位與平台、發行者、L1 的金鑰遺失（區塊 88,185）。主人決定驗證者全放 Caloud、換創世、重新產生平台與發行者金鑰（`docs/decisions/2026-12-13-caloud-validators.md`）；`node.sh` 的驗證者模式、`compose.yml`、`platform-keys.sh` 已備妥，**尚未部署** | 本次 |
| 2026-12-11 | 測試網：三個驗證者換上 0011f44（配對第二步生效，`credentialVersion()` = 2）；Caloud 節點映像 c061 已備妥待推送 | 本次 |
| 2026-12-11 | 配對第二步：協定 `claimOwner`（無主 drone 以第 2 版憑證自己綁定主人）、第 2 版憑證（到期以區塊高度計）、`credentialVersion()`；`droned pair` 對已初始化的無主 drone 送 `claimOwner`，執行中的 droned 一分鐘內換上新主人、開啟收件匣；CHAIN 0.47；規格第 2 版（定案，附測試向量）。驗證者升級待主人確認 | 本次 |
| 2026-12-11 | 配對加入主人 第一步（`docs/PAIRING-PLAN.md` 第 2 版，主人決定）：`droned pair` 輸入主人地址請主人同意，或在 console 顯示 QR code；發行者（CAFECA）當中繼，drone 驗證憑證（鏈上的發行者、主人、鏈）後自己登記、開啟對話；狀態檔接續；`drone.sh` 沒有憑證時自動配對；規格 `docs/spec/pairing.md` 給 CAFECA 實作；PLAN 0.73。開發鏈上測試通過 | 本次 |
| 2026-12-10 | 測試網：Caloud 的 drone 換 c058；L1 容許少付調回 20%；`drone`（0x58f1…）的主人設為 0x7F8B…80f6（主人決定，新增 `borg-chain admin reassign-owner`） | 本次 |
| 2026-12-10 | drone 以模型自己的 tokenizer 重算付給 Locutus 的 token 數：`borg_llm::bpe`（Qwen3.5 byte-level BPE、`qwen35` 前切分），數伺服器實際的提示詞（ChatML、思考說明、`response_format` 的 Schema 約 1,470 token）；與 Strata 對照實作 33 段文字、6 個請求（含真實 drone 請求）完全一致。近似值少算的主要是 Schema，不是文字本身。drone 映像附 `/opt/borg/tokenizer`（`BORG_TOKENIZER`）；設定 `tokenizer = 目錄` | 本次 |
| 2026-12-10 | drone 映像的啟動腳本讀 `OWNER`、`BORG_CAFECA_URL`：自己的電腦上一個 `docker run` 就能以 CAFECA 的憑證登記、開啟對話（`deploy/caloud/README.md`）；主人的 HTTP 入口預設只收主人 | 本次 |
| 2026-12-10 | 經 CAFECA 登記主人與對話（CAFECA `docs/borg-drone-inbox.md`）：`borg-bin::cafeca`（drone 簽章長輪詢 `cafeca_inbox`、訊息成為主人任務或補充指示、任務結束 `cafeca_reply`、紅色生存警戒）、`droned init --cafeca`、`droned cafeca URL|off`、`BORG_CAFECA_URL`；簽章與 CAFECA 實作以測試向量對過。上線要平台 `admin issuer` 加入 CAFECA 的發行者 | 本次 |
| 2026-12-10 | 主人可以是 BorgChain 上的智能合約（ERC-1271，主人決定，CAFECA 的 Passkey 主人）：RPC 簽章不符時替有角色的合約地址問 `isValidSignature`；`borg --as`；協定新增 `fund(drone)`、只有 `fund` 收 nanite（含 view）；參考合約 `BorgOwnerAccount`（Passkey 經 P256VERIFY、工作階段金鑰、代送 `execute`）。協定修改要換驗證者執行檔，待主人同意 | 本次 |
| 2026-12-09 | 瀏覽器 Borg 頁面第三期（協定已有的部分）：Vinculum 頁（倉庫、認領的單元、前沿檢查統計、每期單元數）、倉庫頁、單元頁，drone 頁加 Vinculum 分頁，搜尋認得倉庫與單元；平台指令以條文表格顯示。第二期上線：驗證者逐台換上 `e5b09ca`、Caloud 節點 c052 | 本次 |
| 2026-12-08 | 瀏覽器 Borg 頁面第二期：委託與雇用、陪審（結案前只顯示已投票人數）、指令（每一版全文與差異）頁；drone 頁分成概況、委託與雇用、陪審、稽核錨定、指令；全域搜尋認得 drone、持有者、Locutus 與委託、案件、雇用編號（上游 `index.html` 加 `EXT.search`） | 本次 |
| 2026-12-08 | 瀏覽器 Borg 頁面第一期上線：三台驗證者逐台換上 `borgchain/v0.1.0-9a3389d`（舊版留 `bin/borg-chain.prev-c050`），Caloud 跟隨節點換 c051；https://borg-explorer.caloud.tw/borg 可用，瀏覽器列出的節點全是 9a3389d | 本次 |
| 2026-12-08 | 瀏覽器 Borg 頁面第一期：Borg 事件索引（跟地址索引同一個開關）、`/api/borg/*`、總覽、drone 名錄與 drone 頁、持有者頁（建議撥款與算法）、經濟、Locutus 與模型；頁面併進瀏覽器主體（`/ext.js`，上游 `index.html` 加擴充入口） | 本次 |
| 2026-12-08 | 規劃瀏覽器的 Borg 頁面（`docs/spec/explorer-borg.md`）：併入瀏覽器主體的樣式與導覽；總覽、drone 名錄與 drone 頁、持有者頁、經濟、Locutus 與模型、委託、陪審、指令，分三期；需要 Borg 事件索引與新的 `/api/borg/*`；畫面設計稿在 Design 畫布；持有者決定：事件索引跟地址索引同一個開關、持有者頁顯示建議撥款額並附算法、陪審投票結案前只顯示已投票人數 | 本次 |
| 2026-12-08 | L1 免除 4 隻 drone 修正前的舊帳（主人同意，應付改成已收的憑證，備份 `meter.json.prev-writeoff`）；之後 drone 付到 L1 應收的 96–99%。瀏覽器：驗證者換上帶 commit 的執行檔，Caloud 節點加 DB-IP 國家資料庫（c050） | 本次 |
| 2026-12-08 | 推理 token 計費（PLAN 0.69）：Locutus 依請求在簽章的回覆附上推理內容，Kernel 連同答案重算輸出；L1 已換版。droned 的 HTTP 入口（只收主人簽章）、`borg --url`；Caloud 加 `cafeca-entry`（`borg-cafeca.caloud.tw`）。drone 要 c049 映像才生效（c048 的基底映像 glibc 太舊，Dockerfile 改用 trixie） | 本次 |
| 2026-12-07 | CAFECA 的 3 隻 drone（主人 `0xd9e8…1393`）在 Caloud 登記並開推論通道；登記交易的冪等鍵加上憑證（失敗後換憑證才能重送） | 本次 |
| 2026-12-07 | Locutus 付款檢查（PLAN 0.68）：只服務開著通道的送出者、欠款超過額度就拒絕，L1 拿掉白名單；修正改價不生效（`setModel` 的冪等鍵加上價格），L1 重新登記參考價 | 本次 |
| 2026-12-07 | Caloud 的 drone 改從鏈上找 L1、以推論通道付費（compose 拿掉手寫的 `[[locutus]]`）；`borg-chain admin bootstrap-locutus`（`setBootstrapLocutus`）。L1 標成平台的引導 Locutus（主人同意），drone 開了推論通道 1 | 本次 |
| 2026-12-07 | CAFECA 自架 Borg 的賺取機制（主人決定）：測試網保留上游的出塊獎勵、CAFECA 以驗證者每天領；測試網的 Locutus 改成付費（`locutus.free = 0`、L1 參考價與兌付），評估改用評估專用的 Locutus；再撥 10 nanite 給 CAFECA 的 operator | 本次 |
| 2026-12-07 | 平台撥款給 CAFECA 服務兩個地址各 500 nanite；CAFECA 自架 Borg 每天賺取的機制草案，並發現上游的出塊獎勵仍在發（測試網每期 14,400 nanite 給驗證者） | 12e973a |
| 2026-12-07 | 公開網址前面加過濾：RPC 只放行讀取與送出已簽交易的方法，瀏覽器只轉送 GET（擋下不需認證就能把資料塊存進節點的 `borgchain_hostBlocks`、`POST /api/compute/host`） | a9a8915 |
| 2026-12-07 | 測試網再換一次創世：拿掉範本裡私鑰公開的 3 個開發帳戶、平台初始 10,000 nanite（`borg-chain genesis --no-dev-accounts --platform-nanite`）；Caloud 的 drone 重新登記、不撥款；README 與 chain/README 加上運作方式與組成的 SVG 圖、瀏覽器與 RPC 位址 | de7495b |
| 2026-12-07 | 修正：`Survival`、`Finance` 事件的 i128 欄位在 `type` 標記的事件裡讀不回來（serde 的 `Content` 不支援 i128），drone 重啟就無法開啟自己的事件日誌（Caloud 的 drone 換版時發現）；瀏覽器 logo 改成 BORGCHAIN（8d66572） | 4f7ac86 |
| 2026-12-07 | M6 真模型評估：陪審 68/75（91%）、誤判惡意 0%；可行性判斷原本幾乎都回 p = 0（core Brier 0.920），問法改為說明 drone 本來能做的事、評估工具附上委託方提供的檔案、Kernel 以承接紀錄校準，core Brier 0.049、做不到的仍給 0；`borg-eval feasibility`、`eval/tasks-infeasible/`（`docs/eval/2026-12-07-m6-real-model.md`） | e7be78a |
| 2026-12-07 | 測試網換創世（CHAIN 0.45；.146、.149 重灌後重建驗證者金鑰、信標重新發牌）；drone 改用 Caloud（`deploy/caloud/`，App `borg-testnet`）；公開瀏覽器 `https://borg-explorer.caloud.tw/borg` 與 RPC `https://borg-rpc.caloud.tw`；L1 對外開放加白名單（`docs/decisions/2026-12-07-caloud-testnet.md`） | 6f0a494 |
| 2026-12-07 | 陪審評估第二輪：模型把 `tool verdict` 串在其他指令後面而落到 `tool` 本身（回「no tool verdict」就放棄）；`tool` 對只由 Kernel 處理的子指令說明正確用法，陪審請求寫明單獨執行；第三輪重跑 | 5ec41f7 |
| 2026-12-07 | M6 真模型評估的工具：`borg-eval jury`（25 個案件：抽樣審核 16、委託爭議 5、雇用爭議 4；正確率、誤判惡意率、漏判率、爭議比例誤差）、`--feasibility`（承接時的可行性判斷對照實際結果，Brier 與分箱）；.147 第一輪發現陪審值勤被 8 階段以 EV 負放棄，改為有義務做完的任務（主人、雇主、陪審值勤）不因 EV 放棄（PLAN 0.66），重跑中 | 6d506d6 |
| 2026-12-07 | M6 長時間驗收：10 隻互相委託 7 期（含斷網 2 期）、參考設備 21 期打平、小單之後大單棄單不超過曝險上限 | b7bbb93 |
| 2026-12-06 | M6 第 4 段（雇用）：雇用通道與自己的通道並存、`hireChannelId`、`hireScopeOf`（CHAIN 0.45）、雇主任務只用雇用通道付推論費、RPC 的雇主角色、依 EV 自動接受、每日工作報告與爭議時封給陪審、開發鏈加速驗收（PLAN 0.65） | a36e512 |
| 2026-12-06 | M6 第 3 段（委託）：交付加密與陪審金鑰、`nodeIdOf`、`commissionTimesOf`（CHAIN 0.44）、droned 的委託同步、Kernel 的自動承接（EV、¼ Kelly、姿態、曝險）、`tool commission post`、驗收與仲裁、陪審審委託爭議、開發鏈加速驗收（PLAN 0.64） | d0b3afd |
| 2026-12-06 | M6 第 2 段（陪審）：協定的 `recuse`（CHAIN 0.43）、droned 的陪審值勤、Kernel 的迴避與標準檢查、值勤任務與 `tool verdict`、開發鏈加速驗收（PLAN 0.63） | d265296 |
| 2026-12-05 | 其餘名稱一併改（網域標籤、p2p 主題、RPC、環境變數、代幣名稱、合約、開發用金鑰與創世檔），需要換創世（CHAIN 0.42）；`devnet` 端對端測試的假 Locutus 改成依對話內容回覆（drone 自己的議程與財務反思也會呼叫模型，依呼叫順序回覆會錯位） | b442ba5 |
| 2026-12-05 | 鏈的正式名稱 BorgChain、fork 內套件改名；思考津貼確定維持 0.25（CHAIN 0.41、PLAN 0.62） | c65cf70 |
| 2026-12-05 | 測試網升級到 CHAIN 0.40；.147 開啟瀏覽器（本機 8556） | 1deee0b |
| 2026-12-04 | 協定的 `fundingOf`（持有者撥款與提領）、內建瀏覽器的 drone 頁、思考津貼的分析與文件修正（CHAIN 0.40、PLAN 0.61） | 53107b0 |
| 2026-12-03 | M6 第 1 段的開發鏈加速驗收通過；`openChannel` 列入免費配額（主人決定，CHAIN 0.39） | f67edba |
| 2026-12-02 | M6 財務反思（撥款與提領分開、依來源歸戶、收緊主動額度）、開通道時使用成熟期預支 | 46d5e67 |
| 2026-11-26 | 有瀏覽器時的畫面題組補跑：開 8/9、關 7/9，沙箱內截圖可用 | b5bf8ee |
| 2026-11-25 | 驗收檢查預設開啟（主人決定）；.147 安裝 Chrome headless；PLAN 0.60 | e79f448 |
| 2026-11-24 | 驗收檢查開與關的評估（.147，v30） | 830e688 |
| 2026-11-23 | 驗收檢查（主人決定採用）：理解目的時每項附驗證方法、Kernel 保管並在宣告完成前執行、`revise_acceptance`、`tool shot`；預設關閉待評估；PLAN 0.59 | d9f697f |
| 2026-11-23 | 提案：驗收條件附驗證方法 | 98b6ccd |
| 2026-11-20 | M6 入門練習：依帳戶與當期產生的 shell 題、成熟期的生存驅力、`tool contribute` 驗證、一般認領 | 3252468 |
| 2026-11-20 | M6 推論付款通道：droned 付費模式開通道、簽累計憑證附在下一個請求；Locutus 驗證並保存，locutusd 定期兌付 | cbe3da8 |
| 2026-11-20 | M6 開始（主人決定範圍與順序）：生命狀態、生存監視器與警戒、生存驅力、冬眠、紅色搶占 | 353bb14 |
| 2026-11-20 | 測試網：升級到 M5、Collective 模型、平台指令 v1、drone；完整的貢獻流程跑通；droned 的 Locutus 逾時、libp2p 設定、只裁決的 Locutus | 51acdee |
| 2026-11-19 | M5：依鏈上指定重做前沿檢查（`recheck_units`）；單元編號不含前沿檢查的結果 | 本次 |
| 2026-11-19 | M5 第 3 步：稽核者以 llama.cpp 計分、合併判定；.147 實測通過 | eb1c4a9 |
| 2026-11-19 | M5 第 3 步：似然稽核（`locutusd audit`）、`locutus.fraud_ratio`；Strata 上的實測 | 2daa15e |
| 2026-11-18 | M5 第 2 步：鏈上的 Collective 模型、信標指定、`claimFrontier`、模板限量、補助、`redeemSplit`；`droned unit submit` | adfb8c1 |
| 2026-11-18 | M5 第 1 步：單元格式、排除規則、前沿檢查、`tool contribute`、`ask_remote`；M5 範圍（主人決定） | bd1b51f |
| 2026-11-18 | M4：卡關階梯、隱私掃描（發問前擋下主人資料與個資） | 7746a80 |
| 2026-11-18 | M4：互動記憶與姿態（`peers.db` 快取與重建）、遠期想像（後果表、長期項） | 63aa803 |
| 2026-11-18 | M4：學習議程（議程與練習題、學習驅力、自動評分、成長報告） | 9d9e843 |
| 2026-11-18 | 進度總覽更新（C2 完成、M4 剩餘項目） | 1a43521 |
| 2026-11-17 | 8 階段預設改為有 playbook 才走全部（主人決定） | 6b5e1c2 |
| 2026-11-17 | M4 驗收第三輪：core 16 步時 pass@3 30/31（Python 版 29/31）；8 階段變體的比較與建議 | 640f917 |
| 2026-11-16 | M4 驗收第三輪的準備：`borg-eval --max-steps`、8 階段的變體（`stage_variant`） | 60485ef |
| 2026-11-16 | M4 驗收第二輪（v27）與 Python 版基準（SinoBee 跑同一題組） | aa01f08 |
| 2026-11-15 | M4 驗收第一輪（v26）與修正：主張分級的證據寫法、只退回一次；8 階段不在行動前放棄主人的任務、指令檢驗只看明確禁止的 | ef3df59 |
| 2026-11-15 | 鏈 C2：仲裁費（爭議金額的比例，依輸掉的比例分擔）；使用分潤延到 M7 | 78e5d51 |
| 2026-11-15 | 鏈 C2：引導 Locutus 的收入上限與退場 | a3c73d5 |
| 2026-11-14 | 鏈 C2：主人驗證的期限、發行者移除的寬限期與編號取代 | 6dc946e |
| 2026-11-14 | M4：主動議程（維護、成長驅力，一天 1 nanite） | 93785fe |
| 2026-11-14 | M4：認知循環的 8 個階段 | c214ab9 |
| 2026-11-14 | M4：修正閘門（套用前檢查、指標變差自動退回）、失敗的重現與工具層替換 | 9751761 |
| 2026-11-14 | M4：knowledge 的真值維護（過期、依賴傳播、矛盾偵測、檢索降序） | 4d1dfa6 |
| 2026-11-14 | 鏈 C2：雇用爭議的測試；修正陪審早於結算結案時日薪永遠暫扣 | 本次 |
| 2026-11-14 | M4：主張分級（done 時檢查實測證據與引用的網址、verified 頁的檢查） | e8adb4b |
| 2026-11-14 | M4 其餘的範圍與順序（主人決定） | fd32709 |
| 2026-11-14 | M4：同一步的唯讀動作平行執行（`batch`） | 05e1a48 |
| 2026-11-14 | M4：決策紀錄（從日誌推導、自我稽核） | 560264f |
| 2026-11-14 | M4：教訓依強度路由、同類錯誤自動升級、模型錯誤登錄簿、睡眠報告的反模式檢查 | 06f2b5e |
| 2026-11-14 | M4：上下文標頭與歷史的 token 預算、壓縮、重新附上工具說明、`tool find` | b58de76 |
| 2026-11-09 | M4：經驗試用區、有效期與升級規則、睡眠反思、成長報告 | ef9a424 |
| 2026-11-09 | M4：`delegate` 與子任務摘要消毒 | 1286a27 |
| 2026-11-09 | C2 整體模擬（100 個身份、垃圾單元）；測試網原地升級到 C2 | 792058b、3a780a2 |
| 2026-11-09 | 鏈 C2 ③：推論通道、Locutus 質押與罰沒、設備與宿主、按天雇用、主人登錄 | a082f35 |
| 2026-11-09 | 鏈 C2 ②：陪審原語、good standing、`Commission`、`ask`／`bad_faith`、抽樣審核 | 8f0a98e |
| 2026-11-09 | 鏈 C2 ①：結算、身份獎勵、發行與分配、暫停、延後結算、換金鑰與社交復原 | 08a401f |
| 2026-11-09 | .147 Locutus（sinobee.ai）改用 keystore | d9ee490 |
| 2026-11-09 | 金鑰保存：`borg-keystore`（TPM 封存、v3）、`borg-chain`／`locutusd` 改用，測試網轉換完成 | 2e3aa4c |
| 2026-11-09 | 專案文件：架構、目標、進度、設計語言、共用元件；`CLAUDE.md` | 6462c03 |
| 2026-11-09 | 第 4 階段計畫 | 6462c03 |
| 2026-11-09 | PLAN v0.55：金鑰保存（§11.5），M7 6 週 | 9485102 |
| 2026-11-09 | 三台機器的測試網、Locutus 登記 | 6cca600 |
| 2026-11-08 | 第 3 階段完成：工具網路限制、發布、安裝、勘誤、託管釋出 | 9756287 |

## 4. 阻礙與待主人處理

- Locutus l011 已確認整卡預留 49,152 MiB，但載入後因引擎代號誤判而無法接單。待 l012 換版後再驗收正式站工具、嚴格輸出、首段回應、排隊與長上下文顯存。

- 主網放行（2026-12-31）仍待核准鏈號、平台根、保管人、首日服務、預算、網域與復原目標。三組[隔離演練佐證](MAINNET-ACCEPTANCE.md)不含正式簽核。先完成 NET-2 和兩機創世重建。
- CM-01 至 CM-06　依[資源擴充及見證復原需求](spec/caloud-mainnet-capacity-witness.md)取得兩案報價與窗口。控制面已更新，四台 Runner 尚須核對及對齊版本。須驗證常設獨立見證、指定位置、私有映像冷啟、卷交接、公開入口與驗證副本容量。
- CM-07、CM-08　以正式期長驗收換席後交易恢復、見證換證及復原、跨區斷線、異地追鏈及雙閘道停寫。禁止以過期備份接管簽署。鎖版後仍須連續至少 72 小時、兩次完整結算、外部稽核及獨立發布覆核。
- Caloud 專案部署（2026-12-15）：測試網的 volume `chain3` 沒有備份，要請 Admin 手動備份金鑰與創世檔；專屬 IP（R3）尚未在正式環境啟用，多專案的網路與外部節點加入要等它；Qwen4-35B-A3B Ultra 在 Caloud 現有的 GPU（16 GB）放不下，主人決定改用 AIHub：登記的 Locutus 才有的功能（簽章、付款通道、稽核、前沿檢查）在測試網要先停用，Collective 模型要重新指定。
- 測試網（2026-12-13）：三台實體機器的鏈已停，新鏈在 Caloud（驗證者全在 `node`）。要重做：信標發牌、金鑰託管、Collective 模型、平台指令 v1、`locutus.free`；Kernel 的 `sig::platform_root` 換成新的平台地址並重建 drone 映像；Caloud 的 4 隻 drone 換 volume 重新登記；L1 Locutus 與 sinobee.ai 的供應重建；節點映像換上 `0011f44` 之後的版本。
- 主人是合約帳戶（2026-12-10）：協定的 `fund` 與附帶 nanite 的檢查已在測試網生效（0f326ee）；Caloud 的 drone 已換 c058（c055 起 drone 端 ERC-1271）；CAFECA 端要為主人在 BorgChain 建合約帳戶（與 CAFECA v2 計畫 I-1 衝突，由 CAFECA 決定範圍）並提供代送。
- 經濟規則依[收益決策](decisions/2026-12-20-bolt-rewards.md)保留既有測試網行為。專用引導設定停用上游兩筆獨立增發，按當期實際放款中再生費部分的 5% 計算席位預算。待確認提案及投票比例、公共歷史贊助來源、零收入期維運及第一期服務。公開參與和模型分潤仍在離線試算階段。
- 配對加入主人：CAFECA 要依 `docs/spec/pairing.md` 實作三個方法、配對頁與通知（P1'）；第二步 `claimOwner` 與第 2 版憑證已在三個驗證者生效（0011f44）；Caloud 的跟隨節點要換 c061 映像，換版前不要送 `claimOwner` 或第 2 版憑證。
- Locutus 付款：drone 已改用模型的 tokenizer 重算（2026-12-10，c058），L1 的容許少付已調回 20%。還在用 c057 以前映像的 drone（例如主人自己電腦上的）會少付約一半，欠款超過 0.2 nanite 後被 L1 拒絕，要換新映像。
- Locutus 付款：drone 的推論通道只押 1 nanite，只在啟動時補押金，而且只能從餘額補（成熟期預支只在開通道時用）；餘額 0 的 drone 用完 1 nanite 就停（約 60 次請求），剩下的預支用不到。要讓通道在執行中補押金，並決定預支怎麼分次使用。
- AIHub 的 Locutus 節點（2026-12-16）：映像 `borg-locutus:l001` 已推送並公開，`mock` 在主人的 Mac 以 Docker 走通；健康檢查改過之後要主人重新建置並推送 `l002`（AIHub 用 `l002`）。要主人做的：確認給 AIHub 的回覆（`docs/spec/aihub-reply-from-borg.md`）後交給 AIHub。實測只在 `cafeca-aihub-001` 做（主人決定，2026-12-17），要等映像推送、AIHub 放進 compose 之後。與 AIHub 的需求不符的兩點（容器以 root 啟動、後端聽所有位址但有金鑰）要告訴 AIHub。Strata 在 40 GB 上限與 gVisor 內的行為都還沒實測。
- 平台連線（2026-12-16）：新版 `locutusd` 會核對集線器的名稱。sinobee.ai 的集線器實際送出的 `hub` 還沒確認；重建供應 sinobee.ai 的節點時，名稱若不是 `sinobee.ai` 要在 `[platform]` 加 `hub`，否則連不上。
- 測試網：.146、.149 的視覺 Locutus 隨重灌消失，尚未重建。L1 已是付費模式（引導 Locutus），Caloud 的 drone 以推論通道付費。
- nanite 的尺度：再生費約為推論成本的 260 倍（2026-11-06 留下），待主人決定；思考津貼已確定維持 0.25。
- 法務：Qwen3.8 授權能否用於商業服務；第三方 Locutus 營運者的隱私、分潤與稽核。
- 實機：8 GB 參考設備、離線後備模型的 4／8 GB 測試。
- 測試網（暫不處理）：機器重開後不會自動啟動；.147 持有 2 席。
- 測試網金鑰綁在各機器的 TPM，沒有離線備份；TPM 清除時要重建測試網。

## 5. 更新方式

- 開始一項工作：在 §2 把狀態改成 ◐，備註寫目前在做什麼。
- 完成：改成 ✅，在 §3 加一列（日期、內容、commit）；里程碑的驗收對照寫進對應的 `*-STATUS.md`。
- 遇到阻礙或需要決定：寫進 §4；決定後的結論寫進 `docs/decisions/`。
- 階段結束：§1 更新，寫下一階段的 `PHASE-*-PLAN.md`。
- 狀態符號：✅ 完成、◐ 進行中、⏳ 未開始、⛔ 卡住。

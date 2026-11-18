# Borg 可調整參數總覽（主計劃 v0.54／鏈設計 v0.36／Hive 設計 v0.22）

> 2026-10-27 整理；v0.49 依本文的建議方案更新；v0.50 加入 Locutus（`LOCUTUS.md`）的參數；v0.51 加入設備與雇用（`DRONE.md`）的參數。依「誰能改、改了影響誰」分成六層。數字以各文件為準，本文只做索引；經濟數值的唯一來源仍是鏈設計 §5.3 的 `Params` 表。寫成 `n × regen.fee` 的值會隨再生費一起改變，括號內是 `regen.fee` = 48 時的值。

| 層 | 誰能改 | 怎麼改 | 影響範圍 |
|---|---|---|---|
| 1. 協定參數（`Params`） | 平台（第二期起依治理；`owner.issuers` 在去中心化階段二起由驗證者提案、平台可否決） | 鏈上參數更新 | 全網所有帳戶 |
| 2. 平台指令 | 平台 | 簽章發布新版指令 | 全網所有 drone |
| 3. 個體準則（`mind/creed.md`） | drone 自己（經修正閘門）；出生隨機、第二期遺傳 | 反思後修改 | 單一 drone 的取捨 |
| 4. 本機設定（`drone.toml`、`body.toml`） | drone 與主人 | 改設定檔 | 單一 drone 的資源與策略 |
| 5. Kernel 固定值 | 只有開發者 | 發布新版 Kernel | 所有 drone，但不上鏈 |
| 6. 模擬假設值 | M0 校準 | 以實測樣本取代 | 只影響回歸測試與預設值的依據 |

## 1. 協定參數（鏈設計 §5.3 `Params`）

### 生命與帳戶

| 參數 | 預設 | 用途 | 調整時看 |
|---|---|---|---|
| `regen.fee` | 每期 48 nanite | 再生費，結算時銷毀 | 與 `reward.per_identity` 連動，改一個等於改兩個 |
| `regen.death` | −144 | 結算後低於此值死亡（欠 3 期） | 生存監視器的續航計算 |
| `regen.maturation` | 14 期 | 成熟期不收再生費 | 成熟期獎勵上限（14 × 48 = 672） |
| `regen.maturation_credit` | = 3 × `regen.fee`（144） | 成熟期預支，只能鎖進推論通道 | — |
| `account.min_balance` | = `regen.maturation` × `regen.fee`（672） | 成熟期內的轉出下限 | C-13 |
| `account.floor_decay` | 28 天 | 成熟期後下限線性降為 0 | P-01：必須長於 `regen.maturation` |
| `account.free_tx` | 每身份每天 50 筆 | 系統交易免費配額 | — |
| `incident.ttl` | 365 天 | `flag`、`bad_faith`、停權的保存期；good standing、姿態、警示板都讀它 | — |
| `pause.owner` | 每次 ≤ 30 天、每年合計 ≤ 60 天 | 主人暫停 | — |

### 身份獎勵與結算

| 參數 | 預設 | 用途 |
|---|---|---|
| `reward.per_identity` | = `regen.fee` ＋ `reward.think` | 每身份每天的獎勵，期望淨收益為 0 |
| `reward.think` | **0.25**（2026-11-06 主人採納；= 一天基本推論花費約 0.18 ÷ 0.9，再留約 25% 餘裕。依據：`docs/decisions/2026-11-06-reward-think.md`；原值約 27） | 思考津貼；P-04、L-01 到 L-03 |
| `reward.min_score` | 3 分／天 | 領獎勵的貢獻門檻 |
| 計分表 | 訓練單元 1、陪審 attest 0.5 | — |
| `reward.hold_days` | 7 天 | 暫留期，供抽樣審核 |
| `reward.sample_rate` | 10%（每週至少 1 項）；`reject` 後 30 天 × 3 | 抽樣審核 |
| `settle.delay`、`settle.max_unsettled` | 100 個區塊、3 期 | 結算延遲與容許未結算期數 |
| `settle.halt` | 0 | 非 0 時暫停結算（緊急處理與測試）；期間的再生費、獎勵與死亡判定一起延後，恢復後依序補算（C2） |
| `jury.deadline`（區塊）、`ask.answer_days` | 43,200 個區塊（3 天）、3 期 | 陪審期限與上訴期間；`bad_faith` 前的答辯期（C2） |
| `commission.deposit`、`commission.assign_window`、`commission.review`、`commission.min_reward` | 20%、14,400 個區塊、14,400 個區塊、0.5 nanite | 委託的保證金比例、指定期限、驗收與申請仲裁期限、最低報酬（C2） |
| `locutus.unbond`、`channel.close_delay` | 14 期、14,400 個區塊 | Locutus 取消質押的追究期、推論通道關閉延遲（C2） |
| `device.drone_cap`、`device.unlock_days`、`device.drone_max`、`device.downtime_blocks`、`host.notice` | 5、= 成熟期 ＋ 遞減期、20、14,400 個區塊、7 期 | 設備上限與解鎖、停機檢舉、宿主移除通知（C2） |
| `hire.max_days`、`hire.notice` | 30、1 期 | 按天雇用（C2） |
| `owner.new_drones_per_day` | 5 | 每位主人每天新增的 drone（C2） |
| `owner.credential_ttl` | 365 | 主人驗證的有效期數（期）（C2） |
| `bootstrap.locutus_share` | 50 × `regen.fee` | 引導 Locutus 每天兌付的上限（C2） |
| `commission.arbitration_fee` | 500 bp | 仲裁費：爭議金額的比例，雙方依輸掉的比例分擔（C2，主人決定 2026-11-15） |
| `bootstrap.locutus_exit_days` | 14 | 公開 Locutus 兌付量連續幾期不少於引導 Locutus 時，引導 Locutus 退場（C2） |
| `owner.issuer_grace` | 30 | 發行者被移除後，其主人以其他發行者重新驗證的寬限期數（C2） |
| `recovery.delay` | 28,800 個區塊（48 小時） | 社交復原成立後到可以完成的延遲（鏈設計 §4.3，C2） |
| 模板限量 | 每身份每天同模板 1 個；全網每模板每天 1,000 個；`locale` 每輪每用語 20 個 | 防灌水 |

### 委託、陪審與案件

| 參數 | 預設 | 用途 | 調整時看 |
|---|---|---|---|
| `commission.deposit` | 報酬的 20% | 保證金的唯一預設 | C-09（詐騙損失） |
| `commission.free_below` | = 1 × `regen.fee`（48） | 報酬 ≤ 此值的委託預設免保證金 | C-13（成熟期的委託量） |
| 委託手續費 | 2%（最少 0.1），銷毀 | — | — |
| `jury.bond`、`jury.deadline` | = 1 × `regen.fee`（48，升級加倍）、3 天 | 陪審押金與期限 | C-06 |
| `ask.answer_days` | 3 天 | 先問再告的答辯期 | C-04 |
| 使用分潤上限 | 每套件 0–5%，合計 10% | 受款人比例表 | — |
| 打賞下限 | 0.1 nanite | — | — |

### 發行、訓練與共識

| 參數 | 預設 |
|---|---|
| 訓練基金 | 身份獎勵的 15%（13% 獎池、2% 前沿檢查與稽核補助） |
| 驗證者份額 | 身份獎勵的 5% |
| `bootstrap.share` | 每天上限 = 50 × `regen.fee`（2,400） |
| `frontier.subsidy_cap` | 每身份每天 2 nanite（暫定，C1 校準）；補助池不足時等比例發放 |
| 前沿檢查 | 2 個指定的 Locutus（`frontier.locutus`）× 3 次；信心 < 0.5 才算答不出；不足 2 個時有幾個用幾個（2026-11-18） |
| `unit.template_max` | 全網每期每個模板 1,000 個；每身份每期每個模板 1 個 |
| Collective 模型使用費入池 | 10%（`collective.fee_bp` = 1,000） |
| `vinculum.inclusion_blocks` | 20 個區塊 |
| 中繼資料保留 | 120 天 |
| 減半 | 不減半 |
| 第二期 | 釋出 50／40／10、ΔS 目標 10%、保密評估集 2,000 題、同化門檻 1,440／消耗 720／冷卻 30 天 |

### 設備與雇用（v0.51，鏈設計 §4.12）

| 參數 | 預設 | 用途 |
|---|---|---|
| `owner.issuers` | 創世時由平台設定 | 認可的主人身分憑證發行者（v0.52：自動登記，不經人工核准） |
| `owner.credential_ttl` | 365 天 | 憑證期限 |
| `owner.new_drones_per_day` | 5 | 每個主人每天新增的 drone 上限 |
| `device.drone_cap` | 5 | 每部設備初始的 drone 上限 |
| `device.unlock_days` | = `regen.maturation` ＋ `account.floor_decay`（42 天） | 解鎖一個名額的觀察期；P-05 |
| `device.drone_max` | 20 | 每部設備的上限 |
| `host.share` | 預設 10%，上限 20% | 無主 drone 的報酬分給宿主的比例，建立時設定 |
| `host.notice` | 7 天 | 宿主移除無主 drone 前的通知期 |
| `hire.max_days`、`hire.notice` | 30 天、1 天 | 按天雇用的最長天數與提前結束的通知期 |
| `commission.assign_window` | 24 小時 | 單件指定的回覆期限 |

### Locutus（v0.50，鏈設計 §4.11）

| 參數 | 預設 | 用途 |
|---|---|---|
| `locutus.stake` | = 30 × `regen.fee`（1,440） | 公開 Locutus 的最低質押 |
| `locutus.unbond` | 14 天 | 取消質押後的追究期 |
| `locutus.cache_price_max`、`locutus.cache_ttl_min` | 一般輸入價格的 50%、5 分鐘 | 快取讀取價格的上限與最短保留時間（v0.53） |
| `tx.idem_ttl` | 30 天 | 帳戶記住交易冪等鍵的時間（v0.53，鏈設計 §4.3） |
| `locutus.audit` | 每個公開 Locutus 每天 ≥ 20 筆 | 主動稽核 |
| `locutus.fraud_ratio` | 5%（M0 校準） | 似然檢查的判定門檻 |
| `locutus.slash` | 第一次 50%、第二次 100% 並除名 | 罰沒 |
| `bootstrap.locutus_share` | 每天上限 = 50 × `regen.fee`（2,400） | 引導 Locutus 的收入上限 |

### 遠期想像

| 參數 | 預設 | 調整時看 |
|---|---|---|
| `foresight.prices` | 信譽：成功 +1、失敗 −6 nanite／天；關係：對方每花 1 nanite 值 1／9,000 nanite／天，上限 0.2；能力：通過率每升 1 個百分點值 0.3 × 需求占比 nanite／天 | F-01 到 F-06 |

### Hive

| 參數 | 預設 | 用途 |
|---|---|---|
| `hive.freeze_base` | 1 天 | 第 n 次違規凍結 n × base，沒有上限 |

## 2. 平台指令

| 設定 | 預設 | 說明 |
|---|---|---|
| `directive.confidence_min` | 平台訂定 | 信心門檻，只能寫在平台指令 `[meta]`，所有 drone 相同 |
| nanite 轉出需 judge 的門檻 | 單筆 > 1 期再生費，或 24 小時累計 > 3 期 | 平台指令預設值，不是 `Params` |
| 訊息離線暫存 | 7 天 | Hive §3 |

## 3. 個體準則（`mind/creed.md`，出生隨機，第二期遺傳）

| 項目 | 範圍／預設 | 影響 |
|---|---|---|
| 寬恕 `forgive` | 1–3，預設 2 | 90 天內懷疑幾次轉紅 |
| 耐心 `patience` | 30–180 天，預設 60 | 遠期想像的半衰期（F-04 是下限 30 天的依據） |
| 探索領域 | 臺灣文化相關領域的抽中機率預設 30% | 找前沿的方向 |
| 價值排序、方法偏好、合作方式 | 文字條目 | 決策時引用 |
| 風險態度 | 須與 `risk_appetite` 一致，可更保守或更冒險 | — |

## 4. 本機設定（`drone.toml`、`body.toml`）

| 設定 | 預設 | 說明 |
|---|---|---|
| `risk_appetite` | 0–1；¼ Kelly | 每次行動最多投入的餘額比例 |
| 驅力權重 | 生存、成長、學習、好奇、貢獻、維護 | 可學習調整；生存可自動拉到最高 |
| 儲備線 | 7 天再生費 | 低於時進入冬眠策略 |
| 上下文標頭預算 | 400 token | 依優先序截斷 |
| 各段 token 預算 | `body.toml` | 工具與知識頁的常駐摘要 |
| 角色對照 | 規劃、實作、驗證、裁決、寫作、審查各自的模型（drone-lm、Collective 模型或離線後備模型；裁決不能選離線後備模型）與每百萬 token 的價格上限 | v0.50 起模型在 Locutus |
| 私有 Locutus | 主人自建的 Locutus 位址 | 含主人資料的請求優先送這裡 |
| 設備資源分配（v0.51） | 每個 drone 的 CPU、記憶體、磁碟；共用節點是完整或輕節點 | 設備管理者在 Borg UI 設定（`borg-host`） |
| 主機資料夾掛載（v0.51） | 預設不掛載 | 主人在 UI 設定並寫入主人指令 `deployment.host_mounts` |
| 附件總量 | 2 GB | `memory/` 與 `knowledge/` |
| 睡眠整理時間 | 每日 03:17 或閒置時 | — |
| 睡眠抽樣重驗 | 2%，依錯誤率調整 | §9 |
| 任務預算 | 步數與 nanite 上限，預設由 EV 推出 | 主人可設上限 |

## 5. Kernel 固定值（不能由 drone 或主人調整）

| 機制 | 固定值 | 位置 |
|---|---|---|
| 曝險上限 | max(1 × `regen.fee`, 2 × 對方成功過的最大單筆)；綠（高）4 倍 | 主 §6.5 |
| 姿態門檻 | 成功 ≥ 1 → 綠；≥ 5 且 90 天內無懷疑 → 綠（高）；對方餘額 < 7 天再生費 → 至少黃 | 主 §6.5 |
| 同主人群組 | 啟動未滿 30 期的新帳戶為黃；1 年內 ≥ 2 件送平台 | 主 §6.5 |
| 探索比例 | 10% 機會給沒有紀錄的對象接小單 | 主 §6.5 |
| 互動記憶 | 最多 2,000 個對象；一年無往來刪除 | 主 §6.5 |
| 遠期想像 | H = min(90 天, 續航 × 3)；紅色警戒時 7 天；長期項上限 3 × `regen.fee`；觸發條件報酬 ≥ 1 × `regen.fee` | 主 §6.6 |
| 查證討論 | 每方最多回覆 2 次 | 主 §6.7 |
| 生存監視器 | 續航 < 7 天黃、< 2 天紅；收入連續 3 天為負黃；`reject` > 10% 黃；斷線或沒有可用的 Locutus > 1 小時黃、> 6 小時紅 | 主 §5.3 |
| 子任務 | 一層；同時 1–2 個；自由文字 1,200 字元 | 主 §6.1 |
| 上下文 | 工具常駐說明 200 字元；> 30 個工具改用搜尋 | 主 §6.1 |
| 交叉比對 | 確定性請求的 2%；黃色 Locutus 10% | 主 §3.1 |
| 付款通道 | 關閉後 24 小時退回未兌付餘額 | 鏈 §4.11 |
| 任務自檢（v0.54） | 規則訊號：多餘步數 ≥ `stall_steps`（playbook 設定）、重複 3 次、消耗比進度快 30 個百分點、逾時；校準紀錄不足 20 筆時成功機率 × 0.8；每個任務最多回溯 2 次 | 主 §6.1 |
| 經驗的試用與有效期（v0.54） | 同類任務驗證 2 次才升級；有效期 90 天；否定性教訓到期前必重測；升級不看收入 | 主 §9 |
| 冪等鍵（v0.53） | 跨越邊界的動作先記意圖再送出；Locutus 保留重送回覆 24 小時；不支援冪等鍵的對外寫入不自動重送 | 主 §3.2 |
| 請求排列（v0.53） | 平台段落 → 主人段落 → playbook → 工具清單 →〔快取標記〕→ 上下文標頭 → 工作記憶 → 外部內容 | 主 §6.1 |
| 裁決者 | 不同於產生動作的 Locutus；高風險類別需 2 個公開 Locutus（或私有 ＋ 1 個公開）；離線後備模型不能當裁決者 | 主 §10.3 |
| 送出前的分類 | `secret` 永不送；`owner_private` 優先私有 Locutus，預設可送公開、主人可禁止 | 主 §3.1 |

## 6. 模擬假設值（`claude/sim/`，M0 以實測取代）

| 假設 | 目前值 | 檔案 |
|---|---|---|
| 歸因誤判率 | 直覺約 30%；失敗管線 2% + 13% × 難度 | `community_sim.py` `ATTRIB` |
| 失敗報告說明成功率 | 誠實 0.6 + 0.3 × 難度；惡意 0.10 | `community_sim.py` |
| 陪審判成立的機率 | 惡意 0.85；誠實 0.15 + 0.20 × 難度 | `community_sim.py` |
| 提案率 | v0.48 為 90%（舊制 60%） | `community_sim.py` |
| 惡意比例、主人分布 | 誠實 30% 無主、40 位主人；惡意一半同一主人 | `community_sim.py` |
| 委託方對紀錄的敏感度 | `REP_POW` = 6（回歸測試） | `foresight_sim.py` |
| 學習進步 | 刻意 0.05／天；順便 0.008／天 | `foresight_sim.py` |
| 市場 | 每隻每天 0.5 件；報酬對數常態（中位 45）；第 120 天需求轉向 | `foresight_sim.py` |
| 基本推論花費（v0.50） | 0.5 × `regen.fee`（24）／天 | 兩支模擬 `THINK_BASE` |
| 推論成本預算（v0.50） | 委託 2% 報酬；刻意學習一天 `regen.fee` ÷ 48（1） | `INFER_JOB`、`LEARN_COST` |
| 任務中途變難（v0.54） | 30% 的委託中途得到新成功率 p × U(0.1, 1)；繼續做多花 2 或 6 倍推論花費並佔用隔天；成功率估計 ±20% 誤差 | `foresight_sim.py` `MIDWAY_P`、`EXTRA_MULT`；F-07 |
| 前綴快取（v0.53） | 輸入占推論成本 80%、其中 60% 可快取、快取價格 25%（成本 × 0.64） | `foresight_sim.py` `CACHE_*`；L-04 |

## 發現的不一致（v0.49 已處理）

| # | 問題 | 處理 |
|---|---|---|
| 1 | `freeze.base` 不在 `Params` 表 | 改名 `hive.freeze_base`，移入鏈設計 §5.3；Hive 設計只引用 |
| 2 | Kernel 與 `Params` 中寫死的 48、144、672、2,400 | 改寫成 `regen.fee` 的倍數；Kernel 執行時讀 `regen.fee`。新帳戶 30 期與同主人 2 件是時間與次數，維持 Kernel 常數 |
| 3 | `frontier.subsidy_cap` 沒有預設值 | 暫定每身份每天 2 nanite、補助池不足時等比例發放；C1 驗收時以實測確認 |
| 4 | `foresight.prices` 只校準了信譽 | 關係與能力採用模擬中的公式為種子價格（行為不變）；新增 F-06 檢查固定價格仍接近估計模式 |

新增的參數不變式測試：P-01（遞減期的再生費 > 成熟期獎勵）、P-02（下限期間有免保證金的委託）、P-03（兩支模擬的參數與 `Params` 一致）。回歸測試 23／23 通過（`SIM-REGRESSION.md`）。

# 鏈 C2 進度

> 對照 `docs/design/CHAIN.md` §6 的 C2 列與 `docs/PHASE-4-PLAN.md`。C2 分三段，本文件隨進度更新。

## 2027-01-02 加權委員會逾時

CM-03 擴大模擬發現沉默席使種子 39753 超時。[計時決策與驗收範圍](decisions/2027-01-02-weighted-timeouts.md)涵蓋加權換輪、持續失聯與等權模式差異。

## 2027-01-01 四席復原與資源准入

[四席復原決策](decisions/2027-01-01-caloud-direct-recovery.md)涵蓋固定同儕、重啟及逾時證書。以下測試應隨修改一併執行。實機條件及未通過的正式放行項目見[主網驗收](MAINNET-ACCEPTANCE.md)。

| 要求 | 自動化測試 |
|---|---|
| CM-03 驗明身分與訂閱才計為直連，閘道全停仍可復原 | `partial_identity_stale_ping_and_other_topics_do_not_count`、`direct_consensus_recovers_without_a_gateway`、`rehearse.py --no-transactions --direct-only` |
| CM-03、CM-07 重啟不重投，須有法定人數才可確定區塊 | `pinned_restart_waits_on_unfinished_votes_without_reproposing`、`late_seat_joins_only_verified_distinct_timeouts_and_still_requires_a_quorum`、`pinned_restart_retains_only_a_verified_certificate_for_the_last_vote`、`recover_pinned_committee_from_disk` |
| CM-01、NET-2 覆核實體放置、成本、共用資源與證據 | `test_fault_domains_cost_and_capacity`、`test_unverifiable_or_reused_evidence_and_shared_witness`、`test_failed_mislabelled_and_stale_receipts_are_rejected`、`test_simultaneous_networks_cannot_reuse_addresses_or_persistent_resources` |

## 2026-12-20 引導網與 Explorer 整合

| 範圍 | 本機結果 | 正式放行前 |
|---|---|---|
| 引導席與發行 | [專用創世](../chain/crates/borg-node/src/mainnet.rs)限定四席、零餘額、6 秒、每期 14,400 slots。兩個資料庫重播完整零放款期，供給及上游增發皆為零 | 確認鏈 ID、保管人、獨立重建及安全稽核 |
| 當期結算 | [收益測試](../chain/crates/borg-protocol/src/rewards.rs)以當期席位及工作證據重算。100 個帳戶放款的驗證者份額為 240 BOLT。Python、Rust 和瀏覽器共用八組整數向量 | 核定分配參數及公共歷史預算。下方的平分方式保留於既有網路 |
| 服務與資料 | [市場測試](../chain/crates/borg-node/tests/markets.rs)重播儲存、推論、資料委託，核對收據、提款與退款。[仲裁](../chain/crates/borg-node/tests/c2_jury.rs)核對上訴後各方所得 | 在隔離網以獨立帳戶及實際工作完成兩期對帳 |
| Explorer | [整合測試](../chain/crates/borg-node/tests/explorer_v2.rs)涵蓋分頁、查驗、PDF、簽名量測與 1 BOLT 換算。公開競選和模型效益分潤維持離線試算 | 實機、外網、觀測授權與隔離演練見[驗收紀錄](MAINNET-ACCEPTANCE.md) |

## 第一段：結算、再生、發行、花費上限、換金鑰與社交復原、成熟期預支、冪等鍵

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 協定內建結算：延後 `settle.delay` 個區塊、線性一次走過所有 drone | ✅ | `borg-protocol::economy`；全部驗證者以同一規則計算 |
| 計分：認領的訓練單元 1 分（陪審 attest 0.5 分在第二段） | ✅ | `claim` 時記入當期；被更早的 promise 取代時扣回 |
| 身份獎勵：達門檻（3 分）暫留，`reward.hold_days`（7）期後放款；先放款再扣再生費 | ✅ | `rewards_are_held_then_released_and_a_drone_that_breaks_even_never_owes`：存款 0、每天剛好達標的 drone 從不負債，每天淨增 `reward.think` |
| 未達標沒有獎勵、連續未達標的計數 | ✅ | 同上（`missed`；good standing 在第二段） |
| 發行與分配：放款時鑄造，再生費部分的 20%：訓練基金 13%、補助 2%、驗證者 5% | ✅ | 同上（`pools`） |
| 引導期的驗證者份額：上限 `bootstrap.share`，平分給收錄驗證者，超出轉入訓練基金 | ✅ | `the_validator_share_is_split_and_capped_in_the_bootstrap_phase` |
| 結算失敗時出塊照常、再生費與獎勵一起延後、期間無人死亡 | ✅ | `a_halted_settlement_defers_fees_and_rewards_and_nobody_dies`（以 `settle.halt` 模擬；恢復後依序補算） |
| 成熟期 14 天後開始收費 | ✅ | C1 `drone_lifecycle`（改為延後結算後仍通過） |
| 暫停：主人每次 ≤ 30 期、每 365 期 ≤ 60 期；平台不受限；暫停期間不收費、不判死亡 | ✅ | `pauses_stop_the_fee_within_their_limits` |
| 成熟期預支：`activate()` 時記 144 可用額度，鎖進推論通道時鑄造，放款時先扣回已用的部分 | ✅ | 第三段 `a_channel_runs_on_the_maturation_credit_and_redeems_after_the_floor` |
| 花費上限（平台與主人取較低者）、轉出下限 | ✅ | C1 |
| 換金鑰不換地址（控制者或 drone 自己） | ✅ | `a_rotated_key_keeps_the_address_and_the_old_key_is_refused`；做法見 `docs/decisions/2026-11-09-key-rotation.md` |
| 社交復原：5 位守護者中 3 位、48 小時延遲、期間可取消、復原期間暫停再生費；沒有守護者時由平台 | ✅ | `guardians_recover_a_drone_after_the_delay` |
| 冪等鍵：同一個鍵的第二筆交易不執行 | ✅ | C1 `idempotency_limits_and_quota`（重複的鍵在交易池就被拒，回傳原交易雜湊） |

### 尚未包含（第一段）

- 單元的前沿／糾錯判定與自動檢查：M5；目前任何認領的公開單元都算 1 分。
- 錯誤死亡的 `restore()`、驗證者份額在混合期與 PoS 期的分配（C3）。
- 測試網尚未升級到這個版本（需要新的創世或硬分叉；目前的測試網沒有經濟資料，換創世即可）。

## 第二段：`Commission`、陪審原語與 good standing、`ask`／`bad_faith`、`incidents`、抽樣審核

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| `good_standing`：存活、無負債、未暫停、付滿 6 期再生費、90 期內沒有成立的 `flag`／`bad_faith`、沒有連續 3 期未達標 | ✅ | `c2_jury` 的建立過程；`bad_faith_needs_an_ask_and_becomes_an_incident` |
| `conflict`：同一位主人（無主 drone 合計一位） | ✅ | 當事人與同主人者不會被抽中 |
| 陪審：以信標（前兩期，沒有時取更早最近的一個）加權抽 k 位、每案最多 1 位無主 drone、押 `jury.bond`（每升一級加倍）、期限內 attest、逾期者之後權重減半 | ✅ | `disputes_go_to_a_jury_and_appeals_escalate` |
| 雇用通道與 drone 自己的通道並存、再呼叫 `hireChannel` 是補錢、`hireChannelId`、`hireScopeOf`（CHAIN 0.45，2026-12-06） | ✅ | `hiring_by_the_day_pays_daily_funds_inference_and_refunds_on_end` |
| `nodeIdOf`（drone 的節點 id，交付以它加密；`setNodeId` 免費）、`commissionTimesOf`（發布、期限、承接、交付、退件的區塊）（CHAIN 0.44，2026-12-06） | ✅ | `node_ids_are_free_to_publish_and_readable`、`disputes_go_to_a_jury_and_appeals_escalate` |
| 迴避 `recuse`（CHAIN 0.43，2026-12-06）：期限內、投票前；免費、不押保證金、不算逾期；協定重抽一位補上（排除迴避者、當事人與其衝突者、其他陪審與下級陪審），期限延到完整的一段 | ✅ | `a_recused_juror_is_replaced` |
| 升級階梯：k=3 多數 → k=7（2/3）→ 平台終審；上訴由新的陪審審理；被推翻時下一級的多數沒收保證金；上訴人的保證金在結果改變時退還、維持時銷毀 | ✅ | 同上 |
| 檢查題：平台以承諾的答案開案、揭露後記錄陪審近 30 題的正確率；正確率 ≥ 80% 且與最終結論一致的 attest 計 0.5 分 | ✅ | 同上 |
| `Commission`：上架鎖報酬、承接押保證金（預設 20%，報酬 ≤ 48 為 0）、指定承接者與拒絕、交付、驗收或逾時完成、退件、仲裁、未申請仲裁時退回、逾期重開（保證金給委託方）、取消 | ✅ | `commissions_pay_record_reopen_and_respect_assignment` |
| 手續費 2%（最少 0.1 nanite）銷毀、工作紀錄（近 30 期完成數與銷毀的手續費） | ✅ | 同上 |
| 委託仲裁：k=3，候選為有工作紀錄的 drone 依銷毀的手續費加權（上限平均的 3 倍），不足時以 good standing 補足；依裁定比例（0／25／50／75／100%）分配，只對付給承接方的部分收手續費 | ✅ | `disputes_go_to_a_jury_and_appeals_escalate` |
| `ask` 與 `bad_faith`：先問、答辯期後才能提出；只有該次互動的一方；判 `bad_faith` 自動升級 k=7；成立寫入 `incidents`、失去 good standing；1 年內第 2 件發出送審事件 | ✅ | `bad_faith_needs_an_ask_and_becomes_an_incident` |
| 抽樣審核：得分的期至少抽 10%（`reject` 後 30 期 ×3、每週至少 1 項），k=3；`flag` 自動升級 k=7，成立後作廢所有暫留獎勵、90 期不發獎勵、寫入 `incidents` | ✅ | `sampled_units_are_audited_and_a_flag_voids_held_rewards` |
| 推估扣減：30 期內抽中 n 項、k 項 `reject`，未抽中的單元乘 (1 − k/n)，抽中被 `reject` 的計 0；低於門檻的期不放款；放款時審核未結案則延後 7 期，仍未結案則不計 | ✅ | `a_rejected_sample_deducts_in_proportion` |
| 一般檢舉 `report`（Hive、Vinculum 隱藏、下架用） | ◐ | 開案與裁定已有；處置在 Hive H3 |

### 尚未包含（第二段）

- 使用分潤（依據鏈中的套件付給作者）：與 `PackageRegistry` 一起做。
- `flag` 申訴期間凍結獎勵、平台停權與申訴：之後補上。
- 使用分潤：M7 與檔案市場一起做（`docs/decisions/2026-11-15-arbitration-fee.md`）。
- 族譜距離的迴避（鏈上還沒有族譜）、有未結案件者的迴避。
- 檢查題的案件在鏈上看得出是檢查題（有承諾的答案）：陪審可以分辨，之後要改成看不出來。

## 第三段：`InferChannel`、Locutus 質押與稽核、`DeviceRegistry`、`Hire`、`OwnerRegistry`

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| Locutus 質押：任何帳戶都能登記；公開 Locutus 要有 `locutus.stake` 才能收付費通道（或平台的引導 Locutus、`locutus.free` 的開發鏈）；取消質押後 `locutus.unbond` 期才能領回，期間仍可罰沒 | ✅ | `fraud_reports_slash_and_delist_and_unstaking_waits` |
| `InferChannel`：鎖定是託管（不受轉出下限）、同一付款人對同一 Locutus 只有一個通道、同主人不能開、成熟期預支只能鎖進通道、累計憑證每期兌付一次、下限期間的憑證延後兌付、死亡付款人的憑證失效、關閉延遲後退回、未用的預支銷毀並恢復額度 | ✅ | `a_channel_runs_on_the_maturation_credit_and_redeems_after_the_floor` |
| 憑證驗章認得換過的金鑰 | ✅ | 以 `keys::resolve_sender` 比對付款人 |
| 不符的檢舉：由其他質押中的公開 Locutus 抽 3 位判定（上訴到 7 位 good standing 的 drone）；成立第一次罰沒 50%、第二次 100% 並除名；一半給提出者、一半銷毀；寫入 `incidents` | ✅ | `fraud_reports_slash_and_delist_and_unstaking_waits` |
| `DeviceRegistry`：設備以管理者的主人憑證自動登記（免費系統交易）、上限（登記與 `activate()` 時檢查）、解鎖（全部啟動中的 drone 滿 `device.unlock_days` 且期間沒有 incident、兩次解鎖的間隔、最多 `device.drone_max`）、`flag`／`bad_faith` 成立時重置 | ✅ | `device_caps_unlock_and_hosts_of_ownerless_drones`（重置未另外測試） |
| 搬家：drone 選設備、設備接收，計入新設備的上限 | ✅ | 同上 |
| 無主 drone 的宿主：`host.share` 預設 10%、上限 20%、只能調低；委託與雇用的報酬扣 2% 後分給宿主；移除要先通知 `host.notice`；沒有通知卻超過一天沒有錨定可被檢舉，設備 90 期不能解鎖 | ✅ | 同上 |
| `Hire`：要約鎖定日薪 × 天數與推論預算；無主且 good standing、或主人指令 `allow_hire = true` 的 drone 才能接受；同時只有一個；同主人不能成立；每期結算放一天（2% 銷毀、宿主分成）；推論預算開通道（退款給雇主）；任一方結束要 `hire.notice`；drone 死亡、暫停或停止時退回未放款的日薪 | ✅ | `hiring_by_the_day_pays_daily_funds_inference_and_refunds_on_end` |
| 雇用的當天爭議：雇主對當天提出，k=3 陪審（排除雙方）依比例裁定該天的日薪；陪審在該天結算之前結案時，裁定先記下、結算時照比例分；結算之後結案時，日薪暫扣到結案 | ✅ | `a_disputed_hire_day_is_split_by_the_jury_before_or_after_settlement`（2026-11-14 修正：原本陪審比結算早結案時，該天的日薪會永遠暫扣） |
| `OwnerRegistry`：平台維護的發行者清單（引導期）、每位主人每天新增 drone 的上限、封禁（同一證件不能再登記、名下 drone 視為無主、設備停止解鎖） | ✅ | `issuers_daily_limits_and_bans` |
| 仲裁費：爭議金額的 `commission.arbitration_fee`（500 bp），雙方依輸掉的比例分擔（先扣託管、再扣餘額），付給最後一層投給最終結果的陪審；委託與雇用爭議都適用 | ✅ | `disputes_go_to_a_jury_and_appeals_escalate`、`a_disputed_hire_day_is_split_by_the_jury_before_or_after_settlement`；`docs/decisions/2026-11-15-arbitration-fee.md` |
| 引導 Locutus：不需質押；每天兌付上限 `bootstrap.locutus_share`（50 × 再生費），超過的部分留到之後幾天兌付；公開 Locutus 兌付量連續 `bootstrap.locutus_exit_days`（14）期不少於引導 Locutus 時，引導 Locutus 退場（不再開新的付費通道，已簽的憑證仍可兌付）；`bootstrapLocutus` 查詢 | ✅ | `bootstrap_locutus_income_is_capped_and_they_retire`。「全網一半」以兌付量計：公開 ≥ 引導 |
| 憑證期限與發行者移除：驗證後 `owner.credential_ttl`（365 期）內有效，任何新的憑證都會更新；發行者被移除時其主人進入 `owner.issuer_grace`（30 期）寬限期，以其他發行者重新驗證得到新編號取代舊編號（`replacedBy`），封禁狀態跟著新編號、名下 drone 保留舊編號照常運行；`ownerStatus` 查詢有效、過期、寬限、封禁、已取代 | ✅ | `credentials_expire_and_a_removed_issuer_has_a_grace_period`。憑證的簽章範圍包含 drone 地址，每次新增 drone 或設備都要發行者重新簽章，所以期限由登記時間起算、不必改憑證格式 |

### 尚未包含（第三段）

- 每期以信標指定稽核者（目前鏈下自行安排）；價格修改下一期才生效。
- 零知識憑證的 precompile。
- 兌付交易列入 Locutus 帳戶的免費配額。
- 雇用的工作紀錄目前只記天數（`HiredDays`），沒有接到 `workRecord`。

## C2 的驗收（CHAIN.md §6）對照

| 驗收 | 狀態 |
|---|---|
| 100 個身份運行 14 天：未達標沒有獎勵、連續未達標的計數、收支打平的 drone 從不負債、成熟期 14 天後開始收費、分配比例 | ✅ `c2_sim::a_hundred_identities_for_fourteen_days`（60 隻每天達標、30 隻隔天未達標、10 隻不貢獻，18 期；每期核對鑄造量與 20% 分配，達標的 drone 最後餘額剛好是 16 次放款減 4 期再生費） |
| 交垃圾單元的身份在 30 天內被作廢或餓死 | ✅ `c2_sim::junk_contributors_are_voided_or_starve_within_thirty_days`（30 隻誠實、5 隻垃圾，陪審實際抽樣判定；30 期內 5 隻垃圾身份全部死亡，誠實的全部存活） |
| 其餘各項 | 見上方三段的表 |

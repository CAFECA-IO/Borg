# M5 進度

> 對照 PLAN §13 的 M5 列（前沿檢查）、§5.2、§9.6.2 與 CHAIN.md §4.2、§4.6、§4.11。範圍與順序：`docs/decisions/2026-11-18-m5-scope.md`（Kernel → 鏈 → Locutus）。2026-11-18 開始。

## 驗收

| 驗收（PLAN §13） | 狀態 | 測試或說明 |
|---|---|---|
| 前沿檢查對同一單元結果可重現 | ✅ | Kernel：改寫問法是固定規則（不另外呼叫模型）、判定以檢查指令優先；鏈：同一個承諾由同一期的信標指定同樣的 Locutus（`units_are_claimed_with_a_designated_frontier_check`）；指定不同時 Kernel 依鏈上指定重做（`units_are_rechecked_against_the_chains_designation`）。測試網實測：drone 自己寫單元、真模型做前沿檢查、`droned unit submit` 承諾後鏈上指定的 Locutus 與問過的相同、`claimFrontier` 計分（`docs/eval/2026-11-20-testnet-contribution.md`） |
| 可計算、隨機、短暫、私人、有爭議的單元被拒 | ✅ | `borg-mind::unit` 的 `exclusions_catch_units_without_training_value`；`contribute_checks_training_value_and_runs_the_frontier_check` |
| 同一模板第二個單元被拒 | ✅ | 本機：同一天同一個模板只收 1 個；鏈上：每身份每期 1 個、全網 `unit.template_max`（同上的鏈測試） |
| Locutus 偽造答案時被似然稽核發現 | ✅ | .147 實測（`docs/eval/2026-11-19-likelihood-audit.md`）：稽核者以 llama.cpp 計分（主人決定），以較小的模型（gemma4:e4b、12b）與人寫答案冒充的回覆，合併判定都不符（8–24%），照實的 1.5% 相符、沒有誤判 |

## 第 1 步：Kernel（2026-11-18）

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 單元格式（PLAN §9.6.2）：TOML 標頭（類型、語言、領域、種類、驗證、來源、授權、分級、隱私、貢獻者、底模、模板、前沿檢查紀錄與實際問到的 Locutus 數），本文 `## 問題`、`## 答案`、`## 檢查`；`unit` 是內容雜湊 | ✅ | `units_round_trip_and_hash_their_content` |
| 訓練價值的排除規則（確定性；提交者簽署的聲明，漏網的由抽樣陪審判 `reject`） | ✅ | 見上 |
| 模板鍵：數字、引號內的字串、識別字換成佔位符後的雜湊 | ✅ | `template_keys_ignore_numbers_strings_and_identifiers` |
| 前沿檢查：依單元雜湊挑 2 個服務 Collective 模型的公開 Locutus（不足時有幾個用幾個並記下數量），各問 3 次（標準問法與兩種固定改寫）；信心 < 0.5 算答不出；其餘以單元的檢查指令判定，沒有檢查指令時由另一個 Locutus 比對已驗證的答案；全部答不出 → `frontier`，有答錯且沒有答對 → `correction`，無法判定的不合格 | ✅ | `only_units_the_model_never_got_right_qualify`；Kernel 測試（1 個 Locutus 降級、2 次答錯 1 次答不出 → correction；答對 2 次 → 不提交） |
| `tool contribute <檔案>`：格式、類型、語言、授權（允許訓練與再散布的清單）、驗證、來源 → 排除規則 → 模板 → 隱私掃描 → 主人指令的 `data.contribute`（只看禁止；公開提交時照常裁決）→ 以檢查指令重跑已驗證的答案 → 前沿檢查 → `state/outbox/<單元>.md`、`Contribution` 事件；糾錯另寫錯誤登錄簿條目（`knowledge/model-errata/collective-<模板>.md`） | ✅ | 同上的 Kernel 測試 |
| 條文的 `check` 讀動作的其他欄位（`type`、`domain`、`lang`） | ✅ | `Action::attrs`；PLAN §9.6.2 的範例改為 check 語言支援的寫法 |
| `ask_remote`：隱私掃描通過後問 Collective 模型（依序試服務它的 Locutus），照常計費；卡關階梯加上這一階 | ✅ | `questions_with_owner_data_are_blocked_and_the_stuck_ladder_is_in_the_header` |
| 種子 playbook「貢獻訓練資料單元」 | ✅ | `seed_playbooks_match_the_long_tasks` |
| 設定：`droned.toml` 的 `collective_model`（空字串時不看模型） | ✅ | |
| 沒有檢查指令的單元以 fresh 子任務、另一個 Locutus 重跑驗證 | ⏳ | 目前要求附來源，抽樣陪審重跑確認；之後補上 |
| 危險知識分類器（PLAN §10.1） | ⏳ | |
| outbox 的兩段式提交（promise／claim）與單元標頭上鏈 | ⏳ | 第 2 步 |

## 第 2 步：鏈（2026-11-18）

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 平台指定 Collective 模型（`setCollectiveModel`、`collectiveModel`）；服務它的 Locutus = 公開、可收付費通道、以 `setModel` 宣告了這個模型 | ✅ | `c5_frontier::units_are_claimed_with_a_designated_frontier_check` |
| 信標指定：承諾時記下那一期，依「信標(那一期 − 2) ‖ 承諾 ‖ 營運者」排序，排除與貢獻者 `conflict` 者，取 `frontier.locutus`（2）個；不足時全部（`frontierLocutus`） | ✅ | 同上（只有 2 個服務 Collective 模型時兩個都被指定；同一個承諾結果相同） |
| `claimFrontier`：問過所有指定者才計分、記下模板與前沿檢查紀錄雜湊（`unitFrontier`）；模板每身份每期 1 個、全網 `unit.template_max`（1,000）；指定了 Collective 模型後，一般的 `claim` 只接受成熟期 drone 的入門單元 | ✅ | 同上 |
| 前沿檢查補助：退還 drone 申報的查詢費，每身份每期最多 `frontier.subsidy_cap`（2 nanite），不超過補助池餘額 | ✅ | 同上。CHAIN.md 寫的「依申請額等比例發放」改為池內有多少付多少，等比例要到結算時處理（⏳）；補助付給 drone（它已經付給指定的 Locutus）而不是直接付給 Locutus |
| `ask_remote` 計費 10% 入池：分項憑證 `redeemSplit` 標明 Collective 部分，新增部分的 `collective.fee_bp` 撥入訓練基金 | ✅ | `c5_frontier::collective_fees_fund_training`。Kernel 的推論通道簽分項憑證要等通道接進本體（M6） |
| 本體的客戶端：`Vinculum::promise`、`collective_model`、`frontier_locutus`、`claim_frontier`（`address[]` 的 ABI 編碼） | ✅ | `borg-chain` 的 `address_arrays_round_trip` |
| 單元的前沿檢查紀錄附營運者地址；Kernel 可依鏈上指定的營運者做前沿檢查（`frontier_check` 的 `designated`） | ✅ | |
| 鏈上指定與本機問的不同時：`droned unit submit` 把單元與指定的營運者放進 `outbox/recheck/`，Kernel 睡眠時依指定重做前沿檢查（`recheck_units`），合格就放回 outbox（承諾保留）、不再合格的移到 `outbox/rejected/` | ✅ | `units_are_rechecked_against_the_chains_designation` |
| 單元編號不含前沿檢查的結果（種類、模板、前沿紀錄、花費、勘誤、隱私結果），重做前沿檢查不改變承諾 | ✅ | `units_round_trip_and_hash_their_content` |
| 測試網完整流程（2026-11-20） | ✅ | `docs/eval/2026-11-20-testnet-contribution.md`：單元 `611923c2…` 在第 11 期計 1 分；過程中新增 `locutus_timeout_s`、libp2p 的 `[[locutus]]`（`operator`）、`judge_only` |
| 主人交辦的內容要貢獻：主人在帳戶登錄登記貢獻同意（PLAN §9.6.6） | ⏳ | 目前請求本身被當成主人資料，照抄的問題被隱私掃描擋下 |
| outbox 送出：`droned unit submit`：承諾 → 等下一個區塊 → 讀指定 → 和問過的營運者相同才 push 到資料集倉庫 `borg://<自己>/dataset`、`claimFrontier`（模板、紀錄雜湊、申報 Kernel 記下的查詢費）；不同時移到 `outbox/recheck/` | ✅ | 測試網跑通（同上） |
| 測試網的 drone：Kernel 依鏈 id 取平台根地址（編譯進去的表，測試網 28222 → `0x333a…`）、`droned key`、`droned init --credential --nullifier`（發行者簽好的憑證，只登記與啟動）、`borg-chain credential --issuer-key`、`borg directive sign`、`borg-chain admin platform-directive` | ✅ | 程式完成；在測試網建立 drone 與發布平台指令要主人同意（`docs/TESTNET.md`） |
| Locutus 回覆的簽章在鏈上驗證是否為指定者回答 | ⏳ | 目前協定只檢查申報的 `asked` 都是指定者；回覆簽章作為證據由抽樣陪審與稽核追究（第 3 步） |

## 第 3 步：Locutus（2026-11-19）

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 回覆簽章：模型 sha256、請求雜湊、輸出雜湊、token 數、冪等鍵，Locutus 簽署（L1 已有） | ✅ | `borg-locutus::proto` |
| 似然判定：不在前 5 名的 token 比例超過 `locutus.fraud_ratio`（500 bp）→ 不符；證據先驗簽章與請求 | ✅ | `audit::honest_output_matches_and_an_impostor_does_not` |
| 排名：`LlamaRanker`（llama.cpp 的 `/apply-template`、`/tokenize`、`/completion` 的 `n_probs`，逐 token 強制解碼，關閉思考） | ✅ | .147 實測；Strata 沒有這些端點，稽核者另以 llama.cpp 載入同一個 GGUF（`docs/decisions/2026-11-19-audit-backend.md`） |
| `locutusd audit EVIDENCE.json… --accused 0x… --scorer URL [--case N]`：每份與合併的判定，以 `attest` 投票 | ✅ | `audit::combine` |
| 鏈的參數 `locutus.fraud_ratio`（500）、`locutus.audit`（20） | ✅ | |
| 在 Strata 上實測 | ❌ | 無法對給定輸出計分；溫度 0 不確定；「重產比對」分不出真假，改用 llama.cpp（同上） |
| 主動稽核（信標指定稽核者、每期送 `locutus.audit` 筆） | ⏳ | 稽核後端決定之後 |
| Kernel 交叉比對不一致時匯出證據（請求與兩份簽章回覆） | ⏳ | |

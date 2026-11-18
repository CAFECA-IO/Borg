# M5 進度

> 對照 PLAN §13 的 M5 列（前沿檢查）、§5.2、§9.6.2 與 CHAIN.md §4.2、§4.6、§4.11。範圍與順序：`docs/decisions/2026-11-18-m5-scope.md`（Kernel → 鏈 → Locutus）。2026-11-18 開始。

## 驗收

| 驗收（PLAN §13） | 狀態 | 測試或說明 |
|---|---|---|
| 前沿檢查對同一單元結果可重現 | ◐ | Kernel：指定順序由單元雜湊決定、改寫問法是固定規則（不另外呼叫模型）、判定以檢查指令優先；鏈上的信標指定在第 2 步 |
| 可計算、隨機、短暫、私人、有爭議的單元被拒 | ✅ | `borg-mind::unit` 的 `exclusions_catch_units_without_training_value`；`contribute_checks_training_value_and_runs_the_frontier_check` |
| 同一模板第二個單元被拒 | ◐ | 本機：同一天同一個模板只收 1 個（同上的 Kernel 測試）；鏈上（每身份每天 1 個、全網 1,000 個）在第 2 步 |
| Locutus 偽造答案時被似然稽核發現 | ⏳ | 第 3 步（Locutus） |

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

## 第 2 步：鏈（未開始）

信標指定前沿檢查的 Locutus、單元標頭的前沿檢查紀錄雜湊、模板限量、前沿檢查補助（`frontier.subsidy_cap`）、`ask_remote` 計費 10% 入池。

## 第 3 步：Locutus（未開始）

回覆簽章（模型 sha256、請求雜湊；P2P 回覆已有）、似然稽核（排名前 5 以外的 token 比例）。

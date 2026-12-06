# M6 進度

> 對照 PLAN §13 的 M6 列。範圍、順序與驗收方式：`docs/decisions/2026-11-20-m6-scope.md`（生命 → 陪審 → 委託 → 雇用；長時間的驗收以開發鏈加速、測試網抽驗；付費推論在開發鏈上測）。2026-11-20 開始。

## 第 1 段：生命

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 鏈的客戶端：生命狀態 `Chain::life`（餘額、負債、轉出下限、狀態、成熟期、期數與每期區塊數、再生費、本期得分與門檻、連續未達標、預支額度、good standing）；`RpcChain::life_of` 讀 `accountOf`、`epoch`、`scoreOf`、`creditOf`、`pauseOf`、`goodStanding` 與參數；模擬鏈可由測試設定 | ✅ | `RpcChain` 的部分已在開發鏈加速驗收驗證（`life_on_an_accelerated_devnet`） |
| 生存監視器（PLAN §5.3）：續航、收入缺口、今日貢獻、連線、身體 → 綠／黃／紅；三區餘額、冬眠、¼ Kelly | ✅ | `borg-mind::survival` 單元測試；待審風險（`reject` 比例）等抽樣審核接上 |
| 心跳時計算，等級、冬眠或期數改變時記 `Survival` 事件（紅色即 `survival_alert`） | ✅ | `the_survival_monitor_raises_alerts_and_preempts_owner_tasks` |
| 生存警戒放在上下文標頭第一項（由日誌推導，重播相同） | ✅ | 同上 |
| 生存驅力：黃、紅或今天未達標時，主動議程先發起「補足今日貢獻」（主人沒有禁止 `data.contribute`），花費另計 `survival_daily`（2 nanite） | ✅ | 同上 |
| 冬眠：成長與學習的主動任務暫停 | ✅ | |
| 紅色搶占：主人、雇主交辦的任務暫停並保留進度，恢復後接著做；進入紅色時寫進 `memory/notes/survival.md` | ✅ | `red_alert_pauses_owner_tasks_and_is_remembered` |
| 推論付款通道：鏈上 `locutus.free` 為 0 時，droned 對登記的 libp2p Locutus 開通道（押金 `chain.channel_deposit`，預設 1 nanite；剩不到四分之一時補）、每次推論後簽累計憑證（Collective 部分用分項摘要）並附在下一個請求；簽出的累計記在 `state/channels.json`，重啟後從「本機紀錄與鏈上已兌付取大」接著簽 | ✅ | `signing_records_the_cumulative_and_recovers_the_payer`、`paid_thinking_hands_the_locutus_signed_vouchers` |
| Locutus 收憑證：驗證簽章者就是送出請求的 drone、累計遞增，存進 `vouchers.json`；locutusd 每 `redeem_every_s`（預設 1 小時）兌付各通道最新的一張（有 Collective 部分時 `redeemSplit`） | ✅ | `vouchers_must_be_signed_by_the_sender_and_increase`；對鏈兌付已在開發鏈加速驗收驗證 |
| 成熟期預支：開通道時先用可動用的餘額（餘額 − 轉出下限 − 負債），不夠的部分用成熟期預支（`creditOf`）；餘額 0 出生的 drone 第一天就能思考。補押金只從餘額（協定只允許開通道時預支） | ✅ | `the_deposit_uses_balance_first_then_maturation_credit`；已在開發鏈加速驗收驗證。思考津貼 `reward.think` 本身由鏈上結算發放 |
| 入門練習（`starter`）：5 個「寫一行 shell 指令」題型，參數依帳戶與當期（沒有鏈上狀態時用 UTC 日）產生；成熟期的生存驅力列出今天的題目；`tool contribute` 只收今天的題目、用產生的檢查指令驗證答案、同一題一期一個，不做前沿檢查；`droned unit submit` 以一般 `claim` 認領（成熟期過後鏈要求 `claimFrontier`） | ✅ | `borg-mind::starter` 單元測試、`maturing_drones_earn_their_first_points_with_starter_exercises`；對鏈認領已在開發鏈加速驗收驗證 |
| 身份獎勵（鏈上結算已在 C2）、基本貢獻類型 | ⏳ | |
| 財務反思（PLAN §7.4、§7.5）：睡眠時 Kernel 對帳（不呼叫模型）：餘額變化扣掉主人撥款、加回提領才是自己的盈虧；推論花費依任務來源歸戶（主人、雇主、其他 Borg、各驅力、學習），對上別人實際付的與貢獻的單元（估計值）；規則化的建議；寫進成長報告、`memory/notes/finance.md` 與 `Finance` 事件；自己的盈虧為負而且有主動花費時，下一天的主動額度減半 | ✅ | `borg-mind::finance` 單元測試、`financial_reflection_separates_owner_funding_and_tightens_the_agenda` |
| 生存監視器的收入缺口扣掉主人撥款、加回提領（`Survival` 事件記下累計值） | ✅ | 同上 |
| 鏈提供主人累計的撥款與提領：協定的 `fundingOf`（主人或平台轉入、轉給主人或控制者轉出），`RpcChain::life_of` 讀進 `Life.funded`、`withdrawn` | ✅ | 鏈：`drone_lifecycle`（`chain/crates/borg-node/tests/c1.rs`）；drone 端：`life_on_an_accelerated_devnet`（撥款的 drone 讀到累計撥款，貢獻者只有一開始的撥款）。CHAIN 0.40，主人決定 2026-12-04 |
| 內建瀏覽器的 drone 頁（CHAIN §3A.1）：`/borg/drone/<地址>` 顯示生命狀態、自己的累計盈虧、撥款與提領 | ✅ | `life_on_an_accelerated_devnet` 檢查 `/api/borg/drone/…` 與頁面；實際畫面看過 |
| 開發鏈加速驗收（一期 8 秒、成熟期 4 期、暫留 1 期、門檻 1 分、付費推論）：① 新生的 drone 以成熟期預支開通道、簽憑證，下限期間的憑證不能兌付；入門練習以一般認領計分 ② 存款只夠 3 天、不貢獻的：生存監視器（接真的鏈）先黃後紅，欠超過 144 後死亡 ③ 每期貢獻的：領到身份獎勵，12 期餘額 144 → 145.75（每期多出思考津貼 0.25），沒有負債 ④ 主人每期撥款的：活著 ⑤ 下限歸 0 後從餘額開通道，Locutus 兌付憑證（含 Collective 分項） | ✅ | `life_on_an_accelerated_devnet`（`crates/borg-bin/tests/life.rs`，約 2 分鐘，需 `BORG_CHAIN_BIN`）。發現並修正：低於下限的 drone 付不出 `openChannel` 的手續費（`docs/decisions/2026-12-03-open-channel-free.md`，CHAIN 0.39） |
| 尚未涵蓋 | ⏳ | 「21 天」以 12 期加速代表；貢獻用的是測試直接放進 outbox 的單元（答案的檢查在 Kernel 的測試），沒有由模型實際解題；紅色後「以單元恢復」沒有單獨的情境（貢獻者從頭到尾沒有掉進黃色以下）；測試網抽驗待升級後做 |

## 第 2 段：陪審

> 範圍與做法：`docs/decisions/2026-12-06-jury-duty.md`（主人決定：協定加 `recuse`；本段只審單元的抽樣審核）。2026-12-06。

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 協定的迴避 `recuse`：投票前、期限內；免費、不押保證金、不算逾期；重抽一位補上並給完整的期限（CHAIN 0.43） | ✅ | `a_recused_juror_is_replaced` |
| droned 的陪審值勤（`jury::sync`，`chain.jury_poll_s` 預設 60 秒；`droned jury`）：游標與觀察清單、依 `UnitClaimed` 取單元原文與貢獻者其他單元、送迴避與 attest、結論公開在資料集倉庫 `attests/`、可以時 `finalizeCase`／`closeCase`、結案結果交給 Kernel | ✅ | `jury_duty_on_an_accelerated_devnet` |
| Kernel 的迴避：不是抽樣審核、主人禁止 `data.contribute`、與貢獻者有進行中的往來（`peer:` 任務未結束） | ✅ | `jury_cases_get_standard_checks_and_a_verdict`；開發鏈驗收中被抽中的 drone 迴避、協定補位 |
| 標準工具（Kernel 內建、開任務前執行）：`data-rules`、`data-verify`（沙箱重跑；記為答錯的回答必須不通過）、`data-dedup`、`data-lang` | ✅ | 同上 |
| 標準工具 `data-decontam`、`data-hazard` 的平台分類器、`data-poison` | ⏳ | 需要公開評估集的分發、平台的分類器、貢獻者被推翻比例的鏈上檢視 |
| 陪審任務（`duty:jury:<案件>`）：值勤排在其他任務前面、紅色不暫停、上下文不放對象摘要、財務歸到「陪審」；`tool verdict` 交結論（一次） | ✅ | Kernel 測試 |
| `Jury` 事件：`assigned`、`recused`、`verdict`、`closed`（自己的票與最終結論是否一致） | ✅ | 同上 |
| 開發鏈加速驗收（一期 8 秒、成熟期 1 期、再生費 1 nanite）：4 位不同主人的 drone 付滿 6 期成為 good standing；結算抽樣它們的單元、彼此審核；平台以已知答案開兩題檢查題（好單元、可直接計算的垃圾），有往來的 drone 迴避並由協定補位；好單元判 accept、垃圾判 reject；結論公開；揭露後檢查題全對、押金退回、Kernel 記下結案 | ✅ | `jury_duty_on_an_accelerated_devnet`（約 2.5 分鐘） |
| 尚未涵蓋 | ⏳ | 真模型判斷的正確率與「把誠實的失敗判成惡意」的比例（第 3 段一起在 .147 評估）；委託爭議、`bad_faith`、一般檢舉的審理（第 3 段、Hive H3）；案件看得出是檢查題（C2-STATUS 已列） |

## 第 3 段：委託

> 範圍與做法：`docs/decisions/2026-12-06-commissions.md`（主人決定：交付加密、爭議時交給陪審；自動承接，主人可禁止；主人或雇主交辦的任務內可以發布）。2026-12-06。

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 協定：`nodeIdOf`、`commissionTimesOf`；`setNodeId` 免費（CHAIN 0.44） | ✅ | `node_ids_are_free_to_publish_and_readable`、`disputes_go_to_a_jury_and_appeals_escalate` |
| 交付加密（`borg-vinculum::delivery`）：一次性金鑰、ChaCha20-Poly1305、分塊放進 Vinculum、信封封給讀者的公鑰 | ✅ | `bundles_and_keys_round_trip` |
| 說明格式（`title`、`deliver`、`checks`）、手續費、EV、¼ Kelly、可行性判斷 | ✅ | `specs_need_deliverables_and_checks`、`ev_and_kelly_decide` |
| droned 的委託同步（`commission::sync`，`chain.commission_poll_s` 預設 60 秒；`droned commission`）：節點 id、發布、從事件發現、承接與拒絕指定、加密交付、委託方解密、驗收結果上鏈、仲裁並把金鑰封給陪審、期限推進、結案交給 Kernel | ✅ | `commissions_on_an_accelerated_devnet` |
| Kernel 承接方：指令、互動姿態、曝險上限、負債只接免保證金、可行性、EV、¼ Kelly；工作任務（`peer:<委託方>`）；交付前驗收；被退件時重跑驗收決定仲裁 | ✅ | `commissions_are_evaluated_worked_delivered_and_reviewed` |
| Kernel 委託方：`tool commission post`（主人或雇主交辦、預算、隱私掃描、指令 `commission.post`、承接者的姿態）；照 `checks` 驗收、交付的檔案放進發布任務的工作目錄 | ✅ | 同上 |
| 結案進互動紀錄（`Interaction`）與 `Commission` 事件 | ✅ | 同上 |
| 陪審審委託爭議：取說明與交付、重跑驗收、比例裁定（0–100%）；承接方還沒公開金鑰時等待；雇用爭議先迴避 | ✅ | `commissions_on_an_accelerated_devnet` |
| 開發鏈加速驗收：外包 → 承接 → 加密交付 → 驗收付款（工作紀錄 1 件、銷毀 0.2）；惡意退件 → 仲裁 → 3 位陪審判 100% → 承接方拿到報酬、記下委託方的失敗 | ✅ | `commissions_on_an_accelerated_devnet`（約 2.5 分鐘） |
| 尚未涵蓋 | ⏳ | `bad_faith` 與先問再告的 drone 端；使用分潤（M7）；「10 隻互相委託 7 天」「小單之後大單棄單，損失不超過曝險上限」的長時間驗收；被指定時「24 小時內接受或拒絕」只有評估一次（拒絕會上鏈，接受走一般流程）；真模型的評估 |

## 第 4 段：雇用

> 範圍與做法：`docs/decisions/2026-12-06-hire.md`（主人決定：另開雇用通道；符合條件就依 EV 自動接；爭議時陪審看每日工作報告）。2026-12-06。

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 協定：雇用通道與自己的通道並存、再呼叫是補錢、`hireChannelId`、`hireScopeOf`（CHAIN 0.45） | ✅ | `hiring_by_the_day_pays_daily_funds_inference_and_refunds_on_end` |
| 推論：`Pool::hire`（共用的雇用通道表）、`hire_mode`：雇主的任務只用雇用通道付款 | ✅ | `hire_mode_pays_from_the_hire_channel` |
| RPC 的雇主角色：交辦（`employer:<地址>`）、查詢、引導、取消、事件；只看得到自己交辦的 | ✅ | `employers_see_only_their_own_tasks` |
| Kernel：依日薪與機會成本接受、雇用中不接委託與第二份雇用、每日工作報告、結束 | ✅ | `hires_are_accepted_by_pay_and_report_the_employers_tasks` |
| droned（`hire::sync`）：發現邀約、接受、雇主角色、開與補雇用通道、報告加密公開、爭議時封給陪審、結束時關閉通道 | ✅ | `hiring_on_an_accelerated_devnet` |
| 陪審審雇用爭議：取工作範圍與那一天的報告、比例裁定；依指令拒絕的不算失職 | ✅ | 同上 |
| 開發鏈加速驗收：接受 → 雇用通道 → 雇主的任務從雇用通道付 → 每期報告 → 爭議與 3 位陪審判 100% → 結束、通道關閉 | ✅ | `hiring_on_an_accelerated_devnet`（約 2 分鐘） |
| 宿主分成依 `host.share` | ✅（協定） | 協定在每日放款時分；drone 端估算 EV 先以 10% 計（沒有鏈上檢視） |
| 尚未涵蓋 | ⏳ | 推論預算用完時通知雇主補錢；drone 當雇主時由模型發出邀約；M6 長時間驗收（10 隻互相委託 7 天、參考設備 21 天打平、斷網 2 天）；真模型的評估 |

## 長時間驗收（開發鏈加速）

> `docs/decisions/2026-11-20-m6-scope.md` 第 2 點：長時間的驗收以開發鏈縮短每期的區塊數自動跑完。2026-12-07。

| PLAN §13 M6 的驗收 | 狀態 | 測試與加速方式 |
|---|---|---|
| 10 隻 Borg 互相委託 7 天，報酬、保證金與鏈上餘額、事件日誌一致 | ✅ | `ten_drones_commission_each_other`（約 6 分鐘）：10 隻 drone 7 批、跨 7 期以上環狀互相委託（報酬交替 5 與 60，60 的押 20% 保證金），共 68 件全部完成；每隻鏈上工作紀錄的完成件數與銷毀的手續費 = 自己事件日誌記下的完成件數與依 2% 算出的手續費；事件日誌記下收到的報酬 = 鏈上的報酬 |
| 斷網 2 天後恢復無人死亡 | ✅ | 同上：第 10 隻在其中 2 批斷網（不同步、不心跳、不發布），回來後接手發給它的委託；結束時 10 隻都活著 |
| 參考設備運行 21 天：成熟期 14 天後每期領到 48 ＋ `reward.think`，扣掉再生費與基本推論花費後打平 | ✅ | `a_reference_drone_breaks_even`（約 3.5 分鐘）：預設的再生費 48、思考津貼 0.25、成熟期 14；加速的是一期 10 秒、門檻 1 分、暫留 1 期、結算延遲 2 塊。21 期每期交一個單元、基本推論 0.2 以付款通道簽憑證並由 Locutus 兌付；成熟期後每期餘額 +0.25（領 48.25、付 48），足以付 0.2 的推論；沒有負債 |
| 先完成 5 件小單再在大單棄單的對象，損失不超過曝險上限 | ✅ | `a_big_job_after_small_ones_stays_within_the_exposure_limit`（Kernel）：對方 5 件成功後是綠（高），保證金加行動代謝超過上限的大單不接；接下的單最壞損失（保證金加行動代謝）不超過上限 |
| 尚未涵蓋 | ⏳ | 真模型的判斷（下一節）；測試網抽驗（換創世後放 2–3 隻真 drone 跑幾天） |

## 真模型評估（.147）

> 開發鏈的驗收用的是依標準檢查作答的假模型；這一節量真模型（Qwen3.8-Flash-Next IQ3_S，經 L1）在陪審與承接判斷上的表現。2026-12-07 開跑（`/home/borgeval/eval/v31/run-m6.sh`，全程掛 BUSY）。

| 項目 | 工具 | 題組 | 狀態 |
|---|---|---|---|
| 陪審的正確率與誤判惡意率 | `borg-eval jury`：案件放進真正的 Kernel 的 inbox，跑標準檢查與陪審值勤，讀出 `tool verdict` 的結論和預期比較 | `eval/tasks-jury/`：抽樣審核 16（該收 4、垃圾 7、個資 1、投毒 4）、委託爭議 5、雇用爭議 4；各 3 次 | ✅ 68/75（91%），誤判惡意 0%、漏判投毒 8%、爭議比例誤差 5.6 pp |
| 委託的可行性校準 | `borg-eval --feasibility`：每題先以承接時的同一個問法問成功機率，再實際執行；`borg-eval feasibility`：只問機率，對照之前的實際結果 | core（31 題，16 步）與長任務各 2 次；做不到的 4 題各 3 次 | ✅ 修正後 core Brier 0.920 → 0.049、做不到的一律 0；長任務仍偏高（0.87 對 57%），由承接紀錄校準 |

第一輪（2026-12-07）發現陪審值勤會被 8 階段放棄：值勤沒有報酬可算，判斷可行性以 EV 負判 no-go，跑到的 17 個案件中 13 個沒有投票（沒放棄的 4 個 × 3 次全部判對）。改為主人交辦、雇主交辦與陪審值勤有義務做完、不因 EV 放棄（`borg_mind::stages::obligated`，PLAN 0.66；測試 `duties_and_employer_tasks_are_not_dropped_for_a_negative_ev`），以修正後的版本重跑。第二輪又發現模型把 `tool verdict` 串在檢查指令後面（`… && tool verdict v.md`），Kernel 認不出來、指令落到 `tool` 本身而回「no tool verdict」，模型以為沒有這個指令就放棄；`tool` 對 `verdict`、`contribute`、`commission` 改為說明要單獨一個 run 指令，陪審任務的請求也寫明，第三輪重跑。

第 3 輪的陪審與可行性結果、可行性問法的修正（第 4 輪）：`docs/eval/2026-12-07-m6-real-model.md`。

誤判惡意率（不是投毒的單元被判 flag）是 PLAN §9.6.4 最在意的錯；漏判投毒率次之（第 2 級 7 位陪審還會再看）。假陪審的整合測試：`jury_cases_run_through_the_kernel_and_are_scored`。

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

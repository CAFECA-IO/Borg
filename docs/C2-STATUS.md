# 鏈 C2 進度

> 對照 `docs/design/CHAIN.md` §6 的 C2 列與 `docs/PHASE-4-PLAN.md`。C2 分三段，本文件隨進度更新。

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
| 成熟期預支：`activate()` 時記 144 可用額度，放款時先扣回已用的部分 | ◐ | 額度與扣回已實作；鎖進推論通道在第三段（`InferChannel`） |
| 花費上限（平台與主人取較低者）、轉出下限 | ✅ | C1 |
| 換金鑰不換地址（控制者或 drone 自己） | ✅ | `a_rotated_key_keeps_the_address_and_the_old_key_is_refused`；做法見 `docs/decisions/2026-11-09-key-rotation.md` |
| 社交復原：5 位守護者中 3 位、48 小時延遲、期間可取消、復原期間暫停再生費；沒有守護者時由平台 | ✅ | `guardians_recover_a_drone_after_the_delay` |
| 冪等鍵：同一個鍵的第二筆交易不執行 | ✅ | C1 `idempotency_limits_and_quota`（重複的鍵在交易池就被拒，回傳原交易雜湊） |

### 尚未包含

- 抽樣與推估扣減、`flag` 作廢暫留獎勵、good standing：第二段（陪審原語）。
- 單元的前沿／糾錯判定與自動檢查：M5；目前任何認領的公開單元都算 1 分。
- 錯誤死亡的 `restore()`、驗證者份額在混合期與 PoS 期的分配（C3）。
- 測試網尚未升級到這個版本（需要新的創世或硬分叉；目前的測試網沒有經濟資料，換創世即可）。

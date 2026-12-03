# 開推論通道列入免費配額（2026-12-03）

> 主人決定。起因：M6 第 1 段的開發鏈加速驗收（`crates/borg-bin/tests/life.rs`）。相關：CHAIN.md §4.3、§4.8、§4.11（v0.39）；PLAN §13 M6「成熟期 drone 以餘額 0 出生，用成熟期預支完成第一天的工作」。

## 問題

- 成熟期的 drone 有轉出下限（`account.min_balance` = 成熟期 × 再生費，預設 672 nanite），餘額通常低於它。
- 協定在交易進 EVM 之前檢查「餘額 − 這筆交易最多花的手續費 ≥ 下限」。`openChannel` 不是免費的系統交易，所以低於下限的 drone 連手續費都過不了：
  `transfer floor: the balance must stay at least 192… wei (has 100…, spends up to 11291200000000)`
- 結果：新生的 drone 無法以成熟期預支開推論通道，付費模式下第一天不能思考。

## 決定

- `openChannel` 列入 drone 的系統交易免費配額（`account.free_tx`，每身份每期 50 筆；與登記、錨定、Vinculum 貢獻類提交同一個配額）。
- 沒有採用的做法：讓手續費不受轉出下限限制（影響所有交易，要另外評估）；維持現狀、由主人先撥款到下限以上（與「餘額 0 出生」的設計不符）。
- `topUpChannel` 不列入：補押金只能從餘額出，低於下限時本來就鎖不了。

## 影響

- 協定：`borg-protocol` 的免費交易清單多一項；`RpcChain::open_channel` 以免費交易送出（被拒時退回付費）。
- 濫用：一期最多 50 筆、每對（付款人, Locutus）只能有一條開著的通道，開通道要鎖押金或預支額度。
- 測試網：要升級節點才生效（另排）。

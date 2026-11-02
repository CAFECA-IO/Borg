# 決定：drone-lm 採用 Qwen3.8-Flash-Next（2026-11-01）

> 主人決定。取代 PLAN §3.1「drone-lm 的基底：Gemma 4 E4B（2026-10 決定）」。不啟動第二輪蒸餾。

## 決定

- **drone-lm = Qwen3.8-Flash-Next**，不微調，由 Locutus 服務。目前的參考部署：Strata 執行 IQ3_S 量化版（兩個 GGUF 分檔，sha256 見 `docs/L1-STATUS.md`），單張 RTX A6000（48 GB）。
- **不啟動第二輪蒸餾**；Gemma 4 E4B 的 LoRA 試做保留為紀錄（`docs/eval/2026-11-01-distill-e4b.md`），不登記到 `ModelRegistry`。
- MVP 期間 drone-lm 與 Collective 模型的基底可以是同一個模型；兩層的分工（價格、前沿檢查、第二期的訓練）不變。

## 依據

| 數據 | Qwen3.8 | gemma4:12b ＋審查 | gemma4:e4b ＋審查 | E4B 蒸餾後 | 來源 |
|---|---|---|---|---|---|
| 固定 20 題 | 60/60 | 53/60 | 52/60 | 16/20 | `2026-11-01-m0-cost.md`、`2026-11-01-distill-e4b.md` |
| 臺灣在地 11 題 | 24/33（獨立重跑；原 27/33） | 13/33 | 4/33 | 2/11 | 同上、`2026-11-02-m0-independent.md` |
| 產生題（同類） | 98/100 | 90/100 | — | 93/100 | `2026-10-31-server-gen-judge.md`、`2026-11-01-review-done.md` |
| 每通過一題的 token | 8.0k（獨立重跑；原 7.1k） | 25.6k | 55.2k | 7.7k（同類） | M0 |
| 繁中純度 | 100% | — | — | — | 各次評估 |

- 品質：一般題接近滿分，臺灣在地題明顯領先；Gemma 4 即使加上審查或蒸餾，在沒看過的題型與臺灣在地題仍有大差距。
- 成本：每完成一題的 token 只有 Gemma 4 的 14–43%（獨立重跑後）；小模型每 token 要便宜約 2.5–10 倍才划算。
- 審查與裁決：本來就需要 Qwen3.8 級的模型；drone-lm 用同一級模型，裁決與審查只需要「另一個 Locutus」（不同營運者），不必另備強模型。

## 影響與待辦

| 項目 | 影響 | 處理 |
|---|---|---|
| 授權 | PLAN §3.1 選 Gemma 4 的理由之一是 Apache 2.0；Qwen3.8-Flash-Next 的授權條款需要確認能否修改、隨 Borg 散布與用於蒸餾（第二期） | 法務確認（PLAN §14）；在確認前不散布權重，只由 Locutus 服務 |
| 視覺（`look`） | 目前的 Strata 部署只接受文字輸入（`/v1/models` 回報 `input_modalities: ["text"]`） | `look` 改由登記為視覺模型的 Locutus 提供（`LocutusRegistry` 的 `vision` 欄位），或確認 Qwen3.8 的視覺版本；M1 的 `look` 驗收項目維持 ⏳ |
| Locutus 硬體 | 參考硬體是 48 GB 的 GPU（IQ3_S）；引導 Locutus 至少要 2 個獨立營運（LOCUTUS §2） | 引導期需要第二台 48 GB 等級的節點，裁決與審查才有「另一個 Locutus」 |
| 推論成本與 `reward.think` | 每步的 token 較少，但每 token 的價格由 48 GB 卡的吞吐量決定 | 量測 Strata 在 A6000 上的吞吐量 → 每百萬 token 的 nanite 價格 → 重算 `reward.think`（PLAN §3.1 第 7 點、模擬回歸 L-01 到 L-04） |
| 思考模式 | Strata 上的 Qwen3.8 每次回覆先思考約 300 token | 裁決與審查已改用 Kernel 的 `max_tokens`（1024）；行動步驟的思考長度計入成本量測 |
| 離線後備模型 | 不受影響（約 1B、身上執行），仍待在 4 GB 設備上選定 | M0 待辦 |
| 蒸餾的資料 | 已收集的 Qwen3.8 軌跡（seed 1–6，2,278 步）保留，第二期的 Collective 訓練與個體 LoRA 可用 | 伺服器 `/home/borg/distill/data` |

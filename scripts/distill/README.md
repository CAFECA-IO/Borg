# 蒸餾試做與 M0 比較（實驗伺服器）

- `run-m0.sh`（`/srv/locutus`，使用者 borg）：Qwen3.8 單獨（經 L1 節點）、gemma4:12b 與 gemma4:e4b（關閉思考）＋ Qwen3.8 裁決與審查；
  固定 20 題 ＋ 臺灣在地 11 題（`m0-tasks`），各 3 次。評估以使用者 borgeval 執行，結果在 `/home/borgeval/eval/m0/`。
- `run-distill.sh`（`/home/borg/distill`）：等 M0 完成 → 停 Strata → `train.py` 以 Qwen3.8 在產生題 seed 1–6 的通過軌跡對
  `google/gemma-4-E4B-it` 做 LoRA（r=16、2 輪、只對回覆計 loss）→ 基底與蒸餾後的模型都經 `serve.py`（transformers、溫度 0、
  OpenAI 相容）評估：固定＋臺灣 ＋ 未訓練過的產生題 seed 7 → 恢復 Strata。
- 環境：`uv` 建的 venv（torch cu126、transformers、peft）；`SMOKE=1 python train.py` 以 16 個例子檢查能否訓練。

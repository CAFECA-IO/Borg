# 8 階段的調整：有 playbook 才走全部（2026-11-17）

> 主人決定。依據：`docs/eval/2026-11-15-m4-acceptance.md` 第三輪。前一個決定：`2026-11-14-m4-scope.md`（8 階段完整實作，成本以實測回報）。

## 決定

- Kernel 的預設 `stage_variant` 改為 **`playbook`**：
  - 任務對上 playbook 時，走完整的 8 階段：理解目的、思考策略、判斷可行性、指令檢驗、行動、驗證、反思、創新。
  - 沒對上時，行動前只做理解目的（目標、受益者、驗收清單），結束時的反思與創新照做。
- `droned.toml` 的 `stage_variant` 可改為 `full`、`goal`、`noaccept`；`stages = false` 仍可整個關閉。

## 依據（core 16 步、長任務原步數，Qwen3.8，每題 3 次）

- core 31 題只有 2 題對上 playbook。`goal` 與 `full` 都通過 89/93，`goal` 的輸入 token 少 17%、輸出少 37%、耗時少 39%。
- 長任務 7 題都對上 playbook。`full` 除了後端 502 沒有其他失敗；`goal` 另有 2 次錯誤完成。
- 合併後的設定沒有直接跑過，以每晚的自動評估觀察；退步時回報主人。

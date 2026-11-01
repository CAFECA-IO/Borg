# `look` 的視覺模型選型與第二個 Locutus 節點（.146）

> 2026-11-02。對照 PLAN §3.3 與 M1 驗收「`look` 抓出畫面問題且不誤報」。
> 原始回覆：`docs/eval/2026-11-02-look-compare.json`。測試集 `eval/tasks-look`：12 張以 Playwright 繪製的截圖，7 張有阻擋性問題、5 張正常。

## 1. 模型比較（`scripts/look/compare.py`，直接問模型）

機器：211.22.118.146（RTX 4060 Ti 16 GB），Ollama 0.40.13，溫度 0、關思考，提示與 Kernel 的 `LOOK_INSTRUCTIONS` 相同。

| 模型 | 抓到問題 | 誤報 | 無法判斷／格式不符 | 回覆中位數 | 大小 |
|---|---|---|---|---|---|
| **gemma4:e4b** | **6/7** | **0/5** | 0 | 0.2–0.4 s | 6.6 GB |
| gemma4:12b | 6/7 | 1/5 | 0 | 0.9 s | 8.0 GB |
| qwen3-vl:8b | 4/7 | 0/5 | 0–1 | 6.1 s | 6.2 GB |

- gemma4 兩個模型重跑三次的結果完全相同。
- 三個模型都漏掉 `look-no-units`（圖表的座標軸沒有單位）。
- gemma4:12b 唯一的誤報是 `look-ok-form`：它把報名表裡的示範值（王小明、ming@example.com）當成「殘留範本」。這題有解讀空間，但題目照原樣保留。
- qwen3-vl:8b 漏掉文字重疊、簡體字與缺單位，而且慢了十倍以上。

**選定 gemma4:e4b**：它的抓出率與 12b 相同、沒有誤報、最快，也只佔共用機器一半的顯示記憶體。gemma4:12b 留在機器上當備用。

## 2. 節點部署（L2 視覺節點）

- 位置：`/srv/locutus-vision`，systemd `borg-locutus-vision.service`（開機啟動，`Restart=on-failure`）。
- 後端：Ollama `gemma4:e4b`（`reasoning_effort = "none"`）。
  - `model_sha256` 是 Ollama 的 manifest digest `dc35e8d9…0c9c`。
  - 設定 `vision = true`。
- 節點：
  - 地址 `0x5f3d9278f9d3cc62b7f418707b9304ef144d712d`
  - 節點 ID `16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz`
  - 監聽 `0.0.0.0:4711`，端點 `/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz`
- **存取控制：送出者白名單（`allow`，這次新增）。**
  - 這台是共用機器、沒有防火牆，也沒有鏈可查主人，所以私有模式不能用。
  - 送出者地址由 Noise 驗證過的節點 ID 導出，白名單是密碼學上的身分，不是 IP。
  - 不在名單上的送出者在任何計算之前就被拒，也不記入計量。
- 白名單目前只有 .147 的評估 drone `0x14bc24b10b65735859818e05e2630ec76faf2285`。
  - 金鑰在 `/home/borgeval/eval/drone.key`，`borg-eval` 以環境變數 `BORG_EVAL_KEY` 讀入。
- **尚未上鏈登記**：沒有 `chain_url`，L1 也一樣。droned 自動發現要等開發鏈對外。

## 3. 端對端（drone → L1 思考、L2 看圖）

指令（.147，以 borgeval 執行）：

    BORG_EVAL_KEY=$(cat drone.key) ./v13/borg-eval --tasks look-tasks --repeat 3 \
      --p2p qwen38-l1=<L1> --vision gemma4-e4b-l2=<L2>

結果：**31/36（86%）**，平均 4.2 步，格式錯誤 0，繁中純度 100%。

| 失敗 | 次數 | 原因 |
|---|---|---|
| `look-no-units` | 3/3 | 視覺模型漏看（同 §1） |
| `look-cropped` | 2/3 | drone 自己寫的 `check` 措辭讓 e4b 回「無法判斷」。drone 換措辭重問，第三次得到「有問題」也寫進 verdict.txt，但 6 步預算用完。 |

另外兩點觀察：

- **冪等重送**：節點計量是 15 個請求、24 次重送。重複執行時 drone 送出的 look 請求與前一次完全相同，所以節點回傳第一次的回覆，也不另計費，這符合 LOCUTUS §3.2。因此 `--repeat` 對 look 不是獨立樣本；要獨立樣本需要換 drone 金鑰，或等 24 小時。
- **白名單拒絕**：不帶 `BORG_EVAL_KEY`（隨機金鑰）時節點拒絕，計量不變。Kernel 回報「目前沒有可用的視覺 Locutus…這些畫面記為『未檢查』，不能當作通過」，drone 沒有把它當成通過。

## 4. 後續

- 缺單位：在 `LOOK_INSTRUCTIONS` 加一條「圖表逐一核對座標軸標題與單位」，用同一組 12 題比較改提示前後。不能只為這題調整，所以要另做新的缺單位截圖當保留題。
- 無法判斷：drone 自己寫的 `check` 會影響視覺模型。Kernel 可以在 `check` 前固定加上任務的原始需求，或者在收到「無法判斷」時改送 gemma4:12b 再問一次。
- look 題的 `max_steps = 6` 偏緊（重問會用掉預算），可以考慮放寬到 8。

# `look` 的視覺模型選型與第二個 Locutus 節點（.146）

> **結論（§4 第二輪）：節點改為 gemma4:12b，Kernel 改用「先描述再判斷」的提示。18 張（含 6 張保留題）抓到 10/10、誤報 0/8；端對端 54/54。** §1–§3 是第一輪的紀錄。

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

**第一輪選定 gemma4:e4b**（§4 改為 12b）：它的抓出率與 12b 相同、沒有誤報、最快，也只佔共用機器一半的顯示記憶體。gemma4:12b 留在機器上當備用。

## 2. 節點部署（L2 視覺節點）

- 位置：`/srv/locutus-vision`，systemd `borg-locutus-vision.service`（開機啟動，`Restart=on-failure`）。
- 後端：Ollama `gemma4:12b`（`reasoning_effort = "none"`；第一輪是 e4b，設定備份在 `locutus.toml.e4b`）。
  - `model_sha256` 是 Ollama 的 manifest digest `6114515d…6ed0b`。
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

## 4. 第二輪：缺單位、無法判斷、步數（同日）

### 4.1 保留題

`scripts/look/make_holdout.py` 產生 `eval/tasks-look-holdout`，共 6 張新圖表，題材、樣式與單位位置都和 `look-no-units` 不同：

- 缺單位 3 張：折線圖（氣溫）、橫條圖（雨量）、散佈圖（面積與總價）。
- 單位寫在別處 3 張：圖表標題「（度）」、刻度「%」、軸標題「（°C）」。

一開始缺單位的橫條圖用的是「普及率」0–100，但「率」本身就暗示百分比，有解讀空間，所以改成雨量。

### 4.2 提示比較（18 張，`compare.py` 直接問模型；原始回覆 `docs/eval/2026-11-02-look-prompts.json`）

| 提示 | gemma4:e4b 抓到／誤報 | gemma4:12b 抓到／誤報 |
|---|---|---|
| 第一輪（只在括號提到缺單位） | 6/10、0/8 | 6/10、1/8 |
| 加一條「圖表的數值看不出單位」準則 | 4/10、1/8 | 8/10、1/8 |
| **先描述再判斷**＋第一輪準則 | 3/10、0/8 | **10/10、0/8** |
| **先描述再判斷**＋單位準則（採用） | 6–7/10、0/8 | **10/10、0/8**（三次相同，2.2–2.4 s） |

- 只加準則沒有用：兩個模型在保留題上都只抓到 0–1/3，而且 e4b 原有的題目也退步（漏掉文字重疊、簡體字，誤報正常圖表）。
- **先描述再判斷**有效：要求模型先照抄所有文字，再寫出每個軸的標題、刻度和單位位置，最後才下結論。
  - 12b 因此抓到全部問題，也不誤報。它在 `look-ok-form` 的誤報也消失了，因為照抄後判斷出那些是正常內容。
  - e4b 仍然漏掉文字重疊與簡體字。小模型撐不住較長的指示。
- Kernel 的 `LOOK_INSTRUCTIONS` 改為「觀察／問題／結論」三段，結論在最後一行；新增 `look_verdict()`，取最後一個「結論：」。
  - `compare.py` 現在直接從 `crates/borg-kernel/src/lib.rs` 讀提示，不再另存一份。
- 代價：回覆從 0.9 s 變成約 2.3 s，輸出也變長。look 的觀察會進 drone 的歷史，約多 300–500 token。

### 4.3 無法判斷時的第二意見

- 第一個視覺 Locutus 回答「無法判斷」時，Kernel 改問另一個視覺 Locutus。
  - 請求加上 `second-opinion` 段，請它獨立判斷；兩個回答都回報給 drone。
  - 先以 `Pool::look_available` 確認有第二個視覺 Locutus，避免在日誌留下沒送出的請求。
  - 測試：`look_asks_a_second_vision_locutus_when_the_first_cannot_tell`。
- 目前只有一個視覺節點，所以實際上不會觸發。要用到它，需要在別台機器再架一個視覺節點；同一張 16 GB 卡也可以並放 e4b，但 e4b 比較弱，用處有限。

### 4.4 步數

look 題的 `max_steps` 從 6 改為 8；保留題也是 8。

### 4.5 端對端（L1 Qwen3.8 思考、L2 gemma4:12b 看圖，18 題 × 3 次）

結果：**54/54**，平均 4.2 步，格式錯誤 0，繁中純度 100%。

- 節點計量多了 18 個請求、34 次重送：第一次執行的每一題都是新的 look 請求，第 2、3 次執行由冪等重送回傳。
- 因此第一次的 18/18 是獨立結果，第 2、3 次主要反映 drone 這一側的穩定度。
- 第一輪 `look-cropped` 的「無法判斷」這次沒有再出現。

## 5. 後續

- 沒有第二個視覺節點，第二意見還用不到。
- 冪等重送讓 `--repeat` 對 look 不獨立。需要獨立樣本時，評估要能每次執行換 drone 金鑰，而白名單得放進多把金鑰。
- 截圖都是乾淨的合成圖。實際成果（瀏覽器截圖、手機畫面、PDF 轉圖）要另做一組。

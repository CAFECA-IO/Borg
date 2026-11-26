# 驗收條件附驗證方法（2026-11-23）

> 狀態：**主人決定採用**（2026-11-23）；**預設開啟**（2026-11-25，依評估）。見文末「主人的決定」。起因：主人問「開發一個 Flappy Bird 網頁」時，流程中是否有建立驗收方法。相關：PLAN §6（理解目的、驗證品質）、§6.1、§3.3（`look`）；`docs/decisions/2026-11-17-stage-variant.md`。

## 現況

驗收分成兩段，而且「怎麼驗」決定得太晚。

| 時間點 | 做什麼 | 程式 |
|---|---|---|
| 理解目的（行動前） | 模型列出 3–7 項「可以檢查的驗收條件」，放進每一步的上下文，註明「宣告完成前逐項檢查」。**只有條件，沒有驗證方法** | `borg-mind::stages::instructions(UNDERSTAND)`、`Understanding.acceptance: Vec<String>` |
| 宣告完成（`done`） | ① 最後一次寫檔後沒讀出結果 → 退回一次；② 第一次 done 且有產出 → 要求模型把要求拆成清單、用不同方法驗證（另寫驗證程式），**驗證方法在這裡才建立**；③ 主張分級：實測要附證據；④ 另一個 Locutus 獨立審查；⑤ 有 playbook 時每個子目標要附證據關閉 | `borg-kernel` 的 `verify_before_done`、`checklist_before_done`、`claim_problems`、`review_done` |

問題：

- 行動中沒有明確的通過標準可以對照，模型邊寫邊猜「做到了沒」。
- 驗證方法是模型在最後自己決定的，常常只做語法檢查，或只測容易測的部分。
- 互動與畫面類的條件（按鍵會飛、撞到會結束、文字不重疊）很少被驗到。PLAN §6 的「驗證品質」本來就列了「`look` 看成果截圖」，但要不要做由模型決定，沙箱裡也沒有開網頁截圖的工具。
- 驗證全靠模型與審查模型的判斷，不是 Kernel 確定地執行（與 ARCHITECTURE §3「Kernel 是確定的、模型是建議者」的精神不一致）。

## 提案

### 1. 理解目的：每項驗收條件附驗證方法

理解目的的輸出改為：

```json
{"goal":"一句話的目標","beneficiary":"受益者",
 "acceptance":[
   {"item":"按空白鍵時鳥往上飛","verify":"command","check":"node test/flap.test.js"},
   {"item":"開始畫面與分數文字不重疊","verify":"look","shot":"shots/start.png","check":"分數與標題是否重疊、是否被裁切"},
   {"item":"操作手感自然","verify":"review","why":"主觀感受，無法以指令驗證"}]}
```

| `verify` | 意思 | 由誰判定 |
|---|---|---|
| `command` | 一行檢查指令，在任務工作目錄執行，結束碼 0 = 通過（同訓練資料單元的 `## 檢查`） | Kernel 經行動管線在沙箱執行，確定性 |
| `look` | 先產生截圖檔 `shot`，再以 `look` 依 `check` 判讀 | 視覺 Locutus（預設 2 個，任一說有問題就算有問題） |
| `review` | 無法機器驗證，寫出理由 | 獨立審查時逐項列給審查者 |

規則：

- 至少一項是 `command` 或 `look`；全部 `review` 時要寫理由（簡單問答例外）。
- `command` 不能是空的、恆真（`true`、`exit 0`、`echo`）或不碰任何產出。
- 檢查在動手之前寫好，模型照著它做，比完成後才補的驗證不容易遷就結果。

### 2. 驗收清單由 Kernel 保管

- 清單寫進事件日誌（新的事件 `Acceptance`），存在任務狀態；工作目錄裡沒有可改的副本。
- 模型可以用新動作 `revise_acceptance` 修改，但要寫理由、記進日誌；主人交辦的任務在交付摘要列出修改過的項目。不能刪到只剩 `review`。
- 上下文的「目標與計畫」顯示每項的狀態：未驗、通過、失敗（附最後一次失敗的輸出摘要）。

### 3. 宣告完成：Kernel 先跑驗收

1. Kernel 依序執行所有 `command` 檢查（每個檢查有自己的冪等標籤，同 `run_unit_check`）。有失敗 → 退回 done，附失敗項目與輸出，用掉一步。
2. `look` 項目：最後一次寫檔之後，必須有對應 `shot` 的 `look` 結果且沒有問題；沒有 → 退回並指出缺哪一張。
3. `review` 項目：逐項交給既有的獨立審查。
4. 全部 `command`／`look` 通過時，略過「逐項核對」那次退回（`checklist_before_done`），省一步；主張分級與獨立審查照舊。
5. 沒有任何 `command`／`look`（例如舊的驗收格式）時，退回現行流程。

### 4. 截圖工具

`look` 需要沙箱裡有能開網頁截圖的工具。提議工具 `shot <html 或網址> <輸出.png> [寬x高] [等待毫秒]`，以 headless Chromium 實作，只能讀工作目錄與 `127.0.0.1`；頁面的主控台錯誤另寫到 `<輸出>.console.txt`。8 GB 以下的設備或沒有瀏覽器時，`look` 項目降級為 `review`，交付摘要註明「畫面未檢查」。

### 5. 範圍

- 走理解目的的任務都適用（子任務、陪審任務照舊不走）。
- `droned.toml` 新增 `acceptance_checks = true|false`，預設由驗收評估結果決定。

## Flappy Bird 範例

| 驗收條件 | 方法 |
|---|---|
| 打開 `index.html` 沒有 JS 錯誤 | `command`：`shot index.html shots/start.png && test ! -s shots/start.png.console.txt` |
| 按空白鍵時鳥的速度變為向上 | `command`：`node test/flap.test.js`（測試載入遊戲邏輯模組，模擬一次按鍵） |
| 碰到管子或地面時遊戲結束 | `command`：`node test/collide.test.js` |
| 通過一根管子分數加 1 | `command`：`node test/score.test.js` |
| 開始、遊戲中、結束三個畫面文字清楚不重疊 | `look`：三張截圖，判讀重疊與裁切 |
| 操作手感 | `review`：主觀感受 |

連帶的效果：為了讓檢查能寫，模型會把遊戲邏輯與畫面分開（邏輯可以被 node 載入測試），程式結構也會比較好。

## 成本與風險

- 理解目的的回覆變長（每項多一行），輸出約多 100–300 token；寫檢查與測試會多用幾步。
- 小模型可能寫出無效或過寬的檢查：用第 1 節的規則擋明顯的情況，獨立審查時也把檢查本身列給審查者看（「這個檢查真的驗到這一項嗎」）。
- `shot` 工具要在沙箱裡跑 Chromium：記憶體約 300–500 MB，啟動數秒；沒有時降級（第 4 節）。
- 步數上限小的任務（例如 8 步）可能因為多寫測試而用盡：評估時一併觀察。

## 如何驗收這個提案

在 .147 以 `borg-eval` 跑 core（16 步）與長任務題組，`acceptance_checks` 開與關各 3 次：

- **錯誤完成**（宣告 done 但實際不符）的次數：開啟後應減少。
- **pass@3**：不低於關閉時。
- **成本**：輸入、輸出 token 與步數；增加不超過 15%（提議值）。
- 另加 3 題有畫面的任務（網頁小遊戲、表格頁面、圖表），比較畫面問題被抓到的比例。

## 要改的地方

- 設計：PLAN §6 表格的「理解目的」輸出與「驗證品質」、§6.1；版本 0.59，CHANGELOG 一條。
- 程式：`borg-mind::stages`（驗收項目的結構、說明文字、解析與規則）、`borg-kernel`（任務狀態、`Acceptance` 事件、`revise_acceptance` 動作、done 前的檢查、上下文的狀態行）、`borg-events`（新事件與 `docs/spec/event-log.md`）、種子工具 `shot`、`droned.toml` 設定。

## 主人的決定（2026-11-23）

1. **採用**這個方向。
2. 模型**可以修改**驗收清單，但要提供修改的正當理由：`revise_acceptance` 必須寫理由，Kernel 記進日誌，主人交辦的任務在交付摘要列出；不能刪到只剩 `review`。
3. 沙箱**提供**截圖工具 `shot`（headless Chromium；沒有瀏覽器的設備降級為 `review`）。
4. 預設**先關閉**（`acceptance_checks = false`），依「如何驗收這個提案」的評估結果再決定是否預設開啟。

## 主人的決定（2026-11-25）

依評估（`docs/eval/2026-11-24-acceptance-checks.md`）：

1. 驗收檢查**預設開啟**（Kernel、`droned.toml`、`borg-eval` 都改為開啟；`borg-eval --no-acceptance-checks` 關閉以比較）。
2. 同意在 .147 下載 Chrome 官方的 headless 版本（Chrome for Testing 的 `chrome-headless-shell`）放在 `/home/borgeval/eval/chrome`，補跑畫面題組，量截圖判讀的效果。

## 實作（2026-11-23）

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 理解目的的說明改為每項附驗證方法（`acceptance_checks` 開啟時）；規則：至少一項 `command` 或 `look`、檢查不能恆真、`look` 要有工作目錄內的截圖檔、`review` 要寫理由 | ✅ | `borg-mind::acceptance` 單元測試 |
| 不合規則時請模型重寫一次，仍不合的項目改為 `review`；沒有可執行的檢查時照原本流程 | ✅ | `acceptance_checks_are_written_first_and_run_by_the_kernel` |
| 清單由 Kernel 保管：`Stage` 事件 `acceptance`（沒有另開事件種類，重播與續跑沿用），放在上下文的獨立段落，附每項最近的結果；「目標與計畫」不再重複列出 | ✅ | 同上 |
| `revise_acceptance`：理由至少 8 個字、不能改到沒有可執行的檢查；主人交辦的任務在交付摘要列出修改 | ✅ | 同上 |
| 宣告完成：Kernel 經行動管線執行每個 `command`（每次宣告完成用自己的冪等標籤）、確認 `look` 截圖在最後一次產生檔案之後看過且結論通過；不過就退回並附輸出；全部通過時略過逐項核對 | ✅ | 同上；`look` 的判定（`looked_since_output`）待評估時實測 |
| 獨立審查看得到驗收清單，判斷 `review` 項目與檢查本身有沒有驗到條件 | ✅ | |
| 截圖工具 `tool shot`：內建在 `tool` 指令（不是基因組工具：放進種子會改變種子樹的雜湊，測試網要重新 `addSeed`）；只開工作目錄內的檔案或本機網址；主控台錯誤寫到 `<截圖>.console.txt`；找不到瀏覽器時以 3 結束，droned 啟動時偵測，沒有就把 `look` 降級 | ✅ | `borg-tools::shot` 單元測試（有瀏覽器時實際截圖並抓到主控台錯誤） |
| `droned.toml` 的 `acceptance_checks`（預設關閉）、`borg-eval --acceptance-checks` | ✅ | |
| 評估：.147 上 core 與長任務、開與關各 3 次，另加 3 題有畫面的任務 | ✅ | `docs/eval/2026-11-24-acceptance-checks.md`：長任務 14/21 → 21/21（扣掉後端錯誤 14/17）、core 90/93 不變且步數 8.5 → 6.8、畫面 9/9 → 7/9（沒有瀏覽器，畫面項目降級）。主人決定預設開啟（2026-11-25） |

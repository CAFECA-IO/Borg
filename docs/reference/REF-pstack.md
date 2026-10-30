# pstack 參考分析：可用來改良 Borg 的做法

> 2026-10-26。來源：github.com/cursor/plugins 的 pstack（README、poteto-mode、arena、swarm、interrogate、reflect、show-me-your-work、create-verification-skill、principle-encode-lessons-in-structure、principle-guard-the-context-window、principle-prove-it-works）。互動圖譜見「pstack 架構圖譜」artifact。已排除 v0.43、v0.44 採納過的部分。

## pstack 架構重點

### 入口與設定

- **poteto-mode**：主入口，只能由人觸發。把請求比對到一個 playbook，把它的步驟原文複製成待辦清單的開頭（跳過的步驟要寫理由），依觸發條件轉給其他技能，最後依回覆規則寫給使用者與下一位維護者。每個回覆都要點名影響決策的原則，而且只能引用本次讀過的原則。（skills/poteto-mode/SKILL.md）
- **poteto-help**：不知道該用哪個技能時的導覽。（README）
- **setup-pstack 與模型分工**：選擇推理預算與每個角色的模型，寫進規則檔；預設：最難的程式修改、文字與判斷用最強的模型，例行的機械修改用快速模型；驗證沿用工人的模型。沒有設定檔時技能回退到預設。（README；poteto-mode）
- **自主權分級**：可逆的工作與外部動作直接做；不可逆的一律停下來問：強推共用分支、部署、刪資料、對客戶發訊息。「要去睡了」「跑到完成」這類話授予整個工作階段的完全自主權。（poteto-mode §Autonomy）
- **觸發與路由**：非小改動與架構問題 → how；跨函式 → architect；可平行的 → swarm；設計比稿 → arena；有爭議的設計 → interrogate；文字 → unslop；長時間或無人看守 → show-me-your-work；沒有對應的 → figure-it-out。（poteto-mode §Triggers）
- **先實驗、再發問**：要問人「選哪個做法」之前先分類：如果跑一下就能回答，就先做原型；只有產品或偏好的決定才問人。（poteto-mode；never-block-on-the-human）

### Playbooks

- **Playbook 待辦**：23 個 playbook：investigation、bug fix、perf、hillclimb、runtime／trace forensics、feature、refactoring、prototype、visual parity、authoring a skill、eval、babysit、shipping、autonomous run、orchestrate、autopilot、session pickup、pause safely、multi-phase plan、worktree cleanup、opening a PR。每個都以開 PR 與照規則寫回覆結束。（poteto-mode §Playbooks）
- **Pause safely／Session pickup**：中斷時把狀態收好，下次能從同一個地方接手。（playbooks）
- **Autonomous run／Orchestrate**：無人看守的長時間工作與跨多天的計畫，配合 show-me-your-work 留下決策紀錄。（playbooks）
- **figure-it-out**：沒有對應 playbook 時的通用流程。（skills）

### 原則

- **核心原則**：Laziness Protocol、Foundational Thinking、Redesign from First Principles、Attack the Premise、Subtract Before You Add、Minimize Reader Load、Outcome-Oriented Execution、Experience First、Exhaust the Design Space、Build the Lever。（poteto-mode §Principles）
- **架構原則**：Model the Domain、Boundary Discipline、Type System Discipline、Make Operations Idempotent、Migrate Callers Then Delete Legacy APIs、Separate Before Serializing Shared State。（poteto-mode）
- **驗證原則**：Prove It Works（對真東西驗證，不信代理指標、自我回報或「能編譯」；驗證失敗先懷疑觀察方法；能寫成腳本就寫成腳本）、Fix Root Causes、Sequence Verifiable Units、Test Behavior Not Implementation、Explain the Number。（principle-prove-it-works）
- **委派原則**：Guard the Context Window：上下文用掉就回不來，大輸出交給子代理、只讀相關檔案、分階段限制範圍與回合；Never Block on the Human。（principle-guard-the-context-window）
- **Encode Lessons in Structure**：反覆出現的指示或修正，改用機制強制（lint、旗標、執行期檢查、腳本），然後刪掉文字指示；不能自動化的才加強文字並附失敗範例。回饋迴路：每次人工修正或測試失敗都捕捉、分類（一次性、模式、系統性）、路由到筆記、技能／lint、原則，當下修好或開具體的後續工作。（principle-encode-lessons-in-structure）
- **原則引用**：每個回覆點名影響決策的原則與它改變了哪個選擇；只能引用本次讀過全文的原則。（poteto-mode）

### 平行與審查

- **arena 比稿**：同一任務交給 3 個不同模型平行產出；只有挑選者看得到 3–6 條評分規則；另一家族的唯讀裁判逐條評分並推薦底稿；父代理逐條評分後選底稿，再手工移植落選者最好的一兩個點子；結果發散代表題目太鬆，重新定題；保留選擇理由、移植來源與落選原因。（skills/arena/SKILL.md）
- **swarm 分工**：先定「完成」的條件；把工作切片、或讓 N 個工人競速同一題（事先宣告選擇規則：最先通過、全部排名、或取最好）；每個工人有自己的輸出位置與自足的任務說明；回報 PASS／ISSUES／BLOCKED 並附證據；有人掉隊就以 N−1 繼續並記下缺口；只彙整表格與一行證據，不貼原始輸出。（skills/swarm/SKILL.md）
- **interrogate 多模型審查**：同一個變更交給多個模型唯讀審查；先寫一段「意圖」，審查者檢查程式是否達成意圖；兩個以上模型獨立提出的發現優先；分成「要處理、可考慮、記錄、駁回」四類，各附提出的模型與理由，並畫出一致與分歧的地圖。（skills/interrogate/SKILL.md）
- **每輪用新的代理**：每一輪工作都開新的子代理並給整理過的範圍；只有在有昂貴的現場狀態（檢出的程式、未提交的修改、執行中的伺服器）時才續用舊的；不同模型之間的一致算作訊號。（poteto-mode §Subagents）

### 驗證與反思

- **show-me-your-work**：長時間、無人看守或多階段的工作留下 TSV 決策紀錄：時間、階段、決策、理由、證據（指向 commit、檔案:行號、產物路徑）、結果；只能附加；交回前先對照逐字稿自我稽核，再由另一家族的模型審閱並列出「注意」。（skills/show-me-your-work/SKILL.md）
- **主張分級**：每個主張都標記為實測、推論或猜測；不編造連結。（poteto-mode §Writing）
- **驗證技能**：為每個應用產生 verify-<app> 技能：啟動、Doctor（唯讀健康檢查）、驅動（用真實的使用者路徑）、證據、清理（不刪證據）；features/ 目錄每個功能一個檔案，寫明如何到達、如何操作、可觀察的完成狀態；產生後實際跑一次證明可用，之後持續維護。（skills/create-verification-skill）
- **reflect 反思**：讀自己的逐字稿；判斷、工具、發散三位唯讀審查者平行檢討；彙整成採納、駁回、待辦三張清單並抽查引用；能用 lint、腳本、旗標強制的採納項目改列待辦（交給工具實作）；經使用者同意後修改技能檔，大的改動交給 create-skill；有驗證器就跑一次。（skills/reflect/SKILL.md）
- **correct**：把一次人工修正變成持久的修改。（README）
- **形式驗證與狀態圖**：create／maintain-formal-verification-skill、statechart、tdd、benchmark-checklist。（README）

### 其他技能與發布

- **理解程式**：how、why、teach、blast-radius（改動的影響範圍）、architect、in-your-own-words、sharpen、recall、ketchup。（README）
- **寫作**：unslop（去除 AI 腔）、technical-writing、no-comments（只留非顯而易見的「為什麼」）；回覆用短句、不用破折號。（README；poteto-mode）
- **子代理**：poteto-agent：playbook 步驟中派出的工人，先讀 poteto-mode 再工作，但不能自己跑 playbook；comment-sicko：唯讀的註解審查者。（README）
- **套件與發布**：以 plugin marketplace 安裝，指令有命名空間（/pstack:poteto-mode）；harness/pstack/ 是產生的副本，CI 檢查是否過期；benny 自動化包（Slack 回報分類與修復）預設不啟用。（README）
- **沒有規劃技能**：作者主張「最好的規格就是程式碼」，所以不提供規劃技能，用原型代替。（README）

## 可借鏡的做法（依優先排序）

### [高] 睡眠反思改為三視角審查與結構化落實（主 §9（睡眠週期）、§9.7、§6.2）

- **現況**：睡眠週期把記憶抽象成知識、修補工具，但「學到的教訓」多半變成更多文字；沒有規定哪些教訓該變成機制、誰來檢討、怎麼避免改壞。
- **建議**：睡眠時以子任務（v0.44 `delegate`）平行跑三個唯讀檢討：判斷（決策是否合理）、工具（流程與工具是否順手）、發散（有沒有別的做法）；彙整成採納、駁回、待辦三張清單並抽查引用的事件。採納項目依「教訓結構化」路由：能用機器判定、工具的自我測試、規則或執行期檢查強制的，一律做成機制並刪掉對應的文字提示；只有需要判斷的才寫進 knowledge 並附失敗範例。修改基因組前必須通過評鑑閘門（取代 pstack 的人工同意）；反覆出現的修正（同類錯誤 3 次）自動升級為工具或條文修改建議。
- **關聯**：讓個體改進是可驗證的機制，而不是越積越長的提示

### [高] 以 playbook 驅動小模型（主 §6、§6.1、§4（mind/））

- **現況**：drone-lm 每一步自己決定下一步，長任務容易漏步驟；認知循環的 8 階段是抽象的，沒有依任務類型的具體步驟。
- **建議**：在基因組新增 `mind/playbooks/`：調查、修錯、新功能、委託交付、知識整理、訓練資料提交、值勤事件、暫停與接手等常見任務各一份。任務開始時以規則（不是模型）比對 playbook，把步驟原文複製成工作記憶的待辦清單，跳過的步驟要寫理由；每份 playbook 以「驗證 + 依規則回報」結束。沒有對應的走通用流程。playbook 可以經睡眠反思改良（p1）並隨同化遺傳，不同個體可以有不同版本，由成果決定誰留下。
- **關聯**：把長任務的規劃從模型移到結構

### [高] 主張分級與決策紀錄（主 §6.1、§7.6（委託交付）、§9.6.2、§10.4）

- **現況**：交付給委託方或主人的內容沒有區分哪些是實測、哪些是推論；長時間任務只有事件日誌，人要看懂得重播。
- **建議**：交付、回報與 knowledge 頁裡的每個主張標記為實測、推論或猜測，實測的要附證據指標（事件編號、檔案:行號、Vinculum commit）；訓練資料單元只接受實測。長時間、無人看守或多階段的任務，從事件日誌推導一份決策紀錄（階段、決策、理由、證據指標、結果，只能附加），交回前先對照日誌自我稽核，再由不同模型（`ask_remote`）審閱並列出「注意」事項；委託交付時附上這份紀錄的雜湊。
- **關聯**：讓委託方與審核者不必重播就能信任結果

### [高] 不可逆動作分級與先實驗後發問（主 §10.3、§10.7、§9.5、§7.6）

- **現況**：Borg 沒有人逐次核准，但所有動作在檢驗上一視同仁；遇到不確定時，drone 不知道該停下來問交辦者，還是自己試。
- **建議**：動作依可逆性分級寫進規則引擎：可逆（工作目錄內的修改、可回復的設定）照常；不可逆（刪除無快照的資料、對外部人員發訊息、委託交付、nanite 大額轉出、`ext.write`、公開提交到 Vinculum）一律送裁決者，且必須先有模擬或乾跑的證據（§9.5），工作目錄有快照可回復。遇到「選哪個做法」的問題先分類：能用實驗回答的就先做小原型或模擬，只有產品取捨或主人偏好才問交辦者；問題連同已做的實驗結果一起送出。
- **關聯**：補上「無人核准」下對不可逆動作的額外關卡

### [中] 比稿：多候選、隱藏評分規則、移植（主 §9（工具建立）、§7.6（高價值委託）、§9.6.8）

- **現況**：建立工具或交付高價值委託時，只有一條思路，品質取決於一次生成。
- **建議**：新增 `arena` 工作流程：同一任務由 2–3 個候選平行產出（drone-lm 不同提示，或加上 `ask_remote`），每個候選有自己的工作目錄；評分規則 3–6 條只給挑選者看；另一個模型擔任唯讀裁判逐條評分；挑選者選底稿後手工移植落選者最好的一兩點；結果嚴重發散就重新定題。紀錄底稿理由、移植來源與落選原因。只在依 EV 值得時使用（花費計入任務預算）。

### [中] 審查發現的一致性地圖（主 §9.6.4（審核者）、§9.7.6（勘誤）；鏈 §4.2）

- **現況**：3 人多數決只產生「通過／垃圾／投毒」，沒有保留「誰獨立發現了什麼」；審核者的理由很難被利用。
- **建議**：審核 attest 除了結論，還要列出具體發現；結算時把發現分成「要處理、可考慮、記錄、駁回」，兩位以上審核者獨立提出的發現列為高信號，公開一致與分歧的地圖；審核前先寫一段「意圖」（這個單元或程式碼想證明什麼），審查是否達成意圖，而不是審查意圖本身。高信號的發現自動轉成勘誤或錯誤登錄簿條目。

### [中] 子任務回報狀態與事先宣告的選擇規則（主 §6.1（delegate、workflow））

- **現況**：v0.44 的子任務摘要有固定格式，但沒有規定狀態值、掉隊處理與競速時怎麼選。
- **建議**：子任務摘要的必填欄位 `status`：PASS、ISSUES、BLOCKED，附證據指標；多個子任務競速同一題時，在派出前就宣告選擇規則（最先通過、全部排名或取最好），不能事後改；有子任務掉隊時以 N−1 繼續並記下缺口；每一輪工作都開新的子任務並給整理過的範圍，只有在有昂貴的現場狀態時才續用。

### [中] 每個外部系統與產出都有驗證工具（主 §9.2、§10.7（外部系統）、§4.1）

- **現況**：驗證回饋迴路有通用骨架，但外部系統、drone 做的網頁或服務，沒有固定的「怎麼證明它真的能用」。
- **建議**：登記外部系統或交付應用時，自動產生 `tool/verify-<名稱>/`：啟動、健康檢查（唯讀）、以真實使用者路徑操作、擷取證據（動作與結果狀態，包含寫出的檔案與送出的訊息）、清理（不刪證據）；`features/` 每個功能一個檔案，寫明到達方式與可觀察的完成狀態。產生後立刻跑一次證明可用；驗證不能使用內部設定值或測試專用的端點；驗證失敗時先懷疑觀察方法。

### [中] 決策引用個體準則，讓演化有訊號（主 §6.2（個體準則）、§4.4（同化）、§9（成長報告））

- **現況**：個體準則會在同化時遺傳與變異，但不知道哪一條準則真的影響了決策、帶來了什麼結果。
- **建議**：重要決策（策略選擇、接或不接委託、取捨）在事件日誌記下引用的準則條目與它改變了哪個選擇；只能引用本次讀過的條目。成長報告統計每條準則被引用的次數與對應的任務結果（成功率、nanite 損益、違反指令停止）；同化時的變異優先調整「常被引用但結果差」的條目，並公開這份統計供配對參考。
- **關聯**：把準則與成果連起來，同化不再是盲目變異

### [低] 角色與模型對照表（主 §3.1、§12（body.toml））

- **現況**：什麼工作用 drone-lm、什麼用 `ask_remote`，散在 EV 判斷裡。
- **建議**：`body.toml` 新增角色與模型對照：規劃、實作、驗證、裁決、寫作、審查各自的預設模型與推理強度；驗證沿用實作者的模型（確保可重現），審查與裁決優先用不同的模型；沒有設定時回退到預設，Kernel 記錄每一步實際使用的模型。

### [低] 產生的副本要檢查是否過期（主 §13（驗收）、§4（種子基因組））

- **現況**：種子基因組、Kernel 內建的評估鷹架、指令檢驗測試集，都有「從來源產生的副本」，沒有檢查是否與來源一致。
- **建議**：這些副本都由腳本從來源產生，CI 比對來源與副本，不一致就失敗；Kernel 發布時一併附上來源的 Vinculum commit。

## 不建議照搬

- **不照搬「沒有規劃、規格就是程式碼」**：pstack 用原型取代規劃；Borg 必須在動手前做指令預檢與可行性判斷，所以保留規劃，只把「能用實驗回答的問題先實驗」借過來。
- **不以人工同意作為改基因組的關卡**：pstack 的 reflect 要使用者同意才改技能；Borg 沒有人逐次同意，改由評鑑閘門與事件日誌把關。
- **不寫死特定廠商的模型名稱**：pstack 的預設綁定特定模型；Borg 以角色對照表與 Params 決定，Collective 模型與 drone-lm 會迭代。
- **不採用「一句話授予完全自主」**：pstack 以「要去睡了」授予整段工作的完全自主；Borg 的自主範圍只由指令決定，不能被訊息放寬。

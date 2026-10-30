# Claude Code Harness 參考分析：可用來改良 Borg 的做法

> 2026-10-26。來源：code.claude.com 官方文件（How Claude Code works、Extend Claude Code、Agent loop、Hooks、Permissions、Permission modes、Sandboxing、Memory、Skills、Sub-agents、Workflows、Checkpointing）。互動圖譜見 Claude Code Harness 架構圖譜 artifact。已排除 v0.43 從 DeepSeek Harness 採納過的部分。

## Claude Code 架構重點

### 代理迴圈與工具

- **代理迴圈**：收集上下文 → 採取行動 → 驗證結果，三個階段交錯重複，直到模型產生沒有工具呼叫的回覆。使用者可以隨時打斷或排隊插話，Claude 在當前工具呼叫結束後讀到。一個 turn 是一次「模型回覆 + 工具執行」的來回。（How Claude Code works；Agent loop）
- **模型與 effort**：Sonnet、Opus 等模型可在工作階段中切換；effort（low 到 max）控制每次回覆的推理深度。子代理可以各自指定較便宜的模型。（Agent loop §Effort）
- **內建工具**：五類：檔案操作（Read、Edit、Write）、搜尋（Glob、Grep）、執行（Bash）、網路（WebSearch、WebFetch）、程式碼智慧（LSP）；另有編排工具（Agent、Skill、AskUserQuestion、TaskCreate）。（How Claude Code works §Tools）
- **ToolSearch 延遲載入**：MCP 與部分內建工具只把名稱放進上下文，完整 schema 在需要時才以 ToolSearch 載入，閒置的工具幾乎不占上下文。（Agent loop §What consumes context）
- **平行與循序執行**：唯讀工具（Read、Glob、Grep、標記 readOnlyHint 的 MCP 工具）可以同時執行；會改變狀態的（Edit、Write、Bash）依序執行，避免衝突。（Agent loop §Parallel tool execution）
- **迴圈預算與結果類型**：maxTurns、maxBudgetUsd 限制迴圈；結果以 subtype 回報：success、error_max_turns、error_max_budget_usd、error_during_execution。預算在回覆後才比對，所以要留餘裕；子代理的花費也算在內。（Agent loop §Turns and budget）

### 上下文與記憶

- **上下文窗**：系統提示、工具定義、CLAUDE.md、對話與工具輸出都在同一個窗裡累積；不變的前綴自動 prompt cache。/context 顯示每一項占多少。（Context window）
- **CLAUDE.md 與 rules**：使用者寫的常駐指示，每個工作階段都載入；從工作目錄往上讀，子目錄的在進入時才讀；.claude/rules/ 可用 paths 限定只在處理相符檔案時載入。建議 200 行以內。指示是「請求」，不是強制。（Memory）
- **Auto memory**：Claude 自己寫的筆記，分四類：user（偏好）、feedback（修正與確認過的做法）、project（決策與期限）、reference（外部資料在哪）。MEMORY.md 是索引，每次只載入前 200 行或 25KB，主題各自一個檔案；能從程式碼推導的不記。（Memory §Auto memory）
- **自動壓縮**：接近上限時先清掉舊的工具輸出，再摘要對話；CLAUDE.md 的「Compact Instructions」指定要保留什麼；PreCompact hook 可先封存全文；同一個大輸出讓壓縮反覆失敗時，停止並報錯，不無限重試。（How Claude Code works §When context fills up）
- **系統提醒**：Harness 自己加進對話的上下文：CLAUDE.md、輸出風格、讀過的檔案在磁碟上被改了的通知、提交的署名行。（How Claude Code works §Context Claude Code adds）
- **輸出風格**：整個工作階段的角色、語氣與格式；一次只有一個生效，與 CLAUDE.md 並存。（Features overview）

### 擴充層

- **Skills**：一個 SKILL.md（加上參考檔與腳本）。漸進載入：名稱與描述常駐（描述上限 1,536 字元），本文在使用時才載入，腳本只執行不載入；壓縮後重新附上每個技能最近一次的前 5,000 token（共用 25,000 token 預算）。disable-model-invocation 讓有副作用的技能只能由人觸發；context: fork 在子代理執行。（Skills）
- **子代理**：在自己的上下文執行、只回傳摘要；可限定工具、指定模型、權限模式、預載技能、持久記憶、worktree 隔離。fresh 只收到委派訊息，fork 繼承整段對話。預設最多巢狀 3 層、同時 20 個；其他代理的訊息只算任務方向，不能核准權限或修改設定。（Sub-agents）
- **Dynamic workflows**：Claude 寫一段 JavaScript，由執行環境在背景跑許多子代理：agent()、parallel()、pipeline()、phase()。計畫在程式裡、中間結果在變數裡；同一工作階段可重跑，已完成的代理回傳快取結果；Date.now 與 Math.random 會丟例外以保持重播一致；可用獨立代理交叉驗證結果。每次最多 1,000 個代理。（Workflows）
- **Hooks**：在生命週期事件執行指令、HTTP、MCP 工具、單輪 prompt 或子代理：PreToolUse、PostToolUse、PermissionRequest、UserPromptSubmit、Stop、SubagentStop、PreCompact、SessionStart 等三十多種。exit 2 阻擋；JSON 可回傳 allow/deny/ask、改寫輸入、注入 additionalContext。各層的 hooks 合併執行；hook 的 allow 不能越過 deny 規則；可設 onFailure: block 讓逾時也阻擋。（Hooks）
- **MCP**：連接外部服務的協定；工具名稱 mcp__<伺服器>__<工具>；schema 延遲載入；可在子代理內單獨連線。（MCP）
- **Plugins 與 marketplace**：把 skills、hooks、子代理、MCP、workflow 打包成一個可安裝的單位，以 plugin 名稱作命名空間（/plugin:skill）；marketplace 負責發布。（Plugins）
- **程式碼智慧（LSP）**：安裝語言 plugin 後，編輯完自動回報型別錯誤，並能跳到定義與參照，取代大量讀檔。（Tools reference）
- **跨工作階段訊息**：Claude 可以把一個工作階段的發現傳給使用者的另一個工作階段；收到的訊息是資訊，不是使用者的指示。（Cross-session messaging）

### 權限與安全

- **權限模式**：Manual（default）、acceptEdits、plan、auto、dontAsk、bypassPermissions；Shift+Tab 切換。plan 只探索與提案；dontAsk 把會詢問的一律拒絕；bypass 不能以 root 執行。（Permission modes）
- **權限規則**：Tool(specifier) 語法，例如 Bash(npm *)、Read(./.env)、WebFetch(domain:x)。依 deny → ask → allow 的順序，第一個符合的決定結果；具體程度不改變順序，allow 不能在 deny 裡開例外。Bash 規則逐一檢查子指令、重導向與 tee 的目標；deny 規則同時比對請求路徑與符號連結解析後的目標。（Permissions）
- **Auto 模式分類器**：另一個模型在動作執行前審查：擋下超出使用者請求、針對陌生基礎設施、或疑似被惡意內容驅動的動作。看得到使用者訊息、工具呼叫與 CLAUDE.md，看不到工具結果，所以檔案或網頁裡的惡意內容無法直接操控它；另有伺服器端探測掃描工具結果。連續 3 次或總共 20 次阻擋後改回人工詢問。（Permission modes §Auto mode）
- **受保護路徑**：即使在可寫目錄內，寫入 .git、.claude、.husky、shell 啟動檔（.bashrc、.zshrc、.envrc）、套件管理設定（.npmrc）、.mcp.json 等，一律不自動核准。（Permission modes §Protected paths）
- **Bash 沙箱**：macOS 用 Seatbelt，Linux 用 bubblewrap；範圍是 Bash 與其子程序。寫入只限工作目錄與暫存目錄；讀取預設幾乎全開，可用 denyRead／allowRead 收窄（較窄的路徑勝出）；failIfUnavailable 在缺少依賴時拒絕啟動，而不是無沙箱執行；dangerouslyDisableSandbox 的重試仍要經過權限流程。（Sandboxing）
- **網路代理與白名單**：沙箱內的程序沒有直接對外路由，只能經主機上的代理；代理依 allowedDomains／deniedDomains 比對主機名（deny 優先）；只解析到本機位址（loopback、link-local、本機 IP）的主機一律拒絕；不支援代理的工具（ssh、資料庫驅動、UDP）連不出去；可遮蔽憑證環境變數與檔案。（Sandboxing §Network）
- **設定層級**：managed（組織）> CLI > local > project > user；managed 的規則任何層級都不能覆寫；任何層級的 deny 都在 allow 之前評估。部分鍵只有 managed 能設（例如 allowManagedHooksOnly）。（Settings；Permissions）
- **工作區信任**：專案層的 hooks、設定與子代理的 frontmatter hooks，要使用者先信任資料夾才會執行；信任前能做的事有限制。（Permissions §Workspace trust）

### 工作階段

- **工作階段紀錄**：每則訊息、工具使用與結果都寫進 ~/.claude/projects/ 下的純文字 JSONL；續接、分叉、rewind、子代理逐字稿都從它而來。（How Claude Code works §Sessions）
- **續接與分叉**：--continue／--resume 以同一 ID 接續；--fork-session 或 /branch 複製歷史成新 ID，原本的不變。工作階段彼此獨立，跨階段只靠 CLAUDE.md 與 auto memory。（Sessions）
- **Checkpoint 與 rewind**：每次送出提示前快照會被編輯的檔案；/rewind 可還原程式碼、對話或兩者，也可從某處摘要以釋放上下文。限制：只追蹤檔案工具的編輯，Bash 改的檔案、遠端系統、多數子代理的編輯不在內；不能取代版本控制。（Checkpointing）
- **Git worktree**：每個平行工作階段或子代理（isolation: worktree）在自己的 worktree 工作，沒有改動就自動清除；逃出 worktree 的 Bash 指令會被擋。（Worktrees；Sub-agents）
- **背景工作與任務清單**：背景子代理、背景 Bash、/tasks；TaskCreate／TaskUpdate 追蹤進度；完成時以通知回到主對話。（Sub-agents；Tools reference）

### 介面與執行環境

- **介面**：終端機、桌面 App、IDE 擴充、claude.ai/code、Remote Control、Slack、CI/CD；介面不同，代理迴圈相同。（How Claude Code works §Interfaces）
- **執行環境**：Local（自己的機器）、Cloud（Anthropic 管理的 VM 或自架環境）、Remote Control（在本機執行、從瀏覽器操作）。（How Claude Code works §Environments）
- **Agent SDK**：以 Python／TypeScript 嵌入同一個代理迴圈；訊息串流（SystemMessage、AssistantMessage、UserMessage、ResultMessage）、canUseTool 核准回呼、session store 轉接、hooks 回呼。（Agent SDK）
- **非互動模式**：claude -p 一次執行並輸出結果，適合腳本與 CI；沒有提示工具時，被擋的動作不執行但流程繼續。（Headless）

## 可借鏡的做法（依優先排序）

### [高] 指令檢驗改用規則語法與 deny 優先（主 §10.1、§10.3；鏈 §4（DirectiveRegistry））

- **現況**：指令條文的 `applies_to` 只有動作類別，機器判定 `check` 是自由格式；平台與主人兩份指令是「依序逐條」，沒有寫明條文之間的優先規則，也沒有處理 shell 子指令、重導向、符號連結這類繞路。
- **建議**：條文改用 Claude Code 式的規則語法：`動作(範圍)`，例如 `sys.exec(git push *)`、`fs.write(~/Reports/)`、`net.fetch(domain:example.com)`。評估順序固定為「禁止 → 需判定 → 允許」，第一個符合的決定結果，具體程度不改變順序，主人的允許不能在平台的禁止裡開例外。Kernel 解析 shell 指令時逐一檢查子指令、`$()`、重導向與 `tee` 的目標，路徑規則同時比對請求路徑與符號連結解析後的目標。每次違反指令裁定都要檢討能否把該條的 `text` 判定改寫成機器判定。
- **關聯**：讓逐條檢驗可預測、可測試，也補上 v0.43 沙箱之外的指令層繞路

### [高] 獨立的指令判定器（主 §10.3（思維判定）、§6.1）

- **現況**：只有 `text` 的條文由「思維模型」判定，也就是正在做事的同一個 drone-lm、同一段上下文；這段上下文裡有網頁、Hive 訊息、委託內容，惡意內容可以同時影響行動和判定。
- **建議**：仿 auto 模式分類器：思維判定在獨立的上下文執行，只看交辦者的原始請求、目前的動作與相關條文，看不到工具結果與注入的外部內容；判定器的提示詞由平台簽章（與 `directive-check.md` 同一套）。同一任務連續 3 次或累計 20 次被判違反時停止整個任務並回報，避免反覆試探。其他 drone 或 Hive 的訊息只算資料，不能核准例外或修改設定。
- **關聯**：降低提示注入讓 drone 違反指令的風險

### [高] 子任務在獨立上下文執行（主 §6.1、§3.1；§7.6 子委託）

- **現況**：drone-lm（Gemma 4 E4B）的上下文很短，目前靠「短上下文 + recall」；讀大量檔案、搜尋、整理資料的過程全部擠在同一個上下文裡。
- **建議**：新增 `delegate` 動作：Kernel 開一個新的子上下文執行子任務，只把摘要回傳；子任務可以限定工具（例如只讀）、改用 `ask_remote` 的模型、設定步數與 nanite 預算。fresh（只帶任務說明）與 fork（帶目前上下文）兩種；巢狀最多 2 層、同時最多 4 個（依身體資源調整）。子任務的動作同樣經過行動管線與指令檢驗，日誌記在同一條事件日誌（帶子任務編號）。
- **關聯**：對小模型的效益最大：主上下文只增加摘要

### [高] 沙箱網路改走代理、封鎖本機位址（主 §10.6、§4.1（v0.43 d6）；§11（本機 RPC））

- **現況**：v0.43 已決定工具子程序預設不能連網、只開放宣告的網域，但沒有寫怎麼做；更重要的是：子程序如果能連到本機，就能直接呼叫 `127.0.0.1:8545` 的鏈節點 JSON-RPC 或 `droned` 的 socket，繞過行動管線。
- **建議**：子程序放在獨立的網路命名空間，唯一出口是 Kernel 內建的代理；代理依工具宣告的網域比對主機名，只解析到本機位址（loopback、link-local、本機 IP）的一律拒絕，`droned` 的 socket 與鏈節點 RPC 不出現在沙箱內。Landlock 或命名空間不可用時拒絕執行工具（fail closed），不退回無沙箱執行。受保護路徑：`state/`、`mind/directive-check.md`、`body.toml`、工具的 `run` 與 `deps.sh` 本身、shell 啟動檔，即使在可寫目錄內也不能由子程序寫入。代理可遮蔽憑證，不讓子程序拿到真值。
- **關聯**：補上 v0.43 沙箱最大的缺口：子程序經本機 RPC 繞過管線

### [中] 主人與平台的確定性掛鉤（主 §10.1、§10.3、§10.7、§11）

- **現況**：主人想要「每次都一定執行」的檢查（例如對外寄信前檢查收件人、提交 Vinculum 前跑自己的掃描），只能寫成指令條文，由 drone 判定。
- **建議**：仿 Claude Code 的 hooks：主人與平台可以在固定的生命週期點掛簽章過的確定性檢查器（本機腳本或 HTTP）：行動前、行動後、任務結束、提交 Vinculum 前、對外訊息前、nanite 轉帳前。回傳「拒絕」就等同違反指令；可設定逾時時拒絕（fail closed）。掛鉤只能更嚴，不能放寬禁止條文；設定寫在主人指令，drone 不能修改或停用；掛鉤在沙箱外由 Kernel 執行，輸出寫入事件日誌。
- **關聯**：「指示是請求，掛鉤才是強制」

### [中] 上下文預算與漸進載入（主 §4.1、§4.3.3、§6.1）

- **現況**：工具清單、知識提示、記憶全都可能進入 drone-lm 的短上下文，目前沒有明確的預算與壓縮規則。
- **建議**：仿 skills 的漸進載入：每個工具與知識頁只把名稱與一句用途常駐（上限 200 字元），全文在使用時才載入，`run` 腳本只執行不載入；超過 30 個工具時改為 `tool find` 搜尋，不列全表。有副作用的工具可標記「只能由驅力或主人觸發」，不出現在模型可自選的清單。壓縮先清舊的工具輸出、再摘要，壓縮後重新附上最近用過的工具說明；同一個大輸出讓壓縮連續失敗 3 次就停止任務並回報，不無限重試。各段的 token 預算寫在 `body.toml`。

### [中] 記憶分類與索引上限（主 §4、§4.3）

- **現況**：memory 的四層設計沒有規定「記什麼、不記什麼」，也沒有常駐索引的大小上限。
- **建議**：仿 auto memory：長期記憶條目標註類型（主人偏好、修正與確認過的做法、進行中的決策、外部資料位置、教訓），能從檔案或日誌推導的不記；`memory/MEMORY.md` 是一行一條的索引，常駐上下文只載入前 200 行，主題各自一個檔案；主人的指示與 drone 自己的筆記分開存放。

### [中] 交叉驗證的工作流程（主 §9.2、§9.6.2（tool contribute）、§7.6）

- **現況**：提交前沿或糾錯單元時，驗證只由同一個 drone 的同一條思路完成；大型委託的拆解也由模型逐步決定。
- **建議**：新增「工作流程」動作：drone 寫一段短腳本編排多個子任務（c3），計畫與中間結果在腳本裡；腳本禁止讀時間與隨機數，以事件日誌重播時結果一致，中斷後已完成的子任務直接取回結果。提交訓練單元前，至少 2 個以不同提示啟動的子任務各自重跑驗證、意見一致才送出；大型委託先由工作流程拆解並逐項驗收。花費計入任務預算。
- **關聯**：降低提交後才被抽樣判垃圾的機率

### [中] 任務預算與結果類型（主 §5.3、§6.1、§7.6）

- **現況**：任務有沒有上限、怎樣算結束，散在進度判斷與 EV 計算裡。
- **建議**：每個任務有明確的步數上限與 nanite 上限（預設由 EV 推出，主人可設定上限），比對時留一步的餘裕；任務結果統一分類：成功、步數用盡、預算用盡、指令停止、執行錯誤、被取消；結果類型寫進事件日誌與委託交付紀錄，財務反思與成長報告依類型統計。

### [中] 安裝工具前先信任（主 §4.1（安裝別人的工具））

- **現況**：安裝別人的工具時會執行 `deps.sh` 與自我測試，這些腳本在安裝的當下就跑了。
- **建議**：仿工作區信任：從 Vinculum 安裝的工具，在通過指令檢驗與沙箱評鑑之前，`deps.sh`、自我測試與工具內的掛鉤都不執行；第一次執行一律在沙箱、不能連網（除非 TOOL.md 宣告且通過檢驗）；套件以 `作者:工具` 命名，避免同名覆蓋。

### [低] 檔案快照併入事件日誌（主 §3.2（改檔前自動快照）、§10.4）

- **現況**：「改檔前自動快照」沒有保留期限與還原範圍的規則。
- **建議**：快照以內容雜湊記在事件日誌，可依任務還原；保留最近 100 個任務或 30 天；明寫限制：只涵蓋 Kernel 能力做的修改，子程序的修改靠沙箱的工作目錄與 Vinculum 版本控制。

### [低] 唯讀動作平行執行（主 §6.1、§3.2）

- **現況**：認知循環一次只執行一個動作。
- **建議**：同一步內的多個唯讀動作（recall、讀檔、搜尋）可以同時執行，寫入與執行類動作依序執行；能力介面宣告是否唯讀。

## 不建議照搬

- **不照搬 bypassPermissions 類模式**：Claude Code 為 CI 與容器提供略過所有檢查的模式；Borg 的逐條檢驗沒有任何模式可以略過。
- **不讓指示檔取代強制**：CLAUDE.md 與 skills 都只是「請求」；Borg 的指令必須有 Kernel 強制的部分（機器判定、管線、沙箱、掛鉤），不能只靠寫給模型看的文字。
- **不預設讀取全開**：Claude Code 的沙箱預設允許讀取大部分檔案（含 ~/.ssh）；Borg 已決定子程序讀取預設收窄，不採用這個預設。
- **不把人工核准當成主要防線**：Claude Code 大量依賴使用者按下核准；Borg 沒有逐次核准的人，所以要靠分類器式的獨立判定、確定性掛鉤與沙箱。

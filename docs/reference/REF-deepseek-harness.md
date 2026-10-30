# DeepSeek Harness 參考分析：可用來改良 Borg 的做法

> 2026-10-26。來源：deepseek-ai/deepseek-harness（dsh v0.1 開發者預覽，MIT）的 README、AGENTS.md、docs/architecture.md、docs/defensive-patterns.md、SAFETY.md、BENCHMARK.md，以及 DeepInfra、DataCamp、Eigent 評測。互動圖譜：https://claude.ai/artifact/Lwkx6zRXVjvYzYuMNxscnm

## dsh 架構重點

### Cordis 基礎

- **Cordis 框架**：dsh 的地基，原本來自 Koishi 聊天機器人生態，由 DeepSeek 擴充並內建在 vendor/。核心只負責插件的掛載、卸載與相依；插件向共享的 ctx 貢獻服務、型別化事件與可逆效果。沒有特權核心。（docs/architecture.md；AGENTS.md）
- **一切皆插件**：模型 adapter、工具註冊、session 日誌、agent loop、UI、沙箱、儲存都是插件，可以用設定替換。插件宣告相依，等它需要的服務出現才啟用。（README；architecture）
- **可逆效果**：所有註冊都是效果：透過 ctx.effect() 或 ctx.on()，register() 回傳 disposer。卸載插件時，它的監聽器、提示段落與工具 schema 一起撤掉；但已執行的外部動作（例如 shell 指令）不會撤銷。（AGENTS.md 架構規則）
- **每 agent 範圍註冊**：core/scope：註冊可以只掛在某個 agent 的 agent.ctx 上，子代理或單一 session 擁有自己的工具與服務組合。（architecture §Core packages）
- **服務 ctx.***：插件之間只透過服務互相找到：ctx.tools、ctx.llm、ctx.sessions、ctx.agents、ctx.fs、ctx.shell、ctx.sandbox、ctx.jobs、ctx.goals 等。（architecture）

### 核心套件

- **Session 事件日誌**：只能附加的 SessionEvent 日誌是模型上下文的唯一來源，deriveMessages() 從日誌推導模型歷史。不變式：任何送進模型請求的內容都必須能從日誌重建，執行期有檢查。fork、resume、搜尋、重播、Trajectory 檢視、遙測都從這條流推導。持久化有 JSONL（SQLite 已移除）。（architecture §Session log）
- **system-prompt**：core/system-prompt：組合提示段落與工具 schema；插件卸載時它的段落一起消失。（architecture）
- **工具註冊與守衛管線**：core/tools：有範圍的工具註冊，以及受守衛的執行管線（pre-execute → execute → post-execute）。工具的 UI 呈現意圖（generic、terminal、diff）事先宣告。（architecture；AGENTS.md）
- **Agent 介面**：core/agent：Agent 介面、即時註冊表與 agent/* 事件；每個 agent 有 inbox、step、status。（architecture）
- **agent-loop 預設驅動**：core/agent-loop 是 Agent 介面的預設實作，本身也能被插件替換；修改它必須同步更新架構文件。新行為一律放在擴充點，不改 loop。（architecture；AGENTS.md）
- **LLM 介面與 adapter**：訊息與串流詞彙加上 adapter 接縫；支援 DeepSeek、Anthropic、OpenAI、相容端點與本機模型。可以逐步驟把請求路由到便宜或昂貴的模型；推理模型可能要調整相容設定。（architecture；DeepInfra 評測）

### 回合流程

- **回合與步驟**：step = 一次模型請求加上它呼叫的工具；turn = 零或多個 step。被拒絕的第一個輸入也會關閉一個零步驟的 turn，日誌照樣記下這次嘗試。（architecture §Turn flow）
- **Waterfall 攔截事件**：agent/pre-step、agent/request、llm/stream 與三個 tools/* 事件是 waterfall：監聽者可改寫或拒絕，必須呼叫 next() 才往下傳。agent/turn-stopping 依序執行、不需 next()，用來停止回合。（architecture §Turn flow）
- **Inbox 與 inject**：所有輸入只經由一個 inbox 進入驅動；有些訊息立即喚醒，agent.inject() 注入的上下文要等下一個被接受的請求才出現。（architecture）
- **三類事件**：Session 事件（耐久、可重播）、agent 事件（帶著即時 Agent，用來觀察或攔截）、能力事件（fs/*、tools/*、telemetry/*，不 import loop 就能掛政策）。（architecture §Events）

### 能力接縫

- **能力接縫三角色**：每個能力都要同時有 Service Definition（介面）、Service Provider（實作）與 Consumer（通常是給模型用的工具），三者缺一就不算接縫。換一個 provider 就換了產品行為。（architecture §Capability seams）
- **共同執行世界**：fs、subprocess、shell、terminal（PTY）、LSP 共用同一個執行世界：換成遠端沙箱時，Bash、PTY、LSP 一起搬過去，不會一半在本機、一半在沙箱。（architecture）
- **沙箱 ctx.sandbox**：沙箱後端在啟動前包裝 argv；有原生的 node-addon-landlock-run（Linux Landlock）與 E2B 雲端沙箱的概念驗證。模式：Read Only、Workspace Write、Full access。評測發現 Workspace Write 只限制寫入，讀取不受限。（AGENTS.md；DeepInfra 評測）
- **上下文壓縮**：compaction 能力與基本 provider：上下文過長時壓縮歷史；壓縮結果同樣要記在日誌裡，才符合「送進模型的都可重建」。（AGENTS.md 套件清單）
- **請求上下文插件**：context：在每次請求前加入上下文（例如 AGENTS.md、環境資訊）的插件。（AGENTS.md）
- **技能 skill**：技能 provider 註冊表、本機實作，以及讓模型瀏覽與載入技能的 catalog／loader 工具。（AGENTS.md）
- **web 搜尋與擷取**：搜尋與擷取 provider，加上給模型用的工具 Consumer。（AGENTS.md）
- **背景工作與 workflow**：ctx.jobs 註冊背景工作，job_* 工具收集結果或停止；workflow 以 worker thread 執行多步驟流程。（architecture；AGENTS.md）
- **todo、plan、goals**：todo_write 工具；plan 模式是記在日誌裡的狀態；ctx.goals 管同一個 session 內的目標，透過 agent/* 事件續跑。（architecture；AGENTS.md）
- **guard 迴圈衛生**：迴圈衛生與工具逾時插件：偵測原地打轉、限制單一工具的執行時間。（AGENTS.md）
- **自我修改**：self-modification：agent 檢視並掛載自己的插件。Creator 模式可以在記憶體裡測試插件、組合成新的 preset。（AGENTS.md；DataCamp）
- **credentials 與 settings**：credential 以參照表示，provider 從環境變數或 .env 讀取；settings 有檔案 provider。（AGENTS.md）

### 組成與模式

- **Profile**：Harness home 裡一個具名的組合：列出 bundle、放樹外插件、保存使用者的 cordis.patch.yml。內建 web、headless、sdk、sdk-minimal、acp。（architecture §Composition）
- **Bundle 與 patch 層**：bundle 打包 Cordis 設定列與程式碼：dsh-base（模型、工具、持久化、沙箱與審核政策、設定、憑證、遙測）、dsh-web-app、dsh-headless。疊加順序：bundle → profile patch → home patch → --patch；patch 以列 id 取代或插入。dsh --dump-config 印出最終的設定樹。（architecture）
- **Agent preset 模式**：每個 session 的能力組合：Standard（完整）、Minimal（只有持久 bash 與 str_replace_editor）、PTC（以程式呼叫工具）、Creator（檢視執行期、測試插件）。（DataCamp；Eigent）
- **PTC 程式化工具呼叫**：模型針對自動產生的 SDK 寫一段 TypeScript，以 run_code 一次完成多步驟操作；每個工具呼叫仍然經過政策檢查。（DataCamp；Eigent）
- **Minimal 與基準測試**：DeepSeek 的 Code Agent 基準在 Minimal 模式下執行；Python SDK 的 jsonrpc-agent 最小變體用於基準，每個任務分開工作區與 session ID。結論：分數取決於鷹架。（BENCHMARK.md；Eigent）

### 互通

- **子代理 provider**：同一個介面背後有六種 provider：新的子 agent、委派給 Claude Code、Codex，或任何說 ACP 的 agent。每個 provider 自帶固定版本的 CLI；inheritsParentContext: false，每次委派只收到任務文字與工作目錄。permissionMode 有 dontAsk、acceptEdits、auto、bypassPermissions。（DeepInfra 評測）
- **Hooks 橋接**：直接執行既有的 Claude Code 與 Codex hooks.json，也讀取 AGENTS.md、CLAUDE.md，降低遷移成本。（AGENTS.md；DeepInfra）
- **ACP 伺服器**：只供自動化使用的 Agent Client Protocol 伺服器，讓編輯器或其他 agent 以標準協定驅動 dsh。（AGENTS.md）
- **MCP 用戶端**：可以連接 MCP 伺服器取得外部工具。（DeepInfra 評測）
- **SDK：JSON-RPC 與 Python**：JSON-RPC 協定、伺服器與 TypeScript 用戶端；Python SDK 與內建執行環境。（AGENTS.md）
- **遠端 BFF 與 Typert**：api：遠端 BFF 組裝與 Typert RPC 閘道；typert：型別圖產生器與執行期註冊表。（AGENTS.md）
- **Web UI 與 Trajectory**：本機 127.0.0.1:3080 的瀏覽器介面；聊天節點以 ConversationNodeDefinition 註冊；Trajectory 依來源檢視日誌。headless 一次執行、不開連接埠，適合 CI。（README；DeepInfra）

### 安全與工程紀律

- **審核與權限**：interaction：審核、權限、指令與 ask-user。審核（要不要做）和沙箱（在哪裡、怎麼做）是兩件事，權限 preset 把兩者綁在一起。系統提示裡的「只讀檔案」只是建議，不是邊界。（AGENTS.md；DataCamp）
- **防禦模式七條**：1 分開回報互不相關的結果（timedOut、signal、exitCode），避免被截斷的執行被當成成功；2 公開契約兩端一致；3 非同步狀態不是同步狀態；4 dispose 要等到靜止；5 在分派器裡攔住回呼例外；6 不把環境變數與可預測路徑交給不可信的輸出；7 刪除符號連結而不跟隨。（docs/defensive-patterns.md）
- **免金鑰快照重播**：對模型或使用者可見的變更，必須附上一個可執行範例的免金鑰快照（ACP／headless 重播），在 macOS 與 Linux 都能重播；src 每個檔案 100% 覆蓋率。（AGENTS.md §Testing）
- **設定紀律**：不寫死可調參數（都是驗證過的 Config 欄位）；預設值是明確的 resolve(request): Spec；設定錯誤在載入時大聲失敗；跨邊界 ID 用 Branded 型別；在 parser、檔案、程序、網路邊界驗證。（AGENTS.md §Architecture rules）
- **格式版本與必讀事件**：SESSION_FORMAT_VERSION 只在結構改變時遞增；SessionEventMap 的成員預設「必讀」，不認得的版本拒絕讀取日誌，除非事件標了 ignorable: true；SQLite 用單調的 SCHEMA_VERSION。（AGENTS.md）
- **Agent Notes**：非小改動必須在同一個 PR 附上 Agent Note（.agents/notes/），封存後凍結；AGENTS.md 是 agent 的開發規範。（AGENTS.md）
- **安全聲明**：未經安全稽核；沙箱、審核與權限只能降低風險、不保證隔離。建議最小權限、拋棄式 VM 或容器、不暴露敏感憑證、審查插件與指令。（SAFETY.md）

## 可借鏡的做法（依優先排序）

### [高] 稽核日誌升級為事件日誌（主 §10.4、§6.1、§7.8）

- **現況**：Borg 的稽核日誌只記「做了什麼」，送進 drone-lm 的上下文無法從日誌重建，無法重播、fork 或拿來做評估。
- **建議**：把稽核雜湊鏈改成 dsh 式的事件日誌：每個送進模型的輸入都必須有對應事件（不變式由 Kernel 執行期檢查）。工作記憶、續跑、成長報告、訓練資料的「成功軌跡」都從日誌推導；每 12 次心跳錨定的雜湊就是這條日誌的雜湊。日誌放進 Vinculum 的私人基因組倉庫，轉生時連過去的經歷一起 clone。
- **關聯**：可重播的軌跡也讓抽樣審核能重跑（檢驗報告 中6）

### [高] 指令檢驗做成攔截點（主 §10.3、§10.6）

- **現況**：逐條檢驗目前寫在認知循環的流程裡，新工具或新能力要記得自己呼叫檢驗。
- **建議**：把指令檢驗做成 Kernel 內固定的 tools/pre-execute 攔截點：平台指令在前、主人指令在後，任一條違反就不呼叫 next()。所有能力的呼叫都經過同一條管線，新增器官不可能繞過；directive_stopped 以 agent/turn-stopping 結束整個任務。攔截點本身不可被基因組卸載。

### [高] 器官改為能力接縫（主 §3.2、§12；SANDBOX-PLAN）

- **現況**：sys、sense、net、mem、chain 器官的介面與實作綁在一起，換成容器或遠端身體要逐一改。
- **建議**：每個器官都拆成「介面、provider、工具」三角色；sys、fs、shell、terminal 共用一個執行世界，身體換成 Docker、專用設備或值勤的備援身體時，只換 provider。chain 器官同理：本機節點與輕節點是兩個 provider。

### [中] 工具安裝是可逆效果（主 §4.1、§9.7.6）

- **現況**：從 Vinculum 套件倉庫安裝的工具出錯時，要靠勘誤與手動移除，可能殘留觸發與提示。
- **建議**：工具與知識套件的安裝一律是有 disposer 的效果：卸載時它的觸發、提示段落、工具 schema 一起撤掉；退版就是卸載加安裝舊標籤。文件註明外部動作不會被撤銷，所以有副作用的工具要先在沙箱評鑑。

### [中] 基因組分層與 dump-config（主 §4、§10.1、§12）

- **現況**：平台預設、種子基因組、主人設定、drone 自己的修改混在 drone.toml 與 mind/ 裡，看不出最後生效的是哪一層。
- **建議**：仿 bundle 疊加順序：種子 → 平台 patch → 主人 patch → drone 自己的 patch，以列 id 覆寫；droned --dump-config 印出最終設定並標出每一列來自哪一層。可調數值一律是驗證過的設定欄位，錯誤在載入時拒絕啟動。

### [高] 固定的評估鷹架（主 §9.6.7、§9.6.5；鏈 §4.2）

- **現況**：檢驗報告 嚴重6：評估委員沒有算力，評估方式不固定，ΔS 無法驗證。
- **建議**：仿 DeepSeek 用 Minimal 模式跑基準：平台發布一個固定版本的評估鷹架（只有 bash 與檔案編輯、固定提示、溫度 0），每個任務獨立工作區；託管者用它在確定性設定下執行並簽署結果雜湊，任何人都能重跑比對。ΔS 只認這個鷹架的分數。
- **關聯**：直接解決檢驗報告 嚴重6

### [中] 小模型改寫一段程式（主 §3.1、§6.1）

- **現況**：Gemma 4 E4B 每一步只產生一個動作，多步驟工作的步數多、上下文長、出錯機會多。
- **建議**：新增 PTC 類的動作 `program`：drone-lm 對 Kernel 產生的工具 SDK 寫一段短程式（shell 或 Python），一次完成多步驟；每個工具呼叫仍經過指令攔截點。先在練習題上比較步數、成功率與時間，再決定是否成為預設。

### [中] 迴圈衛生與工具逾時（主 §5.3、§6.1）

- **現況**：「連續沒有進度就重新規劃」只寫成原則，沒有偵測規則與逾時上限。
- **建議**：做成 Kernel 的 guard：同一動作或相同輸出重複 N 次、步數或時間超過預算、單一工具超過逾時，就觸發重新規劃或停止，並寫入事件日誌；目標與待辦是記在日誌裡的狀態，續跑時從日誌恢復。

### [高] 防禦模式寫進 Kernel（主 §9.2、§4.1、§10.6）

- **現況**：驗證回饋迴路依賴工具的結果判斷成功；被逾時截斷的執行可能被當成通過，連帶產生假的「已驗證」訓練資料。
- **建議**：Kernel 執行工具時分開回報 timedOut、signal、exitCode，只有正常結束且 exit 0 才算通過；子程序清除帶憑證的環境變數、暫存檔用私有隨機路徑；刪檔不跟隨符號連結；dispose 等子程序結束。這些寫進 R1 驗收。
- **關聯**：降低假驗證單元（檢驗報告 嚴重1、嚴重4 的背景）

### [高] 讀取也要受沙箱限制（主 §10.6、§12、§4.2）

- **現況**：dsh 的教訓：Workspace Write 只限制寫入，agent 讀到了專案外的筆記。Borg 的工具在有 sudo 的使用者下執行，主人的私人資料一樣讀得到，可能被寫進公開的 Vinculum。
- **建議**：用 Landlock（Linux）限制工具程序的讀取範圍：只開放工作目錄、基因組的公開部分與明確授權的路徑；主人資料夾要在主人指令裡逐一授權。審核（要不要做）與沙箱（能碰到什麼）分開設計，不以提示詞代替邊界。
- **關聯**：降低 Vinculum 隱私外洩（檢驗報告 中12）

### [中] 以 ACP 互通委託與求助（主 §7.6、§3.1 ask_remote）

- **現況**：人類帳戶承接委託時用自己的工具，交付格式與工作紀錄由人工申報（檢驗報告 嚴重2 的來源之一）。
- **建議**：委託的執行介面採用 ACP：drone 把委託當成子代理任務送給承接方（另一個 drone、Claude Code、Codex 或人類的 agent），不繼承上下文、只給任務與工作目錄；交付時附上對方的執行軌跡雜湊，`uses` 從軌跡推導而不是自行申報。
- **關聯**：降低人類自報 uses 的刷分（檢驗報告 嚴重2）

### [中] 免金鑰快照驗收（主 §13 各階段驗收）

- **現況**：各階段驗收多是「運行 N 天」的整合測試，回歸慢、難重現。
- **建議**：對 drone-lm 可見的變更都附上錄好的模型輸出，以免金鑰方式重播整個認知循環；在 amd64 與 arm64 都要能重播。PR 附上決策紀錄（Agent Notes），作為 Collective 日後自我改進的語料。

### [低] 格式版本與必讀欄位（主 §4、§7.8；鏈 §4.5）

- **現況**：基因組格式、Vinculum 物件、稽核事件沒有寫版本與相容規則。
- **建議**：每種格式有單調的版本號，只在結構改變時遞增；新欄位預設必讀，不認得就拒絕載入，除非標記可忽略。舊 Kernel 不會靜默誤讀新 drone 的基因組或 commit。

### [中] 上下文壓縮與注入（主 §4.3、§6.1）

- **現況**：小模型的上下文很短，目前靠「短上下文 + recall」，但何時壓縮、壓縮結果是否可追溯沒有規則。
- **建議**：壓縮是一個可替換的 provider，壓縮結果作為事件寫入日誌（可追溯、可重播）；Hive 訊息、知識提示等外部內容一律經由 inject 進入下一次請求，並標記來源，維持「訊息是資料不是指令」。

### [中] 自我修改先在記憶體試裝（主 §9、§10.6）

- **現況**：睡眠週期建立的新工具要經評鑑才啟用，但評鑑環境與實際掛載是兩套流程。
- **建議**：仿 Creator 模式：新工具先在隔離的 scope 裡掛載、跑評鑑與練習題，通過後才把同一個效果移到正式 scope；不通過就 dispose，不留殘餘。

### [低] 值勤用背景工作模型（主 §10.8）

- **現況**：值勤迴圈與一般任務共用認知循環，事件子任務的生命週期寫得分散。
- **建議**：值勤迴圈做成長期背景工作，事件子任務是它產生的 job，可個別收集或停止；換手時以日誌與職務授權編號恢復。

### [低] 逐步驟模型路由（主 §3.1 ask_remote）

- **現況**：ask_remote 是整個任務層級的決定。
- **建議**：改為逐步驟路由：只有卡關的那一步送到 Collective 模型或外部模型，其餘留在 drone-lm；每一步的模型與花費寫入日誌，供 EV 學習。

## 不建議照搬

- **不照搬 Node／TypeScript 技術棧**：Borg 的 Kernel 已定為 Rust、單一執行檔；只借設計模式（事件日誌、接縫、攔截點、可逆效果），不引入 Cordis 執行期。
- **不讓插件任意替換核心**：dsh 允許替換 agent loop 與任何插件；Borg 的 Kernel、指令攔截點與稽核必須不可變，否則 drone 能卸掉自己的約束。可替換只限 provider 與工具。
- **不載入未簽章的第三方插件**：dsh 的安全聲明承認插件與指令是主要風險；Borg 的工具與 provider 一律來自 Vinculum 套件倉庫、有簽章並經評鑑。
- **不以 bypassPermissions 類模式運作**：子代理的 permissionMode 有略過所有檢查的選項；Borg 的逐條檢驗沒有任何模式可以略過。

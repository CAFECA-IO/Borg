# Borg 文件

| 文件 | 內容 | 更新時機 |
|---|---|---|
| [PROGRESS.md](PROGRESS.md) | **目前進度**、進行中的工作、阻礙 | 每次完成工作或計畫改變 |
| [ARCHITECTURE.md](ARCHITECTURE.md) | 系統架構、drone 內部、不可違反的邊界、文件地圖 | 架構改變時 |
| [GOALS.md](GOALS.md) | 開發目標、MVP 範圍、品質目標、決定的原則 | 設計目標改變時 |
| [DESIGN-LANGUAGE.md](DESIGN-LANGUAGE.md) | 名詞、文字、程式、命令列、畫面的寫法 | 新增慣例時 |
| [COMPONENTS.md](COMPONENTS.md) | 共用元件與該用哪一個 | 新增或整併元件時 |
| [NAMING.md](NAMING.md) | SinoBee → Borg 名詞對照 | |
| [TESTNET.md](TESTNET.md) | 三台機器的測試網 | 測試網改變時 |
| `PHASE-*-PLAN.md` | 各階段的計畫與結果 | 階段開始與結束 |
| `AIHUB-LOCUTUS-PLAN.md` | 供應 AIHub 的 Locutus 節點映像的計畫；AIHub 的需求在 `reference/REF-aihub-locutus-requirements-2026-12-16.md` | 主人決定、分期完成或實測後 |
| [主網與 Explorer 執行計畫](MAINNET-EXECUTION-PLAN.md) | 三份決策、交付順序、責任角色、驗收與放行 | 完成工作或放行條件改變時 |
| [Caloud 主網部署](CALOUD-MAINNET-PLAN.md) | 正式創世、隔離演練與營運復原 | 平台實測或資源配置改變時 |
| [Caloud 主網平台需求](spec/caloud-mainnet-requirements.md) | CM-01 至 CM-08、單機試驗、四席演練、回覆格式 | 平台回覆或取得實測結果時 |
| [主網本機驗收](MAINNET-ACCEPTANCE.md) | 版本、回歸測試及待驗證的部署條件 | 發布檢查或演練結果改變時 |
| [四類 BOLT 收益](BOLT-REWARDS-PLAN.md) | 發行、服務收入、對帳及分階段開放 | 參數定案或對帳完成時 |
| [Explorer v2](spec/explorer-v2.md) | 交易、收益、存證查驗及 PDF 設計規格 | 介面或資料規格改變時 |
| `CALOUD-NET-PLAN.md` | 以 Caloud 專案部署 BorgChain 網路的計畫；給 Caloud 的需求在 `spec/caloud-requirements.md` | 分期完成或 Caloud 回覆時 |
| `*-STATUS.md` | 各里程碑的驗收對照 | 完成驗收項目時 |
| `design/` | 設計文件（`PLAN.md` 是總計劃） | 設計改變時（提高版本、寫 `CHANGELOG.md`） |
| `spec/` | 格式與介面規格 | 介面改變時 |
| `decisions/` | 主人做的決定與理由 | 每次決定 |
| `eval/` | 模型與任務的評估紀錄 | 每次評估 |
| `reference/`、`history/` | 參考研究、歷次審查與提案 | |

開發守則見倉庫根目錄的 [`CLAUDE.md`](../CLAUDE.md)。

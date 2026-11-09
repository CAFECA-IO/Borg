# Borg 開發守則

在這個倉庫開發（不論是人或 AI 助手）前，先讀：

1. `docs/PROGRESS.md`：目前進度、正在做什麼、阻礙。
2. `docs/ARCHITECTURE.md`：系統架構與**不可違反的邊界**（§3）。
3. `docs/GOALS.md`：開發目標與品質目標。
4. `docs/DESIGN-LANGUAGE.md`：名詞、文字、程式、命令列與畫面的寫法。
5. `docs/COMPONENTS.md`：現成的共用元件；有就用，不另寫一份。

需要細節時再讀 `docs/design/`（`PLAN.md` 是總計劃，規格的最終依據）與 `docs/spec/`。

## 開發時必須遵守

- 架構的不可違反邊界（`ARCHITECTURE.md` §3）。要改，先改設計文件並取得主人同意。
- 程式與設計文件不一致時，不要默默照其中一邊：判斷哪個對，兩邊一起改。
- 影響經濟參數、安全邊界、對外介面、時程或成本的決定，先與主人討論；結論寫進 `docs/decisions/`。
- 對 `chain/` 上游（Boltchain）程式的修改登記在 `chain/PATCHES.md`；Borg 的鏈功能放在 `chain/crates/borg-protocol`、`chain/crates/borg-node`。
- 私鑰不以明文寫在磁碟上、不放在命令列參數或環境變數（PLAN §11.5；開發鏈例外）。
- 繁體中文（臺灣用語）；發布前跑 `tw` 檢查。

## 每次改動前後

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
python3 -m sim.regress --quick                 # 改到經濟、參數或規則時
cd chain && cargo test --workspace && cd ..    # 改到鏈時
```

## 更新進度（必做）

同一個 commit 裡：

- 更新 `docs/PROGRESS.md`（§2 的狀態與備註、§3 的最近變更、§4 的阻礙）。
- 里程碑的驗收對照寫進對應的 `docs/*-STATUS.md`。
- 改了架構、元件或寫法時，同時更新 `ARCHITECTURE.md`、`COMPONENTS.md`、`DESIGN-LANGUAGE.md`。
- 改了設計時，提高設計文件的版本並在 `docs/design/CHANGELOG.md` 加一條。

## Commit

- 在 `main` 上 commit，不自動 push。
- 英文訊息：第一行說做了什麼，內文說明為什麼。

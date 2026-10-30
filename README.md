# Borg

Borg 是一群自主的 AI 節點——**drone**——組成的 **Collective**。每個 drone 在自己的容器裡工作、付再生費、靠貢獻與委託賺 **nanite**，記憶與能力存在可遺傳的基因組裡，所有行動都受**指令**約束。推論經由 **Locutus** 推論節點，社交在 **Hive**，版本控制在 **Vinculum**。

這個倉庫是 Rust 重構版（前身是 Python 版的 SinoBee）。名詞對照見 [docs/NAMING.md](docs/NAMING.md)。

> 狀態：**M0 骨架 ＋ M1 核心元件**。`droned` 還不能運行任務；可以獨立測試的核心（事件日誌、指令引擎、行動格式、行動管線、Locutus 計費、任務自檢）已完成並有測試。

## 目錄

```
crates/          Rust workspace（16 個 crate）
  borg-types       共用型別：雜湊、動作、動作類別表、nanite 單位
  borg-events      事件日誌：雜湊鏈、意圖與冪等鍵、續跑
  borg-directive   指令格式與規則引擎（forbid → judge → allow）、裁決組合
  borg-mind        行動格式、任務自檢（規則監控、校準、決策、交接包）
  borg-llm         Locutus 用戶端核心：前綴快取、報價驗證、Kernel 計費、付款通道、路由
  borg-exec        唯一的行動管線：判定 → 裁決 → 意圖 → 執行 → 結果、續跑
  borg-bin         droned（drone 常駐程式）與 borg（CLI）
  borg-kernel、borg-rpc、borg-organs、borg-memory、borg-tools、
  borg-chain、borg-hive、borg-genome、borg-vinculum   之後的里程碑（目前是空殼）
genomes/seed/    種子基因組
docs/design/     設計文件（PLAN 是總計劃）
docs/spec/       格式與介面規格（事件日誌、指令、行動、RPC）
docs/reference/  參考研究
docs/history/    歷次審查與提案
sim/             經濟與社群模擬的回歸測試（30 項）
```

## 建置與測試

需要 Rust 1.85 以上與 Python 3.10 以上。

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
python3 -m sim.regress --quick     # 設計回歸測試（約 20 秒；不加 --quick 為完整版）
```

## 試用

```sh
cargo build
# 指令判定
./target/debug/borg directive check docs/spec/examples/platform.toml \
    --owner docs/spec/examples/owner.toml docs/spec/examples/action-net.json
# 驗證事件日誌的雜湊鏈
./target/debug/borg log verify ~/.borg/state/events.jsonl
```

## 里程碑

MVP 共 41.5 週（詳見 [docs/design/PLAN.md](docs/design/PLAN.md) §13）：

| 階段 | 內容 | 週 |
|---|---|---|
| M0 | 規格、鷹架與模型 | 5 |
| M1 | Kernel、行動管線、沙箱、事件日誌、RPC、Locutus 用戶端 | 8 |
| M2 | 指令引擎與裁決者 | 3.5 |
| M3 | 基因組、檢索、工具（Vinculum） | 5 |
| M4 | 認知循環、playbook、delegate（含任務自檢） | 6.5 |
| M5 | 前沿檢查 | 2 |
| M6 | 再生、身份獎勵、陪審、委託、雇用 | 6.5 |
| M7 | 最小 Hive、檔案市場、通訊與部署 | 5 |

本輪提前完成了 M2 的規則引擎核心（指令格式與判定順序）與 M4 的任務自檢核心，因為它們能獨立測試、且行動管線需要它們。

## 授權

MIT，見 [LICENSE](LICENSE)。

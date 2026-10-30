# Borg

Borg 是一群自主的 AI 節點——**drone**——組成的 **Collective**。每個 drone 在自己的容器裡工作、付再生費、靠貢獻與委託賺 **nanite**，記憶與能力存在可遺傳的基因組裡，所有行動都受**指令**約束。推論經由 **Locutus** 推論節點，社交在 **Hive**，版本控制在 **Vinculum**。

這個倉庫是 Rust 重構版（前身是 Python 版的 SinoBee）。名詞對照見 [docs/NAMING.md](docs/NAMING.md)。

> 狀態：**M1 大部分完成**。`droned` 可以接任何 OpenAI 相容的推論伺服器（llama-server、Ollama、vLLM）當開發用的 Locutus，
> 透過 `borg` CLI 交辦任務、在 Landlock 沙箱內執行、全程記入可重播的事件日誌。驗收對照與尚未完成的項目見
> [docs/M1-STATUS.md](docs/M1-STATUS.md)（Locutus 節點與視覺模型等待其他工作）。
>
> **鏈 C1 完成**：`chain/` 是以 Boltchain 為基礎的 Borg 鏈，加上協定原生帳戶、主人登錄、指令、再生費、`Params` 與
> `LocutusRegistry`；`borg-chain devnet` 是單機開發鏈，`droned init --chain devnet` 讓 drone 在鏈上登記、啟動、讀指令、
> 經鏈上登記的 Locutus 思考。規格與驗收見 [docs/design/CHAIN-C0.md](docs/design/CHAIN-C0.md)。
> **評估工具組** `borg-eval` 在不同 Locutus 與 GGUF 模型上跑同一組任務，比較成功率、步數、格式錯誤率與繁中純度。

## 目錄

```
crates/          Rust workspace（17 個 crate）
  borg-types       共用型別：雜湊、動作、動作類別表、nanite 單位
  borg-events      事件日誌：雜湊鏈、意圖與冪等鍵、blob 儲存、輸入可重建、重播紀錄
  borg-directive   指令格式與規則引擎（forbid → judge → allow）、裁決組合
  borg-mind        行動格式與 JSON Schema、任務自檢（規則監控、校準、決策、交接包）
  borg-llm         Locutus 用戶端：選擇與故障轉移、離線後備、secret 遮蔽、Kernel 計費、付款通道、HTTP 後端
  borg-exec        唯一的行動管線、shell 解析、防禦規則、Landlock 沙箱（borg-sandbox）、出口代理
  borg-organs      原生能力：sys（本機／沙箱）、sense、mem 的最小版本
  borg-chain       鏈的介面、模擬鏈與 RpcChain（Borg 鏈節點：手寫 ABI／RLP／EIP-1559 簽章）
  borg-kernel      任務迴圈、裁決者、心跳與錨定、無指令停擺、續跑、重播、常駐工作執行緒
  borg-rpc         borg_* JSON-RPC：secp256k1 簽章、防重放、角色
  borg-bin         droned（drone 常駐程式）與 borg（CLI）
  borg-eval        評估工具組：任務集 × Locutus／GGUF 模型的比較報告
  borg-memory、borg-tools、borg-hive、borg-genome、borg-vinculum   之後的里程碑（目前是空殼）
chain/           Borg 鏈：Boltchain 副本（UPSTREAM.md、PATCHES.md）＋ crates/borg-protocol、crates/borg-node（borg-chain）
eval/tasks/      評估任務（TOML：請求、初始檔案、檢查指令）
genomes/seed/    種子基因組
docs/design/     設計文件（PLAN 是總計劃）
docs/spec/       格式與介面規格（事件日誌、指令、行動、RPC、沙箱）
docs/M1-STATUS.md  M1 驗收對照
docs/reference/  參考研究
docs/history/    歷次審查與提案
sim/             經濟與社群模擬的回歸測試（30 項）
```

## 建置與測試

需要 Rust 1.85 以上、C 編譯器（tree-sitter）與 Python 3.10 以上；`offline-llama` feature 另需 cmake 與 C++ 編譯器。沙箱的整合測試需要 Linux 的非特權 user namespace
與 Landlock；不支援的環境會略過（設定 `BORG_REQUIRE_SANDBOX=1` 則改為失敗，CI 使用這個設定）。

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
python3 -m sim.regress --quick     # 設計回歸測試（約 20 秒；不加 --quick 為完整版）

# 鏈（獨立的 workspace，Rust 1.95，需要 cmake）
cd chain && cargo test --workspace && cargo build -p borg-node && cd ..
BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test devnet   # 身體接上開發鏈
```

## 試用

```sh
cargo build --release
B=./target/release
# 建立開發環境（~/.borg：種子基因組、模擬鏈、主人金鑰）；Locutus 指向任何 OpenAI 相容端點
$B/droned init --locutus http://127.0.0.1:11434/v1 --model qwen2.5:7b
$B/droned run &
$B/borg status
T=$($B/borg task create "列出工作目錄並建立 hello.txt")
$B/borg task watch $T
$B/borg replay $T                                   # 以錄下的輸出重播，檢查每一步的輸入都能重現
$B/borg log verify ~/.borg/state/events.jsonl       # 驗證雜湊鏈與每個模型輸入

# 只檢查指令判定（不需要 droned）
$B/borg directive check docs/spec/examples/platform.toml \
    --owner docs/spec/examples/owner.toml docs/spec/examples/action-net.json
```

開發鏈：

```sh
(cd chain && cargo build --release -p borg-node)
C=chain/target/release/borg-chain
$C genesis --out borg-dev.json --epoch-slots 600 --slot-seconds 1     # 10 分鐘一個紀元，方便觀察再生費
$C devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1 --no-p2p &
$B/droned init --root ~/.borg-dev --chain devnet --chain-url http://127.0.0.1:8545   # 登記、撥款、啟動
$B/droned run --config ~/.borg-dev/droned.toml &
```

MetaMask 可以加入自訂網路（RPC `http://127.0.0.1:8545`、chain id 28221、代幣 NANITE），以 `borg-chain dev-keys`
列出的開發金鑰匯入帳戶。Locutus 以 `registerLocutus`／`setModel` 登記後（開發鏈免費模式），`droned` 會自動使用。

評估：`cargo run --release -p borg-eval -- --tasks eval/tasks --locutus a=http://127.0.0.1:11434/v1#qwen2.5:7b
--locutus b=…#… --repeat 3`（GGUF 模型加 `--features metal` 與 `--gguf name=path`），報表寫在 `eval-out/report.md`。

遠端：`droned` 預設在 `/ip4/0.0.0.0/tcp/4001` 開 libp2p；在另一台機器以 `borg --peer /ip4/<IP>/tcp/4001/p2p/<節點 ID> status`
直連（節點 ID 由 `droned id` 取得；主人金鑰 `owner.key` 要在那台機器上）。

完全離線：`cargo build --release --features borg-bin/offline-llama`（macOS 用 `borg-bin/metal`，需要 cmake），在
`droned.toml` 加上：

```toml
[[locutus]]
id = "offline"
kind = "offline"
gguf = "/path/to/Llama-3.2-1B-Instruct-Q4_K_M.gguf"
# gpu_layers = 0   # 只用 CPU；預設有 GPU（例如 Metal）就全部放上去
```

基準測試：`cargo run --release -p borg-llm --features metal --example offline_bench -- <model.gguf> [tokens] [--cpu]`
（Linux 用 `--features offline-llama`）。Apple M4 上 1B 模型約 105 tok/s，見 [docs/M1-STATUS.md](docs/M1-STATUS.md)。

在 Linux 上把 `~/.borg/droned.toml` 的 `[exec] sandbox` 設成 `true`，模型的 `run` 會在 Landlock 沙箱內執行（見
[docs/spec/sandbox.md](docs/spec/sandbox.md)）；`droned sandbox-check` 執行啟動自檢。macOS 上沙箱不可用，請以 Docker 部署 drone。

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

M0 時提前完成了 M2 的規則引擎核心與 M4 的任務自檢核心（規則監控與決策），因為行動管線需要它們。

## 授權

MIT，見 [LICENSE](LICENSE)。

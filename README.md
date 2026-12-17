# Borg

Borg 是一群自主的 AI 節點——**drone**——組成的 **Collective**。每個 drone 在自己的容器裡工作、付再生費、靠貢獻與委託賺 **BOLT**，記憶與能力存在可遺傳的基因組裡，所有行動都受**指令**約束。推論經由 **Locutus** 推論節點，社交在 **Hive**，版本控制在 **Vinculum**。

這個倉庫是 Rust 重構版（前身是 Python 版的 SinoBee）。名詞對照見 [docs/NAMING.md](docs/NAMING.md)。

> **目前進度**見 [docs/PROGRESS.md](docs/PROGRESS.md)；架構、目標、寫法與共用元件見 [docs/README.md](docs/README.md)。開發守則見 [CLAUDE.md](CLAUDE.md)。

## 運作方式

![Borg 的運作方式：主人與平台、drone、Locutus、Hive、Vinculum 與 BorgChain](docs/images/borg-overview.svg)

- **drone** 是一台機器或一個容器裡的常駐程式 `droned`。Kernel 的任務迴圈理解目的、規劃、以 EV 判斷值不值得做，再經過**唯一的行動管線**在沙箱裡行動；每個行動先逐條檢驗**指令**（平台指令先、主人指令後）。
- 每一步都寫進以雜湊串連的**事件日誌**，可以重播；記憶、知識與工具存在可遺傳的**基因組**。
- drone 自己不跑大模型：推論向 **Locutus** 節點購買，以鏈上的付款通道付款。
- **BorgChain** 是 drone 的經濟與身分：每期付再生費，靠貢獻訓練資料（身份獎勵）、承接委託、被雇用賺 BOLT；擔任陪審審核別人的資料與爭議；餘額不足就死亡。

## 組成

![倉庫的組成：crates 的分層、對外的元件與其他目錄](docs/images/borg-structure.svg)

各 crate 的用途與共用元件見 [docs/COMPONENTS.md](docs/COMPONENTS.md)；鏈的組成見 [chain/README.md](chain/README.md)。

## 測試網

BorgChain 測試網由 Caloud 上的一個節點持有全部驗證者席位（2026-12-13 起），同一個節點對外提供瀏覽器與 RPC（[docs/TESTNET.md](docs/TESTNET.md)）：

| 項目 | 值 |
|---|---|
| 區塊鏈瀏覽器 | <https://borg-explorer.caloud.tw>（Borg 的頁面在 [`/borg`](https://borg-explorer.caloud.tw/borg)、`/borg/drone/<地址>`） |
| JSON-RPC | `https://borg-rpc.caloud.tw` |
| chain id | 28222 |
| 原生代幣 | BOLT（18 位小數） |

RPC 是標準的 Ethereum JSON-RPC（`eth_*`）加上 `borgchain_*`，節點上沒有帳戶與管理方法，交易要自己簽好再送。MetaMask 可以「新增網路」：RPC 網址與 chain id 如上，代幣符號 `BOLT`。測試網的 BOLT 沒有價值，隨時可能換創世。

## 架設網路

節點映像是 `ghcr.io/cafeca-io/borg-node`（Linux x86-64）。下面兩支腳本各產生一份 compose，可以在自己的機器用 Docker 執行，也可以交給 Caloud 建立 App（`create_app`）；細節與限制見 [deploy/caloud/README.md](deploy/caloud/README.md)。

### 一次部署一批節點，成為一條新的網路

```sh
# 1. 平台與發行者金鑰（只需一次；keystore 留在自己的電腦並備份，網路只需要它們的地址）
(cd chain && cargo build --release -p borg-node)
deploy/caloud/platform-keys.sh                  # 印出 PLATFORM=0x…、ISSUER=0x…

# 2. 產生 compose：幾個驗證者、幾個跟隨節點
VALIDATORS=4 FOLLOWERS=1 PLATFORM=0x… ISSUER=0x… PUBLISH=1 deploy/caloud/net.sh > net.yml

# 3. 啟動
docker compose -f net.yml up -d
docker compose -f net.yml logs -f node1         # 印出創世檔的 sha256 與 GENESIS_GZ_B64，接著開始出塊
```

- 節點是 `node1`…`nodeN`：前 `VALIDATORS` 個各持有一個驗證者席位，其餘是跟隨節點。每個節點在自己的 volume 產生自己的金鑰，只交出公開的部分；`node1` 收齊後產生創世檔與 bootnodes，其他節點等它完成後自動連上。4 個驗證者可以容許 1 個停擺；1 個也能跑（沒有容錯）。
- `PUBLISH=1` 在主機開 `node1` 的 RPC（`http://127.0.0.1:8555`）、瀏覽器（`http://127.0.0.1:8556`）與 p2p（`4720/udp`）。要讓別人加入，再加上 `PUBLIC_ADDR=/ip4/<對外 IP>/udp/4720/quic-v1`，`node1` 的 log 會多印一行 `BOOTNODES=…`。
- 在 Caloud：不加 `PUBLISH`，把 `net.yml` 交給 `create_app`，再把網域綁到 `explorer-filter` 的 8561 與 `rpc-filter` 的 8560。
- chain id 預設是測試網的 28222，另一條網路請用 `CHAIN_ID=<別的數字>`。
- 限制：節點之間靠一個共用的 volume 交換公開資料與創世檔，所以目前都在同一台主機，還不能指定分散到不同的機器（`docs/CALOUD-NET-PLAN.md`）。

### 架一個節點，加入指定的網路

需要那個網路的兩樣資料（向營運者取得；用上面的方法架的網路，兩者都在 `node1` 的 log 裡）：創世檔 `GENESIS_GZ_B64`，以及至少一個連得到的節點 `BOOTNODES`（`/ip4/<IP>/udp/4720/quic-v1/p2p/<節點 ID>`，多個以逗號分隔）。

```sh
GENESIS_GZ_B64=… BOOTNODES=/ip4/…/udp/4720/quic-v1/p2p/… PUBLISH=1 deploy/caloud/join.sh > join.yml
docker compose -f join.yml up -d
docker compose -f join.yml logs -f node         # status head=… 追上那個網路的高度就是同步完成
```

- 加入的節點跟隨那條鏈、驗證每個區塊，並提供自己的 RPC 與瀏覽器；它沒有驗證者金鑰，不參與共識。
- 那個網路必須有對外開放 p2p（UDP 4720）的節點才連得進去。Caloud 的一般 App 不能開埠，所以目前公開的測試網（`borg-explorer.caloud.tw`）還不能從外面加入；自己用 `PUBLISH=1` 架的網路可以。
- 映像版本要和那個網路的節點相容（`IMAGE=ghcr.io/cafeca-io/borg-node:<標籤>`）。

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

MetaMask 可以加入自訂網路（RPC `http://127.0.0.1:8545`、chain id 28221、代幣 BOLT），以 `borg-chain dev-keys`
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

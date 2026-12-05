# 鏈 C0 規格（凍結於 C1）

> 2026-10-31。CHAIN.md §6 的 C0「規格」階段：把 C1 開工前必須定下的決定寫成可以實作、可以測試的規格。
> C1（單機開發鏈）依本文完成，驗收對照見 §8。本文與 CHAIN.md 衝突時，C1 的實作以本文為準；
> 經濟數值仍以 CHAIN.md §5.3 與 PARAMS.md 為唯一來源。

## 1. 決定摘要

| 項目 | 決定 |
|---|---|
| 程式碼來源 | Boltchain（CAFECA-IO/Boltchain，commit `d20ba76e8d72b12707f155cf9bdaedbdc7ad5ab6`）原樣放進 `chain/`，獨立的 Cargo workspace（edition 2024、toolchain 1.95）；Borg 的修改集中在 4 個掛鉤點，列在 `chain/PATCHES.md` |
| 協定模組的掛載 | 一個**協定掛鉤**介面（`borgchain_exec::hooks`）：固定地址的有狀態 precompile、進入 EVM 前的交易驗證、交易後紀錄、區塊開頭（每期結算）。沒有安裝掛鉤時與上游行為完全相同 |
| 協定狀態放哪裡 | 全部存在協定地址 `0x…b046` 的 storage：自然進入狀態根、歷史與證明，不必另外設計承諾方式 |
| 介面 | Solidity ABI（`IBorgProtocol`，§5）：錢包、合約、ethers/viem 都能直接呼叫；讀取用 `eth_call` |
| 原生代幣 | nanite，18 位小數；身體以 micro-nanite（10⁻⁶）計，1 micro-nanite = 10¹² wei |
| 時間單位 | 紀元（epoch）。正式網路 1 紀元 = 14,400 區塊 × 6 秒 = 1 天；開發鏈可設任意長度（測試用 2–4 區塊） |
| chain id | 開發鏈 28221（只在開發使用；公開測試網前另行登記並查核 chainlist） |
| 手續費 | 沿用 Boltchain 的 EIP-1559 與最低基本費 10⁷ wei；登記、啟動、錨定是**免費系統交易**（每身份每紀元 `account.free_tx` 筆，§6.5） |
| 冪等鍵 | 交易 calldata 尾端 `"BORGIDEM" ‖ key(32 bytes)`；協定在 `tx.idem_ttl` 紀元內拒絕重複並回傳第一筆的交易雜湊（§6.4） |
| 主人身分 | 發行者簽章的主人憑證（綁定 chain id、drone、主人地址、nullifier）；開發鏈用公開的開發發行者金鑰 |
| Vinculum 與 git | 以 SHA-256 定址（CID），refs 同時記本地 git oid 與 CID；SHA-1 的 git 倉庫經 `git-remote-borg` 轉換（§10） |

## 2. 程式碼來源與上游合併

- `chain/` 是 Boltchain 的完整副本（不含 `.git`、`.github`），`chain/UPSTREAM.md` 記錄來源 commit。上游的 CI 不在 Borg 執行；Borg 的 CI 另有 chain 工作（§11）。
- Borg 自己的程式放在新的 crate：`chain/crates/borg-protocol`（協定模組）與 `chain/crates/borg-node`（`borg-chain` 執行檔）。
- 對上游檔案的修改只有 `chain/PATCHES.md` 列出的部分，每處都標註 `Borg patch`；合併上游時只需要重新套用這幾處。
- 上游的全部測試在套用修改後仍須通過（ADR 0002 禁止自訂交易類型與 precompile；Borg 依 CHAIN.md §2 的「帳戶改為協定原生」刻意偏離這一條，但只透過掛鉤、預設不啟用）。
- 建置需要 cmake 與 C++ 編譯器（上游的 RandomX）；macOS：`brew install cmake`。

## 3. 鏈參數

| 參數 | 正式網路 | 開發鏈（`borg-chain genesis` 預設） |
|---|---|---|
| chain id | 待登記 | 28221 |
| 區塊時間 | 6 秒 | `--slot-seconds`（預設 6），`devnet --block-time` |
| 紀元長度 | 14,400 區塊（1 天） | `--epoch-slots`（預設 14,400） |
| 原生代幣 | nanite（18 位小數） | 同左 |
| 最低基本費 | 10⁷ wei / gas | 同左 |
| 平台 | 平台多簽（C4） | Hardhat #0 `0xf39f…2266`（公開金鑰），創世時 10 億 nanite |
| 主人憑證發行者 | 正式發行者（C2：零知識憑證 precompile） | Hardhat #1 `0x7099…79c8`（公開金鑰） |
| Locutus 免費模式 `locutus.free` | 0 | 1（`--no-free-locutus` 關閉） |

開發鏈的創世檔以 Boltchain 的 `genesis/dev.json` 為範本（開發驗證者、Hardhat #0–#2 的資金），加上協定地址的初始 storage（平台、發行者、參數覆寫）。協定帳戶 nonce = 1、code = `0xfe`：nonce 讓它永遠不會被 EIP-161 當成空帳戶清除；code 只是讓檢查 `extcodesize` 的合約可以呼叫。

## 4. 協定掛鉤（`borgchain_exec::hooks`）

```rust
pub trait ProtocolHooks: Send + Sync + Debug {
    fn address(&self) -> Address;                                            // precompile 地址
    fn call(&self, s: &mut dyn StateAccess, c: &CallInfo) -> CallResult;     // precompile
    fn validate_tx(&self, s: &mut dyn StateAccess, tx: &TxInfo) -> Result<TxClass, String>;
    fn after_tx(&self, s: &mut dyn StateAccess, tx: &TxInfo, class: TxClass, success: bool) -> Result<(), String>;
    fn begin_block(&self, s: &mut dyn StateAccess, number: u64, timestamp: u64, epoch_slots: u64) -> Result<(), String>;
}
```

| 掛鉤 | 呼叫的地方 | 狀態存取 |
|---|---|---|
| `call` | 每個 EVM（區塊執行、`eth_call`、`eth_estimateGas`、view call）的 precompile provider `BorgPrecompiles` | EVM journal：隨呼叫一起回滾 |
| `validate_tx` | 交易池收單（對最新狀態，唯讀）與區塊執行（交易進入 EVM 前） | 區塊狀態／唯讀 |
| `after_tx` | 區塊執行，每筆交易之後 | 區塊狀態 |
| `begin_block` | 區塊執行，系統呼叫之後、第一筆交易之前 | 區塊狀態 |

- `validate_tx` 回傳錯誤時，交易池拒收（`protocol: …`），區塊建造時視為永久無效、移出交易池。
- `TxClass { free }`：只有 fee cap 為 0 的交易能被判為免費；免費交易在該筆交易的 EVM 環境把 gas price 與 base fee 設為 0。
- precompile 只接受 `CALL` 與 `STATICCALL`：`DELEGATECALL`／`CALLCODE` 會讓呼叫者變成別人，一律回滾。不收 value；`STATICCALL` 中的寫入回滾。

## 5. 介面（`IBorgProtocol`，地址 `0x000000000000000000000000000000000000b046`）

```solidity
interface IBorgProtocol {
    // 帳戶與主人登錄（CHAIN.md §4.3）
    function register(address owner, bytes32 nullifier, bytes credential, bytes nodeId) external;   // 免費
    function activate() external;                                                                  // 免費
    function setController(address controller) external;
    function setLimits(address drone, uint256 perTx, uint256 daily) external;
    function transferFrom(address drone, address to, uint256 amount) external;                     // 控制者
    function anchor(bytes32 head, uint64 events) external;                                         // 免費
    function reassignOwner(address drone, address newOwner, bytes32 nullifier, bytes credential) external; // 平台
    // 指令
    function publishDirective(uint8 kind, address drone, uint64 version, string text) external;
    function revokeDirective(uint8 kind, address drone) external;
    // 參數（平台）
    function setParam(string name, uint256 value) external;
    // LocutusRegistry（最小版）
    function registerLocutus(string endpoint, bool isPrivate, bool vision) external;
    function setModel(string model, uint256 inputPrice, uint256 cachedPrice, uint256 outputPrice, uint64 cacheTtl) external;
    // 讀取
    function accountOf(address account) external view returns (uint8 kind, uint8 status, uint64 ownerId, address owner,
        address controller, uint64 activatedEpoch, uint256 debt, uint256 floor, bytes32 anchorHead, uint64 anchorEvents);
    function limitsOf(address drone) external view returns (uint256 perTx, uint256 daily, uint256 spentThisEpoch);
    function param(string name) external view returns (uint256);
    function directive(uint8 kind, address drone) external view returns (uint64 version, uint64 blockNumber, string text);
    function epoch() external view returns (uint64 current, uint64 slots);
    function idemTx(address sender, bytes32 key) external view returns (bytes32 txHash);
    function ownerIdOf(address owner) external view returns (uint64 ownerId);
    function roles() external view returns (address platform, address issuer);
    function locutusCount() external view returns (uint256);
    function locutusAt(uint256 index) external view returns (address operator, string endpoint, bool isPrivate, bool vision, uint256 models);
    function modelAt(address operator, uint256 index) external view returns (string model, uint256 inputPrice,
        uint256 cachedPrice, uint256 outputPrice, uint64 cacheTtl);
    function burned() external view returns (uint256);

    event Registered(address indexed drone, uint64 ownerId);
    event Activated(address indexed drone, uint64 epoch);
    event Anchored(address indexed drone, bytes32 head, uint64 events);
    event DirectivePublished(uint8 kind, address indexed drone, uint64 version);
}
```

### 5.1 列舉

| 欄位 | 值 |
|---|---|
| `kind`（帳戶） | 0 無（一般 Ethereum 帳戶）、1 drone、2 人類（主人登錄時自動建立） |
| `status` | 0 無、1 已登記、2 已啟動、3 死亡（最終）、4 凍結 |
| 指令 `kind` | 0 平台（`drone` = 0）、1 主人（每個 drone 一份） |

### 5.2 金額與時間

金額一律以 wei 表示（1 nanite = 10¹⁸ wei）。`regen.maturation`、`account.floor_decay`、`tx.idem_ttl` 以紀元計；`account.free_tx` 是每紀元的筆數。

### 5.3 錯誤

回滾資料是標準的 `Error(string)`，`eth_call` 的錯誤 `data` 可以直接解碼（例如 `transfer floor: …`、`only the platform sets parameters`）。進入 EVM 前被拒的交易，在 `eth_sendRawTransaction` 就回傳 `protocol: <原因>`。

### 5.4 gas（暫定）

讀取 2,000 + 每 32 位元組輸入 625；寫入 25,000 起、登記 60,000，字串與位元組每 32 位元組 5,000。C4 前依實測重訂。

## 6. 規則

### 6.1 帳戶與主人登錄

- 任何未登記的 Ethereum 帳戶都是一般帳戶（人類帳戶），可以用 MetaMask 等錢包照常交易，協定不加任何限制。
- `register`：呼叫者是新 drone（drone 自己的金鑰，也是 libp2p 節點金鑰）。主人憑證是發行者對下列摘要的 secp256k1 簽章（65 bytes，v = 27/28）：

  ```
  keccak256("borg-owner-credential" ‖ uint256(chainId) ‖ drone ‖ owner ‖ nullifier)
  ```

  憑證綁定 drone，別人拿不走；`owner = 0` 表示無主（憑證仍由發行者簽，C2 起改為宿主憑證）。
- 主人自動登錄：nullifier 第一次出現時配發主人編號（從 1 起），綁定主人地址並把該地址標為人類帳戶；同一 nullifier 再次出現得到同一個編號（地址必須相同）。
- 控制者只能是**登錄上的現任主人**；`reassignOwner`（平台）改派後，舊主人的控制立即失效（控制者與主人設定的花費上限一併清除）。

### 6.2 交易驗證（進入 EVM 前，依序）

1. **冪等鍵**：calldata 尾端有 `BORGIDEM ‖ key`，且 `(sender, key)` 在 `tx.idem_ttl` 紀元內用過 → 拒絕：`duplicate idempotency key; original transaction 0x…`。
2. **狀態**（只對 drone）：死亡 → 一律拒絕；凍結 → 除了 `anchor` 都拒絕。
3. **負債**：有負債時拒絕任何 value > 0 的交易。
4. **轉出下限**：`balance − (gas_limit × max_fee + value) ≥ floor`（交易能花掉的最大值）。免費系統交易花不到錢，不受下限限制。
5. **花費上限**：value ≤ 每筆上限；本紀元已花 + value ≤ 每紀元上限。平台與主人各設一組，取較低者（0 = 不限）。控制者以自己的帳戶送出 `transferFrom`，不受 drone 的上限限制，但受下限限制。
6. **免費配額**（§6.5）。

### 6.3 轉出下限（CHAIN.md §4.8）

```
k = 目前紀元 − 啟動紀元；m = regen.maturation；d = account.floor_decay；M = account.min_balance
floor = M                     （k < m，成熟期）
      = M × (d − (k − m)) / d （m ≤ k < m + d）
      = 0                     （之後）
```

只對已啟動的 drone 生效。

### 6.4 冪等鍵

- Kernel 的每個跨越邊界的動作都帶冪等鍵（PLAN §3.2）；`RpcChain` 送出前先以 `idemTx(self, key)` 查詢，用過就直接取回第一筆的收據並標記 `duplicate`，不再送出；送出時被拒（競態）也從錯誤訊息取回原交易雜湊。
- 協定在交易執行後記錄 `(sender, key) → (tx hash, 紀元)`，即使交易回滾也記錄（「回傳第一筆的結果」）。過期的鍵視為不存在（實體修剪在 C2）。

### 6.5 免費系統交易

`register`（未登記的帳戶）、`activate` 與 `anchor`（drone）在 fee cap = 0、value = 0、gas ≤ 1,000,000 時免費，每身份每紀元最多 `account.free_tx` 筆（預設 50）。超過配額的零費用交易被拒（`fee too low`），可以改付費送出。

### 6.6 指令

平台指令只有平台能發布、撤銷；主人指令只有該 drone 登錄上的現任主人能發布、撤銷。版本嚴格遞增，撤銷後也不能重用舊版本號。內容 ≤ 64 KiB，原文存在鏈上（C2 起改為 IPFS CID ＋雜湊）。

### 6.7 再生（CHAIN.md §4.8）

- `activate()`：需要已登記、尚未啟動，且鏈上有有效的平台指令；記下啟動紀元，加入結算名單。
- 每紀元第一個區塊結算上一紀元。沒有有效平台指令時整期不收費、不判死亡。
- 對每個已啟動的 drone：上一紀元仍在成熟期（`上一紀元 − 啟動紀元 < regen.maturation`）就跳過；否則先以餘額償還負債，再扣 `regen.fee`（不足的部分記為負債），扣除的 nanite 全部銷毀（`burned()` 累計）。
- 結算後負債 > `regen.death_line`（預設 3 × `regen.fee` = 144）即死亡：最終狀態，任何交易都被拒，餘額永久鎖定。

### 6.8 參數（`Params`）

只有平台能改；沒設定的參數跟著預設公式走，所以改 `regen.fee` 會帶動所有連動的預設值，明確設定過的值則不再跟著變。

| 參數 | 預設 |
|---|---|
| `regen.fee` | 48 nanite |
| `regen.maturation` | 14 紀元 |
| `regen.maturation_credit` | 3 × `regen.fee` |
| `regen.death_line` | 3 × `regen.fee` |
| `account.min_balance` | `regen.maturation` × `regen.fee` |
| `account.floor_decay` | 28 紀元 |
| `account.free_tx` | 50 筆／紀元 |
| `tx.idem_ttl` | 30 紀元 |
| `commission.free_below` | 1 × `regen.fee` |
| `jury.bond` | 1 × `regen.fee` |
| `locutus.stake` | 30 × `regen.fee` |
| `locutus.free` | 0（開發鏈創世設 1） |

### 6.9 LocutusRegistry（最小版）

任何帳戶都能登記端點（`http(s)://…` 的 OpenAI 相容端點，或 libp2p 位址）與模型、價格（快取讀取價不得高於一般輸入價）。`locutus.free = 1` 時不需質押、不收費，drone 直接使用；否則只能登記私有 Locutus（公開 Locutus 的質押與推論通道在 C2）。

## 7. 身體的鏈介面（凍結）

`crates/borg-chain` 的 `Chain` 介面不變：

```rust
pub trait Chain: Send {
    fn height(&self) -> u64;
    fn account(&self, addr: &str) -> Option<Account>;
    fn submit(&mut self, tx: Tx, now_s: u64) -> Result<Receipt, ChainError>;   // 冪等鍵重送回傳第一次的收據
    fn directive(&self, kind: DirectiveKind, drone: Option<&str>) -> Option<DirectiveRecord>;
}
```

`TxKind` 新增 `RegisterSelf { owner, nullifier, credential, node_id }`、`Activate`、`SetController`。實作有兩個：

| 實作 | 用途 |
|---|---|
| `MockChain` | 單元測試與不需要鏈的開發 |
| `RpcChain` | BorgChain 節點（JSON-RPC）：讀取是對 precompile 的 `eth_call`，寫入是以 drone 金鑰簽署的 EIP-1559 交易（ABI、RLP、簽章都在 `borg-chain` 內手寫，Kernel 不必引入 alloy）；`register`／`activate`／`anchor` 先送免費交易，配額用完改付費 |

### 7.1 地址與 ID

在開發鏈上 drone 的 ID 就是它的地址（drone 金鑰 = 帳戶金鑰 = libp2p 節點金鑰）。

### 7.2 `droned init --chain devnet --chain-url <url>`

每一步都可重跑：沒有平台指令就以開發平台金鑰發布開發用平台指令 → 以開發發行者金鑰簽主人憑證（nullifier = `keccak("borg-dev-owner:" ‖ 主人地址)`）→ drone 自己登記（免費）→ 平台撥 100 nanite → `activate()`（免費）。`droned run` 在開發鏈的 Locutus 免費模式下，自動加入 `LocutusRegistry` 上公開、HTTP 端點的 Locutus。

## 8. C1 驗收對照

| CHAIN.md §6 C1 驗收項目 | 測試 |
|---|---|
| 身體能建立並登記帳戶、讀取指令 | `chain/crates/borg-node/tests/c1.rs` `drone_lifecycle`、`directive_registry`；身體端 `crates/borg-bin/tests/devnet.rs` |
| `activate()` 後每次結算扣再生費；結算後餘額低於 −144 死亡 | `drone_lifecycle` |
| 人類帳戶可以送 MetaMask 簽署的一般交易 | `human_account_uses_ordinary_transactions`（EIP-1559 原始交易經 `eth_sendRawTransaction`、`eth_estimateGas` = 21,000） |
| 成熟期內轉出後低於 672 被拒，之後 28 天線性降低 | `drone_lifecycle`、`floor_reaches_zero_after_decay` |
| 主人設為控制者後可以轉出；改派後舊主人立即失去控制 | `drone_lifecycle` |
| `regen.fee` 改為 60 時，`account.min_balance`、`commission.free_below`、`jury.bond` 的預設值跟著改變 | `params_follow_regen_fee` |
| Locutus 可以登記並宣告模型與價格 | `locutus_registry` |
| 開發鏈免費模式下 drone 能經 Locutus 思考 | `crates/borg-bin/tests/devnet.rs`（`droned` 從鏈上找到 Locutus、完成任務） |
| （附帶）冪等鍵、花費上限、免費配額、precompile 呼叫規則 | `idempotency_limits_and_quota`、`precompile_call_rules`；`devnet.rs` 的錨定重送 |

## 9. 評估工具組（`borg-eval`）

同一組任務在不同的 Locutus 端點或 GGUF 模型上執行，比較：

| 指標 | 定義 |
|---|---|
| 成功率 | Kernel 回報 success **且**任務的檢查指令通過 |
| 平均步數 | 每題的步數 |
| 格式錯誤率 | 無法解析為行動格式的回覆 ÷ 回覆數（裁決請求不計） |
| 繁中純度 | 1 − 簡體專用字 ÷ 中文字數（簡體專用字表排除繁簡通用字） |
| 延遲、token | 回覆時間中位數；Kernel 重算的輸入／輸出 token |

任務是 `eval/tasks/*.toml`（請求、放進工作目錄的檔案、`sh -c` 檢查指令）；每題都有參考解答測試，保證檢查指令與題目一致。任務在乾淨的開發環境中由真正的 Kernel 執行。用法：

```sh
cargo run --release -p borg-eval -- --tasks eval/tasks \
  --locutus qwen7b=http://127.0.0.1:11434/v1#qwen2.5:7b \
  --locutus other=http://127.0.0.1:8080/v1#model --repeat 3 --out eval-out
# GGUF：cargo run --release -p borg-eval --features metal -- --gguf llama1b=/path/model.gguf …
```

輸出 `eval-out/report.md` 與 `runs.json`。M0 的模型選定（繁體中文純度、行動格式遵守率、shell 題）以這份報告為依據。第一次以真實模型（雲端 CPU 上的 0.5B、1B GGUF）執行的基線見 `docs/eval/2026-10-31-cloud-cpu-small-models.md`。

## 10. Vinculum 與 git 的雜湊（實驗結果）

以 git 2.43 實測：

| 情境 | 結果 |
|---|---|
| SHA-256 倉庫（`git init --object-format=sha256`）本地操作 | 正常 |
| SHA-256 → SHA-1 遠端 push | 失敗（mismatched algorithms） |
| `extensions.compatObjectFormat`（雙雜湊） | 2.43 不支援 |
| SHA-256 → SHA-256 push，預設協定 | 協商失敗，對方沒有任何 commit |
| SHA-256 → SHA-256 push，`push.negotiate=false` 或 `protocol.version=0` | 正常 |

決定：Vinculum 以 SHA-256（CID）定址物件；ref 同時記錄本地 git oid 與 CID；`git-remote-borg` 在兩者之間轉換，人類的 SHA-1 倉庫照常使用。drone 自己的倉庫用 SHA-256，推送時固定 `push.negotiate=false`。

## 11. 建置與 CI

```sh
cd chain
cargo build --release -p borg-node          # 產生 target/release/borg-chain
./target/release/borg-chain genesis --out borg-dev.json --epoch-slots 14400
./target/release/borg-chain devnet --genesis borg-dev.json --datadir data/borg-dev --rpc 127.0.0.1:8545 --block-time 1
./target/release/borg-chain dev-keys        # 開發平台與發行者的公開金鑰
cargo test --workspace                      # 上游測試＋C1 驗收
```

CI 的 `chain` 工作執行 `chain/` 的全部測試，並以 `BORG_CHAIN_BIN` 執行身體端的 `devnet.rs`。

## 12. 尚未完成

C1 範圍內未完成、需要其他工作的項目：

| 項目 | 狀態 |
|---|---|
| ERC-1271 帳戶墊片合約（經 precompile 查協定狀態） | 未做；需要 solc（Boltchain 以 npm 的 solc 0.8.30 建置合約），排在 C1.5 前 |
| 量測前沿檢查的每身份用量、校準 `frontier.subsidy_cap` | 前沿檢查在 M5；開發鏈已可承載量測 |
| IPFS | 沿用 Boltchain 的 IPFS（gossipsub＋Bitswap，區塊與狀態）；`devnet` 不加 `--no-p2p` 時啟用。Vinculum 物件在 C1.5 |

留到 C2 的部分：

- 推論通道（`InferChannel`）、Locutus 質押、`maturation_credit` 的預支。
- 冪等鍵過期的實體修剪、結算名單移除已死亡的 drone（目前只略過）。
- 合約內部移動的 value（例如透過合約轉出）尚未套用下限與上限：C1 只檢查交易本身的 value 與 gas。
- 指令原文改存 IPFS、簽章驗證；主人憑證改為零知識憑證 precompile；封禁與限速；設備上限。
- 結算失敗時延後補算（CHAIN.md §4.6）、身份獎勵與發行。
- 結算在區塊開頭執行、不產生事件日誌；若需要索引，C2 加上結算紀錄的查詢方法。

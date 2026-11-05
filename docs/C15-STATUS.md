# 鏈 C1.5 Vinculum 進度

> 對照 `docs/design/CHAIN.md` §4.5、§6 的 C1.5 列。「✅」有自動化測試；「◐」部分完成；「⏳」尚未開始。
> 2026-11-05 開始，第 3 階段（`docs/PHASE-3-PLAN.md`）的主線。

## 驗收項目

| 項目 | 狀態 | 測試 |
|---|---|---|
| 人類以一般 git 工具 clone、commit、push | ✅ | `borg-vinculum/tests/git.rs`：SHA-1 倉庫 push（含 1.5 MB 檔案與附註標籤）→ clone 到 SHA-1（commit id 相同、`git fsck --strict` 通過）與 SHA-256 倉庫 → 從 SHA-256 clone 繼續 commit、push → SHA-1 倉庫 `pull --ff-only` 拿到同樣的 commit id |
| drone 建立私人基因組倉庫，另一台機器 clone 轉生 | ✅ | `borg-bin/tests/genome.rs`：`droned` 的 `genome::push`（第一次建立倉庫，免費系統交易）、修改後再推、另一個根目錄以 drone 金鑰與基因組金鑰 `genome::clone`，內容與 commit 相同，轉生後繼續推送；錯的基因組金鑰讀不到 |
| 另一個帳戶登記同一段歷史被拒 | ✅ | `chain/crates/borg-node/tests/c15.rs` `genome_history_belongs_to_one_account`；`git.rs` 以另一隻 drone 對同一個第一個 commit 建立基因組倉庫被拒 |
| 搶先提交被拒 | ✅ | `c15.rs` `front_running_a_revealed_unit_is_refused`：誠實者先 `promise`，觀察者在內容公開後複製、承諾並先 `claim`，誠實者以較早的承諾取回；觀察者之後的 claim 被拒；承諾與 claim 不能在同一個區塊 |
| 4 個驗證者的測試網上，簽了回執卻不收錄的出塊者被罰沒 | ⏳ | 需要多驗證者共識與 gossipsub 回執，下一步 |
| 信標在任一驗證者離線時仍能產生 | ⏳ | 門檻 BLS 信標，下一步 |

## 完成的部分

- **協定狀態**（`chain/crates/borg-protocol/src/vinculum.rs`，precompile 的 `IBorgProtocol` 加上 Vinculum 呼叫）：
  - 倉庫：id 為 `keccak256(擁有者 ‖ 名稱)`；種類（基因組、套件、資料集、模型、程式碼）、公開或私人、授權、維護者。
  - refs：最新推送清單（manifest）的摘要，以 compare-and-swap 更新（同時推送不會互相覆蓋）；公開倉庫另外記錄每個 ref → commit。
  - 公開倉庫的 commit 中繼資料（倉庫、作者、區塊），給之後的結算使用；私人倉庫只記錄清單摘要。
  - 基因組：第一個 commit 綁定一個帳戶，它的 tree 必須是平台以 `addSeed` 登記的種子；每隻 drone 一個；只有 drone 有；必須是私人倉庫；沒有維護者。
  - 兩段式提交：`promise(keccak256(單元 ‖ 貢獻者))`、`claim(倉庫, 單元, commit)`；單元屬於最早承諾的貢獻者。
  - drone 的 `createRepo`、`setRefs`、`promise`、`claim` 計入每日免費配額（CHAIN §4.3）。
- **物件**：git SHA-256 物件就是 IPFS 區塊，CID 為 `CIDv1(raw, sha2-256(物件))`，任何人都能用 commit 檢查區塊。
  開發節點以 `bolt_hostBlocks`／`bolt_getBlocks` 保存在 `<datadir>/objects/`（`borg-node/src/objects.rs`），每個區塊對照 CID 檢查。
  對上游的修改只有 `devnet.rs` 的 `DevnetArgs.host`（`PATCHES.md`）。
- **`git-remote-borg`**（`crates/borg-vinculum`）：`borg://<擁有者>/<名稱>`。
  - SHA-1 ↔ SHA-256：只替換物件內的 id（tree 項目、commit 的 tree／parent、tag 的 object），其餘逐位元組保留，所以 SHA-1 倉庫拿回的 commit id 與推送時相同。宣告 `object-format`，SHA-256 倉庫也能直接用。
  - 公開倉庫：每個物件一個區塊；每次推送一個清單區塊（完整 refs 的兩種 id、這次新增物件的 `[sha256, sha1]` 對照、大於 1 MiB 的物件分塊、上一個清單），SHA-1 倉庫不必重算整段歷史。
  - 私人倉庫（整包加密）：每次推送一個 git bundle，以倉庫金鑰（ChaCha20-Poly1305）加密後分塊；清單也加密；協定只記錄清單摘要。區塊 id 是隨機 nonce 密文的摘要，外人無法以已知檔案比對（取代設計中的 HMAC 物件 ID）。
  - 快轉檢查、`fetch first`、刪除 ref、第一次推送時建立倉庫（`borg.kind`、`borg.private`、`borg.license`）。
- **drone 的基因組**（`crates/borg-bin/src/genome.rs`）：`<root>/drone` 是 git 倉庫，第一個 commit 是為這隻 drone 實例化的種子（種子的 tree、訊息寫出 drone 地址）；`droned genome push`、`droned genome clone`（轉生）。基因組金鑰與 drone 金鑰分開，放在 `state/keys/genome.key`。`droned init --chain devnet` 會以開發平台金鑰登記種子。

## 尚未完成

- 收錄保證（回執、罰沒）與門檻 BLS 信標：需要多驗證者網路，C1.5 的下一步。
- 基因組金鑰的門檻託管（平台＋2 位信標抽出的驗證者，3 取 2）：等信標。
- 私人倉庫每 100 個區塊批次更新 refs（避免暴露作息）：目前每次推送都更新。
- `Assimilation` 的合併 commit 當作基因組的第一個 commit：C2。
- 推送前的隱私掃描、危險知識檢查、`tw-term-check`：M3。
- 人類帳戶的 ERC-1271 簽章：目前以交易簽章代表作者。
- 公開網路上的物件保存（儲存服務與 Bitswap）：開發節點只存在本機。
- 子模組（gitlink）不支援。

## 已知限制

- 私人倉庫綁定物件格式（SHA-1 推送的基因組只能 clone 到 SHA-1 倉庫）；drone 一律使用同一種格式。
- 清單一個區塊最多 1 MiB；新增超過 4000 個物件時，對照表移到額外的區塊。

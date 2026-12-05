# 鏈 C1.5 Vinculum 進度

> 對照 `docs/design/CHAIN.md` §4.5、§6 的 C1.5 列。「✅」有自動化測試；「◐」部分完成；「⏳」尚未開始。
> 2026-11-05 開始（第二批：信標、收錄保證），第 3 階段（`docs/PHASE-3-PLAN.md`）的主線。

## 驗收項目

| 項目 | 狀態 | 測試 |
|---|---|---|
| 人類以一般 git 工具 clone、commit、push | ✅ | `borg-vinculum/tests/git.rs`：SHA-1 倉庫 push（含 1.5 MB 檔案與附註標籤）→ clone 到 SHA-1（commit id 相同、`git fsck --strict` 通過）與 SHA-256 倉庫 → 從 SHA-256 clone 繼續 commit、push → SHA-1 倉庫 `pull --ff-only` 拿到同樣的 commit id |
| drone 建立私人基因組倉庫，另一台機器 clone 轉生 | ✅ | `borg-bin/tests/genome.rs`：`droned` 的 `genome::push`（第一次建立倉庫，免費系統交易）、修改後再推、另一個根目錄以 drone 金鑰與基因組金鑰 `genome::clone`，內容與 commit 相同，轉生後繼續推送；錯的基因組金鑰讀不到 |
| 另一個帳戶登記同一段歷史被拒 | ✅ | `chain/crates/borg-node/tests/c15.rs` `genome_history_belongs_to_one_account`；`git.rs` 以另一隻 drone 對同一個第一個 commit 建立基因組倉庫被拒 |
| 搶先提交被拒 | ✅ | `c15.rs` `front_running_a_revealed_unit_is_refused`：誠實者先 `promise`，觀察者在內容公開後複製、承諾並先 `claim`，誠實者以較早的承諾取回；觀察者之後的 claim 被拒；承諾與 claim 不能在同一個區塊 |
| 4 個驗證者的測試網上，簽了回執卻不收錄的出塊者被罰沒 | ✅（罰沒質押等 C2；過失公開記錄） | `borg-node/tests/c15_validators.rs` `validators_that_receipt_but_omit_are_reported_by_their_peers_sidecars`：4 個 HotStuff 驗證者（libp2p、同一個行程）各帶 Borg 擴充，都簽了回執之後把交易從自己的交易池拿掉；視窗過後各節點的擴充自動送出 `reportOmission`，協定對簽了回執、又出過有空間區塊的驗證者記過失，每人只記一次。以下是先前的協定層測試： `c15.rs` `validators_that_receipted_but_omitted_a_submission_are_faulted`：4 個驗證者輪流出塊，2 位簽了回執；視窗過後檢舉，只有「簽了回執、之後出的區塊還有空間」的那一位記一次過失；回執不足三分之一、非驗證者的回執、非 Vinculum 交易、同一個 nonce 被別的交易用掉，都不成立；同一件只記一次。引導驗證者沒有質押，過失公開記錄（`faults`），罰沒質押等 C2；回執目前由 `borg-chain receipt-sign` 簽，驗證者節點自動簽回執並以 gossipsub 交換尚未接上 |
| 信標在任一驗證者離線時仍能產生 | ✅（分片由驗證者自動送出：`four_validators_exchange_receipts_and_produce_the_beacon_by_themselves`） | `c15.rs` `beacon_survives_an_offline_member`：門檻 BLS（4 取 3），成員 3 離線時由 1、2、4 產生，任何 3 人的組合結果相同；未來紀元、別人的分片、別的紀元、重複的分片都被拒；抽籤用兩個紀元前的信標，沒有就拒絕。`borg-protocol` 單元測試另外驗證 2 份分片不夠 |

## 完成的部分

- **協定狀態**（`chain/crates/borg-protocol/src/vinculum.rs`，precompile 的 `IBorgProtocol` 加上 Vinculum 呼叫）：
  - 倉庫：id 為 `keccak256(擁有者 ‖ 名稱)`；種類（基因組、套件、資料集、模型、程式碼）、公開或私人、授權、維護者。
  - refs：最新推送清單（manifest）的摘要，以 compare-and-swap 更新（同時推送不會互相覆蓋）；公開倉庫另外記錄每個 ref → commit。
  - 公開倉庫的 commit 中繼資料（倉庫、作者、區塊），給之後的結算使用；私人倉庫只記錄清單摘要。
  - 基因組：第一個 commit 綁定一個帳戶，它的 tree 必須是平台以 `addSeed` 登記的種子；每隻 drone 一個；只有 drone 有；必須是私人倉庫；沒有維護者。
  - 兩段式提交：`promise(keccak256(單元 ‖ 貢獻者))`、`claim(倉庫, 單元, commit)`；單元屬於最早承諾的貢獻者。
  - drone 的 `createRepo`、`setRefs`、`promise`、`claim` 計入每日免費配額（CHAIN §4.3）。
- **物件**：git SHA-256 物件就是 IPFS 區塊，CID 為 `CIDv1(raw, sha2-256(物件))`，任何人都能用 commit 檢查區塊。
  開發節點以 `borgchain_hostBlocks`／`borgchain_getBlocks` 保存在 `<datadir>/objects/`（`borg-node/src/objects.rs`），每個區塊對照 CID 檢查。
  對上游的修改只有 `devnet.rs` 的 `DevnetArgs.host`（`PATCHES.md`）。
- **`git-remote-borg`**（`crates/borg-vinculum`）：`borg://<擁有者>/<名稱>`。
  - SHA-1 ↔ SHA-256：只替換物件內的 id（tree 項目、commit 的 tree／parent、tag 的 object），其餘逐位元組保留，所以 SHA-1 倉庫拿回的 commit id 與推送時相同。宣告 `object-format`，SHA-256 倉庫也能直接用。
  - 公開倉庫：每個物件一個區塊；每次推送一個清單區塊（完整 refs 的兩種 id、這次新增物件的 `[sha256, sha1]` 對照、大於 1 MiB 的物件分塊、上一個清單），SHA-1 倉庫不必重算整段歷史。
  - 私人倉庫（整包加密）：每次推送一個 git bundle，以倉庫金鑰（ChaCha20-Poly1305）加密後分塊；清單也加密；協定只記錄清單摘要。區塊 id 是隨機 nonce 密文的摘要，外人無法以已知檔案比對（取代設計中的 HMAC 物件 ID）。
  - 快轉檢查、`fetch first`、刪除 ref、第一次推送時建立倉庫（`borg.kind`、`borg.private`、`borg.license`）。
- **drone 的基因組**（`crates/borg-bin/src/genome.rs`）：`<root>/drone` 是 git 倉庫，第一個 commit 是為這隻 drone 實例化的種子（種子的 tree、訊息寫出 drone 地址）；`droned genome push`、`droned genome clone`（轉生）。基因組金鑰與 drone 金鑰分開，放在 `state/keys/genome.key`。`droned init --chain devnet` 會以開發平台金鑰登記種子。

- **信標**（`borg-protocol/src/beacon.rs`）：委員會持有群組金鑰的 Shamir 分片；每個紀元各成員以分片簽 `borg-beacon ‖ chain id ‖ 紀元`，以 `beaconShare` 交易送出，協定逐一驗證，收到 t 份就以 Lagrange 係數合成群組簽章（BLS 是確定性的，任何 t 份結果相同），信標 = keccak256(簽章)。分片走交易，不需要另外的 gossip 通道，任何人都能轉送。引導期由平台發牌（`borg-chain beacon-deal`、`setBeaconCommittee`）；`draw(subject, 紀元, n)` 用兩個紀元前的信標。
- **收錄保證**（`borg-protocol/src/inclusion.rs`）：協定記錄每個區塊的出塊者、gas 上限、base fee 與交易 gas 上限的總和（已用 gas 的上界，只在一定有空間時才算有空間），每筆送到協定的交易所在區塊，以及每個 (sender, nonce) 用在哪個區塊。`reportOmission(交易原文, 看到時的區塊, 回執)` 依 CHAIN §4.5 判定。上游的修改：`TxInfo.nonce`、`begin_block` 帶 `BlockInfo`。

- **回執交換**（`borg-node/src/receipts.rs`，2026-11-06）：每個驗證者一本 `ReceiptBook`。
  - Vinculum 提交進入交易池時簽回執並廣播（`BORGRCPT` 訊息）。
  - 收到別人的回執，而自己在那個區塊前就持有這筆交易時，簽同一個 S，讓回執收斂到同一個區塊。
  - 視窗過後仍未收錄、且回執達三分之一，就產生 `reportOmission`。
  - 測試 `validators_exchange_receipts_and_report_an_omission`：4 本回執簿互相廣播，從沒持有交易的驗證者也能檢舉，結果只記到該記的出塊者。
  - **多驗證者節點**（2026-11-08）：`borg-chain genesis --validators N`（保留範本的前 N 個開發驗證者，出塊收款地址改為各自的開發帳戶 `dev-keys`，並設為收錄保證的驗證者）、`borg-chain validator --account-key … [--beacon-share 序號:分片]`。
  - 擴充（`borg-node/src/sidecar.rs`）接在上游驗證者迴圈的 `Extension` 掛鉤：交易進入交易池時簽回執並在共識主題廣播；收到別人的回執時共同簽署；約每秒重讀驗證者集合與視窗、對過期未收錄的提交送出 `reportOmission`，並在本期信標未完成時送出自己的信標分片。交易以驗證者帳戶簽署、照常付費。
  - 測試：`four_validators_exchange_receipts_and_produce_the_beacon_by_themselves`（4 個節點都持有同一筆提交的 3 份以上回執、交易收錄、沒有人被記過失；設定委員會後下一期的信標由各節點自動送出的分片產生）。
- **基因組金鑰託管**（`borg-protocol/src/escrow.rs`、`borg-vinculum/src/escrow.rs`，2026-11-06）：
  - 基因組金鑰以 Shamir 2-of-3 分給平台與兩位以信標抽出的驗證者，每一份以 ECIES 加密給持有者。
  - 復原：drone 的控制者（現任主人）提出 `requestRecovery`，`escrow.delay`（預設 28,800 區塊，約 48 小時）之後，各持有者只能釋出自己那一份（重新加密給請求者）。
  - `droned` 端：`genome::escrow`。
  - **持有者自動釋出**（2026-11-08）：驗證者節點的擴充從 `RecoveryRequested` 紀錄得知復原請求，延遲期過後打開加密給自己的那一份、重新加密給請求者並送出 `releaseShare`（`escrow_holders_release_their_shares_by_themselves`：三位持有者都自動釋出，只有請求者解得開）。
  - 測試：鏈上 `genome_key_escrow_and_delayed_recovery`；本體兩份還原金鑰、只有持有者解得開。

## 尚未完成

- 社交復原（以主人指定的親友取代平台那一份）。
- 罰沒質押（C2）；以分散式金鑰產生取代平台發牌。
- 私人倉庫每 100 個區塊批次更新 refs（避免暴露作息）：目前每次推送都更新。
- `Assimilation` 的合併 commit 當作基因組的第一個 commit：C2。
- 推送前的隱私掃描、危險知識檢查（`tw-term-check` 已在 M3 做完）。
- 人類帳戶的 ERC-1271 簽章：目前以交易簽章代表作者。
- 公開網路上的物件保存（儲存服務與 Bitswap）：開發節點只存在本機。
- 子模組（gitlink）不支援。

## 已知限制

- 私人倉庫綁定物件格式（SHA-1 推送的基因組只能 clone 到 SHA-1 倉庫）；drone 一律使用同一種格式。
- 清單一個區塊最多 1 MiB；新增超過 4000 個物件時，對照表移到額外的區塊。

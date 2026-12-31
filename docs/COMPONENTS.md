# 通用元件

> 開發時先找這裡有沒有現成的元件，**有就用，不要另寫一份**。新增可共用的元件時，放進表中對應的 crate 並更新這份文件。
> 最後更新：2026-12-20

## 1. 本體（`crates/`）

| 需要做的事 | 用這個 | crate |
|---|---|---|
| 雜湊、動作、動作類別（可逆性、是否跨界） | `Hash32`、`sha256`、`sha256_parts`、`Action`、`ActionClass`、`ClassTraits` | `borg-types` |
| 記錄事件、意圖與結果、冪等鍵 | `EventLog`、`EventBody`（`Intent`／`Outcome`…）、`idempotency_key`、`verify_chain` | `borg-events` |
| 存大型內容（檔案、模型輸入） | `BlobStore` | `borg-events::blob` |
| 記錄並重建模型輸入、重播 | `record_request`、`record_reply`、`reconstruct`、`verify_inputs` | `borg-events::model` |
| **執行任何對外動作** | `Pipeline`（指令檢驗 → 裁決 → 意圖 → 執行 → 結果）、`Provider`、`Dispatcher` | `borg-exec::pipeline` |
| 解析 shell 指令 | `ShellPlan`、`parse`（tree-sitter-bash） | `borg-exec::shell` |
| 判斷 `run` 的檢驗計畫、是否唯讀 | `plan_run`、`RunPlan`、`read_only` | `borg-exec::classify` |
| 在沙箱執行程式 | `Sandbox`、`SandboxConfig`、`RunSpec`（含 `egress`） | `borg-exec::sandbox`、`runner` |
| 對外網路（網域白名單、封鎖本機位址） | `EgressProxy`、`ProxyPolicy`、`local_addresses` | `borg-exec::proxy` |
| 判定行動是否違反指令 | `Engine`、`Verdict`、`judge_plan` | `borg-directive` |
| 指令簽章、驗章、根金鑰輪替 | `sign`、`verify_platform`、`verify_owner`、`certify_rotation` | `borg-directive::sig` |
| 呼叫模型（選 Locutus、故障轉移、計費、快取） | `Pool`、`Locutus`（trait）、`LlmRequest`、`Prompt`、`Section`、`Price`、`Voucher` | `borg-llm` |
| 雇主任務用雇用通道付推論費 | `Pool::hire`（`HireChannels`）、`Pool::hire_mode`、`Channel::add_deposit` | `borg-llm::pool` |
| 遮蔽 secret | `SecretVault` | `borg-llm` |
| 新的 drone 配對加入主人（主人地址、QR code；驗證發行者的憑證） | `pair::run`、`pair::verify`、`pair::qr_text`；`droned pair` | `borg-bin::pair` |
| 驗證主人身分憑證（第 1、2 版） | `rpc::credential_signer`、`rpc::credential_expiry`、`rpc::sign_credential_v2`、`RpcChain::is_issuer` | `borg-chain` |
| 無主 drone 綁定主人 | `TxKind::ClaimOwner`（協定 `claimOwner`） | `borg-chain` |
| 重算 token 數（模型的 tokenizer ＋ 伺服器的提示詞） | `BpeTokenizer::load`（`assets/tokenizer/qwen35`）、`Tokenizer::count_chat`；沒有檔案時 `ApproxTokenizer` | `borg-llm::bpe`、`borg-llm::pool` |
| 送出前分類與路由（私有、遠端） | `route`、`Route` | `borg-llm` |
| embedding | `LlamaEmbedder`（本機）、`borg-memory::embed::Http` | `borg-llm`、`borg-memory` |
| 核對平台根地址與 drone 的連線 | `sig::platform_root`、`RpcChain::probe_chain_id`、`connect_drone` | `borg-directive`、`borg-chain`、`borg-bin` |
| 與鏈互動 | `Chain`（trait）、`MockChain`（測試）、`RpcChain`（真節點）、`Abi`、`selector` | `borg-chain` |
| 簽交易、RLP | `Tx1559`、`rlp_*`、`address_of`、`keccak` | `borg-chain` |
| `borg_*` RPC 伺服器與用戶端、簽章與角色 | `Server`、`Client`、`Auth`、`Role`、`NonceGuard` | `borg-rpc` |
| libp2p 上的 RPC | `P2pServer`、`P2pRequest` | `borg-rpc::p2p` |
| Borg 事件索引（協定事件 → drone、主人、通道、委託、雇用、案件與陪審、指令每一版、稽核錨定、Vinculum 倉庫與認領的單元、事件列表；每期累計值） | `Index`、`index::start`、`index::get`、`Index::events_of`、`Index::units` | `chain/crates/borg-node`（`index.rs`） |
| 對外的 HTTP 入口（簽章的 JSON-RPC，只收指定角色） | `Server::serve_http`、`Role::parse` | `borg-rpc` |
| 合約帳戶的簽章（ERC-1271：有角色的合約地址以 `isValidSignature` 驗） | `auth::verify_with`、`ContractSignatures`、`Server::set_contract_signatures`、`Key::sign_as`；droned 的鏈上查詢 `erc1271::ChainSignatures` | `borg-rpc`、`borg-bin` |
| 主人的參考合約帳戶（Passkey、工作階段金鑰、代送 `execute`） | `BorgOwnerAccount` | `chain/contracts/src/BorgOwnerAccount.sol` |
| 經 CAFECA 與主人對話（簽章長輪詢、訊息→主人任務、回覆、警戒） | `cafeca::run`、`cafeca::step`、`cafeca::Client`；簽章 `auth::message_in`、`Key::sign_in` | `borg-bin::cafeca`、`borg-rpc` |
| drone 向 AIHub 自助開通 API 金鑰（EIP-4361 登入、金鑰檔、餘額） | `aihub::ensure_key`、`aihub::provision`、`aihub::Client`（`borg-bin`）；簽章 `borg_locutus::proto::personal_sign` | `borg-bin::aihub`、`borg-locutus` |
| 解析模型的行動 | `ModelAction`、`action_schema` | `borg-mind::action` |
| 經驗條目（試用、升級、期限、重測、上下文段落） | `experience::Entry`、`context_section` | `borg-mind::experience` |
| 上下文預算：token 估算、標頭截斷、歷史壓縮、找出用過的工具 | `context::Budget`、`estimate_tokens`、`fit_header`、`compress_history`、`tools_used`、`clip_middle` | `borg-mind::context` |
| 認知循環的階段：說明、回覆解析、可行性的 EV 決定、取出指令、目標與計畫段落 | `stages::decide`、`parse_*`、`commands`、`plan_section`、`is_simple` | `borg-mind::stages` |
| 驗收檢查的規則：驗收項目、恆真檢查、降級、清單紀錄與上下文 | `acceptance::Item`、`Record`、`problems`、`trivial`、`degrade`、`salvage` | `borg-mind::acceptance` |
| 生存監視器：等級、三區餘額、冬眠、¼ Kelly、標頭 | `survival::assess`、`zones`、`kelly_fraction`、`header` | `borg-mind::survival` |
| 財務反思的對帳規則：來源歸戶、撥款與提領分開、建議、報告 | `finance::reflect`、`render`、`origin_of`、`Period`、`Report` | `borg-mind::finance` |
| 成熟期入門練習（依帳戶與當期產生題目與檢查） | `starter::exercises`、`find`、`brief` | `borg-mind::starter` |
| 雇用的規則：雇主任務的交辦者、接受與否、每日工作報告 | `hire::is_employer`、`employer_of`、`net_daily`、`decide`、`report`、`Offer` | `borg-mind::hire` |
| 委託的規則：說明格式、手續費、EV、¼ Kelly、可行性判斷、工作任務、交接檔 | `commission::Spec`、`fee`、`ev`、`kelly_stake`、`decide`、`Offer`、`PostRequest`、`Note` | `borg-mind::commission` |
| 陪審的規則：案件檔、結論格式、近似重複、標準檢查的報告、任務請求 | `jury::Case`、`Closed`、`parse_verdict`、`similarity`、`nearest`、`request`、`JURY_FROM` | `borg-mind::jury` |
| 訓練資料單元：格式、排除規則、模板鍵、前沿判定、標準問法與改寫 | `unit::Unit`、`exclusions`、`template_key`、`frontier_kind` | `borg-mind::unit` |
| 隱私掃描：個資樣式、秘密、照抄主人資料（遮蔽後回報） | `privacy::scan`、`Sources`、`explain` | `borg-mind::privacy` |
| 卡關階梯：依做過的動作算出下一階 | `ladder::next_rung`、`AVAILABLE` | `borg-mind::ladder` |
| 遠期想像：後果表的解析、時間係數、長期項（種子價格、上限） | `foresight::parse`、`evaluate`、`Prices` | `borg-mind::foresight` |
| 互動記憶與姿態：紀錄的累計與減半、三步規則、曝險上限、準則中的數值 | `peers::Peers`、`stance`、`exposure_limit`、`creed_number` | `borg-mind::peers` |
| 學習議程：議程與練習題的格式、pass@3 評估、下一題 | `learning::Agenda`、`Exercise`、`assess`、`next_exercise` | `borg-mind::learning` |
| 主張分級：解析標記、檢查實測證據、沒讀過的網址、verified 頁 | `claims::parse`、`invalid`、`unread_urls`、`verified_ok`、`only_measured` | `borg-mind::claims` |
| 教訓路由、同類錯誤的鍵、自動升級、提案與登錄簿頁面 | `lessons::route_lesson`、`key`、`escalations`、`trigger`、`proposal_markdown`、`errata_page` | `borg-mind::lessons` |
| 子任務說明與摘要消毒（不可信資料） | `delegate::child_brief`、`parse_summary`、`sanitize`、`wrap` | `borg-mind::delegate` |
| playbook 比對與待辦 | `Playbook`、`select` | `borg-mind::playbook` |
| 任務自檢、繼續／轉向／放棄的決定 | `Monitor`、`Signal`、`decide`、`Calibration`、`Handoff` | `borg-mind::selfcheck` |
| 記憶與知識的檢索 | `Index`（FTS5＋embedding）、`Page`、`Hit` | `borg-memory` |
| knowledge 的真值維護：過期、標記錯誤並傳播到下游、矛盾偵測 | `truth::expire`、`mark`、`contradictions`、`set_status`、`facts` | `borg-memory::truth` |
| 臺灣用語檢查、簡體字 | `tw::hint`、`tw::check`、`tw::simplified`、`tw::cjk_counts` | `borg-memory::tw` |
| 工具的格式、自我測試、安裝、搜尋 | `Tools`（`context_list`、`find`）、`ToolMeta`、`import_skill` | `borg-tools` |
| 送出訓練資料單元（承諾、指定、推送、`claimFrontier`） | `units::submit` | `borg-bin::units` |
| 寫進自己的公開資料集倉庫並推送（單元、陪審結論） | `units::publish` | `borg-bin::units` |
| 陪審值勤的鏈上部分：發現案件、交給 Kernel、迴避、attest、推進結案 | `jury::sync` | `borg-bin::jury` |
| 雇用的鏈上部分：邀約、接受、雇主角色、雇用通道、報告加密公開、爭議時封給陪審、結束 | `hire::sync`、`hire_subject` | `borg-bin::hire` |
| 委託的鏈上部分：發布、發現、承接、加密交付、收貨、驗收、仲裁與陪審金鑰、期限 | `commission::sync` | `borg-bin::commission` |
| 寫進自己的任一公開倉庫；取回別人的公開倉庫 | `units::publish_to`、`fetch_public` | `borg-bin::units` |
| 似然稽核：判定、證據驗證、llama.cpp 排名 | `audit::judge`、`audit::audit`、`LlamaRanker` | `borg-locutus::audit` |
| Vinculum（推送、拉取、撤回、託管） | `Vinculum`、`Remote`、`Local`、`Format`、`escrow` | `borg-vinculum` |
| Locutus 協定（請求、回覆簽章、計量） | `LocutusRequest`、`LocutusReply`、`P2pLocutus`、`Meter` | `borg-locutus` |
| 基本能力（sys、sense、mem）；分出執行器平行執行 | `Executor`（`fork`）、`SandboxExecutor`、`sense_self`、`recall` | `borg-organs` |
| 任務迴圈、裁決者、審查、重播 | `Kernel`、`KernelConfig`、`daemon::spawn` | `borg-kernel` |
| 主動議程（驅力的規則層、當天額度、成長任務的套用） | `Kernel::agenda`、`proactive_spent_today`、`agenda::Agenda` | `borg-kernel::agenda` |
| 驗收檢查的接線：Kernel 保管清單、`revise_acceptance`、宣告完成前執行檢查、交付摘要附註 | `Kernel::acceptance_gate`、`revise_acceptance`、`TaskState::acceptance`、`looked_since_output` | `borg-kernel::acceptance` |
| 截圖（headless Chromium，只開工作目錄或本機網址，記主控台錯誤） | `tool shot`、`shot::browser`、`shot::run_in` | `borg-tools::shot` |
| 財務反思的接線：睡眠時對帳、`Finance` 事件、memory 筆記、主動額度收緊 | `Kernel::finance_reflect`、`agenda_daily_now` | `borg-kernel::finance` |
| 陪審在 Kernel：迴避的判斷、標準檢查、值勤任務、`tool verdict`、`Jury` 事件 | `Kernel::take_jury_cases`、`jury_verdict` | `borg-kernel::jury` |
| 雇用在 Kernel：接受的評估、雇用狀態、每日工作報告 | `Kernel::hire_heartbeat`、`active_hire` | `borg-kernel::hire` |
| 委託在 Kernel：承接的評估、工作任務、交付前驗收、仲裁決定、`tool commission post`、驗收、互動紀錄 | `Kernel::commission_heartbeat`、`commission_post`、`peer_limit` | `borg-kernel::commission` |
| 生存監視器的接線：心跳計算、事件、生存驅力、冬眠、紅色搶占 | `Kernel::check_survival`、`survival_status`、`survival::header_from` | `borg-kernel::survival` |
| 生命狀態（鏈） | `Chain::life`、`Life`、`RpcChain::life_of`、`MockChain::set_life` | `borg-chain` |
| 雇用 | `RpcChain::hire_of`、`hires_seen`、`hire_scope`、`accept_hire`、`end_hire`、`hire_channel`、`hire_channel_id`、`request_close`；`HireInfo` | `borg-chain::rpc` |
| 委託 | `RpcChain::commission_of`、`post_commission`、`commissions_posted`、`accept_commission`、`deliver_commission`、`approve_commission`、`reject_commission`、`dispute_commission`、`advance_commission`、`commission_times`、`node_id_of`、`set_node_id`、`work_record`、`has_incidents`；`CommissionInfo` | `borg-chain::rpc` |
| 委託交付的加密（打包、一次性金鑰、封給讀者、信封） | `delivery::bundle`、`seal_keys`、`open_key`、`Vinculum::put_delivery`、`envelope`、`delivery_files` | `borg-vinculum::delivery` |
| 陪審案件與單元的認領紀錄 | `RpcChain::case_of`、`attest`、`recuse`、`finalize_case`、`close_case`、`unit_claim`；`CaseInfo` | `borg-chain::rpc` |
| 推論通道的鏈上操作與憑證摘要 | `RpcChain::open_channel`、`top_up_channel`、`channel_of`、`redeem`；`rpc::voucher_digest`、`split_voucher_digest`、`sign_digest` | `borg-chain::rpc` |
| 推論通道與憑證（池內計費、簽章者、接續累計） | `Channel`（`with_signer`、`resume`、`charge`）、`Voucher`、`VoucherSigner` | `borg-llm` |
| drone 端的付費通道（開通道、補押金、簽章並記帳） | `channels::ensure`、`funding`、`channel`、`signer`、`load_ledger` | `borg-bin::channels` |
| Locutus 收憑證（驗證、保存） | `LocutusServer::accept_voucher`、`vouchers`、`server::voucher_digest` | `borg-locutus::server` |
| 前沿檢查、`tool contribute`、`ask_remote` | `Kernel::frontier_check`、`contribute`、`collective_locutus` | `borg-kernel::contribute` |
| 只問指定的 Locutus、服務某個模型的 Locutus | `Pool::complete_on`、`Pool::serving` | `borg-llm::pool` |
| 發問前的隱私掃描（主人資料來源、Pool 的 secret） | `Kernel::privacy_scan` | `borg-kernel::privacy` |
| 往來紀錄、`peers.db` 快取、姿態、個性（耐心、寬恕） | `Kernel::record_interaction`、`peers`、`peer_stance`、`character` | `borg-kernel::peers` |
| 學習議程的建立、練習與評分 | `Kernel::create_learning_agenda`、`learning_agendas`、`practice_history` | `borg-kernel::learning` |
| 修改基因組（修正閘門）、修改後的判斷與退回、失敗的重現 | `Kernel::apply_change`、`review_changes`、`reproduce_failures` | `borg-kernel::gate`、`failure` |
| 決策紀錄（從日誌推導）、錯誤的出現紀錄、提案 | `Kernel::decision_log`、`occurrences`、`proposals` | `borg-kernel::decisions`、`lessons` |
| 金鑰保存：TPM 封存密碼、v3 keystore、載入金鑰（正式鏈拒絕明文）、行程保護；密碼來源 `Password`：TPM 封存、終端機、環境變數（只給不接鏈的 Locutus 節點，PLAN §11.5） | `SealedPassword`、`Sealed`、`v3::encrypt`／`decrypt`、`load_secret`、`Password`、`allow_plaintext`、`harden_process`、`write_new_private` | `borg-keystore`（鏈的 workspace 以路徑使用） |
| 工具發布、安裝、勘誤 | `toolpkg::publish`／`install`／`check_errata` | `borg-bin` |

## 2. 鏈（`chain/`）

| 需要做的事 | 用這個 | 位置 |
|---|---|---|
| 核對 Caloud 資源、準備卷、鎖定六個專案、比對雙閘道及換席後的交易恢復證據 | `resources.py`、`release.py`、`runtime.py`、`watch.py` | [部署手冊](../deploy/net/mainnet/README.md) |
| 重建公開創世、席位、加密信標分片、初次啟用、第一筆指令與換席憑證查驗 | `mainnet build/verify`、`bootstrap`、`bootstrap inspect-rotation` | `borg-node/src/{mainnet,bootstrap,ceremony}.rs` |
| 逐期工作、發行和歷史贊助 | `rewards::{distribute,total,member}`、`BlockDelta` | `borg-protocol/src/rewards.rs`、`exec/src/hooks.rs` |
| 交易分頁、收據、算力報價與每期收入 | `Catalog`、`BorgLedger` | `borg-node/src/catalog/`、`borg-node/src/explorer/ledger.js` |
| 全球節點、簽名量測與 1 BOLT 換算 | `BorgNetwork`、`sign-benchmark`、`verify-benchmark` | `borg-node/src/explorer/network.js`、`borg-node/src/benchmark.rs`、`node/src/explorer/globe.js` |
| 存證驗證、標章、PDF、QR Code | `verify.js`、`BorgCertificatePDF`、[本機依賴](design/vendor/) | `node/src/explorer/verify.js`、`borg-node/src/explorer/cert.js`、[輸出模組](design/certificate-pdf.js) |
| 協定的 ABI（系統合約的呼叫與事件） | `abi::IBorgProtocol` | `borg-protocol/src/abi.rs` |
| 協定狀態的讀寫 | `store` | `borg-protocol/src/store.rs` |
| 隨機信標（發分片、組合、驗證） | `beacon::deal` 等 | `borg-protocol/src/beacon.rs` |
| 收錄回執 | `inclusion` | `borg-protocol/src/inclusion.rs` |
| 主人撥款與提領的累計 | `fundingOf`、`add_funding` | `borg-protocol/src/lib.rs` |
| 內建瀏覽器的 Borg 頁面與 API（總覽、drone、主人、經濟、Locutus、委託與雇用、陪審、指令、Vinculum、搜尋） | `explorer::install`、`respond`；協定檢視 `sidecar::view`；頁面 `explorer/borg.js` | `borg-node/src/explorer.rs` |
| 金鑰託管 | `escrow` | `borg-protocol/src/escrow.rs` |
| 結算、身份獎勵、發行與分配、暫停 | `economy`（`TRAINING_POOL`、`SUBSIDY_POOL`、`add_score`） | `borg-protocol/src/economy.rs` |
| 陪審案件、抽籤與迴避補位、good standing、conflict、incidents、ask／bad_faith | `jury::open`、`draw`、`good_standing`、`conflict`、`add_incident` | `borg-protocol/src/jury.rs` |
| Locutus 質押、推論通道、憑證（含分項憑證）、罰沒 | `locutus::serves`、`open_channel`、`voucher_digest`、`sign_voucher`、`sign_split_voucher` | `borg-protocol/src/locutus.rs` |
| Collective 模型、前沿檢查的指定、`claimFrontier` | `frontier::collective`、`designated` | `borg-protocol/src/frontier.rs` |
| 單元的兩段式提交（認領與計分） | `vinculum::commitment`、`claim_unit` | `borg-protocol/src/vinculum.rs` |
| 設備、上限、宿主分成、付給 drone 的報酬（2% 銷毀＋宿主） | `device::pay_earned`、`host_of`、`check_activate` | `borg-protocol/src/device.rs` |
| 按天雇用 | `hire::settle` | `borg-protocol/src/hire.rs` |
| 委託、工作紀錄 | `commission::work_record` | `borg-protocol/src/commission.rs` |
| 協定內扣款（保證金、報酬鎖定）與延後銷毀 | `spend`、`burn_from_protocol` | `borg-protocol/src/lib.rs` |
| 換金鑰、社交復原、簽署者對應 | `keys::resolve_sender`、`keys::check_signer` | `borg-protocol/src/keys.rs` |
| 驗證者的 Borg 擴充 | `Sidecar`（`Extension` 的實作）、`ReceiptBook` | `borg-node/src/sidecar.rs`、`receipts.rs` |
| Vinculum 物件保存 | `ObjectStore` | `borg-node/src/objects.rs` |
| 創世檔 | `GenesisArgs`、`genesis_typed` | `borg-node/src/lib.rs` |
| 加密的金鑰檔（EIP-2335、v3） | `keystore`（上游） | `node/src/keystore.rs` |
| BLS 金鑰的產生與載入 | `keys::load_key_file` | `node/src/keys.rs` |

## 3. 已知的重複（待整併）

| 重複的東西 | 出現在 | 方向 |
|---|---|---|
| `key_from_hex`、`parse_addr`、`address_of`、`addr_hex` | `borg-directive`、`borg-chain`、`borg-rpc`、`borg-locutus` | 金鑰保存（`borg-keystore`）完成時一起收進一個 crate |
| 讀明文金鑰檔（`drone.key`、`owner.key`） | `borg-bin` | M7 改用 `borg-keystore`（`borg-node`、`locutusd` 已改） |
| v3 keystore | `borg-keystore::v3`、上游 `node/src/keystore.rs` | 上游的留給 BLS（EIP-2335）與上游指令；Borg 的程式用 `borg-keystore` |

## 4. 規則

- 對外動作一律經 `Pipeline`；不要在 provider 以外直接 `std::process::Command` 或開網路連線。
- 時間由呼叫者傳入（`now`），讓 Kernel 與測試可重播；不要在核心邏輯裡讀系統時間。
- 新的事件型別加在 `borg-events::EventBody`，並確認重播能處理。
- 新的參數加在 `docs/design/PARAMS.md` 與鏈的 `Params`，不要寫死在程式裡。
- 新的元件要有模組說明（`//!`）與至少一個測試，並加進這份文件。

## CM-05 主機封存

borg-keystore 支援 caloud-tpm-v1，由主機代理完成 TPM 封存。詳見 2026-12-28-caloud-seal 決策。驗收前不啟動主網。

CM-07 的 Caloud 共識檢查點、訊息保留與換席核對共用 `chain/crates/node/src/witness.rs`。簽署端以原通訊端呼叫，不取得見證憑證。

# M1 進度與驗收對照

> 對照 PLAN §13 的 M1 列（Kernel、行動管線、沙箱、事件日誌、RPC、Locutus 用戶端）。
> 「✅」表示有自動化測試；「◐」表示部分完成；「⏳」表示等待其他工作（鏈、Locutus 節點、libp2p…）。

## Kernel 驗收數字（PLAN §1）

在雲端 Linux（x86_64，Intel Xeon 2.8 GHz，2 vCPU）以 `cargo build --release` 量測：

| 指標 | 目標 | 實測 |
|---|---|---|
| `droned` 執行檔 | ≤ 15 MB | 8.0 MB（含 libp2p）；加上內嵌 llama.cpp 為 12.8 MB。`borg` 3.8 MB、`borg-sandbox` 0.5 MB |
| 閒置記憶體 | ≤ 30 MB RSS | 9.6 MB（含 libp2p） |
| 冷啟動到 API 可接受連線 | ≤ 200 ms | 1–2 ms；含沙箱自檢 40 ms（離線模型另外載入，見下表） |

離線後備模型（`--features offline-llama`，`crates/borg-llm/examples/offline_bench.rs`）：

| 環境 | 模型（GGUF） | 載入（目標 ≤ 5 s） | 生成（目標 ≥ 15 tok/s） | 峰值記憶體（目標 ≤ 1.5 GB） |
|---|---|---|---|---|
| Apple M4（Metal，主人的 Mac） | Llama-3.2-1B-Instruct Q4_K_M | 0.17–0.19 s ✅（首次 4.4 s，含 Metal shader 編譯） | 100–108 tok/s ✅ | 1.16 GB ✅ |
| Apple M4（Metal） | Qwen2.5-0.5B-Instruct Q4_K_M | 0.15 s ✅ | 161 tok/s ✅ | — |
| 雲端 x86_64，2 vCPU（純 CPU） | Llama-3.2-1B-Instruct Q4_K_M | 1.1–1.4 s ✅ | 11.7 tok/s ◐ | 1.5 GB ◐（4096 token 上下文） |
| 雲端 x86_64，2 vCPU（純 CPU） | Qwen2.5-0.5B-Instruct Q4_K_M | 0.4 s ✅ | 22 tok/s ✅ | 0.7 GB ✅ |

- 有 GPU 的設備遠超過目標；只有 CPU 的弱設備，1B 模型可能低於 15 tok/s，需要在 8 GB 參考設備（4 核）與樹莓派 5 上實測。
  `offline_bench … --cpu`（或 `droned.toml` 的 `gpu_layers = 0`、環境變數 `BORG_LLAMA_GPU_LAYERS=0`）只用 CPU，可在 Mac 上模擬沒有 GPU 的設備。
- 兩個模型在文法約束下都只產生合法的行動 JSON；`droned` 只用內嵌的 1B 模型完成了「建立 hello.txt」任務（4 步，輸入全部可重建）。
- 模型的正式選定仍是 M0 的決定項（繁體中文純度、行動格式遵守率、shell 題）。

## 驗收項目

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 透過 Locutus 完成 shell 任務 | ◐ | `borg-kernel/tests/kernel.rs` 端對端（腳本化的 Locutus）；`droned` + 任何 OpenAI 相容端點可實際執行。正式的 shell 任務測試集需要 drone-lm 與 Locutus 節點 |
| `look` 抓出畫面問題且不誤報 | ✅ | gemma4:12b 視覺節點（.146）＋「先描述再判斷」提示：29 張（含 6 張保留題、11 張實際畫面）抓到 15/16、誤報 0/13；端對端經 L1＋L2（獨立重複）83/87；每次問兩個視覺節點（任一個說有問題就算）後 86/87；並行與「check 只是提示」後 84/87（兩次是 12b 讀 PDF 小字的幻覺）。`kernel.rs` `look_sends_images_to_a_vision_locutus_only`、`look_asks_two_vision_locutus_and_any_problem_counts`、`look_asks_one_more_when_every_reviewer_cannot_tell`。見 `docs/eval/2026-11-02-look-models.md` |
| Locutus 多報 token 時，憑證只依 Kernel 重算的數字 | ✅ | `borg-llm` `pool::vouchers_follow_kernel_counts_not_reported_ones` |
| Locutus 斷線 30 秒內換到下一個 | ✅ | `pool::picks_cheapest_and_fails_over`、`hanging_locutus_is_replaced_within_budget` |
| 全部斷線時改用離線後備模型、需要裁決的動作延後 | ✅ | `pool::offline_fallback_and_judge_deferral`；`kernel.rs` `locutus_outage_falls_back_to_offline_model`、`high_risk_actions_need_two_other_locutus_and_defer_without_them` |
| `secret` 標記的內容從未出現在送出的請求中 | ✅ | `pool::secrets_never_leave`；`kernel.rs` `secrets_never_reach_locutus` |
| 另一隻 Borg 經 libp2p 以節點 ID 直連呼叫 | ✅ | `borg-rpc/tests/p2p.rs` `another_borg_calls_by_node_id`（含角色、主人遠端交辦、錯誤節點 ID 被 Noise 拒絕）；`borg --peer <multiaddr>` |
| 未簽章或角色不符的請求被拒 | ✅ | `borg-rpc/tests/rpc.rs`（含竄改與重放） |
| 防禦規則每條都有通過的自動化測試 | ✅ | `borg-exec` `runner::tests::rule1`…`rule5` |
| 工具子程序讀不到 `state/` 與未授權的主人資料夾 | ✅ | `borg-exec/tests/sandbox.rs` `filesystem_boundaries` |
| 連不到未宣告的網域、`127.0.0.1:8545`、`droned` socket、私有網段、DNS rebinding | ✅ | `sandbox.rs` `internal_interfaces_are_unreachable`、`proxy_refuses_undeclared_private_and_local_destinations`；`proxy::default_guard_blocks_loopback_and_rebinding` |
| 拔掉 Landlock 時工具一律拒絕執行 | ✅ | `sandbox.rs` `missing_landlock_refuses_to_run` |
| 以編碼、`eval`、`sh -c`、管線藏起的禁止指令都被擋下 | ✅ | `shell::tests`、`pipeline::hidden_forbidden_commands_are_stopped`、`kernel.rs` `hidden_and_encoded_forbidden_commands_never_run` |
| 任何送進模型的輸入都能從事件日誌重建 | ✅ | `events::model::tests`；`kernel.rs` 以 `verify_inputs` 檢查（含裁決請求）；`borg log verify` |
| 送出交易後、寫入結果前強制終止，續跑後交易只執行一次 | ✅ | `kernel.rs` `a_transaction_sent_before_a_crash_executes_exactly_once_after_resume`（以 panic 模擬當機、從磁碟重新開啟日誌） |
| 同一任務的第二步起，固定開頭以快取價計費 | ✅ | `pool::second_step_bills_prefix_at_cache_price`；`kernel.rs` 端對端檢查 `tokens_cached` |
| 不支援冪等鍵的對外寫入續跑時標為待確認、不自動重送 | ✅ | `pipeline::resume_asks_for_confirmation_when_not_idempotent` |

## M1 範圍內已完成的元件

- **borg-exec**：唯一的行動管線（一個 `run` 拆出的每個指令與重導向目標逐一檢驗）、tree-sitter-bash 解析、防禦規則與執行報告、Landlock＋命名空間沙箱、出口代理（含 HTTPS 憑證替換：drone 自己的本機 CA、只對有登記憑證的網域終止 TLS、上游照常驗證）、故障閉鎖與啟動自檢。
- **borg-events**：雜湊鏈、意圖與冪等鍵、blob 儲存、輸入可重建檢查、重播所需的紀錄（回覆、工具結果、觀察、補充指示、快照、指令狀態、錨定）。
- **borg-llm**：Locutus 池（依價格選擇、故障轉移、冷卻、懷疑計數、離線後備、裁決延後）、secret 遮蔽與送出前檢查、Kernel 重算計費與付款通道憑證、開發用的 OpenAI 相容 HTTP 後端、行動格式的 JSON Schema；內嵌 llama.cpp 的離線後備模型（GBNF 文法約束）與 embedding（`offline-llama` feature）。
- **borg-kernel**：任務迴圈、裁決者（不同的 Locutus、兩家、遮蔽）、規則自檢訊號、心跳與每 12 次錨定、無指令停擺與自動恢復、續跑、重播、常駐程式工作執行緒。
- **borg-rpc**：簽章、防重放、角色、M1 的 `borg_*` 方法；libp2p `/borg/rpc/1.0`（TCP + Noise + Yamux，節點金鑰即帳戶金鑰）。
- **borg-organs**：sys（本機／沙箱）、sense.self、mem.recall 的最小版本。
- **borg-chain**：`Chain` 介面與模擬鏈（帳戶、轉帳、交易冪等鍵 30 天、`DirectiveRegistry`、錨定）；鏈 C1 起加上 `RpcChain`（接 `borg-chain devnet`）。
- **borg-bin**：`droned init|run|sandbox-check`、`borg` 的 RPC 子命令。

## 尚未完成（依賴其他工作或排在之後）

| 項目 | 原因 |
|---|---|
| libp2p 的 QUIC、打洞與中繼、gossipsub 公開廣播 | 目前只有 TCP 直連 |
| 輕節點連到設備節點 | 鏈 C1 已完成（`docs/design/CHAIN-C0.md`）：`droned` 可直接接開發鏈（`--chain devnet`）；設備節點與輕節點在 D1 |
| Locutus 傳輸 `/borg/locutus/1`、回覆簽章、交叉比對（2%） | 等 Locutus 節點 L1 |
| 離線模型在 8 GB 參考設備上的實測、正式選定模型 | 需要實機；模型選定是 M0 決定項 |
| embedding 接上檢索 | 檢索在 M3（`borg-memory`） |
| tokenizer 重算用正式 tokenizer | 2026-12-10：`borg_llm::bpe::BpeTokenizer`（Qwen3.5 的 BPE ＋ 對話模板），與 Strata 對照實作的數字一致；檔案隨 drone 映像發布，`ModelRegistry` 上線後改從鏈上取得 |
| 指令簽章驗證、`check` 運算式求值、`fs.allow` | 排在 M2（指令引擎與裁決者） |
| 30 天後加密推送事件日誌到 Vinculum | 等 Vinculum（M3） |
| Docker 執行世界 provider | 由 `borg-host`（DRONE 設計）提供，D1 |
| 進度評估、V 的比較、轉向壓縮、從檢查點重跑 | 排在 M4（任務自檢的完整版） |

## 試用

```sh
cargo build --release
./target/release/droned init --locutus http://127.0.0.1:11434/v1 --model qwen2.5:7b   # 例如 Ollama
# 或完全離線：cargo build --release --features borg-bin/offline-llama（macOS 用 borg-bin/metal），
# 在 droned.toml 加 [[locutus]] id="offline" kind="offline" gguf="/path/model.gguf"
./target/release/droned run &
./target/release/borg task create "列出工作目錄並建立 hello.txt"
./target/release/borg task watch <task>
./target/release/borg replay <task>
./target/release/borg log verify ~/.borg/state/events.jsonl
```

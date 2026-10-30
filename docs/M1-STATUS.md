# M1 進度與驗收對照

> 對照 PLAN §13 的 M1 列（Kernel、行動管線、沙箱、事件日誌、RPC、Locutus 用戶端）。
> 「✅」表示有自動化測試；「◐」表示部分完成；「⏳」表示等待其他工作（鏈、Locutus 節點、libp2p…）。

## Kernel 驗收數字（PLAN §1）

在雲端 Linux（x86_64，2 vCPU）以 `cargo build --release` 量測：

| 指標 | 目標 | 實測 |
|---|---|---|
| `droned` 執行檔 | ≤ 15 MB | 5.1 MB（`borg` 1.1 MB、`borg-sandbox` 0.5 MB） |
| 閒置記憶體 | ≤ 30 MB RSS | 7 MB |
| 冷啟動到 API 可接受連線 | ≤ 200 ms | 2 ms；含沙箱自檢 40 ms |
| 離線後備模型 ≥ 15 tokens/s（8 GB）、4 GB 可運行 | — | ⏳ 內嵌 llama.cpp 尚未做；目前以 HTTP 後端指向本機的推論伺服器 |

## 驗收項目

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 透過 Locutus 完成 shell 任務 | ◐ | `borg-kernel/tests/kernel.rs` 端對端（腳本化的 Locutus）；`droned` + 任何 OpenAI 相容端點可實際執行。正式的 shell 任務測試集需要 drone-lm 與 Locutus 節點 |
| `look` 抓出畫面問題且不誤報 | ⏳ | 需要視覺模型；目前回報「這個版本還不支援」 |
| Locutus 多報 token 時，憑證只依 Kernel 重算的數字 | ✅ | `borg-llm` `pool::vouchers_follow_kernel_counts_not_reported_ones` |
| Locutus 斷線 30 秒內換到下一個 | ✅ | `pool::picks_cheapest_and_fails_over`、`hanging_locutus_is_replaced_within_budget` |
| 全部斷線時改用離線後備模型、需要裁決的動作延後 | ✅ | `pool::offline_fallback_and_judge_deferral`；`kernel.rs` `locutus_outage_falls_back_to_offline_model`、`high_risk_actions_need_two_other_locutus_and_defer_without_them` |
| `secret` 標記的內容從未出現在送出的請求中 | ✅ | `pool::secrets_never_leave`；`kernel.rs` `secrets_never_reach_locutus` |
| 另一隻 Borg 經 libp2p 以節點 ID 直連呼叫 | ⏳ | 等 libp2p 整合；方法與簽章已就緒，傳輸目前是本機 Unix socket |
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

- **borg-exec**：唯一的行動管線（一個 `run` 拆出的每個指令與重導向目標逐一檢驗）、tree-sitter-bash 解析、防禦規則與執行報告、Landlock＋命名空間沙箱、出口代理、故障閉鎖與啟動自檢。
- **borg-events**：雜湊鏈、意圖與冪等鍵、blob 儲存、輸入可重建檢查、重播所需的紀錄（回覆、工具結果、觀察、補充指示、快照、指令狀態、錨定）。
- **borg-llm**：Locutus 池（依價格選擇、故障轉移、冷卻、懷疑計數、離線後備、裁決延後）、secret 遮蔽與送出前檢查、Kernel 重算計費與付款通道憑證、開發用的 OpenAI 相容 HTTP 後端、行動格式的 JSON Schema（文法約束）。
- **borg-kernel**：任務迴圈、裁決者（不同的 Locutus、兩家、遮蔽）、規則自檢訊號、心跳與每 12 次錨定、無指令停擺與自動恢復、續跑、重播、常駐程式工作執行緒。
- **borg-rpc**：簽章、防重放、角色、M1 的 `borg_*` 方法。
- **borg-organs**：sys（本機／沙箱）、sense.self、mem.recall 的最小版本。
- **borg-chain**：`Chain` 介面與模擬鏈（帳戶、轉帳、交易冪等鍵 30 天、`DirectiveRegistry`、錨定）。
- **borg-bin**：`droned init|run|sandbox-check`、`borg` 的 RPC 子命令。

## 尚未完成（依賴其他工作或排在之後）

| 項目 | 原因 |
|---|---|
| libp2p 直連與 `/borg/rpc/1.0` | 需要引入 libp2p；方法層已就緒 |
| 鏈節點、IPFS、輕節點連到設備節點；切換到開發鏈 | 等鏈 C1 |
| Locutus 傳輸 `/borg/locutus/1`、回覆簽章、交叉比對（2%） | 等 Locutus 節點 L1 |
| 內嵌 llama.cpp 的離線後備模型與 embedding | 需要選定模型（M0 決定項）與 C++ 建置；目前可用 HTTP 後端指向本機伺服器 |
| tokenizer 重算用正式 tokenizer | 等 `ModelRegistry`；目前以近似 tokenizer 計算 |
| 指令簽章驗證、`check` 運算式求值、`fs.allow` | 排在 M2（指令引擎與裁決者） |
| 30 天後加密推送事件日誌到 Vinculum | 等 Vinculum（M3） |
| HTTPS 的憑證替換 | 需要代理終止 TLS |
| Docker 執行世界 provider | 由 `borg-host`（DRONE 設計）提供，D1 |
| 進度評估、V 的比較、轉向壓縮、從檢查點重跑 | 排在 M4（任務自檢的完整版） |

## 試用

```sh
cargo build --release
./target/release/droned init --locutus http://127.0.0.1:11434/v1 --model qwen2.5:7b   # 例如 Ollama
./target/release/droned run &
./target/release/borg task create "列出工作目錄並建立 hello.txt"
./target/release/borg task watch <task>
./target/release/borg replay <task>
./target/release/borg log verify ~/.borg/state/events.jsonl
```

# M2 進度與驗收對照

> 對照 PLAN §13 的 M2 列（指令引擎與裁決者）。「✅」有自動化測試；「◐」部分完成；「⏳」等待其他工作。
> 規格：`docs/spec/directive-format.md`。2026-11-01，commit 59609ed。

## 驗收項目

| 項目 | 狀態 | 測試或說明 |
|---|---|---|
| 沒有平台指令 → 無法運行 | ✅ | `kernel.rs` `no_platform_directive_means_standstill` |
| 簽章不符 → 無法運行 | ✅ | `kernel.rs` `only_validly_signed_platform_directives_run`（沒有簽章、別的金鑰簽的、簽完被竄改）；`sig::tests` |
| 被撤銷 → 無法運行 | ✅ | `no_platform_directive_means_standstill`（撤銷後停擺） |
| 只在本機檔案或 API 收到指令 → 無法運行 | ✅ | 設計上 Kernel 只從鏈讀取指令（`Chain::directive`），沒有任何 RPC 方法或設定檔能提供指令；簽章另外擋住寫進合約的假指令 |
| 節點落後或斷網時依已同步的指令照常運行 | ✅ | `an_unreachable_chain_keeps_the_synced_directive`；從沒同步過時停擺。`Chain::directive` 改回傳 `Result`，區分「鏈上沒有」與「連不上」 |
| 新版本在區塊確認後立即生效 | ✅ | `a_new_directive_version_applies_to_the_next_action`：每一步開始前比對鏈上版本，任務進行中發布的 forbid 在下一個動作生效 |
| 主人指令寫了相反的內容時平台的 forbid 仍然有效 | ✅ | `borg-directive` `platform_forbid_beats_owner_allow` |
| 改派主人後舊主人的請求被拒 | ✅ | `owner_directives_follow_the_current_owner`：舊主人的指令作廢、主人角色換人（RPC 的主人角色依 `Status.owner`，即帳戶登錄上的現任主人）；舊主人的簽章冒用新主人的位置也無效 |
| 沒有經過管線的能力呼叫無法執行 | ✅ | 架構：Kernel 的每個能力都經 `borg-exec` 的唯一管線（M1 起）；`pipeline::tests` |
| 明確 forbid 與 allow 不呼叫任何模型 | ✅ | `owner_allow_skips_class_default_judge`；`hidden_and_encoded_forbidden_commands_never_run`；`writes_into_state_are_refused_before_any_judge` |
| 裁決者看不到工具結果與子任務摘要 | ✅ | `judges_never_see_tool_results`（子任務在 M4，屆時加上摘要的測試） |
| 沒有唯讀預覽的刪除被拒 | ✅ | `deletes_without_a_read_only_preview_are_refused`：同一行預覽加刪除也被拒；預覽過後交給裁決者 |
| `ext.*` 一律被平台指令擋下 | ✅ | 開發用平台指令 P-9；`borg-directive` `plan_example_parses_and_matches` |

## M2 範圍內完成的元件

- **指令簽章**（`borg_directive::sig`）：`secp256k1-eip712`；平台根地址編譯進 Kernel（開發鏈為 Hardhat #0），輪替金鑰需要根金鑰簽發的證書，序號不能倒退；主人指令以帳戶登錄上的現任主人驗證；簽章綁定種類、drone 地址與 Registry 版本。
- **指令的讀取與生效**：每一步與每次心跳比對鏈上的版本與區塊，只有改變時才重新解析與驗證；連不上鏈時沿用已同步的指令。
- **`check` 運算式**（`borg_directive::check`）：白名單的比較、邏輯、整數運算與函式；無法求值時 forbid／judge 交給裁決者、allow 不生效。
- **`fs.allow`**：授權成為沙箱的唯讀／可讀寫目錄（`Executor::set_fs_grants`），與 `state/` 重疊的一律不給。
- **`state/` 保護**：Kernel 的 `write` 不經指令與裁決者直接拒絕寫入 `state/`（含 `..`）；沙箱一律以 tmpfs 蓋掉 `state/`。
- **改派**：`TxKind::ReassignOwner`（開發鏈 `reassignOwner`），模擬鏈同時作廢舊主人的指令。
- **輪替序號跨重啟保存**：已接受的最大序號寫進 `state/platform-key-serial`（`accepted_rotation_serials_survive_a_restart`）。
- **錨定排隊**：送不出去的錨定留到下一次心跳重送，心跳不失敗。

## 尚未完成

| 項目 | 原因 |
|---|---|
| 「提交 Vinculum 前」的確定性掛鉤 | 需要 Vinculum（鏈 C1.5、M3）；指令與管線的介面已可擴充 |
| `check` 的 `Params` 變數 | 求值器支援外部數值（`Engine::with_vars`）；接上鏈的 `Params` 讀取在 M6（鏈 C2 的參數） |
| 正式的平台根金鑰 | 主網前以離線保存的根金鑰取代開發金鑰（PLAN §14） |

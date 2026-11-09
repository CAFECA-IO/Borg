# 換金鑰不換地址：簽署者對應（2026-11-09，主人選定）

## 問題

CHAIN.md §4.3：控制者或社交復原（5 位守護者中 3 位、48 小時延遲）可以更換 drone 的金鑰，帳戶地址、nanite、Hive 帳號與工作紀錄都不變。以太坊式的鏈上，交易的發送者就是簽署者的地址，換金鑰通常等於換地址。

## 選項

1. **簽署者對應**（採用）：協定記錄「新金鑰 → 帳戶」，上游的區塊執行、交易池與 RPC 在進入 EVM 前把簽署者換成它代表的帳戶。新金鑰的交易以原地址、原 nonce 執行，錢包、合約與 Vinculum 都照常；舊金鑰之後被拒。約多 1 週。
2. 協定代理：新金鑰呼叫 `PROTOCOL.execute(account, …)`，只能轉帳與呼叫協定，不能以原地址呼叫合約。
3. 延後到 C2 其餘部分之後再決定。

## 結果

- 上游修改：`ProtocolHooks::resolve_sender`、`TxInfo.signer`、`BlockBuilder::add`、交易池（依帳戶排 nonce、交出簽署者）、RPC 的 `HeadState`（`chain/PATCHES.md`）。
- 協定：`rotateKey`（drone 自己或控制者，立即）、`setGuardians`、`approveRecovery`（3／5 守護者，或沒有守護者時由平台）、`cancelRecovery`（目前的金鑰或控制者）、`completeRecovery`（延遲 `recovery.delay` 後任何人）、`setNodeId`。復原成立時再生費暫停最多 7 期。
- 注意：換過金鑰後，錢包要以**帳戶地址**查 nonce（`eth_getTransactionCount(帳戶)`），不是新金鑰的地址；`accountOfKey(key)` 查金鑰對應的帳戶，鏈外驗章（ERC-1271 墊片）也要用它。

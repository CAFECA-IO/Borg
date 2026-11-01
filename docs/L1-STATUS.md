# Locutus 節點 L1 進度

> 對照 `docs/design/LOCUTUS.md` §3、§6、§9 與 PLAN §13 的 Locutus 工作 L1。2026-11-01，commit d2936d0。

## 完成的部分

| 項目 | 實作 | 測試 |
|---|---|---|
| `/borg/locutus/1`（libp2p：TCP ＋ Noise ＋ Yamux） | `borg-locutus` `p2p`：送出者地址由 Noise 驗證過的節點 ID 導出，請求不另外簽章 | `tests/p2p.rs` |
| 回覆簽章 | 簽章涵蓋請求雜湊、輸出、三個 token 數、模型 sha256、冪等鍵、Locutus 地址 | `proto::tests`：改輸出、改 token 數、別的請求、冒充、模型不符都被拒 |
| drone 端驗證 | `P2pLocutus`：簽署者必須是 `LocutusRegistry` 上的營運者、回覆對應這個請求、模型 sha256 相符；不符時當成這個 Locutus 失敗 | `a_drone_thinks_through_a_locutus_node_over_libp2p` |
| 計費依 Kernel | Locutus 回報的 token 數只寫進回覆，計費仍由 Kernel 重算（M1 的池） | 同上：Locutus 多報 100 萬 token，計費只依重算 |
| 冪等鍵 24 小時 | 同一個送出者重送同一個鍵：回傳第一次的回覆與簽章，不重算、不另計 | `server::tests`、`tests/p2p.rs` |
| 計量 | 每個送出者的請求數、token 數、重送次數，寫到 `meter.json` | 同上 |
| 送出者白名單 | `allow`：只服務名單上的地址（Noise 驗證過的身分），不在名單上的在計算前就拒絕、不記計量；給沒有鏈可查主人的共用機器用 | `server::tests::allowlist_refuses_other_senders_before_any_work` |
| 私有模式 | `private_owner`：只服務帳戶登錄上主人相符的 drone（查開發鏈） | `server::tests` |
| 鏈上登記 | `locutusd register`：`registerLocutus` ＋ `setModel`（端點是含 `/p2p/<節點 ID>` 的 multiaddr） | 開發鏈既有的 Registry 測試 |
| droned 自動發現 | Registry 上的 libp2p 端點 → `P2pLocutus`（以登記的營運者地址驗證）；HTTP 端點照舊 | 編譯與既有的 devnet 測試 |
| 交叉比對 2% | 池每 50 個步驟請求另送一個 Locutus 比對；不一致時兩者各記一次懷疑；Kernel 記錄 `CrossCheck` 事件與比對的推論費用 | `pool::crosschecks_compare_another_locutus_and_record_disagreement` |
| 評估 | `borg-eval --p2p NAME=MULTIADDR@OPERATOR#MODEL`；`--vision` 也接受 p2p 端點；`BORG_EVAL_KEY` 指定 drone 金鑰（白名單用） | — |

## 實驗伺服器上的節點

- `/srv/locutus`：`locutusd` 在 Strata（Qwen3.8-Flash-Next IQ3_S）前面，地址 `0xb0afd75f592612c6fcfb261cd60f382550fee9d7`，
  節點 ID `16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw`。模型 sha256 是兩個 GGUF 分檔的 sha256 以 `+` 連接。
- 目前只聽 `127.0.0.1:4710`：伺服器沒有防火牆，免費模式公開監聽等於讓任何人使用 GPU。要從外部使用時以 SSH 通道，或等推論通道（C2）的付費模式。
- 端對端：`borg-eval` 經 L1 跑固定 20 題：19/20（csv-sum 宣告完成但結果不對；這次沒有審查者），平均 3.8 步，
  沒有任何回覆被驗證拒收；節點計量 76 個請求，等於 20 題 × 3.8 步。

- **視覺節點（.146）**：`/srv/locutus-vision`，systemd `borg-locutus-vision`。
  - 後端是 Ollama gemma4:12b（第一輪是 e4b），`vision = true`。
  - 地址 `0x5f3d9278f9d3cc62b7f418707b9304ef144d712d`，端點 `/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz`。
  - 對外監聽，但只服務白名單上的 .147 評估 drone。
  - 選型與端對端結果（look 18 題 × 3：54/54）見 `docs/eval/2026-11-02-look-models.md`。

## 尚未完成

| 項目 | 原因 |
|---|---|
| 推論通道、憑證兌付、付費模式 | 鏈 C2（`InferChannel`） |
| 文法約束解碼 | 請求帶行動格式的 JSON Schema，後端（Strata）是否以它約束取決於後端；llama.cpp 後端支援 `response_format` |
| 似然稽核、主動稽核 | L2（需鏈 C2） |
| 交叉比對不一致的證據送稽核 | 本機日誌已保存請求與 `CrossCheck` 事件；送出的流程在 L2 |
| 連線重用 | 目前每個請求建立一次 libp2p 連線（約數十毫秒）；之後改為長連線 |
| QUIC、打洞、中繼 | libp2p 的後續工作（與 M1 相同） |

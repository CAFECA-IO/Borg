# drone 經 AIHub 推論與自助開通（規格草稿）

> 第 1 版，2026-12-15。主人決定：測試網的 drone 用 AIHub（<https://aihub.caloud.tw/docs>）推論，不架 Locutus 節點；金鑰由 drone 自助開通；預設的模型測試後決定（`docs/decisions/2026-12-15-caloud-project.md`）。
> AIHub 的介面依它的文件與公開端點（2026-12-15）。**自助開通已經寫好但還沒編譯與測試**（`crates/borg-bin/src/aihub.rs`、`tests/aihub.rs`；寫的環境沒有 Rust）。儲值由主人代為處理（主人決定）。

## 1. 範圍

- drone 以 AIHub 的 OpenAI 相容端點取得推論（`https://aihub.caloud.tw/v1/chat/completions`）。
- drone 以自己的帳戶金鑰向 AIHub 登入、取得 API 金鑰，不需要主人到主控台開金鑰。
- 不在範圍：鏈上登記的 Locutus 才有的功能（回覆簽章、推論付款通道、交叉比對、似然稽核、前沿檢查）。測試網上先停用（主人決定）；自架 Locutus 的網路不受影響。

## 2. 設定

```toml
[[locutus]]
id = "aihub"
kind = "public"
url = "https://aihub.caloud.tw/v1"
model = "dashscope/qwen3.8-flash"      # 預設的模型待評估後決定（§4）
provision = "aihub"                     # 新增：金鑰由 droned 自助開通、保存在 state/aihub.key
# limit_usd = 5                         # 選填：這把金鑰的累計花費上限
```

- 沒有 `provision` 時照舊：金鑰由 `api_key_env` 指定的環境變數提供（現在就能用，不必改程式）。
- `provision = "aihub"` 與 `api_key_env` 不同時使用。

## 3. 自助開通

AIHub 接受 secp256k1 金鑰以 EIP-4361 登入（不接受合約帳戶）。drone 用它的帳戶金鑰（`drone.key`，就是鏈上的 drone 地址）：

1. `GET /v1/auth/nonce?address=<drone 地址>` → `data.message`（5 分鐘內有效）。
2. 以 EIP-191（`personal_sign`）簽這段訊息，內容不得更動。簽章沿用 `borg_locutus::proto::personal_sign`（平台連線已經在用同樣的簽法）。簽之前檢查訊息的第一行是 `aihub.caloud.tw wants you to sign in with your Ethereum account:`、第二行是自己的地址，否則拒簽：drone 不對任意文字簽章。
3. `POST /v1/auth/keys`，JSON：`message`、`signature`、`name`（`borg-<drone 地址前 8 碼>`）、`limit_usd`（有設定時）。回 201：`data.key`（只出現這一次）、`data.id`、`data.prefix`、`data.account`、`data.limit_usd`。
4. 金鑰寫到 `state/aihub.key`（0600）。它是 API 金鑰、不是私鑰，但同樣不寫進事件日誌、不放環境變數，並加入 `pool.vault`（任何提示詞都不會帶出去）。
5. 之後啟動時直接讀檔；`GET /v1/key` 回 401 時刪掉舊檔重新開通。一個帳號最多 20 把有效的金鑰（409 `too_many_keys`）：這時停下來回報，不自動撤銷別的金鑰。

第一版只在 `droned` 的輸出印一行「opened an AIHub key」；事件日誌的 `AihubProvisioned` 之後再加。AIHub 連不上時，磁碟上已有的金鑰照用；沒有金鑰又連不上時 `droned` 啟動失敗（由容器的重啟策略重試）。

`droned aihub [--config FILE]`：印出帳號、金鑰的前綴、上限與餘額（沒有金鑰時先開通）。

## 4. 模型的選擇

以 `borg-eval` 的固定題組比較（`scripts/eval/aihub-models.sh`）：`dashscope/qwen3.8-flash`、`dashscope/qwen4-max`，另加一兩個價位相近的對照。看通過率、平均步數、格式錯誤率、繁中純度、回覆時間與每題的費用。評估用主人在主控台開的金鑰（`AIHUB_API_KEY`，設花費上限），不必等自助開通做完。

## 5. 開始前要先解決的事

1. **AIHub 的儲值目前不能用**：`GET /v1/deposit` 回 503 `deposit_unavailable`（儲值合約沒有部署或連不上）。測試網在 2026-12-13 換過創世，合約要由 AIHub 在新鏈上重新部署。在那之前，自助開通的金鑰沒有額度，除非 AIHub 另外給。
2. **最低儲值與 drone 的規模不相稱**：最低 100 美元、手續費 5%；文件的範例匯率是每 BOLT 0.1 美元，也就是一次至少 1,000 BOLT。drone 的成熟期預支只有 144 BOLT、再生費每期 48 BOLT，平台的創世餘額是 10,000 BOLT。drone 自己付不起最低儲值。可行的做法：
   - 儲值是呼叫合約的 `deposit(account, minUsdMicro)`，額度記在 `account` 參數上、不是付款人：**主人替 drone 的地址儲值**（主人決定 2026-12-15：現階段由主人代儲值）。
   - 請 AIHub 對代理帳號降低最低儲值，或調整測試網的匯率。
3. **費用怎麼進 drone 的帳**：Kernel 現在以付給 Locutus 的 BOLT 計推論成本；AIHub 以美元計價、從預付額度扣。第一版建議：每次推論依 `/v1/models` 的價格與回報的 token 數算出美元，再以 `GET /v1/deposit` 的 `rate_usd_per_bolt` 換成 BOLT 記入事件日誌（只記帳、不另外付款）；額度不足（402）時當成 Locutus 不可用並回報主人。這影響 drone 的 EV 計算，要另外寫決定。
4. **資料去向**：主人或雇主的內容會經 AIHub 送到上游的供應商。`droned` 的祕密過濾照常生效；平台指令與說明要寫明這一點。

## 6. 實作的位置

- `borg-bin`：`aihub` 模組（登入、金鑰檔、`/v1/key`）；`LocutusConfig.provision`、`limit_usd`；`droned` 啟動時開通；`droned aihub`。放在 `borg-bin` 是因為簽章沿用 `borg-locutus` 的 `personal_sign`。
- `borg-llm`：`HttpLocutus` 去掉金鑰前後的空白，金鑰有不能放進 HTTP 標頭的字元時給明確的錯誤。
- 還沒做：價格與匯率的查詢、費用記帳（§5 第 3 點）、事件日誌。
- 測試：以本機的假伺服器走完登入流程（訊息檢查、簽章可由 AIHub 的方式還原出 drone 地址、金鑰檔權限、401 後重新開通、409 的處理）。

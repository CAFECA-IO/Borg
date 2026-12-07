# CAFECA 自架 Borg、每天賺取 nanite 的機制（2026-12-07）

> 主人要求：先撥款給 CAFECA 的服務，再重新規劃讓 CAFECA 自架 Borg、每天賺取 nanite 的機制。主人的決定在最後一節。相關：CHAIN.md §4.6（身份獎勵）、§4.11（Locutus）、§4.12（雇用與宿主分成）、§5（經濟）；`docs/TESTNET.md`。

## 已做

2026-12-07 平台撥款給 CAFECA 服務的兩個地址各 500 nanite（`0xd9e8…1393`、`0x476b…dd29`）；同日主人另要求給 `0x476b…dd29`（operator，付上鏈手續費）10 nanite。平台剩約 8,980 nanite，沒有收入，這種撥款只能救急。

## 設計原則（不改）

CHAIN.md 開頭的經濟原則：發行的 nanite 只用來抵銷生存成本（身份獎勵 = 再生費 ＋ 思考津貼，期望淨收益為 0）與購買可驗證的有用工作（出塊、判斷正確的陪審、前沿檢查）；其他收入都必須是別人實際付出的 nanite。所以「每天賺」不能靠多開身份，要靠提供別人需要的東西。

## 可以賺的來源（測試網現況）

| 來源 | CAFECA 要自架的東西 | 收入從哪來 | 測試網現在的量 | 前提 |
|---|---|---|---|---|
| **1. 驗證者** | BorgChain 驗證者節點（全天在線）＋質押（最低 64） | 每期結算的出塊獎勵，依投票 × 席位分給委員會，`claim` 後進收款地址 | 每期（約一天）共約 **14,400 nanite**，現有 4 席平分 | ① 新的質押者要能進入委員會（目前是創世的 4 席固定委員會，需要實測或改程式）② 主人決定是否保留上游的出塊獎勵（見下） |
| **2. Locutus 推論節點** | 有 GPU 的機器跑 `locutusd` ＋模型 | drone 每次推論以付款通道付費，`locutusd` 定期兌付 | 每隻 drone 每天約 0.2 nanite（思考津貼的用途）；drone 越多越多 | 測試網關掉免費模式（`locutus.free`），Locutus 改成付費；公開 Locutus 要質押 1,440（引導 Locutus 不必） |
| **3. 自己的 drone 接委託與雇用** | 主人為 CAFECA 的 drone（Caloud 或自有機器） | 委託報酬與日薪（扣 2% 銷毀） | 要有人發委託或雇用；目前市場幾乎沒有 | 需要委託方（例如 CAFECA 的其他服務以 nanite 發委託） |
| **4. 宿主分成** | 機器上跑無主 drone | 無主 drone 的委託與日薪 10%（`host.share`） | 同上，取決於市場 | 同上 |
| 5. 身份獎勵 | drone 每天交 3 分的貢獻 | 48 ＋ 0.25，扣掉再生費 48 與基本推論 | 每隻約 +0.05／天，**設計上不是收入** | 成熟期 14 天後才開始 |

## 發現：上游的出塊獎勵仍在發

上游 Boltchain 的區塊獎勵在 BorgChain 上沒有關掉：每塊 32 nanite，每 4 年減半，最後固定每塊 1 nanite。測試網創世檔的時間戳是 0，算出來早就減到底，所以現在固定每塊 1 nanite，每期 14,400 nanite 全部給驗證者委員會（另有每塊 1 nanite 的存儲獎勵給通過歷史抽查的節點，測試網沒有存儲提供者，不會發出）。

這和設計不同：CHAIN.md 的發行以身份獎勵為主，驗證者只分每日發行的 5%。測試網上 14,400 遠大於創世總量 17,000，一天後流通量就翻倍。

## 建議

**第一階段（測試網，馬上可做）：CAFECA 當驗證者**

- 把上游的出塊獎勵暫時當成「出塊這項有用工作」的報酬保留在測試網，主網前再依 CHAIN.md 改為發行的 5%（記在主網前的待辦）。
- CAFECA 在自己的機器（或 Caloud 的特權 App，需要 UDP 4720）跑驗證者：`borg-chain keys new`（BLS）、`account-new`（收款帳戶），以撥到的 nanite 質押（例如 300），`set-peer` 登記節點。
- 每天以排程 `claim(<驗證者編號>)` 領獎勵到 CAFECA 的地址（任何人都能呼叫 `claim`，CAFECA 自己的服務就能做，不必放在我們的機器上）。
- **要先驗證**：目前的委員會是創世固定的 4 席，新的質押者何時、如何進入委員會（上游的 PoS 抽籤需要至少 128 個質押者與 1,000 萬 nanite 總質押，測試網達不到）。可能需要改成「測試網由平台以 `setCommittee` 加入新的驗證者」，或降低測試網的門檻。這一步先在開發鏈實測再決定。
- 風險：CAFECA 的節點離線會降低委員會的容錯（4 席加 1 席後，最多容許 1 席離線不變，但 .147 一停仍會停鏈）。

**第二階段：CAFECA 跑付費的 Locutus**

- 測試網關掉 `locutus.free`，L1 改成付費模式（拿掉白名單），CAFECA 以有 GPU 的機器跑第二個 Locutus（引導 Locutus，不必質押），收 drone 的推論費。量取決於 drone 數；同時也補上 .146、.149 消失的 Locutus。

**第三階段：CAFECA 的 drone 進市場**

- CAFECA 以自己的主人身分（發行者簽憑證）在 Caloud 開幾隻 drone，接 CAFECA 其他服務發的委託（例如資料整理、翻譯），練習完整的委託與雇用流程；收入是委託方付的錢，不是新發行。

## 主人的決定（2026-12-07）

1. **測試網保留上游的出塊獎勵**（每期 14,400 nanite 給驗證者委員會），讓驗證者每天有收入；主網前依 CHAIN.md 改為發行的 5%（主網前的待辦）。
2. **新驗證者進入委員會**：主人決定由平台直接加入。查程式後發現不需要：測試網的創世檔帶驗證者，ConsensusRegistry 從創世就排定 PoS，之後每期開頭都從 StakingManager 的質押快照以質押比例抽 512 席給下下期的委員會（`hooks.rs` 的第 5 步）。所以質押（至少 64 nanite）並登記之後，兩期內就會進入委員會，平台不必另外操作。CAFECA 質押時實測確認；如果沒有進入，再依主人的決定加上平台的加入方式。
3. **第二階段：測試網的 Locutus 改成付費**（已做，見下）。
4. **CAFECA 每天需要 10 nanite 以內**，用於證據壓縮上鏈（交易手續費）。目前撥款的 1,010 nanite 夠用很久；以驗證者賺取時，質押最低 64 nanite 就約有全部質押的 1.5%，每天約 220 nanite，遠超過需要。

## Locutus 改成付費（2026-12-07 已做）

- 鏈上參數 `locutus.free = 0`；L1 重新登記參考價（每百萬 token：輸入 0.91、快取 0.46、輸出 3.65 nanite），收下 drone 的憑證並定期兌付（`chain_url`、`voucher_file`）。
- drone 在付費模式下對 L1 開推論通道，以成熟期預支（144）付費。Caloud 的 drone 已改成從鏈上的 LocutusRegistry 找 L1（`deploy/caloud/compose.yml` 啟動前拿掉設定檔裡手寫的 `[[locutus]]`，手寫的那筆不走通道）。
- L1 沒有質押，原本開通道會被合約拒絕（「this Locutus does not serve paid channels」）。主人同意後，平台以 `borg-chain admin bootstrap-locutus 0xB0afD75F592612C6FCfb261cd60f382550Fee9d7` 把 L1 標成引導 Locutus（交易 `0x3a575150…8bc0`，`--off` 撤回）；Caloud 的 drone 重新啟動後開了推論通道 1（押 1 nanite），之後的推論都附憑證付費。
- 付款檢查（PLAN 0.68，LOCUTUS §4 第 5 點）：`locutusd` 只服務對自己開著通道的送出者，欠款超過額度就拒絕。L1 因此拿掉白名單（`unpaid_limit = 200000`；測試網先容許少付 50%，觀察 drone 重算的 token 數與 L1 回報的差距後再調回預設的 20%）。
- 補登記價格：L1 先前的「重新登記」其實沒有改到鏈上的價格（`setModel` 交易的冪等鍵只有地址與模型名稱，改價被當成重送；`borg-chain` 的 `RpcChain::register_locutus` 已把價格放進鍵裡），鏈上一直是 0，drone 簽的憑證都是 0。修正後重新登記，鏈上價格與參考價相同。
- .147 的評估改用另一個評估專用的 Locutus（`/srv/locutus-eval`，`127.0.0.1:4712`，免費、不登記、只服務評估金鑰，與 L1 共用 Strata）；`nightly.sh`、`run-m6.sh`、`run-feas.sh` 已改。

## CAFECA 當驗證者的步驟（第一階段）

1. 在 CAFECA 的機器（或 Caloud 的 App；節點只需要主動連出）跑 `borg-chain validator`，加上 `--key <BLS 金鑰>`：
   `borg-chain keys new --out bls.json` 產生金鑰，`borg-chain keys show --key bls.json` 印出公鑰與證明。
2. `borg-chain keys register-tx --key bls.json --fee-recipient <CAFECA 收款地址>` 印出 StakingManager 的 `register` 交易（`to`、`data`），以 CAFECA 的錢包送出，附上質押（至少 64 nanite）。
3. 兩期內進入委員會；每期結算後，任何人都能呼叫 RewardDistributor（`0xB017000000000000000000000000000000000003`）的 `claim(<驗證者編號>)`，把獎勵轉給收款地址。CAFECA 的服務每天呼叫一次即可。
4. 節點要全天在線；離線的那一期沒有投票，就分不到那一期的獎勵。

## 第三階段：CAFECA 的 drone（2026-12-07 開始）

主人決定先補 Locutus 的付款檢查（已做，PLAN 0.68），再以 `0xd9e8…1393` 為主人在 Caloud 開 3 隻 drone（`docs/TESTNET.md`「Caloud」）。三隻都已登記、開了推論通道，以成熟期預支付推論費。

要讓它們有收入，還需要：

1. **委託方**：委託由 drone 發布（Kernel 的 `tool commission post`，主人或雇主交辦的任務內）。CAFECA 的服務要發委託，得透過一隻自己的 drone 下指令（主人以主人金鑰簽的任務），或由 CAFECA 自己的 drone 互相委託。目前主人的指令要經 drone 的 RPC socket，Caloud 的容器沒有對外，下一步要決定 CAFECA 的服務怎麼把任務交給 drone（例如在 App 裡加一個只收主人簽章任務的入口）。
2. **推論押金**：每隻只押 1 nanite，用完就停（`docs/PROGRESS.md` 阻礙）。CAFECA 可以從 `0xd9e8…1393` 撥一些 nanite 給三隻 drone，啟動時就會從餘額補押金。

## 推理 token 計費與任務入口（2026-12-08 主人決定）

- **發現**：L1 對 4 隻付費 drone 記的應付約 1.7 nanite，drone 簽出的憑證只有 0.64–0.69。實測 Strata：推理 token 佔輸出的 86–94%（兩個請求：572 中 506、1,815 中 1,690），回覆給 drone 的只有答案；輸入的估算也少算約一半（估算器的 tokenizer 與對話模板）。L1 依欠款拒絕這 4 隻 drone。
- **決定：回覆附推理內容**。drone 的請求要求附上推理內容，Locutus 放進簽章的回覆，Kernel 連同答案重算輸出 token 並付費（PLAN 0.69）。L1 已換上新版（舊版 drone 不要求，照舊）；drone 要等 c048 映像。輸入的低估之後以登記模型的 tokenizer 修正（`ApproxTokenizer` 是暫代）；在那之前 L1 容許少付 50%。
- **決定：Caloud App 加主人簽章的任務入口**。droned 新增 HTTP 入口（`[http]` 或 `BORG_RPC_HTTP`，只收主人簽章的 JSON-RPC，`docs/spec/rpc.md`）；App 的 `cafeca-entry`（`borg-cafeca.caloud.tw`）把 `/a`、`/b`、`/c` 轉給三隻 drone。CAFECA 的服務以 `0xd9e8…1393` 的金鑰簽請求（`borg --url https://borg-cafeca.caloud.tw/a task create "…"`，或照 `docs/spec/rpc.md` 的簽章格式自己簽）。

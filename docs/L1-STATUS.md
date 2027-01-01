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
| 平台供應節點 | `[platform]`：節點以 WebSocket 主動連到平台的 Locutus 集線器（任何執行這個協定的平台，sinobee.ai 是第一個），以 EIP-191 簽 challenge 證明地址（平台只接受後台登錄的地址；集線器的名稱與 `[platform] hub` 或連線位址的主機名稱不符時不簽）；派來的 OpenAI／Anthropic 請求原樣交給後端、串流原樣送回，結束時送簽章收據（請求雜湊、模型、token）；可取消、自動重連；選用的 `wait_ready`（後端就緒才連線、停了就斷線）；收到 SIGTERM 時收尾（進行中的請求最多等 `stop_grace_s` 秒）；`listen = []` 時只供應平台。規格 `docs/spec/locutus-platform-link.md` | `tests/link.rs`（握手與 viem 產生的簽章相同、不簽別的集線器的 challenge、後端就緒才連線、收尾、超過 8 MiB 的串流的用量、兩種格式的預設思考等級、串流與 UTF-8 邊界、收據、取消、拒絕後重連、後端不通）；與 SinoBee.ai 的集線器實測（見下） |
| 按需載入 | `[on_demand]`：有請求才以 `start` 啟動後端、等 `GET /models` 就緒；閒置 `idle_s` 秒（沒有進行中的請求，`activity_file` 也沒被寫）就以 `stop` 停止，釋出顯示記憶體 | `ondemand::tests`（啟動一次、閒置停止、再請求重啟；節點外的使用延後停止；一直不就緒是錯誤） |
| 評估 | `borg-eval --p2p NAME=MULTIADDR@OPERATOR#MODEL`；`--vision` 也接受 p2p 端點；`--vision` 可以多個（依序）；每次重複一把 drone 金鑰（冪等重送以送出者區分）；`BORG_EVAL_KEY` 可列多把（白名單用） | `harness.rs` `factories_see_which_repeat_they_run_in` |

## 實驗伺服器上的節點

- `/srv/locutus`：`locutusd` 在 Strata（Qwen3.8-Flash-Next IQ3_S）前面，地址 `0xb0afd75f592612c6fcfb261cd60f382550fee9d7`，
  節點 ID `16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw`。模型 sha256 是兩個 GGUF 分檔的 sha256 以 `+` 連接。
- **按需載入（2026-11-02，主人要求 GPU 未使用時釋出顯示記憶體）**：Strata 只在有請求時啟動（冷啟動約 1 分鐘），
  閒置 10 分鐘後停止，顯示記憶體由 48 GB 降到 0.4 GB（剩下的是別的帳號的 ComfyUI）。`serve.log` 的修改時間算作使用，
  評估腳本直接呼叫 Strata（例如 `--judge`）時不會被停；但這類腳本要自己先啟動 Strata（`sudo /srv/strata/start.sh`）。
  節點仍以 `/srv/locutus/start.sh` 啟動（建立 systemd 服務被安全檢查擋下，需要的話請主人設定）。
- 目前只聽 `127.0.0.1:4710`：伺服器沒有防火牆，免費模式公開監聽等於讓任何人使用 GPU。要從外部使用時以 SSH 通道，或等推論通道（C2）的付費模式。
- 端對端：`borg-eval` 經 L1 跑固定 20 題：19/20（csv-sum 宣告完成但結果不對；這次沒有審查者），平均 3.8 步，
  沒有任何回覆被驗證拒收；節點計量 76 個請求，等於 20 題 × 3.8 步。

- **視覺節點（.146）**：`/srv/locutus-vision`，systemd `borg-locutus-vision`。
  - 後端是 Ollama gemma4:12b（第一輪是 e4b），`vision = true`。
  - 地址 `0x5f3d9278f9d3cc62b7f418707b9304ef144d712d`，端點 `/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz`。
  - 對外監聽，但只服務白名單上的 .147 評估 drone（3 把金鑰，每次重複一把）。
  - Ollama 預設閒置 5 分鐘卸載模型，所以不需要按需設定；.149 同樣。
- **第二個視覺節點（.149）**：`/srv/locutus-vision`，以 `start.sh` 啟動，後端是 Ollama gemma4:31b（部分在 CPU 上跑，中位數 17 s）。
  - 地址 `0x11d1e2175bbd48f60802071fd87e5839b6d76c2f`，端點 `/ip4/211.22.118.149/tcp/4711/p2p/16Uiu2HAmGev5s2Ye8sPmteSJHwHykbT4ufKcZmGy8gxPDUR8AedA`，白名單同 .146。
  - 每次 look 都會問它（`look_reviewers = 2`，任一個說有問題就算有問題）；第一個視覺節點斷線時也由它接手。見 `docs/eval/2026-11-02-look-models.md` §7。
  - 選型與端對端結果（look 29 題 × 3，獨立重複：83/87）見 `docs/eval/2026-11-02-look-models.md`。

- **平台供應節點（2026-11-04）**：
  - 跨語言實測：Rust 的 `locutusd` 連上 SinoBee.ai 的 `scripts/locutus-hub.ts`。串流、收據（viem 驗證）、模型改名、計量、集線器重啟後自動重連都正常。
  - 在 .147 對真的 Strata 測試（`examples/link_probe.rs` 扮演集線器）：
    - OpenAI 串流：冷啟動 Strata，第一個位元組 30 s；
    - OpenAI 非串流：1.1 s；
    - Anthropic 串流：0.6 s；
    - 收據簽章與用量都正確。
  - **已上線（2026-11-04）**：
    - 路徑：Cloudflare → .150 的 Nginx Proxy Manager（Docker，proxy host #15 sinobee.ai，Advanced 加上 `location /locutus/link`）→ 集線器（只聽 Docker 閘道 172.18.0.1:10026；`.env` 設 `LOCUTUS_HUB_HOST`／`LOCUTUS_HUB_URL`）。
    - .147 的 L1 節點加上 `[platform] url = "wss://sinobee.ai/locutus/link"`，以 `147-strata` 連上，跨過 Cloudflare 的閒置逾時仍穩定。
    - 換下的檔案留在 `/srv/locutus/*.prev-*`。
    - 剩下：在後台同步模型目錄，為 `locutus/qwen3.8-flash-next-iq3_s` 定價並開放。
  - **視覺節點也供應平台（2026-11-05）**：.146（`gemma4-12b`）與 .149（`gemma4-31b`）的 `locutus.toml` 加上 `[platform]`，
    原本的 p2p 白名單服務不變。
    - Ollama 在 16 GB 顯示卡預設上下文只有 4096，平台的請求會被截斷：改用 `gemma4:12b-c32k`（.146，仍 100% GPU）
      與 `gemma4:31b-c16k`（.149，速度與 4096 相同，約 12 s）。權重相同，`model_sha256` 不變。
    - 平台的 OpenAI 格式請求沒指定思考程度時，節點加上自己的 `reasoning_effort`（Gemma 4 為 `none`）。
    - .146 的系統是 Ubuntu 22.04（glibc 2.35）：執行檔以 `cargo zigbuild --target x86_64-unknown-linux-gnu.2.31` 建置；
      musl 不行（`borg-exec` 的沙箱用到 glibc 才有的常數）。
    - 換下的檔案留在 `/srv/locutus-vision/*.prev-platform`。

## Locutus l012

2027-01-01 · [DeepSeek 節點](../deploy/locutus/README.md#l012)

| 項目 | 驗收依據 |
|---|---|
| 實機故障 | l011 通過自檢，後端已載入，但 `locutusd` 回報 `engine=healthy`、`reason=model_failed`。內部金鑰查不到模型，直接請求回 404。 |
| 版本來源 | [dsv41 的 INFO](https://github.com/Niko1221/Strata/blob/v0.2.47/engine/src/dsv41/ds4_model.cu#L17312-L17314) 回報 `engine=ds4-0.1`。[Strata 的載入流程](https://github.com/Niko1221/Strata/blob/v0.2.47/terminal/serve/server.py#L1575-L1578) 用此值覆蓋清單版本，[模型屬性](https://github.com/Niko1221/Strata/blob/v0.2.47/terminal/serve/server.py#L11815-L11817) 因此顯示 `Strata ds4-0.1`。 |
| 自檢 | `verify-engine.py --deepseek` 驗簽與核對檔案後，執行 `strata-dsv41 --version`，比對 0.1.99 與 BUILD.json 的提交。 |
| 代號與能力 | `deepseek_runtime_label_needs_the_pinned_engine_and_startup_checks` 在舊版重現誤判。新版拒絕錯誤版本、未知代號、其他模型及缺少自檢的代號。原有 `deepseek_requires_verified_runtime_and_template` 繼續檢查模板及能力上限。 |

## Locutus l011

2027-01-01 · [DeepSeek 節點](../deploy/locutus/README.md#l011)本機驗收

| 項目 | 結果 |
|---|---|
| 引擎 | 在 Linux amd64 映像核對 dsv41 0.1.99 的清單、簽章及檔案。載入與服務版本矛盾時停止派送。 |
| 模型能力 | 用 1214 第一個 GGUF 分片的聊天模板測試 Strata。未知模板、漏做自檢或缺少引擎驗證時不宣告強制工具與嚴格驗證。 |
| 跨服務測試 | 本機 AIHub 與實際 locutusd 透過 WebSocket 派送。以合成輸出通過映像內 Strata 的驗證路徑，含指定工具、平行呼叫、錯誤工具、有效／無效／無解 Schema 與串流錯誤。 |
| 正式驗收 | 待測實卡長上下文、首個 token 延遲、持續吞吐量與記憶體。合成輸出不計入模型推論成績。 |

## 尚未完成

| 項目 | 原因 |
|---|---|
| 推論通道、憑證兌付、付費模式 | 鏈 C2（`InferChannel`） |
| 文法約束解碼 | 請求帶行動格式的 JSON Schema，後端（Strata）是否以它約束取決於後端；llama.cpp 後端支援 `response_format` |
| 似然稽核、主動稽核 | L2（需鏈 C2） |
| 交叉比對不一致的證據送稽核 | 本機日誌已保存請求與 `CrossCheck` 事件；送出的流程在 L2 |
| 連線重用 | 目前每個請求建立一次 libp2p 連線（約數十毫秒）；之後改為長連線 |
| QUIC、打洞、中繼 | libp2p 的後續工作（與 M1 相同） |

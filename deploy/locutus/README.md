# 供應平台的 Locutus 節點映像

目前的 DeepSeek 節點請看 [l013 建置與部署](#l013)。舊版 Qwen、測試後端及當時的預設值保留供查閱。

> 2026-12-16 建立。計畫與現況：`docs/AIHUB-LOCUTUS-PLAN.md`；協定：`docs/spec/locutus-platform-link.md`。
> **現況（2026-12-17）：`mock` 預設檔已在本機走完（握手、三種格式、收據、SIGTERM、降權、後端金鑰、下載與核對）。映像 `l001` 已建置、推送並公開，`mock` 在 Docker 裡走通（主人的 Mac，amd64 模擬：握手與三種格式的收據）；`qwen4-35b-a3b` 預設檔的檔案清單與 sha256 已填，但沒有在有 GPU 的機器上執行過。**

映像 `ghcr.io/cafeca-io/borg-locutus:<標籤>`（`l001` 起）以 Strata 官方的 CUDA 13 映像為基底（`ghcr.io/niko1221/strata:0.2.33-cuda13`，以摘要固定），加上 `locutusd`、測試用的假後端與啟動腳本。節點只供應一個平台：主動連到平台的集線器，不聽任何對外的埠，不接 BorgChain。

## 環境變數

| 變數 | 必填 | 說明 |
|---|---|---|
| `LOCUTUS_HUB` | 是 | 集線器位址，`ws://` 或 `wss://` |
| `LOCUTUS_HUB_NAME` | 否 | 集線器自稱的名稱（challenge 的 `hub`）。不設的話是 `LOCUTUS_HUB` 的主機名稱；名稱不符時節點不簽、連不上 |
| `LOCUTUS_MODEL` | 是 | 模型預設檔 id（`presets/` 的檔名）；不在清單或顯示記憶體不夠時啟動失敗，不自動降級 |
| `LOCUTUS_KEYSTORE_PASSWORD` | 是 | 節點金鑰 keystore 的密碼，至少 16 個字元。用平台的加密變數注入；只交給 `locutusd`，後端拿不到 |
| `LOCUTUS_SLOTS` | 否 | DeepSeek 預設 1，舊版 Qwen 預設 2 |
| `LOCUTUS_CONTEXT` | 否 | 每槽上下文長度。l013 預設 262144，l012 預設 32768 |
| `LOCUTUS_STRATA_TOKENIZE` | 否 | l013 的 DeepSeek 映像預設為 1，啟用後以本機 Strata 的對話模板計數 |
| `LOCUTUS_VRAM_MB` | 否 | 顯存預留量，未設時採用 `CALOUD_GPU_MEMORY_MB` 或整卡容量。DeepSeek 只接受完整顯卡，請勿以此變數模擬引擎硬上限 |
| `LOCUTUS_REASONING` | 否 | 請求沒指定時的預設思考等級：`none`、`low`、`medium`、`high`，預設 `low` |
| `LOCUTUS_TIMEOUT_S` | 否 | 單一請求上限，預設 1800 |
| `LOCUTUS_STOP_GRACE_S` | 否 | 收到 SIGTERM 後等進行中的請求幾秒，預設 30；容器的停止寬限要比它長 |

## 健康檢查

映像的 `HEALTHCHECK` 是**存活檢查**，不是就緒判斷（`l002` 起）：

- 下載權重、核對 sha256、產生金鑰、載入模型期間都回報 healthy，部署不會因為等待逾時而失敗。
- 只有流程壞了才 unhealthy：啟動腳本沒在跑，或後端、`locutusd` 其中一個結束了（這時容器也會自己以非 0 結束）。
- l008 會在啟動時連線並回報進度。只有平台顯示引擎正常、模型已載入且可接單才算就緒。

`l003` 的 `qwen4-35b-a3b` 也起不來：少了 tokenizer 的四個檔案（指定自己的模型檔時 Strata 不會自己下載 tokenizer），`l004` 加上，並在後端結束時把 Strata 安裝紀錄（`/data/state/strata/launch/docker.setup.log`）的結尾印到 log。`l002` 的 `qwen4-35b-a3b` 起不來：啟動腳本把就緒檢查的字串寫進 `locutus.toml` 時引號沒處理好（`mock` 沒有這個設定，所以沒測到），`l003` 修正。

`l001` 的健康檢查要等模型載入完成才 healthy（最多等 2 小時），第一次下載約 50 GB 時部署會等到逾時。

## compose 要設的

Strata 的要求（它的 Docker 說明）：

```yaml
    ulimits: { memlock: -1 }     # 引擎會鎖定大量記憶體
    shm_size: 2g
    stop_grace_period: 3m        # 卸載模型要時間；要比 LOCUTUS_STOP_GRACE_S 加兩分鐘長
    # 不要設記憶體上限：引擎依主機的記憶體規劃，會載入數十 GB
```

主機的 NVIDIA 驅動要 580 以上。

## 資料（`/data`，具名 volume）

- `node/`：`key.json`（節點金鑰，v3 keystore）、`meter.json`（用量）、`locutus.toml`（每次啟動由變數重新產生）。
- `models/<預設檔>/`：權重。
- `Strata-data/`、`state/` 等：Strata 自己的資料（準備好的模型包、設定）。

容器以 root 啟動：Strata 的映像需要 root 才能用 GPU 裝置與鎖定記憶體。`locutusd` 由啟動腳本降為使用者 `locutus`（uid 10001），`node/` 歸它；後端拿不到 keystore 的密碼。後端在容器內聽所有位址，由每次啟動隨機產生的金鑰保護，只有後端與 `locutusd` 知道。

- 第一次啟動自動產生金鑰；每次啟動在 log 印出 `locutus: node 0x…`，管理者把這個地址登錄到平台後臺。
- **volume 遺失等於換一個地址，要重新登錄。** 備份只需要 `node/key.json`：它是加密的，可以直接複製出來保存；還原時放回 `/data/node/key.json`，並用同一個 `LOCUTUS_KEYSTORE_PASSWORD`。密碼換了就打不開。
- 權重已在 volume 時不重新下載；每次啟動都核對 sha256，不符就不啟動。

## 模型的 `sha256`（hello 與收據裡的 `model_sha256`）

檔案清單的雜湊：每個檔案一行 `<檔名> <sha256>`（一個空白、小寫十六進位、行尾換行），依檔名的位元組順序排序，整份文字的 sha256。啟動時 log 會印出來。沒有檔案的預設檔（`mock`）是預設檔 id 的 sha256。

## 預設檔

| id | 後端 | 狀態 |
|---|---|---|
| `deepseek-v4.1-flash-1214` | Strata 0.2.47，dsv41 0.1.99 | l013 使用 DeepSeek 專用映像，不包含假後端 |
| `mock` | 映像內的假後端（`examples/mock_backend.rs`），不需要 GPU、不下載 | 可用：給平台測試集線器 |
| `qwen4-35b-a3b` | Strata 的 Ultra 檔 | 檔案與 sha256 已固定；**沒有在有 GPU 的機器上執行過** |

`qwen4-35b-a3b` 的檔案（Hugging Face `strata-engine/Qwen4-35B-A3B-Strata`，固定在版本 `7075570a`，合計約 50.2 GB）：

| 檔案 | 大小 | sha256 |
|---|---|---|
| `Qwen4-35B-A3B-Ultra.strata` | 28.08 GB | `63c6473c4e561457590e9b209ad6b0366011a60fdec12f6d74781e2bb2205438` |
| `Qwen4-35B-A3B-PLE-Q8_0.gguf`（n-gram 嵌入表，放主機記憶體） | 21.76 GB | `d40e5a44c5859d1a9c215c219feb1108d212898f8f3b74565703e3147d7bbf56` |
| `Qwen4-35B-A3B-MTP.strata`（草稿層） | 0.38 GB | `a88c15d27b271bb379ff03755c49bea761d5c17ec55ddb0b3ef36e1a3eebcbc2` |
| `tokenizer.json` | 13.3 MB | `acfb8b5f1aefe5b6705cb33f4bd82e0525efcd6c26658f26a15397696983262e` |
| `tokenizer_config.json` | 8.6 kB | `316eca8075beddb07a7b31357de252d0a208b9e550d44ec723459e46c8dafda9` |
| `chat_template.jinja` | 11.9 kB | `33d8fe1cbc49b3320af4afe54b00b9cb14dbf26745e2284fa601bbf46eb958e0` |
| `generation_config.json` | 201 B | `fd7aeda4b1c5c23c80381ab32a06bde66a1da9a0266a3ae75eff7395c83a09fc` |

這份清單的雜湊，也就是節點宣告的模型 `sha256`：`79878507444ed545b38fe628311e530db5e82fb0b63d0af75fec1a49fdd4457d`。

新增模型：加一個 `presets/<id>.sh`（檔案清單、最低顯示記憶體、最大上下文、`preset_start`），出新標籤。

檔案清單的寫法：`PRESET_FILES` 每行「檔名 sha256 網址」。還不知道 sha256 時先寫 `TODO`，以 `LOCUTUS_PIN=1` 啟動一次會印出算好的幾行；貼回去之前要和來源公布的 sha256 對過。

## 用 `mock` 測集線器

```yaml
services:
  locutus:
    image: ghcr.io/cafeca-io/borg-locutus:l009
    environment:
      LOCUTUS_HUB: ws://gateway:8080/locutus/link
      LOCUTUS_HUB_NAME: aihub.caloud.tw      # 集線器自稱的名稱；和位址的主機名稱相同時可以不寫
      LOCUTUS_MODEL: mock
      LOCUTUS_KEYSTORE_PASSWORD: ${LOCUTUS_KEYSTORE_PASSWORD}
    volumes:
      - locutus:/data
volumes:
  locutus:
```

假後端回固定的內容：一般對話、串流、有 `tools` 時的工具呼叫、有 `response_format` 時的 JSON、Anthropic 格式，都帶 `usage`。`MOCK_DELAY_MS` 調大可以測取消。

## 舊版 Qwen 與測試映像

```sh
cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31 -p borg-locutus --bin locutusd --example mock_backend
cp target/x86_64-unknown-linux-gnu/release/locutusd deploy/locutus/
cp target/x86_64-unknown-linux-gnu/release/examples/mock_backend deploy/locutus/mock-backend
cd deploy/locutus
docker login ghcr.io          # GitHub 帳號，權杖要有 write:packages
./build-push.sh l009
```

- 推送後到 GitHub 的 Packages 把 `borg-locutus` 設成 Public，Caloud 才拉得到。
- 換 Strata 的版本：`STRATA_IMAGE=ghcr.io/niko1221/strata:<版本>-cuda13@sha256:<摘要> ./build-push.sh <新標籤>`，並重跑驗收。

## 早期 Qwen 待驗項目

- `MODEL_PATH` 指到我們下載的資料夾時，Strata 是否還要另外下載東西（例如 tokenizer）。
- 顯示記憶體上限：以 `STRATA_SET` 的 `vram-reserve-mib` 傳給引擎，是否生效、40 GB 下的實際用量；`LOCUTUS_STRATA_SET` 可以不重建映像就補設定。
- `CONTEXT` 是每個槽位還是合計；閒置時是否會卸載模型。
- gVisor 內的 `nvidia-smi`、`memlock`、root。
- 對真的 Strata：串流的 `usage`、思考 token 的計法、Anthropic 格式的預設思考等級。

## l006 模型識別

對外仍使用 `locutus/qwen4-35b-a3b`。Ultra 預設檔將 `backend_model` 設為 `qwen4-35b-a3b-ultra`，和 Strata v0.2.33 的 `qwen4_family.model_key("Ultra")` 一致。推論和模型比對共用此值。Strata 的 `/health` 回傳正常且模型已載入、`/v1/models` 也列出相符的就緒模型時才可接單。模型異動時可從節點日誌 `locutusd: model report` 查閱 expected、actual、state、engine 及 reason。

`crates/borg-locutus/tests/fixtures/strata-ultra.json` 取自 l005 映像原版 serve/server.py（Strata v0.2.33，4f07a6b）搭配官方 q4s_mock_engine.py、本機 32768 上下文及 Ultra 模型名稱的 HTTP 實測。上限取決於執行環境，請勿將測試值寫入正式設定。

## l007 能力與版本

在同一份乾淨的 Borg checkout 編譯並建置。建置腳本把標籤與目前 HEAD 寫入 OCI 標籤及節點環境，hello.agent 以 `locutusd/版本 標籤@完整提交` 回報。這是建置資訊，不能當成映像簽章。

- [Strata 0.2.33 的 /props](https://github.com/Niko1221/Strata/blob/4f07a6b1821ddb9f367ed113d68341d7761b1ceb/terminal/serve/server.py#L8647-L8675) 以 model_alias 核對已載入的模型。chat_template_caps 提供工具宣告、工具歷史、平行呼叫與推理歷史。探測失敗時仍可依健康檢查及模型清單派送，不沿用上次的額外能力。
- 預設 Qwen4 Ultra 的模板 SHA-256 為 `33d8fe1c…`，Strata 讀取後換行正規化為 LF，雜湊變為 `fa5c7fb0…`。核對後才能推定 [指定工具](https://github.com/Niko1221/Strata/blob/v0.2.33/terminal/serve/frontend.py#L1406)、推理輸出與 [JSON 格式](https://github.com/Niko1221/Strata/blob/v0.2.33/terminal/serve/structured.py#L76)。只有引擎內附 Python 能匯入驗證套件才宣告 JSON Schema。這是生成後驗證，並非約束解碼。更換映像或模板時需重驗。
- 驗收請使用內部金鑰核對 /v1/models，再檢查具名工具、平行工具及 JSON 回應。模板能表示多個呼叫，不保證模型一定會選用工具或遵循平行開關。

## l008 可重現的引擎與啟動進度

- 保持 Strata Terminal 0.2.33，使用 [v0.2.44 發布清單](https://github.com/Niko1221/Strata/releases/tag/v0.2.44) 選定的 Linux AMD64 CUDA 13 Qwen 引擎 0.1.94。建置時下載 638,138,027 bytes 並比對封裝與清單 SHA-256。建置和啟動均以 Strata 的信任金鑰驗簽並核對檔案。啟動時只使用映像中的本地更新來源。換版需同步檢查 Dockerfile、verify-engine.py 與上游清單。
- 建置腳本可重用 Borg 下的 `target/locutus/qwen-0.1.94/qwen.tar.gz`。先比對固定 SHA-256，再以 BuildKit 具名 context 使用，缺檔或不符時改用 Dockerfile 固定的官方來源。
- schema.lock 固定 Python 3.12 相依套件與雜湊。建置與啟動時透過 Strata 的 prepare_format 驗證合法物件、錯誤型別、必填及額外欄位。未通過即停止。這是原生輸出驗證，模型生成不符時 Strata 會回報 structured_output_failed。
- 授權成功後可見啟動階段。模型檔案皆核對通過才執行後端。舊平台仍等候後端就緒。新平台驗收須核對啟動中不派送、模型就緒後內部目錄出現 structured_outputs、引擎版本與重啟後版本一致。

## l009 啟動階段

先更新 AIHub 以接受 model_prepare。權重校驗後，Strata 的準備與完整性檢查顯示為準備模型檔案，開始載入後忽略延遲的準備訊息。

## l013

從 Borg 倉庫根目錄執行。Docker 需已登入 GHCR 並有套件寫入權限。建置腳本會把目前的 Git 提交寫入映像。

```sh
cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.31 -p borg-locutus --bin locutusd &&
install -m 0755 target/x86_64-unknown-linux-gnu/release/locutusd deploy/locutus/locutusd &&
./deploy/locutus/build-push.sh l013 &&
docker buildx imagetools inspect ghcr.io/cafeca-io/borg-locutus:l013
```

- 使用 `Dockerfile.deepseek`，沿用 l010 的六個權重檔與 `/data`。Strata 0.2.47 的 Python 3.12 安裝 `schema.lock` 指定版本並比對雜湊。建置與啟動都要驗證引擎、檢查 JSON Schema 正反例和 DSML 的強制與指定工具前綴。
- Caloud 保留 `gpu_singleton: true`，省略 `x-caloud.gpu_memory`。整卡預留防止其他服務共用。若預留值低於驅動顯示的容量，或無法取得卡容量，節點會在下載前結束。GPU 預留不代表模型已載入。
- 就緒條件包括模型清單、健康檢查與 `/props` 一致。模板須符合 1214 的實際雜湊，並通過引擎與驗證器自檢，才回報推理、可指定工具及嚴格輸出。Schema 驗證發生在 Strata 送出最後答案之前，不保證模型每次都能產生合規答案。
- dsv41 的 `INFO engine=ds4-0.1` 會讓 Strata 在 `/props` 送出 `Strata ds4-0.1`。只有通過清單、簽章、檔案、執行檔版本與提交核對的 0.1.99，且啟動自檢成功，才接受這個完整代號。節點仍回報 `engineVersion=0.1.99`。其他版本和模型不能沿用這個代號。
- 確認遠端映像可讀取後，才將 AIHub 的映像標籤改成 `l013`。驗收要涵蓋錯誤 Schema（400）、無解條件（502 或串流錯誤）、工具選擇、首個 token 耗時及長上下文顯存用量。若需復原，保留整卡預留、節點身分與資料卷。舊版 `l010` 只提供基本能力，不能用於嚴格驗證。

### l012 相容性

l013 預設使用 262,144 token、單槽。正式部署仍由 AIHub Compose 明訂上下文、槽位與整卡預留。啟用 `LOCUTUS_STRATA_TOKENIZE=1` 的節點會與新版集線器協商 [對話分詞](../../docs/spec/locutus-platform-link.md#l013)。舊平台仍能派單。舊節點未宣告分詞能力時，只能提供估計值。已宣告分詞能力但查詢失敗時應回覆暫不可用。管理頁會標示計數來源。

### l011

實機會把 dsv41 的代號誤判為版本衝突。即使 Strata 已就緒，節點仍回報 `model_failed`，AIHub 會停止派送。詳見[驗收紀錄](../../docs/L1-STATUS.md#locutus-l012)。

### l010 · DeepSeek-V4.1-Flash-1214

在本目錄執行 `./build-push.sh l010`，使用 Dockerfile.deepseek 和 linux/amd64 的 locutusd。
固定 [Strata 0.2.47](https://github.com/Niko1221/Strata/tree/v0.2.47) CUDA 13 及 [ISTA-DASLab 權重](https://huggingface.co/ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF/tree/02631ea947c2548e52b520d72a8fe63d43804bf5)。
五個 IQ1_S 分片與 IQ4_NL Engram 合計 214,435,721,541 bytes。第一次啟動前建議 /data 至少有 210 GiB 可用空間。
預設一個槽位、32,768 tokens，關閉視覺與 DSpark。節點沿用 /data/node，下載可續傳，逐檔校驗。
內部模型為 `locutus/deepseek-v4.1-flash-1214`，上游為 `deepseek-v4.1-flash-gsq-rco-iq1_s`。
部署後核對引擎載入、實際 GPU 與主記憶體用量、模型清單及第一筆推理。回復舊版需同時改回 l009 和 qwen4-35b-a3b。

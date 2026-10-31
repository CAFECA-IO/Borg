# 評估：Strata 上的 Qwen3.8-Flash-Next（實驗用 Locutus 節點）

> 2026-10-31。主人的伺服器 `cafeca-aich-001`（211.22.118.147）：Ubuntu 24.04、28 核、188 GB RAM、NVIDIA RTX A6000 48 GB
> （驅動 560.35）。Strata 提供 OpenAI 相容端點，當成 Locutus；同一台機器上以 Ollama 跑 Gemma 4 作為對照。
> `borg-eval` 在伺服器上以沒有 sudo 的帳號 `borgeval` 執行（模型產生的指令在共用機器上執行，不能用有 sudo 的帳號）。

## 結果

| 受測對象 | 引擎 | 通過 | 成功率 | 平均步數 | 格式錯誤率 | 繁中純度 | 回覆中位數 (ms) | 輸入 token | 輸出 token |
|---|---|---|---|---|---|---|---|---|---|
| **Qwen3.8-Flash-Next IQ3_S**（`--repeat 3`） | Strata | **30/30** | **100%** | **3.6** | 0.0% | 100.0% | 2820 | 172868 | 3450 |
| Qwen3.8-Flash-Next IQ3_S（`--repeat 1`） | Strata | 10/10 | 100% | 3.7 | 0.0% | 100.0% | 2595 | 58458 | 993 |
| gemma4:31b-it-q8_0 | Ollama | 9/10 | 90% | 6.3 | 0.0% | 100.0% | 10490 | 108647 | 3297 |
| gemma4:e4b | Ollama | 8/10 | 80% | 5.3 | 0.0% | 100.0% | 2873 | 106081 | 7557 |

| 任務 | Qwen3.8-Flash-Next | gemma4:31b | gemma4:e4b |
|---|---|---|---|
| count-lines、grep-todo、hello-file、json-active、rename-ext、scaffold、zh-summary | ✅ | ✅ | ✅ |
| csv-sum | ✅ | ❌（8 步用完） | ✅ |
| fix-typo | ✅ | ✅ | ❌（8 步用完） |
| largest-file | ✅ | ✅ | ❌（思考用完輸出額度，答案是空的） |

與 Mac 上的結果（`2026-10-31-mac-*.md`）比較時注意：這裡是 Linux（GNU 指令）、Gemma 兩者只跑 1 次，Mac 上是 macOS（BSD 指令）、3 次。
同一題重複幾乎都得到相同結果，所以 1 次與 3 次的差別主要在穩定度，不在平均。

## 判斷

- Qwen3.8-Flash-Next（125B MoE，Strata 的 IQ3_S）是目前唯一全部通過的模型，而且步數最少（3.6 步：讀、做、檢查、完成），
  沒有一次多餘的 `think`；回覆中位數 2.8 秒，與 4B 的 gemma4:e4b 相當，是 gemma4:31b 的四分之一。
- 它在 A6000 上幾乎占滿 48 GB VRAM（專家快取 39.9 GB）並用約 27 GB RAM；在共用的機器上會和其他 GPU 工作搶資源（見「營運」）。
- 作為 Locutus：品質足以當主要的思考來源。M0 的 drone-lm 選定應以它為「教師」上限，看較小的模型（gemma4:e4b、gemma4:12b）
  蒸餾後能接近多少。

## Borg 在這次實驗中發現並修正的問題

| 問題 | 修正 |
|---|---|
| Ollama 0.31（llama.cpp）對每個請求回 HTTP 400「failed to parse grammar」：行動格式的 JSON Schema 帶有 `maxLength` 8,000 與 1,000,000，llama.cpp 把它展開成同樣次數的重複規則 | schema 不帶長度上限；上限由 `ModelAction::parse` 檢查（commit 80094d4） |
| gemma4:31b 在思考之後把最後的行動包在 ```json 程式碼框裡，任務在最後一步失敗 | 整段被一個程式碼框包住的回覆先拆框再解析 |
| `borg-eval` 的事前檢查只給 32 個 token，思考模型一定不通過 | 改為與 Kernel 相同的 1024 |

## Locutus 節點的架設紀錄

Strata 的預建 CUDA 12 引擎需要驅動 575.51 以上（CUDA 13 需要 580.65），這台機器是 560.35，所以引擎改為自行編譯；驅動沒有更動。

```sh
# 1. Strata Terminal（使用者層級，資料放在 /srv/strata）
curl -fsSL https://github.com/Niko1221/Strata/releases/latest/download/install.sh -o install.sh
STRATA_DATA_DIR=/srv/strata/data sh install.sh
# 2. 下載並準備模型（IQ3_S：83.6 GB 模型＋5 GB 草稿層；記憶體約 54.8 GB）
STRATA_CUDA=12 strata launch --family qwen --model iq3_s --data-dir /srv/strata/models \
  --context 64k --vision off --access local --port 8080 --no-api-key --yes --no-tui
#    → 模型準備完成，但「找不到這台電腦的引擎」（驅動太舊）
# 3. CUDA 12.6 toolkit（只裝 toolkit，不動驅動；Ubuntu 套件的 nvcc 12.0 不支援 >4 KB 的 kernel 參數）
sudo apt-get install -y --no-install-recommends cuda-toolkit-12-6 cmake ninja-build
# 4. 從原始碼編譯引擎（sm_86、gcc 12）
git clone --depth 1 https://github.com/Niko1221/Strata.git /srv/strata/src && cd /srv/strata/src
cmake -S . -B build-cu126 -G Ninja -DCMAKE_BUILD_TYPE=Release -DSTRATA_ENABLE_CUDA=ON -DSTRATA_BUILD_TESTS=OFF \
  -DCMAKE_CUDA_ARCHITECTURES=86 -DCMAKE_CUDA_COMPILER=/usr/local/cuda-12.6/bin/nvcc \
  -DCMAKE_CUDA_HOST_COMPILER=/usr/bin/g++-12 -DCMAKE_C_COMPILER=gcc-12 -DCMAKE_CXX_COMPILER=g++-12
cmake --build build-cu126 --target strata -j 16
# 5. 以 setup 產生的設定（~/.local/share/strata/install/strata-iq3_s.json）複製一份，exe 指向自編的引擎
#    → /srv/strata/strata-iq3_s-local.json，然後啟動服務（只聽 127.0.0.1）
cd /srv/strata/data/terminal/0.1.54
./python/bin/python3.12 serve/server.py --engine strata --config /srv/strata/strata-iq3_s-local.json \
  --host 127.0.0.1 --port 8080 --no-api-key
```

啟動約 2.5 分鐘（載入 46.8 GB 專家、填滿 39.9 GB 的 GPU 專家快取），之後端點是 `http://127.0.0.1:8080/v1`，模型名稱
`qwen3.8-flash-next-iq3_s`。

### 從 Mac 使用

```sh
ssh -i ~/Documents/workspace/faith/BORG.pem -N -L 8080:127.0.0.1:8080 borg@211.22.118.147   # 另開一個終端機
# droned.toml
[[locutus]]
id = "strata"
kind = "public"
url = "http://127.0.0.1:8080/v1"
model = "qwen3.8-flash-next-iq3_s"
# 評估
cargo run --release -p borg-eval -- --tasks eval/tasks --repeat 3 \
  --locutus qwen38=http://127.0.0.1:8080/v1#qwen3.8-flash-next-iq3_s
```

### 營運

- 服務以 `setsid` 在背景執行，登出不會停，但重新開機後不會自動啟動（要常駐時改成 systemd 服務）。
- 停止：`pkill -f "serve/server.py --engine strata"`；GPU 會釋放。
- 共用機器：它占用幾乎整張 A6000。`server.py` 有 `--idle-unload SECONDS`（閒置後卸載、下次請求再載入，冷啟動約 2.5 分鐘）
  與 `--min-free-vram-mib`，需要和其他 GPU 使用者共用時可以改用。
- 這是開發用的免費端點，不是 L1 的 Locutus 節點（`/borg/locutus/1`、回覆簽章、計量都還沒有）；鏈上登記可用
  `RpcChain::register_locutus`（開發鏈的免費模式）。

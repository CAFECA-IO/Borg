# 鏈的正式名稱 BorgChain；思考津貼維持 0.25（2026-12-05）

> 主人決定。

## 思考津貼

`reward.think` 維持 **0.25 nanite**（依 `docs/eval/2026-12-04-reward-think.md` 的建議）。實測一個單元的推論花費、以及 nanite 尺度的問題決定之後再檢討。

## 名稱

- 鏈的正式名稱是 **BorgChain**（之前文件裡稱「Borg 鏈」）。上游專案 CAFECA-IO/Boltchain 保留原名；說明來源時仍寫「以 Boltchain 為上游」。
- fork 內的套件一起改名（主人選擇連 crate 名稱一起改）：
  - `boltchain` → `borgchain`（上游的節點執行檔也改名 `borgchain`），`bolt-<x>` → `borgchain-<x>`，Rust 路徑 `bolt_<x>` → `borgchain_<x>`；
  - 看得到的名稱：註解、訊息、瀏覽器畫面、fork 內的文件（`chain/README.md`、`chain/docs/`）、節點版本字串（`borgchain/v…`，libp2p identify 的 agent）。
  - Borg 自己的部分不變：`borg-chain`（BorgChain 的節點執行檔）、`borg-protocol`、`borg-node`。
- 改名以 `chain/scripts/rename-borgchain.py` 進行（可重跑、只改上面列的範圍）。之後合併上游時，先在上游的副本上跑這支腳本，再套 `patches/borg.diff`。

## 刻意不改的

改了會讓執行中的測試網分裂，或讓既有的簽章、雜湊失效：

| 類別 | 例 |
|---|---|
| 簽章與雜湊的網域標籤、被簽的文字 | `b"boltchain/vote/v2"`、`b"boltchain/genesis-seed"`、"Boltchain validator key binding…" |
| p2p 主題與協定 id | `/bolt/<chain id>/consensus`、`/bolt/<chain id>/kad/1.0.0` |
| RPC 方法 | `bolt_hostBlocks`、`bolt_getBlocks`、`bolt_relay`（drone 的 Vinculum 用到） |
| 環境變數 | `BOLT_PASSWORD`、`BOLT_COMMIT` |
| 合約 ABI、`contracts/`、`genesis/` | `stakeBolt`；創世檔內的合約位元組碼與原始碼雜湊 |
| 其他 | vault／art 的標籤、瀏覽器載入的 `bolt_vault.js`、模擬 TPM 的測試憑證、`third_party/` |

這些若要改，要和換創世一起做（另行決定）。

## 測試網

協定行為不變，測試網不需要立刻升級；下一次升級時換成改名後的執行檔即可（版本字串會變成 `borgchain/v…`）。

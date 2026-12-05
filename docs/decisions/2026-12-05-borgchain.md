# 鏈的正式名稱 BorgChain；思考津貼維持 0.25（2026-12-05）

> 第一步只改套件與看得到的名稱；第二步（同日）把其餘名稱也一併改，見「第二步」。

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

## 第二步：其餘名稱也一併改（同日，主人決定）

第一步刻意保留的名稱，主人決定一併修改。`chain/scripts/rename-borgchain.py` 改為完整改名：

| 類別 | 改成 |
|---|---|
| 簽章與雜湊的網域標籤、被簽的文字 | `b"borgchain/vote/v2"`、`b"borgchain/genesis-seed"`、"BorgChain validator key binding…"（長度與原本相同） |
| p2p 主題與協定 id | `/borgchain/<chain id>/…` |
| RPC 方法、指標 | `borgchain_hostBlocks`、`borgchain_getBlocks`、`borgchain_relay`…；Prometheus 指標 `borgchain_*`（drone 的 Vinculum 一起改） |
| 環境變數 | `BORGCHAIN_PASSWORD`、`BORGCHAIN_COMMIT`、算力市場的 `BORGCHAIN_*` |
| 原生代幣 | 上游的 BOLT 就是 nanite：程式裡 `BOLT` → `NANITE`、`…Bolt` → `…Nanite`（例如 `stakeNanite`、`posMinStakeNanite`、`WEI_PER_NANITE`），文字裡寫 nanite；`WBOLT` → `WNANITE` |
| PoW 函式 | RandomBOLT → RandomBORG（BorgChain 不用 PoW，只是名稱一致） |
| 合約 | 原始碼一起改，以 `contracts/build.mjs`（solc 0.8.30）重新編譯 `contracts/out/`；`LimitedWallet` 的儲存槽常數依新標籤重算（`keccak256("borgchain.limited-wallet.v1") - 1`） |
| 開發用的固定金鑰與創世檔 | 開發驗證者、手續費帳戶與模擬 TEE 信任根的推導字串改成 `borgchain-insecure-dev-…`，`genesis/dev.json`、`pow-dev.json` 的驗證者公鑰、持有證明、地址與 `devTeeRoot` 跟著重算；各創世檔的 extra data 改成 BorgChain；`devnet.json`、`testnet.json` 的 genesis hash 重新釘住，`contracts/forks/8018-tee` 的 `LimitedWallet`、`EnclaveLease` 換成新編譯的版本（上游的 8018 測試網與我們本來就不相連） |
| 其他 | vault 與 art 的標籤、瀏覽器載入的 `borgchain_vault.js`、模擬 TPM 的測試憑證名稱、`deploy/testnet/borgchain.service` |

仍不改的：`third_party/`、`UPSTREAM.md`、`patches/`（上游的差異）、連到上游專案 CAFECA-IO/Boltchain 的連結、瀏覽器內嵌的 logo 圖片。

## 測試網要換創世

網域標籤與合約改了，新的節點無法接續現在的測試網：

- 依主人決定，先讓測試網的 drone（`0xeb8f…134c`）照設計餓死（約 6 期，12-11 前後）；在那之前測試網照舊執行 CHAIN 0.40 的執行檔。
- 之後換創世：三台清掉 `data/`、以新執行檔與新創世重啟，重新設定信標委員會、託管金鑰、平台指令、Collective 模型與 Locutus 登記（平台金鑰的操作，屆時再請主人同意）。

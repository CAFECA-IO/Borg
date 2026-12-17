# 只供應平台的 Locutus 節點：keystore 密碼取自環境變數（2026-12-16）

> 主人決定（2026-12-16）三項：容器內 keystore 密碼的來源、hello 的 `sha256` 定義、映像的名稱與標籤。相關：`docs/AIHUB-LOCUTUS-PLAN.md` §6、`docs/design/PLAN.md` §11.5（v0.74）、`deploy/locutus/README.md`。

## 決定

1. **keystore 密碼**：供應 AIHub 的節點跑在 Caloud 的 gVisor 容器裡，沒有 TPM，也沒有終端機。密碼用 Caloud 的加密專案變數，以環境變數 `LOCUTUS_KEYSTORE_PASSWORD` 交給 `locutusd`（`locutus.toml` 的 `password_env`）。這是 PLAN §11.5 的例外，只限沒有 `chain_url` 的節點。
2. **hello 的 `sha256`**：檔案清單的雜湊。每個檔案一行 `<檔名> <sha256>`，依檔名排序，整份文字的 sha256。
3. **映像**：`ghcr.io/cafeca-io/borg-locutus`，標籤 `l001` 起。
4. （2026-12-17 補）不沿用之前的 `borg-locutus-strata` 映像；實測只在 `cafeca-aihub-001` 做。

## 為什麼可以破例

- 這把金鑰不持有鏈上的資產，只簽平台連線的 hello 與收據。外洩的後果是有人能冒充這個節點；平台管理者移除登錄的地址就失效。
- 仍然是兩層：volume 裡只有加密的 keystore，密碼在 Caloud 的變數裡，單獨拿到其中一個解不開。
- 沒有採用的做法：密碼檔放在同一個 volume（等於沒加密）；遠端簽署者（正式網的方向，這一批太重）。

## 限制（程式裡的檢查）

- 有 `chain_url` 時 `locutusd` 拒絕 `password_env`；登記到 BorgChain 的節點仍要 `password_seal` 或終端機輸入。
- 用 `password_env` 時不接受明文金鑰檔；密碼至少 16 個字元。
- `locutusd` 讀完就把變數從自己的環境拿掉；映像的啟動腳本啟動後端前先拿掉這個變數。
- 啟動時印出「金鑰未受硬體保護」。

## 還沒解決

- 行程啟動時的環境在 `/proc/<pid>/environ` 仍然存在。`locutusd` 關閉了 dumpable，同使用者的其他行程讀不到；容器內的 root 讀得到。
- 密碼換了舊的 keystore 就打不開；輪替密碼的指令還沒有。

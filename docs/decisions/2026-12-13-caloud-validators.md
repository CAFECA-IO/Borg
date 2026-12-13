# 測試網的驗證者改放 Caloud、換創世（2026-12-13）

> 主人決定（2026-12-13）。相關：`docs/TESTNET.md`、`deploy/caloud/`、`docs/decisions/2026-12-07-caloud-testnet.md`。

## 發生了什麼

.147 與 .149 重灌。4 個驗證者席位中 3 個（n147a、n147b、n149）的金鑰封存在那兩台的 TPM，沒有離線備份，隨重灌遺失；測試網在區塊 88,185（2026-12-13 10:58:46 UTC）停止，只剩 .146 一席，無法恢復。平台金鑰（`0x333a…c62b`）、發行者金鑰（`0x876B…C566`）與 L1 Locutus 的金鑰也只在 .147，一併遺失。Caloud 的跟隨節點沒有 BLS 金鑰，所以瀏覽器與 RPC 還在，但停在同一個區塊。

## 決定

1. **驗證者全部放在 Caloud**：`borg-testnet` 的 `node` 持有全部 4 個席位，瀏覽器與 RPC 不再依賴實體機器。金鑰是 volume 裡的明文檔（Caloud 沒有 TPM；測試網適用 PLAN §11.5 的開發鏈例外）。
2. **換創世**，chain id 仍是 28222。**平台與發行者金鑰重新產生**（沒有備份），放在主人的電腦（`deploy/caloud/platform-keys.sh`，v3 keystore），不放 Caloud；創世只需要它們的地址：平台 `0xD587908cD9D72EB33C1A81F701ADB55f12a53854`、發行者 `0x17F9eFB6778abf0CE77aA733bF0AFb5216b72dc3`（金鑰在主人電腦的 `~/.borg-testnet/keys`）。
3. **這次只恢復鏈、瀏覽器與 RPC**。drone 與 Locutus 之後再處理。

## 做法

- `deploy/caloud/node/node.sh` 增加驗證者模式（`VALIDATOR_SEATS`）：第一次啟動在 volume 產生 BLS 金鑰與帳戶金鑰，以 App 環境變數 `PLATFORM`、`ISSUER` 產生創世檔（平台 10,000 nanite、不放開發帳戶，與 12-07 相同），之後出塊；log 印出創世檔的 sha256 與 `GENESIS_GZ_B64`（給之後的跟隨節點）。
- `compose.yml` 的 `node` 以 entrypoint 覆寫帶入同一份腳本（公開的映像最新是 c054，裡面還是舊的 `node.sh`），volume 換成 `chain3`。

## 影響與還沒做

- 一台機器持有全部席位：沒有容錯，也不是多方共識；測試網只用來開發。之後要加回實體機器的席位，需要再換創世或走質押登記。
- 隨機信標還沒發牌（`beacon-deal`、`admin beacon-committee`），金鑰託管（`escrow-keys`）、Collective 模型、平台指令 v1、`locutus.free` 等平台設定都要在新鏈上重做；在那之前陪審、前沿檢查等功能不能用。
- 平台根地址編譯在 Kernel（`sig::platform_root`）：drone 要用新的平台地址重建映像、平台指令要重簽，Caloud 的 4 隻 drone 要換 volume 重新登記。在那之前它們連著新鏈但沒有登記，不會運作。
- L1 Locutus（.147 的 Qwen3.8）與 sinobee.ai 的供應要重建。
- 節點映像是 c054（`0f326ee`），沒有配對第二步（`claimOwner`，`0011f44`）；新映像推送後原地換上。
- .146 的舊驗證者可以停掉（`kill $(cat ~/borgnet/node.pid)`），它連不上新鏈。

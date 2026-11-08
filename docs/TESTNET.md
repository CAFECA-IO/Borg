# Borg 測試網（.146、.147、.149）

> 2026-11-09 建立。三台實體機器組成的輕量 Borg 鏈，給 Locutus 節點登記、drone 與 Vinculum 的實機測試用。開發用：BLS 與帳戶金鑰以明文存在各機器，信標分片經命令列參數傳入，不放有價值的東西。這是 PLAN §11.5 允許的開發鏈例外；正式的金鑰保存在 M7 實作。

## 組成

| 項目 | 值 |
|---|---|
| chain id | 28222 |
| 共識 | HotStuff，4 個驗證者席位：n146、n147a、n147b、n149（.147 持有 2 席），容錯 1 席 |
| p2p | UDP 4720（QUIC），bootnodes 見 `deploy/testnet/bootnodes.txt` |
| RPC | 各機器 `127.0.0.1:8555`（只聽本機） |
| 平台 | `0x333aC7C4cf17f67AD6fd1bE6F8CACc15f9abC62b`（金鑰只在 .147 `~/borgnet/keys`） |
| 發行者 | `0x876B21bc5Ee17d2c1ec9d27761363D8Ac9d2C566`（同上） |
| 驗證者帳戶 | .146 `0x9C785a…92d4`、.147 `0x049D21…BD18`（兩席共用）、.149 `0x857C0B…719c`；也是收錄驗證者與手續費收款人 |
| 隨機信標 | 3 個成員、門檻 2；分片 .146＝1、.147＝2、.149＝3（`keys/beacon-share`），驗證者自動送出 |
| 金鑰託管 | 平台與 3 個驗證者帳戶的公鑰（`admin escrow-keys`） |

埠選 4720／8555 是為了避開同機的其他鏈：.146 的 isuncoin（30303／8545）、.149 的 twaicloud boltchain（8545）。

## 檔案

每台機器的 `~/borgnet/`：

- `bin/borg-chain`：`cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31` 建出（mdbx 需要 `-Wno-date-time`、空的 `asm/cachectl.h`、連結 libgcc.a，見下）。
- `genesis.json`：`deploy/testnet/genesis.sh` 產生，sha256 `aab26c91573e5dc9…`，三台相同。
- `keys/`：`bls-*.json`（`borg-chain keys`）、`node.key`（libp2p）、`account.key`（secp256k1，`borg-chain account-new`）、`beacon-share`。
- `data/`、`node.log`、`node.pid`。
- `locutus-reg/locutus.toml`：Locutus 設定加上 `key_file` 與 `chain_url = "http://127.0.0.1:8555"`。

## 操作

```sh
~/borgnet/start.sh                  # 啟動（已在跑就不動）
kill $(cat ~/borgnet/node.pid)      # 停止
tail -f ~/borgnet/node.log
curl -s -XPOST -H content-type:application/json \
  --data '{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}' http://127.0.0.1:8555
```

平台操作在 .147（`borg-chain admin --key keys/platform.key --rpc http://127.0.0.1:8555 …`）：`beacon-committee --deal FILE`、`escrow-keys HEX…`、`param NAME VALUE`、`fund ADDRESS NANITE`。每個指令等到收據才回來。

- 行程以 `nohup` 啟動，**機器重開後不會自己起來**，要再執行 `start.sh`。要長期運作需改成 systemd 服務（尚未做，需主人同意）。
- 同時重啟三台時共識會因 round 退避停約 3 分鐘再恢復；逐台重啟較快，但 .147 一停就少 2 席、整條鏈停住，直到它回來。
- 換創世要清掉三台的 `data/` 並重新登記 Locutus。

## Locutus 登記

各機器的 Locutus 帳戶由平台撥 10 nanite，`locutusd register --config ~/borgnet/locutus-reg/locutus.toml` 登記。鏈上 `locutusCount() = 3`：

| 機器 | operator | endpoint | 模型 | vision |
|---|---|---|---|---|
| .146 | `0x5f3d…712d` | `/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV…` | gemma4-12b | ✅ |
| .149 | `0x11d1…6c2f` | `/ip4/211.22.118.149/tcp/4711/p2p/16Uiu2HAmGev5…` | gemma4-31b | ✅ |
| .147 | `0xb0af…e9d7` | `/ip4/211.22.118.147/tcp/4710/p2p/16Uiu2HAm5enG1…` | qwen3.8-flash-next-iq3_s | — |

.147 的 `locutusd` 目前只聽 `127.0.0.1:4710`（給同機的 sinobee.ai 平台連線用），登記的公開位址外面連不到；要對外供應需改聽 `0.0.0.0` 並開防火牆。

## 建置備忘

```sh
cd chain
CFLAGS_x86_64_unknown_linux_gnu="-I$FAKEINC -Wno-date-time" \
CXXFLAGS_x86_64_unknown_linux_gnu="-Wno-date-time" \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="-C link-arg=$(gcc -print-libgcc-file-name)" \
cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31 -p borg-node
```

`$FAKEINC` 放一個空的 `asm/cachectl.h`。musl 目標不行（randomx 要 C++ 執行環境）。

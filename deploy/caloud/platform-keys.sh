#!/bin/sh
# Info: (20261219 - Luphia) 產生測試網的平台與發行者金鑰（在主人的電腦上執行；金鑰不放到 Caloud）。
# Info: (20261219 - Luphia) 用法：deploy/caloud/platform-keys.sh [目錄]     預設 ~/.borg-testnet/keys
# Info: (20261219 - Luphia) 需要 borg-chain：(cd chain && cargo build --release -p borg-node)，或以 BORG_CHAIN=<執行檔> 指定。
# Info: (20261219 - Luphia) 金鑰是 v3 keystore，密碼在終端機輸入（這台電腦沒有 TPM 封存時）；請另外備份這個目錄與密碼：
# Info: (20261219 - Luphia) 2026-12-13 的平台與發行者金鑰就是只放在 .147、隨重灌遺失的。
set -e
B=${BORG_CHAIN:-$(dirname "$0")/../../chain/target/release/borg-chain}
[ -x "$B" ] || { echo "borg-chain not found at $B: build it (cd chain && cargo build --release -p borg-node) or set BORG_CHAIN"; exit 1; }
K=${1:-$HOME/.borg-testnet/keys}
mkdir -p "$K"
chmod 700 "$K"
for n in platform issuer; do
  if [ -f "$K/$n.json" ]; then
    echo "$n: $K/$n.json already exists (kept)"
  else
    echo "$n: new key, choose its keystore password"
    "$B" account-new --out "$K/$n.json"
  fi
done
echo
echo "Set these as the environment variables of the Caloud app borg-testnet:"
echo "PLATFORM=$("$B" address "$K/platform.json")"
echo "ISSUER=$("$B" address "$K/issuer.json")"

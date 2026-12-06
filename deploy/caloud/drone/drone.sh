#!/bin/sh
# drone 的啟動流程（測試網，PLAN §11.5 的開發鏈例外：drone 金鑰是 volume 裡的明文檔，0600）：
# 1. 第一次啟動產生 drone 金鑰，印出地址後等待；
# 2. 平台以發行者金鑰簽憑證、撥款後，把 CREDENTIAL、NULLIFIER 放進環境變數重新部署；
# 3. droned init 在鏈上登記（無主）並啟用，加上 L1 的 Locutus；之後每次啟動直接 droned run。
set -e
R=${DRONE_ROOT:-/data/drone}
CHAIN=${CHAIN_URL:-http://node:8555}
ADDR=$(droned key --root "$R")
echo "drone address: $ADDR"
until curl -s -m 5 -o /dev/null -XPOST -H content-type:application/json \
  --data '{"jsonrpc":"2.0","id":1,"method":"eth_blockNumber","params":[]}' "$CHAIN"; do
  echo "waiting for the chain at $CHAIN"; sleep 10
done
if [ ! -f "$R/droned.toml" ]; then
  if [ -z "${CREDENTIAL:-}" ] || [ -z "${NULLIFIER:-}" ]; then
    echo "drone $ADDR: waiting for CREDENTIAL and NULLIFIER (the platform signs the credential and funds the drone)"
    exec sleep infinity
  fi
  droned init --root "$R" --drone-id "$ADDR" --chain devnet --chain-url "$CHAIN" \
    --credential "$CREDENTIAL" --nullifier "$NULLIFIER"
  C="$R/droned.toml"
  sed -i 's/^sandbox = true/sandbox = false/' "$C"
  if [ -n "${LOCUTUS_URL:-}" ]; then
    cat >> "$C" <<TOML

[[locutus]]
id = "${LOCUTUS_ID:-l1}"
kind = "public"
url = "$LOCUTUS_URL"
model = "${LOCUTUS_MODEL:-qwen3.8-flash-next-iq3_s}"
operator = "${LOCUTUS_OPERATOR:-}"
TOML
  fi
fi
exec droned run --config "$R/droned.toml"

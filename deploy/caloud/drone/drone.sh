#!/bin/sh
# drone 的啟動流程（測試網，PLAN §11.5 的開發鏈例外：drone 金鑰是 volume 裡的明文檔，0600）：
# 1. 第一次啟動產生 drone 金鑰，印出地址後等待主人身分憑證；
# 2. 憑證由發行者簽給這個地址：平台（無主或平台指定的主人），或 CAFECA（會員的主人合約，設定 → Borg drone）；
#    把 CREDENTIAL、NULLIFIER（以及有主人時的 OWNER）放進環境變數重新啟動；
# 3. droned init 在鏈上登記並啟用；之後每次啟動直接 droned run。
#
# 環境變數：
#   CHAIN_URL        鏈的 JSON-RPC（預設 http://node:8555；自己的電腦上可用 https://borg-rpc.caloud.tw）
#   CREDENTIAL、NULLIFIER、OWNER   發行者簽的主人身分憑證（OWNER 是主人地址；CAFECA 給的是主人合約）
#   BORG_CAFECA_URL  經 CAFECA 與主人對話（例如 https://cafeca.io/api/borg/drone；droned 每次啟動都讀）
#   LOCUTUS_URL…     手動指定的 Locutus（測試網通常不用：drone 從鏈上的登記找付費 Locutus）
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
    echo "drone $ADDR: waiting for CREDENTIAL and NULLIFIER (and OWNER): ask an issuer for an owner credential for this address"
    echo "  (CAFECA: Settings → Borg drone; then restart with -e OWNER=… -e CREDENTIAL=… -e NULLIFIER=…)"
    exec sleep infinity
  fi
  set -- --root "$R" --drone-id "$ADDR" --chain devnet --chain-url "$CHAIN" \
    --credential "$CREDENTIAL" --nullifier "$NULLIFIER"
  [ -n "${OWNER:-}" ] && set -- "$@" --owner "$OWNER"
  [ -n "${BORG_CAFECA_URL:-}" ] && set -- "$@" --cafeca "$BORG_CAFECA_URL"
  droned init "$@"
  C="$R/droned.toml"
  sed -i 's/^sandbox = true/sandbox = false/' "$C"
  # 主人的 HTTP 入口（BORG_RPC_HTTP）只收主人
  grep -q '^\[http\]' "$C" || printf '\n[http]\nroles = ["owner"]\n' >> "$C"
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

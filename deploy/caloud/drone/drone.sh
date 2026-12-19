#!/bin/sh
# Info: (20261219 - Luphia) drone 的啟動流程（測試網，PLAN §11.5 的開發鏈例外：drone 金鑰是 volume 裡的明文檔，0600）：
# Info: (20261219 - Luphia) 1. 第一次啟動產生 drone 金鑰，印出地址；
# Info: (20261219 - Luphia) 2. 加入主人（docs/spec/pairing.md）：
# Info: (20261219 - Luphia)    - 有 OWNER（主人合約地址）：請主人在 CAFECA 同意；
# Info: (20261219 - Luphia)    - 沒有 OWNER：印出 QR code，主人用手機掃描同意（docker run -it 時可以在終端機輸入主人地址）；
# Info: (20261219 - Luphia)    - 已經有發行者簽好的 CREDENTIAL、NULLIFIER（以及 OWNER）：直接登記，不配對；
# Info: (20261219 - Luphia) 3. 在鏈上登記並啟用；之後每次啟動直接 droned run。
#
# Info: (20261219 - Luphia) 環境變數：
# Info: (20261219 - Luphia)   CHAIN_URL        鏈的 JSON-RPC（預設 http://node:8555；自己的電腦上可用 https://borg-rpc.caloud.tw）
# Info: (20261219 - Luphia)   OWNER            主人合約地址（配對時請這位主人同意；有憑證時是憑證上的主人）
# Info: (20261219 - Luphia)   PAIR_URL         配對的發行者端點（預設 https://cafeca.io/api/borg/drone）；PAIR_LABEL 主人看到的名稱
# Info: (20261219 - Luphia)   CREDENTIAL、NULLIFIER   發行者簽好的主人身分憑證（不配對時）
# Info: (20261219 - Luphia)   BORG_CAFECA_URL  經 CAFECA 與主人對話（例如 https://cafeca.io/api/borg/drone；droned 每次啟動都讀）
# Info: (20261219 - Luphia)   LOCUTUS_URL…     手動指定的 Locutus（測試網通常不用：drone 從鏈上的登記找付費 Locutus）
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
  if [ -n "${CREDENTIAL:-}" ] && [ -n "${NULLIFIER:-}" ]; then
    set -- --root "$R" --drone-id "$ADDR" --chain devnet --chain-url "$CHAIN" \
      --credential "$CREDENTIAL" --nullifier "$NULLIFIER"
    [ -n "${OWNER:-}" ] && set -- "$@" --owner "$OWNER"
    [ -n "${BORG_CAFECA_URL:-}" ] && set -- "$@" --cafeca "$BORG_CAFECA_URL"
    droned init "$@"
  else
    # Info: (20261219 - Luphia) 配對：主人同意後 droned pair 自己登記、開啟與主人的對話；失敗（主人拒絕等）10 分鐘後再試
    set -- --root "$R" --chain-url "$CHAIN"
    [ -n "${OWNER:-}" ] && set -- "$@" --owner "$OWNER"
    [ -n "${PAIR_URL:-}" ] && set -- "$@" --url "$PAIR_URL"
    [ -n "${PAIR_LABEL:-}" ] && set -- "$@" --label "$PAIR_LABEL"
    until droned pair "$@"; do
      echo "drone $ADDR: pairing did not finish; trying again in 10 minutes"
      sleep 600
    done
  fi
  C="$R/droned.toml"
  sed -i 's/^sandbox = true/sandbox = false/' "$C"
  # Info: (20261219 - Luphia) 主人的 HTTP 入口（BORG_RPC_HTTP）只收主人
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
# Info: (20261219 - Luphia) 已初始化但無主的 drone 有 OWNER 時：背景配對，主人同意後以 claimOwner 綁定（配對第二步；有主人時立即結束）
if [ -n "${OWNER:-}" ]; then
  set -- --root "$R" --chain-url "$CHAIN" --owner "$OWNER" --if-ownerless --no-qr
  [ -n "${PAIR_URL:-}" ] && set -- "$@" --url "$PAIR_URL"
  [ -n "${PAIR_LABEL:-}" ] && set -- "$@" --label "$PAIR_LABEL"
  droned pair "$@" < /dev/null &
fi
exec droned run --config "$R/droned.toml"

#!/bin/sh
# BorgChain 測試網的節點。兩種模式：
# - 驗證者（VALIDATOR_SEATS 有值；2026-12-13 起 Caloud 持有全部席位）：第一次啟動在 volume 產生驗證者金鑰，
#   以 PLATFORM、ISSUER（平台與發行者的地址，金鑰在主人手上）產生創世檔，之後出塊。金鑰是 volume 裡的明文檔
#   （0600；測試網適用 PLAN §11.5 的開發鏈例外）。
# - 跟隨（沒有 VALIDATOR_SEATS）：沒有 BLS 金鑰、不參與共識，只主動連出 bootnodes。
set -e
D=${BORG_DATA:-/data}
mkdir -p "$D"
# 瀏覽器的節點地圖：DB-IP 的 IP to Country Lite（CC BY 4.0，每月更新；build-push.sh 放進映像）
GEO=""
[ -f /opt/borg/dbip-country-lite.csv.gz ] && GEO="--geoip /opt/borg/dbip-country-lite.csv.gz"
BOOT=""
if [ -n "${BOOTNODES:-}" ]; then
  for b in $(echo "$BOOTNODES" | tr ',' ' '); do BOOT="$BOOT --bootnode $b"; done
fi

if [ -n "${VALIDATOR_SEATS:-}" ]; then
  K=$D/keys
  G=$D/genesis.json
  mkdir -p "$K"
  chmod 700 "$K"
  [ -f "$K/account.key" ] || borg-chain account-new --out "$K/account.key" --plain > /dev/null
  i=1
  while [ "$i" -le "$VALIDATOR_SEATS" ]; do
    [ -f "$K/bls-$i.json" ] || borg-chain keys new --out "$K/bls-$i.json" --plain > /dev/null
    i=$((i + 1))
  done
  ACCOUNT=$(borg-chain address "$K/account.key")
  echo "node: validator account $ACCOUNT, peer id $(borg-chain node-id --node-key "$D/node.key")"
  if [ ! -f "$G" ]; then
    if [ -z "${PLATFORM:-}" ] || [ -z "${ISSUER:-}" ]; then
      echo "node: waiting for PLATFORM and ISSUER (the platform's and the issuer's addresses) to write the genesis"
      exec sleep infinity
    fi
    V=""
    i=1
    while [ "$i" -le "$VALIDATOR_SEATS" ]; do
      S=$(borg-chain keys show --key "$K/bls-$i.json")
      PUB=$(echo "$S" | sed -n 's/^BLS public key *//p')
      POP=$(echo "$S" | sed -n 's/^proof of possession *//p')
      [ -n "$PUB" ] && [ -n "$POP" ] || { echo "node: cannot read $K/bls-$i.json" >&2; exit 1; }
      V="$V --validator ${VALIDATOR_NAME:-caloud}$i,$PUB,$POP,$ACCOUNT"
      i=$((i + 1))
    done
    # shellcheck disable=SC2086
    borg-chain genesis --chain-id "${CHAIN_ID:-28222}" --platform "$PLATFORM" --issuer "$ISSUER" \
      --platform-nanite "${PLATFORM_NANITE:-10000}" --no-dev-accounts $V --out "$G.new" > /dev/null
    mv "$G.new" "$G"
    echo "node: wrote the genesis for platform $PLATFORM, issuer $ISSUER, $VALIDATOR_SEATS seat(s)"
  fi
  # 其他節點要跟隨這條鏈時用的創世檔（GENESIS_GZ_B64）
  echo "node: genesis sha256 $(sha256sum "$G" | cut -d' ' -f1)"
  echo "node: GENESIS_GZ_B64=$(gzip -9n -c "$G" | base64 | tr -d '\n')"
  KEYS=""
  for k in "$K"/bls-*.json; do KEYS="$KEYS --key $k"; done
  # shellcheck disable=SC2086
  exec borg-chain validator --genesis "$G" --datadir "$D/chain" $KEYS --account-key "$K/account.key" \
    --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$D/node.key" $BOOT \
    --explorer --gateway 0.0.0.0:8556 $GEO
fi

# 跟隨：創世檔與 bootnodes 由環境變數蓋過映像裡的（換創世或換驗證者時不必重建映像）
[ -n "${GENESIS_GZ_B64:-}" ] && echo "$GENESIS_GZ_B64" | base64 -d | gunzip > /opt/borg/genesis.json
if [ -z "$BOOT" ]; then
  for b in $(cat /opt/borg/bootnodes.txt); do BOOT="$BOOT --bootnode $b"; done
fi
# shellcheck disable=SC2086
exec borg-chain validator --genesis /opt/borg/genesis.json --datadir "$D/chain" \
  --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$D/node.key" $BOOT \
  --explorer --gateway 0.0.0.0:8556 $GEO

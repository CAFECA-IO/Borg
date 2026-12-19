#!/bin/sh
# Info: (20261219 - Luphia) BorgChain 的節點。三種模式：
# Info: (20261219 - Luphia) - 一批節點（NET_VALIDATORS 有值；net.sh 產生的 compose）：每個節點在自己的 volume 產生自己的金鑰（主人決定
# Info: (20261219 - Luphia)   2026-12-15：各節點獨立建立金鑰），只把公開的部分（BLS 公鑰與持有證明、帳戶地址、p2p 位址）放到共用的 volume
# Info: (20261219 - Luphia)   /net。NET_INIT=1 的節點等全部到齊後產生創世檔與 bootnodes，其他節點等它完成。NET_SEAT 是這個節點持有的
# Info: (20261219 - Luphia)   席位（沒有就是跟隨節點）。
# Info: (20261219 - Luphia) - 單一驗證者（VALIDATOR_SEATS 有值；2026-12-13 起測試網由 Caloud 的一個節點持有全部席位）：第一次啟動在 volume 產生驗證者金鑰，
# Info: (20261219 - Luphia)   以 PLATFORM、ISSUER（平台與發行者的地址，金鑰在主人手上）產生創世檔，之後出塊。金鑰是 volume 裡的明文檔
# Info: (20261219 - Luphia)   （0600；測試網適用 PLAN §11.5 的開發鏈例外）。
# Info: (20261219 - Luphia) - 加入既有的網路（以上都沒有）：GENESIS_GZ_B64 與 BOOTNODES 指定網路；沒有 BLS 金鑰、不參與共識，只主動連出 bootnodes。
set -e
D=${BORG_DATA:-/data}
mkdir -p "$D"
# Info: (20261219 - Luphia) 瀏覽器的節點地圖：DB-IP 的 IP to Country Lite（CC BY 4.0，每月更新；build-push.sh 放進映像）
GEO=""
[ -f /opt/borg/dbip-country-lite.csv.gz ] && GEO="--geoip /opt/borg/dbip-country-lite.csv.gz"
BOOT=""
if [ -n "${BOOTNODES:-}" ]; then
  for b in $(echo "$BOOTNODES" | tr ',' ' '); do BOOT="$BOOT --bootnode $b"; done
fi

if [ -n "${NET_VALIDATORS:-}" ]; then
  N=${NET_DIR:-/net}
  G=$N/genesis.json
  K=$D/keys
  NAME=${NET_NAME:-node}
  TOTAL=$((NET_VALIDATORS + ${NET_FOLLOWERS:-0}))
  ME=${NET_INDEX:-${NET_SEAT:-}}
  [ -n "$ME" ] || { echo "node: NET_INDEX (this node's number, from 1) is required" >&2; exit 1; }
  # Info: (20261219 - Luphia) 1. 這個節點自己的金鑰（只在自己的 volume）與公開資料（放到共用的 volume 給 NET_INIT 的節點收集）
  mkdir -p "$K" "$N/pub"
  chmod 700 "$K"
  MINE=$(borg-chain node-id --node-key "$K/node.key")
  if [ -n "${NET_SEAT:-}" ]; then
    [ -f "$K/account.key" ] || borg-chain account-new --out "$K/account.key" --plain > /dev/null
    [ -f "$K/bls.json" ] || borg-chain keys new --out "$K/bls.json" --plain > /dev/null
    S=$(borg-chain keys show --key "$K/bls.json")
    PUB=$(echo "$S" | sed -n 's/^BLS public key *//p')
    POP=$(echo "$S" | sed -n 's/^proof of possession *//p')
    [ -n "$PUB" ] && [ -n "$POP" ] || { echo "node: cannot read $K/bls.json" >&2; exit 1; }
    LINE="$NAME$ME,$PUB,$POP,$(borg-chain address "$K/account.key")"
  else
    LINE=follower
  fi
  if [ ! -f "$N/pub/$ME" ]; then
    printf '%s\n%s\n' "/dns4/$NAME$ME/udp/4720/quic-v1/p2p/$MINE" "$LINE" > "$N/pub/$ME.new"
    mv "$N/pub/$ME.new" "$N/pub/$ME"
  fi
  # Info: (20261219 - Luphia) 2. NET_INIT 的節點等所有節點的公開資料到齊，產生創世檔與 bootnodes
  if [ "${NET_INIT:-}" = 1 ] && [ ! -f "$N/ready" ]; then
    if [ -z "${PLATFORM:-}" ] || [ -z "${ISSUER:-}" ]; then
      echo "node: waiting for PLATFORM and ISSUER (the platform's and the issuer's addresses) to write the genesis"
      exec sleep infinity
    fi
    i=1
    while [ "$i" -le "$TOTAL" ]; do
      until [ -f "$N/pub/$i" ]; do
        echo "node: waiting for the public keys of $NAME$i"
        sleep 5
      done
      i=$((i + 1))
    done
    V=""
    : > "$N/bootnodes.new"
    i=1
    while [ "$i" -le "$TOTAL" ]; do
      sed -n 1p "$N/pub/$i" >> "$N/bootnodes.new"
      L=$(sed -n 2p "$N/pub/$i")
      if [ "$i" -le "$NET_VALIDATORS" ]; then
        [ "$L" != follower ] && [ -n "$L" ] || { echo "node: $NAME$i has no validator keys (NET_SEAT missing?)" >&2; exit 1; }
        V="$V --validator $L"
      fi
      i=$((i + 1))
    done
    # shellcheck disable=SC2086
    borg-chain genesis --chain-id "${CHAIN_ID:-28222}" --platform "$PLATFORM" --issuer "$ISSUER" \
      --platform-nanite "${PLATFORM_NANITE:-10000}" --no-dev-accounts $V --out "$G.new" > /dev/null
    mv "$G.new" "$G"
    mv "$N/bootnodes.new" "$N/bootnodes.txt"
    : > "$N/ready"
    echo "node: wrote the genesis: $NET_VALIDATORS validator(s), ${NET_FOLLOWERS:-0} follower(s), platform $PLATFORM, issuer $ISSUER"
  fi
  until [ -f "$N/ready" ]; do
    echo "node: waiting for the genesis from the node with NET_INIT=1"
    sleep 5
  done
  for b in $(grep -v "/dns4/$NAME$ME/" "$N/bootnodes.txt"); do BOOT="$BOOT --bootnode $b"; done
  if [ "${NET_INIT:-}" = 1 ]; then
    # Info: (20261219 - Luphia) 別的節點要加入這個網路時用的創世檔與 bootnode（PUBLIC_ADDR 是這個節點對外的位址，例如 /ip4/203.0.113.7/udp/4720/quic-v1）
    echo "node: genesis sha256 $(sha256sum "$G" | cut -d' ' -f1)"
    echo "node: GENESIS_GZ_B64=$(gzip -9n -c "$G" | base64 | tr -d '\n')"
    [ -n "${PUBLIC_ADDR:-}" ] && echo "node: BOOTNODES=$PUBLIC_ADDR/p2p/$MINE"
  fi
  KEYS=""
  if [ -n "${NET_SEAT:-}" ]; then
    KEYS="--key $K/bls.json --account-key $K/account.key"
    echo "node: $NAME$ME validator seat $NET_SEAT, peer id $MINE"
  else
    echo "node: $NAME$ME follower, peer id $MINE"
  fi
  # shellcheck disable=SC2086
  exec borg-chain validator --genesis "$G" --datadir "$D/chain" $KEYS \
    --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$K/node.key" $BOOT \
    --explorer --gateway 0.0.0.0:8556 $GEO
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
  # Info: (20261219 - Luphia) 其他節點要跟隨這條鏈時用的創世檔（GENESIS_GZ_B64）
  echo "node: genesis sha256 $(sha256sum "$G" | cut -d' ' -f1)"
  echo "node: GENESIS_GZ_B64=$(gzip -9n -c "$G" | base64 | tr -d '\n')"
  KEYS=""
  for k in "$K"/bls-*.json; do KEYS="$KEYS --key $k"; done
  # shellcheck disable=SC2086
  exec borg-chain validator --genesis "$G" --datadir "$D/chain" $KEYS --account-key "$K/account.key" \
    --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$D/node.key" $BOOT \
    --explorer --gateway 0.0.0.0:8556 $GEO
fi

# Info: (20261219 - Luphia) 跟隨：創世檔與 bootnodes 由環境變數蓋過映像裡的（換創世或換驗證者時不必重建映像）
[ -n "${GENESIS_GZ_B64:-}" ] && echo "$GENESIS_GZ_B64" | base64 -d | gunzip > /opt/borg/genesis.json
if [ -z "$BOOT" ]; then
  for b in $(cat /opt/borg/bootnodes.txt); do BOOT="$BOOT --bootnode $b"; done
fi
# shellcheck disable=SC2086
exec borg-chain validator --genesis /opt/borg/genesis.json --datadir "$D/chain" \
  --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$D/node.key" $BOOT \
  --explorer --gateway 0.0.0.0:8556 $GEO

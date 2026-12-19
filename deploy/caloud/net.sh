#!/bin/sh
# Info: (20261219 - Luphia) 產生「一次架起一批節點、成為一條新的 BorgChain 網路」的 compose（印到標準輸出）。
#
# Info: (20261219 - Luphia)   VALIDATORS=4 FOLLOWERS=1 PLATFORM=0x… ISSUER=0x… deploy/caloud/net.sh > net.yml
# Info: (20261219 - Luphia)   docker compose -f net.yml up -d          # 自己的機器；Caloud：把 net.yml 的內容交給 create_app
#
# Info: (20261219 - Luphia)   VALIDATORS   驗證者節點的數量（每個節點一個席位；預設 4，容錯 1）
# Info: (20261219 - Luphia)   FOLLOWERS    跟隨節點的數量（不參與共識；預設 0）
# Info: (20261219 - Luphia)   PLATFORM、ISSUER  平台與發行者的地址（deploy/caloud/platform-keys.sh；金鑰留在自己手上）
# Info: (20261219 - Luphia)   CHAIN_ID     預設 28222（測試網；正式用途請換一個）
# Info: (20261219 - Luphia)   IMAGE        節點映像，預設 ghcr.io/cafeca-io/borg-node:c054
# Info: (20261219 - Luphia)   PUBLISH=1    在主機開埠：node1 的 p2p（4720/udp）、RPC（8555）與瀏覽器（8556）。自己的機器用；Caloud 的一般 App
# Info: (20261219 - Luphia)                不能開埠，改用下面的過濾服務加網域。
# Info: (20261219 - Luphia)   PUBLIC_ADDR  node1 對外的 p2p 位址（例如 /ip4/203.0.113.7/udp/4720/quic-v1）；有給時 node1 的 log 會印出別人
# Info: (20261219 - Luphia)                加入這個網路要用的 BOOTNODES
# Info: (20261219 - Luphia)   FILTERS=0    不要 rpc-filter（8560）與 explorer-filter（8561）。對外公開時請保留：節點有不需認證就能把資料
# Info: (20261219 - Luphia)                存進節點的入口，過濾服務只放行讀取與送出已簽交易。
#
# Info: (20261219 - Luphia) 節點的服務名稱是 node1…nodeN（node/node.sh 的「一批節點」模式）：每個節點在自己的 volume 產生自己的金鑰，
# Info: (20261219 - Luphia) 只把公開的部分放到共用的 volume `net`；node1 等全部到齊後產生創世檔與 bootnodes。
set -e
cd "$(dirname "$0")"
V=${VALIDATORS:-4}
F=${FOLLOWERS:-0}
T=$((V + F))
IMAGE=${IMAGE:-ghcr.io/cafeca-io/borg-node:c054}
[ "$V" -ge 1 ] || { echo "VALIDATORS must be at least 1" >&2; exit 1; }
[ -n "${PLATFORM:-}" ] && [ -n "${ISSUER:-}" ] || { echo "PLATFORM and ISSUER are required (deploy/caloud/platform-keys.sh prints them)" >&2; exit 1; }
embed() { sed 's/\$/$$/g; s/^/        /; s/^ *$//' "$1"; }

echo "# 由 deploy/caloud/net.sh 產生：$V 個驗證者、$F 個跟隨節點，chain id ${CHAIN_ID:-28222}。"
echo "services:"
i=1
while [ "$i" -le "$T" ]; do
  echo "  node$i:"
  echo "    image: $IMAGE"
  echo "    restart: unless-stopped"
  if [ "$i" -eq 1 ]; then
    # Info: (20261219 - Luphia) 映像裡的 node.sh 可能比這份舊，所以帶入這個倉庫的版本
    echo "    entrypoint: &node"
    echo "      - sh"
    echo "      - -c"
    echo "      - |"
    embed node/node.sh
  else
    echo "    entrypoint: *node"
    echo "    depends_on:"
    echo "      - node1"
  fi
  echo "    environment:"
  echo "      NET_VALIDATORS: \"$V\""
  echo "      NET_FOLLOWERS: \"$F\""
  echo "      NET_INDEX: \"$i\""
  [ "$i" -le "$V" ] && echo "      NET_SEAT: \"$i\""
  echo "      CHAIN_ID: \"${CHAIN_ID:-28222}\""
  if [ "$i" -eq 1 ]; then
    echo "      NET_INIT: \"1\""
    echo "      PLATFORM: \"$PLATFORM\""
    echo "      ISSUER: \"$ISSUER\""
    [ -n "${PUBLIC_ADDR:-}" ] && echo "      PUBLIC_ADDR: \"$PUBLIC_ADDR\""
  fi
  echo "    volumes:"
  echo "      - net:/net"
  echo "      - node$i:/data"
  if [ "$i" -eq 1 ] && [ -n "${PUBLISH:-}" ]; then
    echo "    ports:"
    echo "      - \"4720:4720/udp\""
    echo "      - \"8555:8555\""
    echo "      - \"8556:8556\""
  fi
  i=$((i + 1))
done
if [ "${FILTERS:-1}" != 0 ]; then
  echo "  rpc-filter:"
  echo "    image: python:3.12-slim"
  echo "    restart: unless-stopped"
  echo "    depends_on:"
  echo "      - node1"
  echo "    environment:"
  echo "      MODE: rpc"
  echo "      UPSTREAM: http://node1:8555"
  echo "      PORT: \"8560\""
  echo "    command: &filter"
  echo "      - python3"
  echo "      - -c"
  echo "      - |"
  embed rpc-filter/filter.py
  echo "  explorer-filter:"
  echo "    image: python:3.12-slim"
  echo "    restart: unless-stopped"
  echo "    depends_on:"
  echo "      - node1"
  echo "    environment:"
  echo "      MODE: explorer"
  echo "      UPSTREAM: http://node1:8556"
  echo "      PORT: \"8561\""
  echo "    command: *filter"
fi
echo "volumes:"
echo "  net:"
i=1
while [ "$i" -le "$T" ]; do
  echo "  node$i:"
  i=$((i + 1))
done

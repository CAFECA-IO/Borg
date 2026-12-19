#!/bin/sh
# Info: (20261219 - Luphia) 產生「架一個節點、加入指定的 BorgChain 網路」的 compose（印到標準輸出）。節點跟隨那條鏈（不參與共識），
# Info: (20261219 - Luphia) 提供自己的 RPC 與瀏覽器。
#
# Info: (20261219 - Luphia)   GENESIS_GZ_B64=… BOOTNODES=… deploy/caloud/join.sh > join.yml
# Info: (20261219 - Luphia)   docker compose -f join.yml up -d         # 自己的機器；Caloud：把 join.yml 的內容交給 create_app
#
# Info: (20261219 - Luphia)   GENESIS_GZ_B64  那個網路的創世檔（gzip 後 base64）：網路的 node1 啟動時在 log 印出；手上有 genesis.json 時
# Info: (20261219 - Luphia)                   gzip -9n -c genesis.json | base64 | tr -d '\n'
# Info: (20261219 - Luphia)   BOOTNODES       那個網路裡連得到的節點，逗號分隔：/ip4/<IP>/udp/4720/quic-v1/p2p/<節點 ID>
# Info: (20261219 - Luphia)   IMAGE           節點映像，預設 ghcr.io/cafeca-io/borg-node:c054（要和那個網路的節點版本相容）
# Info: (20261219 - Luphia)   PUBLISH=1       在主機開埠：RPC（8555）、瀏覽器（8556）、p2p（4720/udp）
# Info: (20261219 - Luphia)   FILTERS=0       不要 rpc-filter（8560）與 explorer-filter（8561）；對外公開時請保留
set -e
cd "$(dirname "$0")"
IMAGE=${IMAGE:-ghcr.io/cafeca-io/borg-node:c054}
[ -n "${GENESIS_GZ_B64:-}" ] && [ -n "${BOOTNODES:-}" ] || { echo "GENESIS_GZ_B64 and BOOTNODES are required (the network's operator gives them)" >&2; exit 1; }
embed() { sed 's/\$/$$/g; s/^/        /; s/^ *$//' "$1"; }
echo "# 由 deploy/caloud/join.sh 產生：加入既有網路的跟隨節點。"
echo "services:"
echo "  node:"
echo "    image: $IMAGE"
echo "    restart: unless-stopped"
echo "    entrypoint:"
echo "      - sh"
echo "      - -c"
echo "      - |"
embed node/node.sh
echo "    environment:"
echo "      GENESIS_GZ_B64: \"$GENESIS_GZ_B64\""
echo "      BOOTNODES: \"$BOOTNODES\""
echo "    volumes:"
echo "      - node:/data"
if [ -n "${PUBLISH:-}" ]; then
  echo "    ports:"
  echo "      - \"4720:4720/udp\""
  echo "      - \"8555:8555\""
  echo "      - \"8556:8556\""
fi
if [ "${FILTERS:-1}" != 0 ]; then
  for m in rpc explorer; do
    if [ "$m" = rpc ]; then up=8555; port=8560; else up=8556; port=8561; fi
    echo "  $m-filter:"
    echo "    image: python:3.12-slim"
    echo "    restart: unless-stopped"
    echo "    depends_on:"
    echo "      - node"
    echo "    environment:"
    echo "      MODE: $m"
    echo "      UPSTREAM: http://node:$up"
    echo "      PORT: \"$port\""
    if [ "$m" = rpc ]; then
      echo "    command: &filter"
      echo "      - python3"
      echo "      - -c"
      echo "      - |"
      embed rpc-filter/filter.py
    else
      echo "    command: *filter"
    fi
  done
fi
echo "volumes:"
echo "  node:"

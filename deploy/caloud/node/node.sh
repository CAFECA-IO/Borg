#!/bin/sh
# 跟隨測試網（沒有 BLS 金鑰，不參與共識）；只主動連出 bootnodes，不需要對外的 p2p 埠。
set -e
D=${BORG_DATA:-/data}
mkdir -p "$D"
# 換創世或換驗證者時不必重建映像：GENESIS_GZ_B64（gzip 後 base64 的創世檔）、BOOTNODES（逗號分隔）蓋過映像裡的
[ -n "${GENESIS_GZ_B64:-}" ] && echo "$GENESIS_GZ_B64" | base64 -d | gunzip > /opt/borg/genesis.json
[ -n "${BOOTNODES:-}" ] && echo "$BOOTNODES" | tr ',' '\n' > /opt/borg/bootnodes.txt
BOOT=""
for b in $(cat /opt/borg/bootnodes.txt); do BOOT="$BOOT --bootnode $b"; done
# 瀏覽器的節點地圖：DB-IP 的 IP to Country Lite（CC BY 4.0，每月更新；build-push.sh 放進映像）
GEO=""
[ -f /opt/borg/dbip-country-lite.csv.gz ] && GEO="--geoip /opt/borg/dbip-country-lite.csv.gz"
exec borg-chain validator --genesis /opt/borg/genesis.json --datadir "$D/chain" \
  --rpc 0.0.0.0:8555 --p2p-port 4720 --node-key "$D/node.key" $BOOT \
  --explorer --gateway 0.0.0.0:8556 $GEO

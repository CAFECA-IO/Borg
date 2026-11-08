#!/bin/sh
# 啟動這台機器的 Borg 測試網驗證者（p2p 4720，RPC 只聽本機 8555）。用法：start.sh（stop：kill $(cat ~/borgnet/node.pid)）
set -e
cd ~/borgnet
[ -f node.pid ] && kill -0 "$(cat node.pid)" 2>/dev/null && { echo "already running: $(cat node.pid)"; exit 0; }
KEYS=""
for k in keys/bls-*.json; do KEYS="$KEYS --key $k"; done
BOOT=""
for b in $(cat bootnodes.txt); do BOOT="$BOOT --bootnode $b"; done
SHARE=""
[ -f keys/beacon-share ] && SHARE="--beacon-share $(cat keys/beacon-share)"
nohup bin/borg-chain validator --genesis genesis.json --datadir data $KEYS \
  --rpc 127.0.0.1:8555 --p2p-port 4720 --node-key keys/node.key $BOOT \
  --account-key keys/account.key $SHARE >> node.log 2>&1 &
echo $! > node.pid
echo "started $(cat node.pid)"

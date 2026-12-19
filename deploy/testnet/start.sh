#!/bin/sh
# Info: (20261219 - Luphia) 啟動這台機器的 Borg 測試網驗證者（p2p 4720，RPC 只聽本機 8555）。用法：start.sh（stop：kill $(cat ~/borgnet/node.pid)）
# Info: (20261219 - Luphia) 金鑰是 TPM 封存密碼的 keystore（migrate-keys.sh），命令列上沒有任何祕密（PLAN §11.5）。
set -e
cd ~/borgnet
[ -f node.pid ] && kill -0 "$(cat node.pid)" 2>/dev/null && { echo "already running: $(cat node.pid)"; exit 0; }
KEYS=""
for k in keys/bls-*.ks.json; do KEYS="$KEYS --key $k"; done
BOOT=""
for b in $(cat bootnodes.txt); do BOOT="$BOOT --bootnode $b"; done
EXTRA=""
# Info: (20261219 - Luphia) 這台機器另外要加的參數（例如 .147 的瀏覽器：--explorer --gateway 127.0.0.1:8556）
[ -f extra-args ] && EXTRA=$(cat extra-args)
SHARE=""
[ -f keys/beacon.json ] && SHARE="--beacon-share-file keys/beacon.json"
nohup bin/borg-chain --seal keys/password.seal validator --genesis genesis.json --datadir data $KEYS \
  --rpc 127.0.0.1:8555 --p2p-port 4720 --node-key keys/node.key $BOOT \
  --account-key keys/account.json $SHARE $EXTRA >> node.log 2>&1 &
echo $! > node.pid
echo "started $(cat node.pid)"

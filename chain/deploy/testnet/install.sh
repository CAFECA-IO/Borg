#!/usr/bin/env bash
# Info: (20261219 - Luphia) Runs on a testnet host as root (deploy.sh uploads it with the binary and genesis to
# Info: (20261219 - Luphia) /tmp/borgchain-deploy). Idempotent: keys are created once and never overwritten.
#
# Info: (20261219 - Luphia)   install.sh <mining-threads> <validator-keys> <public-rpc 0|1> <randomx-fast 0|1>
set -euo pipefail
THREADS=${1:-1}
KEYS=${2:-2}
PUBLIC_RPC=${3:-0}
FAST=${4:-0}
SRC=/tmp/borgchain-deploy
BIN=/opt/borgchain/borgchain

id borgchain >/dev/null 2>&1 || useradd --system --home-dir /var/lib/borgchain --shell /usr/sbin/nologin borgchain
install -d -m 755 /opt/borgchain
install -d -m 750 -o borgchain -g borgchain /var/lib/borgchain
install -d -m 700 -o borgchain -g borgchain /etc/borgchain /etc/borgchain/keys
install -m 755 "$SRC/borgchain" "$BIN.new" && mv -f "$BIN.new" "$BIN"
install -m 644 "$SRC/testnet.json" /opt/borgchain/testnet.json
install -m 644 "$SRC/borgchain.service" /etc/systemd/system/borgchain.service

# Info: (20261219 - Luphia) Keys stay on this host: an account (mining rewards, stake owner), validator keys, node identity.
[ -f /etc/borgchain/wallet.json ] || "$BIN" wallet new --plain --out /etc/borgchain/wallet.json >/dev/null
for i in $(seq 1 "$KEYS"); do
  [ -f "/etc/borgchain/keys/v$i.json" ] || "$BIN" keys new --plain --out "/etc/borgchain/keys/v$i.json" >/dev/null
done
"$BIN" node-id --node-key /var/lib/borgchain/node.key > /etc/borgchain/peer-id
chown -R borgchain:borgchain /etc/borgchain /var/lib/borgchain

ADDR=$(python3 -c 'import json;print(json.load(open("/etc/borgchain/wallet.json"))["address"])' 2>/dev/null \
  || grep -o '"address": *"0x[0-9a-fA-F]*"' /etc/borgchain/wallet.json | grep -o '0x[0-9a-fA-F]*')
RPC=127.0.0.1:8545
[ "$PUBLIC_RPC" = 1 ] && RPC=0.0.0.0:8545
ARGS="--genesis /opt/borgchain/testnet.json --datadir /var/lib/borgchain --rpc $RPC --p2p-port 8017"
ARGS+=" --metrics 127.0.0.1:9017 --gateway 0.0.0.0:8080"
ARGS+=" --mine --mining-threads $THREADS --beneficiary $ADDR --extra-data $(hostname -s | cut -c1-24)"
[ "$FAST" = 1 ] && ARGS+=" --randomx-fast"
for k in /etc/borgchain/keys/v*.json; do ARGS+=" --key $k"; done
if [ -f /etc/borgchain/bootnodes ]; then
  while read -r b; do [ -n "$b" ] && ARGS+=" --bootnode $b"; done < /etc/borgchain/bootnodes
fi
echo "BORGCHAIN_ARGS=\"$ARGS\"" > /etc/borgchain/borgchain.env
chown borgchain:borgchain /etc/borgchain/borgchain.env

# Info: (20261219 - Luphia) Open the P2P port if a firewall is active.
if command -v ufw >/dev/null && ufw status | grep -q active; then
  ufw allow 8017 >/dev/null; ufw allow 8080/tcp >/dev/null
  [ "$PUBLIC_RPC" = 1 ] && ufw allow 8545/tcp >/dev/null
fi

systemctl daemon-reload
systemctl enable borgchain >/dev/null 2>&1
systemctl restart borgchain
echo "peer $(cat /etc/borgchain/peer-id) account $ADDR"

#!/usr/bin/env bash
# Info: (20261219 - Luphia) On every host: stake each validator key with <amount> nanite from the host's mining account and
# Info: (20261219 - Luphia) publish the node as its history peer. Run once the accounts have mined enough.
#
# Info: (20261219 - Luphia)   stake.sh <hosts.txt> <amount-per-key> [ssh-key]
set -euo pipefail
HOSTS=$1; AMOUNT=$2; KEY=${3:-}
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o ConnectTimeout=15)
[ -n "$KEY" ] && SSH_OPTS+=(-i "$KEY")
while read -r name target _rest; do
  [[ -z ${name:-} || $name == \#* ]] && continue
  echo "== $name"
  pre=""; [[ $target == root@* ]] || pre="sudo"
  ssh "${SSH_OPTS[@]}" "$target" "$pre bash -c '
    B=/opt/borgchain/borgchain
    \$B wallet balance --wallet /etc/borgchain/wallet.json
    for k in /etc/borgchain/keys/v*.json; do
      \$B wallet stake --wallet /etc/borgchain/wallet.json --key \$k --amount $AMOUNT || true
      \$B wallet set-peer --wallet /etc/borgchain/wallet.json --key \$k --node-key /var/lib/borgchain/node.key || true
    done'"
done < "$HOSTS"

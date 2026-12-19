#!/usr/bin/env bash
# Info: (20261219 - Luphia) Deploys or upgrades the testnet on the hosts in hosts.txt (see hosts.txt.example).
#
# Info: (20261219 - Luphia)   deploy.sh <hosts.txt> <dist-dir> [ssh-key]
#
# Info: (20261219 - Luphia) dist-dir holds borgchain-linux-x86_64 and/or borgchain-linux-aarch64 and testnet.json.
# Info: (20261219 - Luphia) The first run starts every node, collects peer ids and then restarts all nodes with the full
# Info: (20261219 - Luphia) bootnode list; later runs upgrade binaries in place (keys and data are kept).
set -euo pipefail
HOSTS=$1
DIST=$2
KEY=${3:-}
HERE=$(cd "$(dirname "$0")" && pwd)
SSH_OPTS=(-o StrictHostKeyChecking=accept-new -o ConnectTimeout=15)
[ -n "$KEY" ] && SSH_OPTS+=(-i "$KEY")
ssh_() { ssh "${SSH_OPTS[@]}" "$@"; }
scp_() { scp -q "${SSH_OPTS[@]}" "$@"; }
sudo_() { local t=$1; shift; if [[ $t == root@* ]]; then ssh_ "$t" "$@"; else ssh_ "$t" sudo "$@"; fi; }

multiaddrs=()
while read -r name target public threads keys rpc fast; do
  [[ -z ${name:-} || $name == \#* ]] && continue
  arch=$(ssh_ "$target" uname -m)
  case $arch in x86_64) bin=borgchain-linux-x86_64 ;; aarch64|arm64) bin=borgchain-linux-aarch64 ;; *) echo "$name: unsupported $arch"; exit 1 ;; esac
  echo "== $name ($target, $arch)"
  ssh_ "$target" "mkdir -p /tmp/borgchain-deploy"
  scp_ "$DIST/$bin" "$target:/tmp/borgchain-deploy/borgchain"
  scp_ "$DIST/testnet.json" "$HERE/install.sh" "$HERE/borgchain.service" "$target:/tmp/borgchain-deploy/"
  out=$(sudo_ "$target" bash /tmp/borgchain-deploy/install.sh "$threads" "$keys" "$rpc" "$fast")
  echo "   $out"
  peer=$(echo "$out" | awk '/^peer/{print $2}')
  if [[ $public =~ ^[0-9.]+$ ]]; then proto=ip4; else proto=dns4; fi
  multiaddrs+=("/$proto/$public/udp/8017/quic-v1/p2p/$peer" "/$proto/$public/tcp/8017/p2p/$peer")
done < "$HOSTS"

printf '%s\n' "${multiaddrs[@]}" > "$HERE/bootnodes.txt"
echo "== bootnodes (saved to bootnodes.txt)"
cat "$HERE/bootnodes.txt"
while read -r name target public threads keys rpc fast; do
  [[ -z ${name:-} || $name == \#* ]] && continue
  own=$(sudo_ "$target" cat /etc/borgchain/peer-id 2>/dev/null || true)
  grep -v "${own:-none}" "$HERE/bootnodes.txt" | ssh_ "$target" "cat > /tmp/borgchain-deploy/bootnodes"
  sudo_ "$target" "install -m 644 -o borgchain /tmp/borgchain-deploy/bootnodes /etc/borgchain/bootnodes"
  sudo_ "$target" bash /tmp/borgchain-deploy/install.sh "$threads" "$keys" "$rpc" "$fast" >/dev/null
  echo "restarted $name with $(grep -vc "${own:-none}" "$HERE/bootnodes.txt") bootnodes"
done < "$HOSTS"

#!/usr/bin/env bash
# Info: (20261219 - Luphia) Starts nodes 1..N in detached screen sessions (nanite-n<i>); already running ones are left alone.
N=${1:-$(ls -d "$HOME"/borgchain/n* 2>/dev/null | wc -l)}
for i in $(seq 1 "$N"); do
  if screen -ls | grep -q "\.nanite-n$i\b"; then echo "n$i running"; continue; fi
  screen -dmS "nanite-n$i" "$HOME/borgchain/node.sh" "$i"
  echo "n$i started"
done

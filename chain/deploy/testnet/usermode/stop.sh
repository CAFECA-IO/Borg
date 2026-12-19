#!/usr/bin/env bash
# Info: (20261219 - Luphia) Stops all nodes (their supervisors first, so they are not restarted).
for s in $(screen -ls | grep -o '[0-9]*\.nanite-n[0-9]*'); do screen -S "$s" -X quit; done
pkill -INT -u "$(id -u)" -f 'borgchain/bin/borgchain validator' || true
sleep 3
pkill -KILL -u "$(id -u)" -f 'borgchain/bin/borgchain validator' || true
echo stopped

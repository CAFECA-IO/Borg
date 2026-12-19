#!/bin/sh
# Info: (20261219 - Luphia) M5 似然稽核實測，第二段：Strata 閒置停止後，以 llama.cpp（只用 CPU，不佔 GPU）載入同一個 GGUF，對每份證據執行
# Info: (20261219 - Luphia) `locutusd audit --scorer`。用法：audit_run.sh MODEL_GGUF ACCUSED_ADDR EVIDENCE_DIR LOCUTUS_TOML
set -u
M=$1; A=$2; DIR=$3; CFG=$4
nice -n 19 /home/borgeval/llama.cpp/build/bin/llama-server -m "$M" -ngl 0 -c 4096 -t 24 --host 127.0.0.1 --port 8090 > scorer.log 2>&1 &
P=$!
for i in $(seq 1 240); do curl -s -m 2 http://127.0.0.1:8090/health | grep -q ok && break; sleep 5; done
for f in "$DIR"/*.json; do
  printf "%s " "$(basename "$f" .json)"
  ./locutusd audit --config "$CFG" "$f" --accused "$A" --scorer http://127.0.0.1:8090 2>&1 | tail -1
done
kill $P

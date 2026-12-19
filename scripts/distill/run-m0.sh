#!/bin/sh
# Info: (20261219 - Luphia) M0 成本與品質比較：Qwen3.8 單獨（經 L1）、gemma4:12b／e4b（關思考）＋ Qwen3.8 裁決與審查；固定 20 題 + 臺灣 11 題，各 3 次
E=/home/borgeval/eval
L1="/ip4/127.0.0.1/tcp/4710/p2p/16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw@0xb0afd75f592612c6fcfb261cd60f382550fee9d7#qwen3.8-flash-next-iq3_s"
J="--judge qwen38=http://127.0.0.1:8080/v1#qwen3.8-flash-next-iq3_s"
# Info: (20261219 - Luphia) 以 borgeval 執行並由它寫日誌（borg 沒有 /home/borgeval 的權限）
run() { log=$1; shift; sudo -u borgeval sh -c "cd $E && ./v12/borg-eval --tasks m0-tasks --repeat 3 $* > $log 2>&1"; }
run m0-qwen38.log "--out m0/qwen38 --export-traces m0/traces-qwen38.jsonl --p2p qwen38-l1=$L1"
sudo /srv/strata/stop.sh; sleep 6; sudo /srv/strata/start-shared.sh
for i in $(seq 1 60); do sleep 5; curl -s -m 3 127.0.0.1:8080/v1/models | grep -q loaded && break; done
run m0-gemma12.log "--out m0/gemma12 --export-traces m0/traces-gemma12.jsonl --locutus gemma4-12b=http://127.0.0.1:11434/v1#gemma4:12b-c16k --reasoning gemma4-12b=none $J"
ollama stop gemma4:12b-c16k
run m0-e4b.log "--out m0/e4b --export-traces m0/traces-e4b.jsonl --locutus gemma4-e4b=http://127.0.0.1:11434/v1#gemma4:e4b-c16k --reasoning gemma4-e4b=none $J"
ollama stop gemma4:e4b-c16k
sudo /srv/strata/stop.sh; sleep 6; sudo /srv/strata/start.sh
for i in $(seq 1 60); do sleep 5; curl -s -m 3 127.0.0.1:8080/v1/models | grep -q loaded && break; done
sudo -u borgeval sh -c "echo done > $E/m0.done"

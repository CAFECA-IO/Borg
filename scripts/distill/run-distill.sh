#!/bin/sh
# Info: (20261219 - Luphia) 蒸餾試做：等 M0 比較與環境準備完成 → 停 Strata 讓出 GPU → LoRA 訓練 → 基底與蒸餾後的模型以同一條路徑評估 → 恢復 Strata
D=/home/borg/distill
E=/home/borgeval/eval
cd $D
# Info: (20261219 - Luphia) borg 沒有 /home/borgeval 的讀取權限：以 sudo 檢查
while ! sudo test -f $E/m0.done || ! grep -q SETUP_DONE setup.log; do sleep 60; done
mkdir -p data
for s in 1 2 3 4 5 6; do sudo cat $E/traces-qwen38-gen-s$s.jsonl > data/traces-qwen38-gen-s$s.jsonl; done
wc -l data/*.jsonl
sudo /srv/strata/stop.sh; sleep 6
. venv/bin/activate
python train.py out > train.log 2>&1 || { echo TRAIN_FAILED; sudo /srv/strata/start.sh; exit 1; }
sudo -u borgeval sh -c "cd $E && [ -d gen-s7 ] || ./v12/borg-eval gen --out gen-s7 --seed 7 --count 100 && mkdir -p distill-tasks && cp m0-tasks/*.toml gen-s7/*.toml distill-tasks/"
ev() {  # Info: (20261219 - Luphia) $1 名稱 $2 模型路徑 $3 埠
  python serve.py $2 $3 $1 > serve-$1.log 2>&1 &
  P=$!
  for i in $(seq 1 120); do sleep 5; curl -s -m 3 127.0.0.1:$3/v1/models | grep -q $1 && break; done
  sudo -u borgeval sh -c "cd $E && ./v12/borg-eval --tasks distill-tasks --out distill/$1 --timeout 300 --locutus $1=http://127.0.0.1:$3/v1#$1" > eval-$1.log 2>&1
  kill $P; sleep 5
}
sudo -u borgeval mkdir -p $E/distill
ev e4b-base models/gemma-4-E4B-it 8091
ev e4b-distilled out/merged 8092
sudo /srv/strata/start.sh
echo DISTILL_DONE

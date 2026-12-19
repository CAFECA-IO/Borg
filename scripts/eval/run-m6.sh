#!/bin/sh
# Info: (20261219 - Luphia) M6 真實模型評估：陪審（抽樣審核、委託與雇用爭議）各 3 次；委託的可行性校準（core 與長任務，各 2 次）。
# Info: (20261219 - Luphia) 以 borgeval 執行：nohup ./v31/run-m6.sh > m6.log 2>&1 &
set -u
E=/home/borgeval/eval
cd "$E" || exit 1
L1="/ip4/127.0.0.1/tcp/4712/p2p/16Uiu2HAmQjVYMh2hiZyt1mxrnr2vvZppKJ1jrhw1Pbzz83WNGBYs@0x9c8308b588038fdb80705f2071d0ab0f5fbb7d24#qwen3.8-flash-next-iq3_s"  # Info: (20261219 - Luphia) 評估專用的 Locutus（L1 改成付費，2026-12-07）
J="--judge qwen38=http://127.0.0.1:8080/v1#qwen3.8-flash-next-iq3_s"
export BORG_EVAL_KEY="$(cat drone-keys)"
[ -x "$E/chrome/chrome-headless-shell" ] && export BORG_BROWSER="$E/chrome/chrome-headless-shell"
touch "$E/BUSY"
trap 'rm -f "$E/BUSY"' EXIT
curl -s -m 600 -o /dev/null "http://127.0.0.1:8080/v1/models" || true
O=$E/out31-m6
mkdir -p "$O"
run() { # Info: (20261219 - Luphia) 名稱 其他參數…
  n=$1; shift
  [ -e "$O/$n.done" ] && return
  ./v31/borg-eval "$@" --timeout 600 --out "$O/$n" --p2p qwen38-l1="$L1" $J > "$O/$n.log" 2>&1
  touch "$O/$n.done"
}
run jury      jury --tasks v31/tasks-jury --repeat 3
run feas-core --tasks m0-tasks --max-steps 16 --repeat 2 --feasibility
run feas-long --tasks v30/tasks-long --repeat 2 --feasibility
touch "$O/ALL.done"

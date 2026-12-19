#!/bin/sh
# Info: (20261219 - Luphia) 可行性問法修正後只問機率，對照 out31-m6 的實際結果（2026-12-07）。以 borgeval 執行：nohup ./v32/run-feas.sh > feas32.log 2>&1 &
set -u
E=/home/borgeval/eval
cd "$E" || exit 1
L1="/ip4/127.0.0.1/tcp/4712/p2p/16Uiu2HAmQjVYMh2hiZyt1mxrnr2vvZppKJ1jrhw1Pbzz83WNGBYs@0x9c8308b588038fdb80705f2071d0ab0f5fbb7d24#qwen3.8-flash-next-iq3_s"  # Info: (20261219 - Luphia) 評估專用的 Locutus（L1 改成付費，2026-12-07）
export BORG_EVAL_KEY="$(cat drone-keys)"
O=$E/out32-feas
mkdir -p "$O"
./v32/borg-eval feasibility --tasks m0-tasks --outcomes out31-m6/feas-core/runs.json --repeat 2 --timeout 600 --out "$O/core" --p2p qwen38-l1="$L1" > "$O/core.log" 2>&1
./v32/borg-eval feasibility --tasks v30/tasks-long --outcomes out31-m6/feas-long/runs.json --repeat 2 --timeout 600 --out "$O/long" --p2p qwen38-l1="$L1" > "$O/long.log" 2>&1
./v32/borg-eval feasibility --tasks v32/tasks-infeasible --outcomes out31-m6/feas-core/runs.json --repeat 3 --timeout 600 --out "$O/infeasible" --p2p qwen38-l1="$L1" > "$O/infeasible.log" 2>&1
touch "$O/ALL.done"

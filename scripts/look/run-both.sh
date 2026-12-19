#!/bin/sh
# Info: (20261219 - Luphia) 2026-11-03：look 每次同時問兩個視覺節點（L2 .146 gemma4:12b、L3 .149 gemma4:31b），任一個說有問題就算有問題。
# Info: (20261219 - Luphia) look 29 題 × 3，每次重複一把 drone 金鑰。
E=/home/borgeval/eval
L1="/ip4/127.0.0.1/tcp/4710/p2p/16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw@0xb0afd75f592612c6fcfb261cd60f382550fee9d7#qwen3.8-flash-next-iq3_s"
L2="/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz@0x5f3d9278f9d3cc62b7f418707b9304ef144d712d#gemma4-12b"
L3="/ip4/211.22.118.149/tcp/4711/p2p/16Uiu2HAmGev5s2Ye8sPmteSJHwHykbT4ufKcZmGy8gxPDUR8AedA@0x11d1e2175bbd48f60802071fd87e5839b6d76c2f#gemma4-31b"
cd $E
export BORG_EVAL_KEY="$(cat drone-keys)"
./v17/borg-eval --tasks look-tasks3 --repeat 3 --out out17-look-both --p2p qwen38-l1=$L1 --vision gemma4-12b-l2=$L2 --vision gemma4-31b-l3=$L3 > run17-look-both.log 2>&1
echo done > run-both.done

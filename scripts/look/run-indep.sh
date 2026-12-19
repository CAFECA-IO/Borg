#!/bin/sh
# Info: (20261219 - Luphia) 2026-11-02：每次重複一把 drone 金鑰（獨立樣本）。
# Info: (20261219 - Luphia) ① M0 Qwen3.8 經 L1，固定 20 題＋臺灣 11 題 × 3（舊結果的第 2、3 次多是冪等重送）
# Info: (20261219 - Luphia) ② look 29 題（合成 12、保留 6、實際畫面 11）× 3，L1 思考、L2（.146 gemma4:12b）看圖；L2 有白名單，用 drone-keys 的 3 把
# Info: (20261219 - Luphia) L1 的 Strata 是按需載入：第一個請求會等它啟動（約 1 分鐘）
E=/home/borgeval/eval
L1="/ip4/127.0.0.1/tcp/4710/p2p/16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw@0xb0afd75f592612c6fcfb261cd60f382550fee9d7#qwen3.8-flash-next-iq3_s"
L2="/ip4/211.22.118.146/tcp/4711/p2p/16Uiu2HAmRJ6SV2EyHt2pbuNJByrki4FCUmsTopJrrP1dSqWk5Viz@0x5f3d9278f9d3cc62b7f418707b9304ef144d712d#gemma4-12b"
cd $E
./v15/borg-eval --tasks m0-tasks --repeat 3 --out m0-indep/qwen38 --p2p qwen38-l1=$L1 > m0-indep-qwen38.log 2>&1
BORG_EVAL_KEY="$(cat drone-keys)" ./v15/borg-eval --tasks look-tasks3 --repeat 3 --out out14-look --p2p qwen38-l1=$L1 --vision gemma4-12b-l2=$L2 > run14-look.log 2>&1
echo done > run-indep.done

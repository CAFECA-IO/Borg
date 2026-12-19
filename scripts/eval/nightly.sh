#!/bin/sh
# Info: (20261219 - Luphia) 真模型夜間評估（第 3 階段順手收尾）：GPU 空閒時以 Qwen3.8（經 L1）跑固定題組，與前一晚比較，退步時記錄。
# Info: (20261219 - Luphia) 安裝（在 .147，以 borgeval 的 crontab）：17 2 * * * /home/borgeval/eval/nightly.sh
# Info: (20261219 - Luphia) 需要：$E/current/borg-eval 與同目錄的 tool（指向最新版的連結）、$E/m0-tasks（固定 20 題＋臺灣 11 題）、$E/current/tasks-long。
set -u
E=/home/borgeval/eval
L1="/ip4/127.0.0.1/tcp/4712/p2p/16Uiu2HAmQjVYMh2hiZyt1mxrnr2vvZppKJ1jrhw1Pbzz83WNGBYs@0x9c8308b588038fdb80705f2071d0ab0f5fbb7d24#qwen3.8-flash-next-iq3_s"  # Info: (20261219 - Luphia) 評估專用的 Locutus（L1 改成付費，2026-12-07）
J="--judge qwen38=http://127.0.0.1:8080/v1#qwen3.8-flash-next-iq3_s"
# Info: (20261219 - Luphia) L1 對外開放後有送出者白名單（2026-12-07）：用白名單裡的評估金鑰
export BORG_EVAL_KEY="$(cat $E/drone-keys)"
D=$(date +%Y-%m-%d)
OUT=$E/nightly/$D
mkdir -p "$OUT"
cd "$E" || exit 1
# Info: (20261219 - Luphia) 另一個評估（例如里程碑驗收，執行時建立 $E/BUSY）正在跑就略過，避免兩者搶 GPU、互相干擾計時
[ -e "$E/BUSY" ] && { echo "$D skipped: another evaluation is running" >> nightly/REGRESSIONS.log; exit 0; }
# Info: (20261219 - Luphia) 別人正在用 GPU（超過 8 GB）就延後到明天
used=$(nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits | head -1)
if [ "${used:-0}" -gt 8192 ] && ! pgrep -f strata >/dev/null; then
  echo "$D skipped: GPU busy (${used} MiB)" >> nightly/REGRESSIONS.log
  exit 0
fi
# Info: (20261219 - Luphia) 由 L1 的按需載入啟動 Strata；裁決者直接連 Strata，所以先等它就緒
curl -s -m 600 -o /dev/null "http://127.0.0.1:8080/v1/models" || true
for suite in m0-tasks current/tasks-long; do
  name=$(basename "$suite")
  ./current/borg-eval --tasks "$suite" --timeout 600 --out "$OUT/$name" --p2p qwen38-l1="$L1" $J > "$OUT/$name.log" 2>&1
done
python3 "$E/nightly_compare.py" "$E/nightly" "$D" >> nightly/REGRESSIONS.log 2>&1

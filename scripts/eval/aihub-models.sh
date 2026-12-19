#!/bin/sh
# Info: (20261219 - Luphia) 以固定題組比較 AIHub 上的模型，決定 drone 預設用哪一個（docs/spec/aihub.md §4）。
# Info: (20261219 - Luphia) 用法：AIHUB_API_KEY=sk-aihub-… scripts/eval/aihub-models.sh [模型…]
# Info: (20261219 - Luphia)   金鑰請在 AIHub 的主控台開一把並設花費上限，以環境變數提供（不要寫進檔案或命令列）。
# Info: (20261219 - Luphia)   REPEAT=3      每題重複次數
# Info: (20261219 - Luphia)   JUDGE=deepseek/deepseek-flash   裁決者（另一個模型；drone 的動作需要裁決時問它）。沒有裁決者時，需要裁決的題目
# Info: (20261219 - Luphia)                 會以「judge unavailable」失敗，那不是受測模型的問題。JUDGE=none 不設。
# Info: (20261219 - Luphia)   REASONING=low 送給每個受測模型的 reasoning_effort（none、low、medium…；各家支援的值不同）。不設就用模型的預設；
# Info: (20261219 - Luphia)                 思考模型預設會輸出大量的推理 token，又慢又貴。
# Info: (20261219 - Luphia)   TASKS=eval/tasks   題組；另外跑臺灣題組：TASKS=eval/tasks-tw
# Info: (20261219 - Luphia)   OUT=eval-out/aihub
# Info: (20261219 - Luphia) 需要先建置：cargo build --release -p borg-eval（題目裡模型產生的指令會在這台機器執行，請用沒有重要資料的帳號或容器）。
set -e
cd "$(dirname "$0")/../.."
[ -n "${AIHUB_API_KEY:-}" ] || { echo "AIHUB_API_KEY is required" >&2; exit 1; }
B=${BORG_EVAL:-target/release/borg-eval}
[ -x "$B" ] || { echo "build borg-eval first: cargo build --release -p borg-eval" >&2; exit 1; }
URL=https://aihub.caloud.tw/v1
[ $# -gt 0 ] || set -- dashscope/qwen3.8-flash dashscope/qwen4-max deepseek/deepseek-flash google/gemini-3.5-flash-lite
ARGS=""
for m in "$@"; do
  name=$(echo "$m" | tr '/.' '--')
  ARGS="$ARGS --locutus $name=$URL#$m@AIHUB_API_KEY"
  [ -n "${REASONING:-}" ] && ARGS="$ARGS --reasoning $name=$REASONING"
done
JUDGE=${JUDGE:-deepseek/deepseek-flash}
[ "$JUDGE" = none ] || ARGS="$ARGS --judge judge=$URL#$JUDGE@AIHUB_API_KEY"
# shellcheck disable=SC2086
exec "$B" --tasks "${TASKS:-eval/tasks}" --repeat "${REPEAT:-3}" --timeout 300 --out "${OUT:-eval-out/aihub}" $ARGS

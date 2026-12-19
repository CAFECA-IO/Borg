#!/bin/sh
# Info: (20261219 - Luphia) Python 版（SinoBee）技能轉成工具，並統計「轉換後可直接執行」的比例（PLAN §13 M3）。
# Info: (20261219 - Luphia) 用法：import-sinobee.sh <SinoBee 的 bundled_skills 目錄> <工作目錄>
# Info: (20261219 - Luphia) 需要 PATH 上有 `tool`。通過自我測試的存進 <工作目錄>/genome/tool/，報表寫到 <工作目錄>/report.txt。
set -u
S=${1:?bundled_skills dir}
W=${2:?work dir}
rm -rf "$W/src" "$W/genome"
mkdir -p "$W/src"
export BORG_GENOME="$W/genome"
ok=0; fail=0
: > "$W/report.txt"
for d in "$S"/*/; do
  n=$(basename "$d")
  [ -f "$d/SKILL.md" ] || continue
  if ! r=$(tool import-skill "$d" "$W/src/$n" 2>&1); then
    echo "IMPORT-FAIL $n: $r" >> "$W/report.txt"; fail=$((fail+1)); continue
  fi
  if t=$(timeout 300 tool test "$W/src/$n" 2>&1); then
    ok=$((ok+1)); tool save "$W/src/$n" > /dev/null
    echo "ok $n: $t" >> "$W/report.txt"
  else
    fail=$((fail+1))
    echo "FAIL $n: $t" >> "$W/report.txt"
  fi
done
echo "runnable $ok / $((ok+fail))" >> "$W/report.txt"
cat "$W/report.txt"

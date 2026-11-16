#!/usr/bin/env python3
"""把 Borg 的 core 題組（eval/tasks、eval/tasks-tw 的 TOML）轉成 SinoBee（Python 版）的評估格式，
用來在同一個模型上取得 Python 版的 pass@3 基準（PLAN §13 M4 驗收「core pass@3 不低於 Python 版」）。

對應：request → prompt；setup → setup.files；check.run → command 評分；另加 status done（與 Borg 的
「Kernel 回報 success 且檢查指令通過」相同）。每題 3 次、逾時 600 秒。
注意：SinoBee 沒有 Borg 的 max_steps（8）上限，它用自己的進度與預算規則。

用法：python3 scripts/eval/to_sinobee_suite.py eval/tasks eval/tasks-tw > borg-core.json
在 .147：sinobee eval run <絕對路徑>/borg-core.json -m strata/qwen3.8-flash-next-iq3_s -k 3
（環境變數 STRATA_BASE_URL=http://127.0.0.1:8080/v1、STRATA_API_KEY=x、SINOBEE_HOME 指向獨立的目錄）
"""
import glob
import json
import sys
import tomllib

tasks = []
for d in sys.argv[1:]:
    for f in sorted(glob.glob(f"{d}/*.toml")):
        t = tomllib.load(open(f, "rb"))
        tasks.append({
            "id": t["id"], "prompt": t["request"], "kind": "capability", "trials": 3, "timeout": 600,
            "toolsets": ["files", "shell"],
            "setup": {"files": {s["path"]: s["content"] for s in t.get("setup", [])}},
            "graders": [{"type": "status", "is": "done"}, {"type": "command", "cmd": t["check"]["run"]}],
        })
json.dump({"title": "Borg core（m0-tasks）", "description": "Borg 的 core 題組，轉成 SinoBee 的評估格式。",
           "tasks": tasks}, sys.stdout, ensure_ascii=False, indent=1)

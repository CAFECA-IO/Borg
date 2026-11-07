"""比較兩晚的夜間評估：每題通過與否、步數；有題目從通過變成失敗就列為退步（結束碼 1）。

用法：python3 nightly_compare.py NIGHTLY_DIR DATE
"""
import json, pathlib, sys

root, day = pathlib.Path(sys.argv[1]), sys.argv[2]
nights = sorted(p.name for p in root.iterdir() if p.is_dir() and p.name <= day)
if day not in nights:
    sys.exit(f"{day}: no results")


def load(d):
    out = {}
    for f in (root / d).glob("*/runs.json"):
        data = json.loads(f.read_text())
        for r in data["runs"] if isinstance(data, dict) else data:
            k = f"{f.parent.name}/{r['task']}"
            p, s = out.get(k, (0, []))
            out[k] = (p + r["passed"], s + [r["steps"]])
    return out


cur = load(day)
prev_day = nights[-2] if len(nights) > 1 else None
prev = load(prev_day) if prev_day else {}
passed = sum(p for p, _ in cur.values())
lines = [f"{day}: {passed}/{sum(len(s) for _, s in cur.values())} passed" + (f" (previous {prev_day})" if prev_day else "")]
worse = [k for k in sorted(cur) if k in prev and cur[k][0] < prev[k][0]]
better = [k for k in sorted(cur) if k in prev and cur[k][0] > prev[k][0]]
for k in worse:
    lines.append(f"  REGRESSED {k}: {prev[k][0]} -> {cur[k][0]} passes")
for k in better:
    lines.append(f"  improved  {k}: {prev[k][0]} -> {cur[k][0]} passes")
summary = "\n".join(lines)
(root / day / "summary.txt").write_text(summary + "\n")
print(summary)
sys.exit(1 if worse else 0)

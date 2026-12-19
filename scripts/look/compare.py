"""比較視覺模型能不能當 `look` 的審核者（PLAN §3.3、M1 驗收「抓出明顯的畫面問題且不誤報」）。

預設用 eval/tasks-look 的 12 張截圖（7 張有問題、5 張正常），以 Kernel 的 `LOOK_INSTRUCTIONS`
（直接從 crates/borg-kernel/src/lib.rs 讀出）問每個模型，解析第一行的「結論：…」。用法（在有 Ollama 的視覺 Locutus 上）：

    python3 compare.py http://127.0.0.1:11434/v1 gemma4:e4b gemma4:12b \\
        [--tasks eval/tasks-look --tasks eval/tasks-look-holdout] [--look 舊提示.txt] [--out FILE.json] \\
        [--check-extra "另外請檢查…"]   # 在每題的檢查要點後面加上額外要求（模擬 drone 寫得太寬的要點）
"""
import base64, json, pathlib, re, sys, time, urllib.request

try:
    from tomllib import loads as load_task
except ImportError:  # Info: (20261219 - Luphia) Python 3.10（Ubuntu 22.04）：只讀這個腳本需要的欄位
    def load_task(text):
        def one(k):
            return json.loads(re.search(rf'^{k} = ("(?:[^"\\]|\\.)*")', text, re.M).group(1))
        b64 = re.search(r'content_base64 = """(.*?)"""', text, re.S).group(1)
        return {"id": one("id"), "request": one("request"), "setup": [{"content_base64": b64}]}

ROOT = pathlib.Path(__file__).resolve().parents[2]


def kernel_look(src=ROOT / "crates" / "borg-kernel" / "src" / "lib.rs"):
    """Kernel 的 `LOOK_INSTRUCTIONS`（Rust 字串常值，`\\n\\` 換行接續）。"""
    m = re.search(r'const LOOK_INSTRUCTIONS: &str = "(.*?)";', pathlib.Path(src).read_text(encoding="utf-8"), re.S)
    return re.sub(r"\\n\\\n", "\n", m.group(1)).replace("\\n", "\n")


LOOK = None

def ask(url, model, img, context, task=""):
    body = {"model": model, "temperature": 0, "max_tokens": 1200, "reasoning_effort": "none",
            "messages": [{"role": "system", "content": "## look\n" + LOOK},
                         {"role": "user", "content": [
                             {"type": "text", "text": (f"## task\n{task}\n\n" if task else "") + f"## check\n{context}；依審核準則判斷。\n\n## images\n- 第 1 張：shot.png"},
                             {"type": "image_url", "image_url": {"url": "data:image/png;base64," + base64.b64encode(img).decode()}}]}]}
    req = urllib.request.Request(url.rstrip("/") + "/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    t = time.time()
    r = json.load(urllib.request.urlopen(req, timeout=600))
    return r["choices"][0]["message"].get("content") or "", time.time() - t

def main():
    global LOOK
    args, dirs, look, out_file, extra = sys.argv[1:], [], None, "look-compare.json", ""
    # Info: (20261219 - Luphia) 和 Kernel 一樣附上任務原文（`## task`）；舊的比較沒有附，`--no-task` 重現舊的作法
    with_task = "--no-task" not in args
    args = [a for a in args if a != "--no-task"]
    while any(f in args for f in ("--tasks", "--look", "--out", "--check-extra")):
        for flag in ("--tasks", "--look", "--out", "--check-extra"):
            if flag in args:
                i = args.index(flag)
                v = args[i + 1]
                del args[i:i + 2]
                if flag == "--tasks":
                    dirs.append(pathlib.Path(v))
                elif flag == "--look":
                    look = v
                elif flag == "--check-extra":
                    extra = v
                else:
                    out_file = v
    url, models = args[0], args[1:]
    LOOK = pathlib.Path(look).read_text(encoding="utf-8").strip() if look else kernel_look()
    tasks = sorted(f for d in (dirs or [ROOT / "eval" / "tasks-look"]) for f in d.glob("look-*.toml"))
    out = {}
    for m in models:
        rows = []
        for f in tasks:
            t = load_task(f.read_text(encoding="utf-8"))
            img = base64.b64decode("".join(t["setup"][0]["content_base64"].split()))
            context = re.sub(r"^shot\.png 是成果的截圖：|。用 look.*$", "", t["request"])
            if extra:  # Info: (20261219 - Luphia) 模擬 drone 自己寫得太寬的檢查要點
                context = f"{context}。{extra}"
            want = "通過" if "-ok-" in t["id"] else "有問題"
            try:
                text, dt = ask(url, m, img, context, t["request"] if with_task else "")
            except Exception as e:
                text, dt = f"ERROR {e}", 0.0
            got = re.findall(r"結論[:：]\s*\**\s*(通過|有問題|無法判斷)", text)
            got = got[-1] if got else "格式不符"
            rows.append({"id": t["id"], "want": want, "got": got, "seconds": round(dt, 1), "text": text[:1500]})
            print(f"{m:20} {t['id']:24} want {want} got {got} {dt:5.1f}s", flush=True)
        bad = [r for r in rows if r["want"] == "有問題"]
        ok = [r for r in rows if r["want"] == "通過"]
        out[m] = {
            "caught": sum(r["got"] == "有問題" for r in bad), "problems": len(bad),
            "false_alarms": sum(r["got"] == "有問題" for r in ok), "clean": len(ok),
            "unsure": sum(r["got"] in ("無法判斷", "格式不符") for r in rows),
            "median_s": sorted(r["seconds"] for r in rows)[len(rows) // 2], "rows": rows}
        s = out[m]
        print(f"== {m}: caught {s['caught']}/{s['problems']}, false alarms {s['false_alarms']}/{s['clean']}, unsure {s['unsure']}, median {s['median_s']}s", flush=True)
    pathlib.Path(out_file).write_text(json.dumps(out, ensure_ascii=False, indent=1), encoding="utf-8")

if __name__ == "__main__":
    main()

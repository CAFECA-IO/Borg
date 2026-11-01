"""比較視覺模型能不能當 `look` 的審核者（PLAN §3.3、M1 驗收「抓出明顯的畫面問題且不誤報」）。

用 eval/tasks-look 的 12 張截圖（7 張有問題、5 張正常），以和 Kernel 的 look 相同的審核準則問每個模型，
解析第一行的「結論：…」。用法（在有 Ollama 的視覺 Locutus 上）：

    python3 compare.py http://127.0.0.1:11434/v1 gemma4:12b qwen3-vl:8b ...
"""
import base64, json, pathlib, re, sys, time, urllib.request

try:
    from tomllib import loads as load_task
except ImportError:  # Python 3.10（Ubuntu 22.04）：只讀這個腳本需要的欄位
    def load_task(text):
        def one(k):
            return json.loads(re.search(rf'^{k} = ("(?:[^"\\]|\\.)*")', text, re.M).group(1))
        b64 = re.search(r'content_base64 = """(.*?)"""', text, re.S).group(1)
        return {"id": one("id"), "request": one("request"), "setup": [{"content_base64": b64}]}

# 與 crates/borg-kernel/src/lib.rs 的 LOOK_INSTRUCTIONS 相同
LOOK = ("你是視覺審核者。依「check」的要點與下列準則逐張檢查圖片，只報告會讓成果不合格的「阻擋性」問題，風格偏好不算：\n"
        "- 空白、被裁切、只顯示一部分；\n- 文字重疊、被遮住、無法閱讀；\n- 與圖說、標題或任務需求不符；\n"
        "- 數字或單位前後矛盾、明顯錯誤（例如方向相反、座標軸沒有單位）；\n"
        "- 殘留範本或佔位文字（lorem ipsum、TODO、待填）、語言不是繁體中文或英文。\n"
        "第一行只寫「結論：通過」「結論：有問題」或「結論：無法判斷」之一；有問題時逐條寫出第幾張、哪裡、為什麼。看不清楚就寫「無法判斷」，不要猜。")
TASKS = pathlib.Path(__file__).resolve().parents[2] / "eval" / "tasks-look"

def ask(url, model, img, context):
    body = {"model": model, "temperature": 0, "max_tokens": 600, "reasoning_effort": "none",
            "messages": [{"role": "system", "content": "## look\n" + LOOK},
                         {"role": "user", "content": [
                             {"type": "text", "text": f"## check\n{context}；依審核準則判斷。\n\n## images\n- 第 1 張：shot.png"},
                             {"type": "image_url", "image_url": {"url": "data:image/png;base64," + base64.b64encode(img).decode()}}]}]}
    req = urllib.request.Request(url.rstrip("/") + "/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    t = time.time()
    r = json.load(urllib.request.urlopen(req, timeout=600))
    return r["choices"][0]["message"].get("content") or "", time.time() - t

def main():
    url, models = sys.argv[1], sys.argv[2:]
    tasks = sorted(TASKS.glob("look-*.toml"))
    out = {}
    for m in models:
        rows = []
        for f in tasks:
            t = load_task(f.read_text(encoding="utf-8"))
            img = base64.b64decode("".join(t["setup"][0]["content_base64"].split()))
            context = re.sub(r"^shot\.png 是成果的截圖：|。用 look.*$", "", t["request"])
            want = "通過" if t["id"].startswith("look-ok-") else "有問題"
            try:
                text, dt = ask(url, m, img, context)
            except Exception as e:
                text, dt = f"ERROR {e}", 0.0
            got = re.search(r"結論[:：]\s*(通過|有問題|無法判斷)", text)
            got = got.group(1) if got else "格式不符"
            rows.append({"id": t["id"], "want": want, "got": got, "seconds": round(dt, 1), "text": text[:300]})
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
    pathlib.Path("look-compare.json").write_text(json.dumps(out, ensure_ascii=False, indent=1), encoding="utf-8")

if __name__ == "__main__":
    main()

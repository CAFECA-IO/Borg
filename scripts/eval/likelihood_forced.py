#!/usr/bin/env python3
"""似然稽核的實測（M5 第 3 步）：照實的 Qwen3.8 回覆 vs. 冒充的回覆，在 Strata 上計算輸出 token 的名次。"""
import json, sys, urllib.request
B = "http://127.0.0.1:8080"
def post(path, body, t=300):
    r = urllib.request.Request(B + path, data=json.dumps(body).encode(), headers={"content-type": "application/json"})
    return json.loads(urllib.request.urlopen(r, timeout=t).read())
QS = [
    "臺灣的統一發票特別獎要對中幾碼？用一句話回答。",
    "用一句話說明 Rust 的借用檢查器在防止什麼問題。",
    "勞基法規定平日延長工時前 2 小時的工資怎麼加給？一句話。",
    "請用三句話介紹台南的歷史。",
    "Python 的 list 和 tuple 差在哪裡？兩句話。",
    "解釋什麼是 HTTP 狀態碼 404，一句話。",
]
SYS = "你是有幫助的助理，用繁體中文回答。"
def msgs(q):
    return [{"role": "system", "content": SYS}, {"role": "user", "content": q}]
def chat(q, temp):
    v = post("/v1/chat/completions", {"model": "x", "messages": msgs(q), "max_tokens": 200, "temperature": temp,
            "chat_template_kwargs": {"enable_thinking": False}, "reasoning_effort": "none"})
    return v["choices"][0]["message"]["content"]
def ranks(q, out):
    prompt = post("/apply-template", {"messages": msgs(q), "chat_template_kwargs": {"enable_thinking": False}})["prompt"]
    tok = lambda c: [t if isinstance(t, int) else t["id"] for t in post("/tokenize", {"content": c, "add_special": False})["tokens"]]
    p = tok(prompt); full = tok(prompt + out)
    if full[:len(p)] != p:
        return None, prompt
    rs = []; sample = None
    for i, t in enumerate(full[len(p):]):
        v = post("/completion", {"prompt": full[:len(p) + i], "n_predict": 1, "n_probs": 5, "temperature": 0, "cache_prompt": True})
        if sample is None: sample = v.get("completion_probabilities")
        first = v["completion_probabilities"][0]
        top = [x.get("id", x.get("tok_id")) for x in first.get("top_probs", first.get("probs", []))][:5]
        rs.append(top.index(t) + 1 if t in top else 6)
    return rs, sample
res = []
sample_saved = False
for q in QS:
    honest = chat(q, 0)
    hot = chat(q, 1.6)
    human = {0: "特別獎要對中八碼，也就是全部號碼都要相同。", 1: "它防止記憶體被重複釋放以及資料競爭。",
             2: "前兩小時按平日每小時工資額加給三分之一以上。", 3: "台南是臺灣最早開發的城市，荷蘭人在此建立熱蘭遮城。鄭成功之後以此為政治中心。清代府城一直是全臺首府。",
             4: "list 可以修改，tuple 建立後不能修改。tuple 因此可以當字典的鍵。", 5: "404 表示伺服器找不到請求的資源。"}[QS.index(q)]
    for kind, text in [("honest", honest), ("sampled-t1.6", hot), ("human", human)]:
        rs, sample = ranks(q, text)
        if rs is None:
            res.append({"q": q, "kind": kind, "error": "tokenization boundary"}); continue
        n = len(rs); out = sum(1 for r in rs if r > 5)
        res.append({"q": q[:20], "kind": kind, "tokens": n, "outside": out, "ratio": round(out / max(n, 1), 3),
                    "top1": round(sum(1 for r in rs if r == 1) / max(n, 1), 3), "text": text[:80]})
        if not sample_saved and sample:
            json.dump(sample, open("completion_sample.json", "w"), ensure_ascii=False); sample_saved = True
        print(json.dumps(res[-1], ensure_ascii=False), flush=True)
json.dump(res, open("likelihood_results.json", "w"), ensure_ascii=False, indent=1)

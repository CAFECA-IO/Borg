#!/usr/bin/env python3
"""似然稽核的實測（M5 第 3 步，Strata 沒有強制解碼）：稽核者以同一請求重新產生（溫度 0、top_logprobs 5），
沿著重產的 token 比對被稽核的回覆：相同算第一名；第一個不同處看回覆的下一段是不是前 5 名之一。"""
import json, urllib.request, time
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
HUMAN = ["特別獎要對中八碼，也就是全部號碼都要相同。", "它防止記憶體被重複釋放以及資料競爭。",
         "前兩小時按平日每小時工資額加給三分之一以上。", "台南是臺灣最早開發的城市，荷蘭人在此建立熱蘭遮城。鄭成功之後以此為政治中心。清代府城一直是全臺首府。",
         "list 可以修改，tuple 建立後不能修改。tuple 因此可以當字典的鍵。", "404 表示伺服器找不到請求的資源。"]
def req(q, temp, lp):
    b = {"model": "x", "messages": [{"role": "system", "content": "你是有幫助的助理，用繁體中文回答。"}, {"role": "user", "content": q}],
         "max_tokens": 200, "temperature": temp, "reasoning_effort": "none", "chat_template_kwargs": {"enable_thinking": False}}
    if lp: b.update({"logprobs": True, "top_logprobs": 5})
    return post("/v1/chat/completions", b)["choices"][0]
def compare(q, claimed):
    c = req(q, 0, True)
    toks = c["logprobs"]["content"]
    pos = 0; ranks = []
    for t in toks:
        rest = claimed[pos:]
        if not rest: break
        if rest.startswith(t["token"]):
            ranks.append(1); pos += len(t["token"]); continue
        cands = [x["token"] for x in t["top_logprobs"]][:5]
        hit = [i for i, x in enumerate(cands) if x and rest.startswith(x)]
        ranks.append(hit[0] + 1 if hit else 6)
        break
    return {"verified_chars": pos, "claimed_chars": len(claimed), "first_divergence_rank": ranks[-1] if ranks and ranks[-1] != 1 else None,
            "matched_tokens": sum(1 for r in ranks if r == 1)}
out = []
for i, q in enumerate(QS):
    honest = req(q, 0, False)["message"]["content"]
    again = req(q, 0, False)["message"]["content"]
    hot = req(q, 1.6, False)["message"]["content"]
    for kind, text in [("honest", honest), ("sampled-t1.6", hot), ("human", HUMAN[i])]:
        r = compare(q, text); r.update({"q": q[:16], "kind": kind, "text": text[:60], "repeat_identical": honest == again})
        out.append(r); print(json.dumps(r, ensure_ascii=False), flush=True)
json.dump(out, open("likelihood_results2.json", "w"), ensure_ascii=False, indent=1)

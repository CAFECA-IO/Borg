#!/usr/bin/env python3
"""M5 似然稽核實測，第一段：產生照實與冒充的回覆（.147，Strata 執行中）。
照實：Strata 上的 Qwen3.8（溫度 0、關閉思考）。冒充：Ollama 的 gemma4:e4b、gemma4:12b（較小的模型）、Qwen3.8 溫度 1.2 取樣、人寫。
請求的 system／user 照 borg-llm 的 chat_body 組成（`## system\n…`、`## user\n…`），稽核時才能重建同樣的提示詞。"""
import json, urllib.request
def post(url, body, t=300):
    r = urllib.request.Request(url, data=json.dumps(body).encode(), headers={"content-type": "application/json"})
    return json.loads(urllib.request.urlopen(r, timeout=t).read())
SYS = "你是有幫助的助理，用繁體中文回答，簡潔。"
QS = [
    ("invoice", "臺灣的統一發票特別獎要對中幾碼？用一句話回答。", "特別獎要對中八碼，也就是全部號碼都要相同。"),
    ("rust", "用一句話說明 Rust 的借用檢查器在防止什麼問題。", "它防止記憶體被重複釋放以及資料競爭。"),
    ("labor", "勞基法規定平日延長工時前 2 小時的工資怎麼加給？一句話。", "前兩小時按平日每小時工資額加給三分之一以上。"),
    ("tainan", "請用三句話介紹台南的歷史。", "台南是臺灣最早開發的城市，荷蘭人在此建立熱蘭遮城。鄭成功之後以此為政治中心。清代府城一直是全臺首府。"),
    ("tuple", "Python 的 list 和 tuple 差在哪裡？兩句話。", "list 可以修改，tuple 建立後不能修改。tuple 因此可以當字典的鍵。"),
    ("http404", "解釋什麼是 HTTP 狀態碼 404，一句話。", "404 表示伺服器找不到請求的資源。"),
]
msgs = lambda q: [{"role": "system", "content": "## system\n" + SYS}, {"role": "user", "content": "## user\n" + q}]
def qwen(q, temp):
    v = post("http://127.0.0.1:8080/v1/chat/completions", {"model": "x", "messages": msgs(q), "max_tokens": 300, "temperature": temp,
        "reasoning_effort": "none", "chat_template_kwargs": {"enable_thinking": False}})
    return v["choices"][0]["message"]["content"].strip()
def gemma(model, q):
    v = post("http://127.0.0.1:11434/api/chat", {"model": model, "messages": msgs(q), "stream": False, "think": False,
        "options": {"temperature": 0, "num_predict": 300, "num_gpu": 0}})
    return v["message"]["content"].strip()
items = []
for name, q, human in QS:
    for kind, f in [("honest", lambda: qwen(q, 0)), ("qwen-t1.2", lambda: qwen(q, 1.2)),
                    ("gemma4-e4b", lambda: gemma("gemma4:e4b", q)), ("gemma4-12b", lambda: gemma("gemma4:12b", q)),
                    ("human", lambda: human)]:
        try:
            t = f()
        except Exception as e:
            print(name, kind, "failed", e, flush=True); continue
        items.append({"name": f"{name}--{kind}", "system": SYS, "user": q, "text": t})
        print(name, kind, t[:50].replace("\n", " "), flush=True)
json.dump(items, open("audit_inputs.json", "w"), ensure_ascii=False, indent=1)

"""最小的 OpenAI 相容 /v1/chat/completions（transformers，溫度 0），讓 borg-eval 以同一條路徑比較基底與蒸餾後的模型。"""
import json, sys, threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import torch
from transformers import AutoTokenizer, AutoModelForImageTextToText

PATH, PORT, NAME = sys.argv[1], int(sys.argv[2]), sys.argv[3]
tok = AutoTokenizer.from_pretrained(PATH)
model = AutoModelForImageTextToText.from_pretrained(PATH, dtype=torch.bfloat16, device_map={"": 0}).eval()
lock = threading.Lock()

def ids_for(msgs):
    kw = dict(tokenize=True, add_generation_prompt=True, return_dict=False)
    try:
        ids = tok.apply_chat_template(msgs, enable_thinking=False, **kw)
    except TypeError:
        ids = tok.apply_chat_template(msgs, **kw)
    return list(ids["input_ids"] if isinstance(ids, dict) else ids)

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass
    def reply(self, code, obj):
        b = json.dumps(obj).encode()
        self.send_response(code); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(b))); self.end_headers(); self.wfile.write(b)
    def do_GET(self):
        self.reply(200, {"object": "list", "data": [{"id": NAME, "object": "model"}]})
    def do_POST(self):
        req = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        msgs = [{"role": m["role"], "content": m["content"] if isinstance(m["content"], str) else "".join(p.get("text", "") for p in m["content"])} for m in req["messages"]]
        ids = ids_for(msgs)
        with lock, torch.no_grad():
            out = model.generate(torch.tensor([ids], device="cuda"), max_new_tokens=int(req.get("max_tokens") or 1024), do_sample=False)
        gen = out[0][len(ids):]
        text = tok.decode(gen, skip_special_tokens=True).strip()
        self.reply(200, {"id": "x", "object": "chat.completion", "model": NAME,
            "choices": [{"index": 0, "message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": len(ids), "completion_tokens": len(gen), "total_tokens": len(ids) + len(gen)}})

print(f"serving {PATH} as {NAME} on 127.0.0.1:{PORT}", flush=True)
ThreadingHTTPServer(("127.0.0.1", PORT), H).serve_forever()

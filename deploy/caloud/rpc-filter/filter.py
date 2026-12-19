# Info: (20261219 - Luphia) 公開網址前面的過濾（2026-12-07）。節點有幾個不需認證就能把資料塊存進節點的入口（RPC 的
# Info: (20261219 - Luphia) borgchain_hostBlocks、瀏覽器的 POST /api/compute/host），任何人都能塞滿磁碟。
# Info: (20261219 - Luphia) - MODE=rpc（borg-rpc.caloud.tw）：JSON-RPC 方法白名單，只放行讀取與送出已簽交易的方法。
# Info: (20261219 - Luphia) - MODE=explorer（borg-explorer.caloud.tw）：只轉送 GET，擋下所有 POST。
# Info: (20261219 - Luphia) - MODE=route（2026-12-08，主人的任務入口）：`/<名稱>` 轉給 ROUTES 裡那隻 drone 的 HTTP 入口
# Info: (20261219 - Luphia)   （ROUTES="a=http://cafeca-a:8570,b=…"）。drone 自己檢查主人簽章，這裡只分流、限制大小。
# Info: (20261219 - Luphia) 只用 Python 標準庫；UPSTREAM 是節點的 RPC（http://node:8555）或瀏覽器（http://node:8556）。
import json, os, urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODE = os.environ.get("MODE", "rpc")
UPSTREAM = os.environ.get("UPSTREAM", "http://node:8555")
PORT = int(os.environ.get("PORT", "8560"))
MAX_BODY = 2 * 1024 * 1024
ALLOW_PREFIX = ("eth_", "net_", "web3_")
ALLOW = {"borgchain_getBlocks", "borgchain_verifierKeys"}
DENY = {"eth_sendTransaction", "eth_sign", "eth_signTransaction", "eth_signTypedData"}
ROUTES = dict(x.split("=", 1) for x in os.environ.get("ROUTES", "").split(",") if "=" in x)


def route(path):
    name = path.strip("/").split("?")[0]
    return ROUTES.get(name)


def allowed(m):
    return isinstance(m, str) and m not in DENY and (m in ALLOW or m.startswith(ALLOW_PREFIX))


def error(id_, code, msg):
    return {"jsonrpc": "2.0", "id": id_, "error": {"code": code, "message": msg}}


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        pass

    def reply(self, status, body):
        data = json.dumps(body).encode() if not isinstance(body, bytes) else body
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.send_header("access-control-allow-origin", "*")
        self.end_headers()
        self.wfile.write(data)

    def do_OPTIONS(self):
        self.send_response(204)
        self.send_header("access-control-allow-origin", "*")
        self.send_header("access-control-allow-methods", "POST, GET, OPTIONS")
        self.send_header("access-control-allow-headers", "content-type")
        self.send_header("content-length", "0")
        self.end_headers()

    def do_GET(self):
        if MODE == "route":
            up = route(self.path)
            if not up:
                return self.reply(404, {"error": "unknown drone", "drones": sorted(ROUTES)})
            return self.forward(up + "/", None)
        if MODE != "explorer":
            return self.reply(200, {"ok": True, "rpc": "POST JSON-RPC to this URL"})
        try:
            r = urllib.request.urlopen(UPSTREAM + self.path, timeout=60)
            status, ctype, data = r.status, r.headers.get("content-type", ""), r.read()
        except urllib.error.HTTPError as e:
            status, ctype, data = e.code, e.headers.get("content-type", ""), e.read()
        except Exception:
            return self.reply(502, {"error": "upstream unavailable"})
        self.send_response(status)
        if ctype:
            self.send_header("content-type", ctype)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def forward(self, url, raw):
        try:
            req = urllib.request.Request(url, raw, {"content-type": "application/json"} if raw else {})
            r = urllib.request.urlopen(req, timeout=90)
            self.reply(r.status, r.read())
        except urllib.error.HTTPError as e:
            self.reply(e.code, e.read())
        except Exception:
            self.reply(502, {"error": "drone unavailable"})

    def do_POST(self):
        if MODE == "explorer":
            return self.reply(405, {"error": "the public explorer is read-only"})
        n = int(self.headers.get("content-length") or 0)
        if n <= 0 or n > MAX_BODY:
            return self.reply(413, error(None, -32600, "request body missing or too large"))
        raw = self.rfile.read(n)
        if MODE == "route":
            up = route(self.path)
            if not up:
                return self.reply(404, {"error": "unknown drone", "drones": sorted(ROUTES)})
            return self.forward(up + "/", raw)
        try:
            req = json.loads(raw)
        except ValueError:
            return self.reply(200, error(None, -32700, "parse error"))
        items = req if isinstance(req, list) else [req]
        if not items or len(items) > 100:
            return self.reply(200, error(None, -32600, "empty batch or more than 100 calls"))
        for it in items:
            m = it.get("method") if isinstance(it, dict) else None
            if not allowed(m):
                return self.reply(200, error(it.get("id") if isinstance(it, dict) else None, -32601,
                                             "method not allowed on the public RPC: %s" % m))
        try:
            r = urllib.request.urlopen(urllib.request.Request(
                UPSTREAM, raw, {"content-type": "application/json"}), timeout=60)
            self.reply(r.status, r.read())
        except urllib.error.HTTPError as e:
            self.reply(e.code, e.read())
        except Exception as e:
            self.reply(502, error(None, -32603, "upstream unavailable"))


ThreadingHTTPServer(("0.0.0.0", PORT), H).serve_forever()

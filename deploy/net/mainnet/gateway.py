# Info: (20261220 - Luphia) Single public listener. Upstreams are fixed loopback sockets.
from collections import deque
from http.client import HTTPConnection, HTTPException
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import re
import threading
import time
from urllib.parse import urlsplit

READ = frozenset("""
    web3_clientVersion net_version net_listening net_peerCount eth_syncing eth_chainId eth_blockNumber
    eth_gasPrice eth_maxPriorityFeePerGas eth_getBalance eth_getTransactionCount eth_getCode
    eth_getStorageAt eth_getProof eth_call eth_estimateGas eth_getBlockByNumber eth_getBlockByHash
    eth_getBlockTransactionCountByNumber eth_getTransactionByHash eth_getTransactionReceipt
    eth_getBlockReceipts eth_getLogs eth_feeHistory
""".split())
BODY_LIMIT = 256 * 1024
RESPONSE_LIMIT = 12 * 1024 * 1024
RPC = 8555
EXPLORER = 8556
METRICS = 9017


def unique(items):
    obj = dict(items)
    if len(items) != len(obj):
        raise ValueError("duplicate key")
    return obj


def strict(raw):
    def reject(value):
        raise ValueError("unexpected number")
    return json.loads(raw.decode("utf-8"), object_pairs_hook=unique, parse_constant=reject, parse_float=reject)


def authorize(path, raw):
    if len(raw) > BODY_LIMIT:
        return False
    value = strict(raw)
    batch = value if isinstance(value, list) else [value]
    if not 1 <= len(batch) <= 16 or path == "/submit" and isinstance(value, list):
        return False
    for request in batch:
        if not (isinstance(request, dict) and request.get("jsonrpc") == "2.0"
                and set(request) <= {"jsonrpc", "method", "id", "params"}
                and type(request.get("id")) in (str, int)
                and isinstance(request.get("method"), str)):
            return False
        method, params = request["method"], request.get("params", [])
        if not isinstance(params, list):
            return False
        if path == "/rpc":
            if method not in READ:
                return False
        elif path == "/submit":
            if (method != "eth_sendRawTransaction" or len(params) != 1 or not isinstance(params[0], str)
                    or not re.fullmatch("0x(?:[0-9a-fA-F]{2})+", params[0])):
                return False
        else:
            return False
    return True


def request(port, path, raw=None, timeout=8):
    conn = HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        conn.request("POST" if raw is not None else "GET", path, raw,
                     {"Content-Type": "application/json", "Connection": "close"})
        res = conn.getresponse()
        body = res.read(RESPONSE_LIMIT + 1)
        if len(body) > RESPONSE_LIMIT:
            raise ValueError("response too large")
        return res.status, res.getheader("Content-Type", "application/octet-stream"), body
    finally:
        conn.close()


def rpc(method, *params):
    status, _, body = request(RPC, "/", json.dumps(
        dict(method=method, params=params, id=1, jsonrpc="2.0")).encode(), 3)
    if status != 200:
        raise ValueError("RPC status")
    return json.loads(body)["result"]


class Budget:
    def __init__(self, limit, seconds):
        self.lock = threading.Lock()
        self.calls = deque()
        self.limit = limit
        self.seconds = seconds

    def take(self):
        with self.lock:
            now = time.monotonic()
            while self.calls and self.calls[0] <= now - self.seconds:
                self.calls.popleft()
            if len(self.calls) >= self.limit:
                return False
            self.calls.append(now)
            return True


class Edge(ThreadingHTTPServer):
    allow_reuse_address = True

    def __init__(self, addr, state, gateway=False, submit=False, public=None, rpc_port=RPC, explorer_port=EXPLORER,
                 *, stop_file=None, rehearsal_host=None, private=False):
        self.state = state
        self.gateway = gateway
        self.rpc_port, self.explorer_port = rpc_port, explorer_port
        self.submit = gateway and submit
        self.stop_file = stop_file
        self.rehearsal_host = rehearsal_host
        self.private = private or not gateway
        self.submissions_allowed()
        self.public = public or {}
        self.slots = threading.BoundedSemaphore(24)
        self.reads, self.writes = Budget(120, 10), Budget(10, 10)
        super().__init__(addr, Handler)

    def submissions_allowed(self):
        # Info: (20261231 - Luphia) CM-08 Any stop entry or stat failure latches writes off until reviewed restart.
        if self.submit and self.stop_file is not None:
            try:
                self.stop_file.lstat()
            except FileNotFoundError:
                pass
            except OSError:
                self.submit = False
            else:
                self.submit = False
        return self.submit

    def process_request(self, request, client_address):
        if not self.slots.acquire(blocking=False):
            self.shutdown_request(request)
            return
        request.settimeout(8)
        try:
            super().process_request(request, client_address)
        except Exception:
            self.slots.release()
            raise

    def process_request_thread(self, request, client_address):
        try:
            super().process_request_thread(request, client_address)
        finally:
            self.slots.release()


class Handler(BaseHTTPRequestHandler):
    server_version = "Borg"
    sys_version = ""

    def log_message(self, *args):
        pass

    def parse_request(self):
        if not super().parse_request():
            return False
        # Info: (20261231 - Luphia) CM-04 Caloud terminates TLS and replaces both forwarding headers.
        # Info: (20261231 - Luphia) Private health probes send neither header. Host ports must remain closed.
        host = self.server.rehearsal_host
        if not self.server.private and host is None:
            return True
        forwarded = self.headers.get_all("X-Forwarded-Host", [])
        proto = self.headers.get_all("X-Forwarded-Proto", [])
        if not forwarded and not proto and "X-Forwarded-For" not in self.headers:
            if self.server.private or (self.command == "GET" and self.path in ("/live", "/preflight", "/ready")):
                return True
        elif not self.server.private and proto == ["https"] and forwarded == [host]:
            names = self.headers.get_all("Host", [])
            if len(names) == 1 and names[0].lower() in (host, host + ":443"):
                return True
        self.close_connection = True
        self.reply(403, {})
        return False

    def reply(self, status, body, mime="application/json"):
        if not isinstance(body, bytes):
            body = json.dumps(body, separators=(",", ":")).encode()
        self.send_response(status)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("X-Frame-Options", "DENY")
        self.send_header("Access-Control-Allow-Origin", "*")
        if self.path.startswith("/ipfs/"):
            self.send_header("Content-Disposition", "attachment")
            self.send_header("Content-Security-Policy", "default-src 'none'; sandbox")
        self.end_headers()
        self.wfile.write(body)

    def forward(self, port, target, body=None):
        try:
            status, mime, data = request(port, target, body)
        except (HTTPException, ValueError, OSError):
            return self.reply(502, {"error": "upstream unavailable"})
        if target.startswith("/ipfs/"):
            mime = "application/octet-stream"
        return self.reply(status, data, mime)

    def do_OPTIONS(self):
        if self.path not in ("/rpc", "/submit") or not self.server.gateway:
            return self.reply(404, {})
        self.send_response(204)
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Content-Type")
        self.end_headers()

    def do_GET(self):
        s = self.server
        health = s.state()
        if self.path in ("/live", "/preflight"):
            return self.reply(200 if health.get("live") else 503, {"live": health.get("live", False)})
        if self.path == "/ready":
            if s.gateway:
                health = dict(health, submitEnabled=s.submissions_allowed() and health.get("ready") is True)
            return self.reply(200 if health.get("ready") else 503, health)
        if not s.gateway:
            return self.reply(404, {})
        if not self.path.startswith("/") or len(self.path) > 4096 or "\\" in self.path:
            return self.reply(400, {})
        if not s.reads.take():
            return self.reply(429, {})
        if self.path in s.public:
            return self.reply(200, s.public[self.path])
        path = urlsplit(self.path).path
        if path.startswith("/ipfs/") and not re.fullmatch(r"/ipfs/[A-Za-z0-9]{8,192}\?format=raw", self.path):
            return self.reply(403, {})
        if path in ("/rpc", "/submit", "/metrics", "/health"):
            return self.reply(405, {})
        return self.forward(s.explorer_port, self.path)

    def do_POST(self):
        s = self.server
        if not s.gateway or self.path not in ("/rpc", "/submit"):
            return self.reply(403, {})
        write = self.path == "/submit"
        if write and not s.submissions_allowed():
            return self.reply(403, {})
        if not s.state().get("ready"):
            return self.reply(503, {})
        if not (s.writes if write else s.reads).take():
            return self.reply(429, {})
        lengths = self.headers.get_all("Content-Length") or []
        if ("Transfer-Encoding" in self.headers or len(lengths) != 1 or not re.fullmatch("[0-9]{1,8}", lengths[0])
                or self.headers.get_content_type() != "application/json"):
            return self.reply(400, {})
        length = int(lengths[0])
        if not 0 < length <= BODY_LIMIT:
            return self.reply(413, {})
        try:
            body = self.rfile.read(length)
            if len(body) != length or not authorize(self.path, body):
                return self.reply(403, {})
        except (ValueError, RecursionError, OSError):
            return self.reply(400, {})
        if write and (not s.submissions_allowed() or not s.state().get("ready")):
            return self.reply(403, {})
        return self.forward(s.rpc_port, "/", body)

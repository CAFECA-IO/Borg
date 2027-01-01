#!/usr/bin/env python3
# Info: (20261220 - Luphia) Disposable, loopback-only rehearsal of the encrypted operator CLI.
import argparse
from contextlib import ExitStack
import fcntl
import json
import os
from pathlib import Path
import re
import secrets
import select
import signal
import socket
import subprocess
import tempfile
import termios
import time
import threading
from gateway import Edge
from runtime import PROTOCOL, REWARDS, SUPPLY, MINTED, Probe
from watch import matches_explorer
import urllib.request

HOST = "127.0.0.1"
ID = 99432002
# Info: (20261228 - Luphia) A disposable address for checking gateway configuration only. No contract is deployed here.
CERTIFICATES = "0x" + "42" * 20


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def ports(n):
    with ExitStack() as stack:
        result = []
        while len(result) < n:
            s = stack.enter_context(socket.socket())
            s.bind((HOST, 0))
            port = s.getsockname()[1]
            udp = stack.enter_context(socket.socket(type=socket.SOCK_DGRAM))
            try:
                udp.bind((HOST, port))
            except OSError:
                continue
            result.append(port)
        return result


def url(port, path="", data=None):
    request = urllib.request.Request(
        f"http://{HOST}:{port}/{path}", data=json.dumps(data).encode() if data else None,
        headers={"Content-Type": "application/json"})
    with urllib.request.build_opener(urllib.request.ProxyHandler({})).open(request, timeout=3) as res:
        return json.load(res)


def rpc(port, method, *args):
    obj = url(port, data={"id": 1, "method": method, "jsonrpc": "2.0", "params": list(args)})
    check("error" not in obj, f"{method} failed: {obj.get('error')}")
    return obj["result"]


def wait(test, timeout, label):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if test():
            return
        time.sleep(0.5)
    raise TimeoutError(label)


class Child:
    # Info: (20261220 - Luphia) Only a generated per-role password is sent over a terminal.
    def __init__(self, binary, cwd, password, args):
        self.log = tempfile.TemporaryFile()
        self.password = password
        master, tty = os.openpty()
        self.master = master
        attrs = termios.tcgetattr(tty)
        attrs[3] &= ~termios.ECHO
        termios.tcsetattr(tty, termios.TCSANOW, attrs)
        env = {"PATH": os.defpath, "RUST_LOG": "warn", "TOKIO_WORKER_THREADS": "2"}

        def terminal():
            os.setsid()
            fcntl.ioctl(0, termios.TIOCSCTTY, 0)

        try:
            self.p = subprocess.Popen([binary, *map(str, args)], cwd=cwd, stdin=tty,
                                      stdout=self.log, stderr=tty, env=env, preexec_fn=terminal)
        finally:
            os.close(tty)
        self.err = b""

    def read(self, timeout):
        if select.select([self.master], [], [], timeout)[0]:
            try:
                self.err += os.read(self.master, 16384)
            except OSError:
                return
            self.err = self.err[-32768:]
            if self.err.endswith(b": ") and b"assword" in self.err.split(b"\n")[-1]:
                check(not termios.tcgetattr(self.master)[3] & termios.ECHO, "password terminal is echoing")
                os.write(self.master, self.password + b"\n")
                self.err = b""

    def result(self):
        self.read(0)
        self.log.seek(0)
        output = self.log.read().decode(errors="replace")
        errors = self.err.replace(self.password, b"[hidden]").decode(errors="replace")
        return output, errors

    def close(self):
        if self.p.poll() is None:
            self.p.send_signal(signal.SIGINT)
            try:
                self.p.wait(timeout=8)
            except subprocess.TimeoutExpired:
                self.p.kill()
                self.p.wait()
        os.close(self.master)
        self.log.close()


class Rehearsal:
    def __init__(self, binary, root, *, no_transactions=False):
        self.no_transactions = no_transactions
        self.binary = binary
        self.root = root
        self.passwords = [secrets.token_hex(32).encode() for _ in range(8)]
        self.nodes = {}
        self.probes = {}
        p = ports(20)
        self.p2p, self.rpc, self.metrics, self.ui = p[:6], p[6:12], p[12:18], p[18:]
        self.pins = ["--manifest", "manifest.json", "--genesis", "genesis.json", "--release-pin", "pin.json"]

    def run(self, i, *args, reject=None):
        c = Child(self.binary, self.root, self.passwords[i], args)
        try:
            deadline = time.monotonic() + 90
            while c.p.poll() is None:
                check(time.monotonic() < deadline, f"timeout in {args[:2]}")
                c.read(.1)
            out, err = c.result()
            if reject:
                check(c.p.returncode and reject in err, f"expected rejection {reject}: {err[-300:]}")
            else:
                check(c.p.returncode == 0, f"{args[:2]}: {err[-500:]}")
            return out
        finally:
            c.close()

    def provision(self):
        accounts, seats = [], []
        for i in range(8):
            if i < 6:
                self.run(i, "bootstrap", "node-key", "--out", f"{i}.peer")
            if i in (4, 5):
                continue
            out = self.run(i, "account-new", "--out", f"{i}.account")
            accounts.append(re.search(r"address\s+(0x[0-9a-fA-F]{40})", out)[1])
            if i >= 4:
                continue
            self.run(i, "keys", "new", "--out", f"{i}.bls")
            seat = self.run(i, "bootstrap", "seat", "--chain-id", ID, "--node-key", f"{i}.peer",
                            "--key", f"{i}.bls", "--account-key", f"{i}.account")
            seats.append(json.loads(seat))
            print(f"v{i + 1} encrypted identity and public binding verified", flush=True)
        self.write("seats.json", seats)
        beacon = json.loads(self.run(6, "bootstrap", "deal", "--chain-id", ID, "--seats", "seats.json",
                                     "--out", "envelopes.json"))
        self.start_at = int(time.time()) + 90
        self.write("manifest.json", dict(chainId=ID, timestamp=self.start_at, platform=accounts[4],
                   issuer=accounts[5], validators=seats, proposalBps=2000, firstDirective="quota-v1",
                   bootnodes=[f"/ip4/{HOST}/udp/{self.p2p[i]}/quic-v1/p2p/{s['peerId']}"
                              for i, s in enumerate(seats)], **beacon))
        pin = json.loads(self.run(6, "mainnet", "build", "--manifest", "manifest.json",
                                  "--chain-id", ID, "--out", "genesis.json"))
        self.write("pin.json", pin)
        self.write("network.json", dict(chainId=ID, genesisHash=pin["genesisHash"], name="rehearsal"))
        self.pin = pin
        self.probes = {i: Probe(f"local-{i}", pin, self.start_at) for i in range(6)}
        for i in range(4):
            role = ["--role", f"v{i + 1}"]
            self.run(i, "bootstrap", "import-share", *self.pins, *role, "--deal", "envelopes.json",
                     "--account-key", f"{i}.account", "--out", f"{i}.share")
            self.run(i, "bootstrap", "arm", *self.pins, *role, "--datadir", f"data{i}")
        # Info: (20261231 - Luphia) CM-07 Never create a signed transaction in a read-only drill.
        if self.no_transactions:
            self.tx = "0x"
            print("Read-only rehearsal prepared", flush=True)
            return
        (self.root / "directive").write_text("Disposable loopback rehearsal", encoding="utf-8")
        self.tx = self.run(6, "bootstrap", "first-directive", *self.pins, "--platform-key", "6.account",
                           "--text-file", "directive").strip()
        check(self.tx.startswith("0x02"), "missing signed transaction")
        print("Beacon shares, first directive and release prepared", pin, flush=True)

    def write(self, file, data):
        (self.root / file).write_text(json.dumps(data), encoding="utf-8")

    def args(self, i):
        args = ["validator", *self.pins, "--node-key", f"{i}.peer", "--datadir", f"data{i}",
                "--p2p-host", HOST, "--p2p-port", self.p2p[i], "--rpc", f"{HOST}:{self.rpc[i]}",
                "--metrics", f"{HOST}:{self.metrics[i]}", "--archive"]
        if self.no_transactions:
            args.append("--no-transactions")
        if i < 4:
            return args + ["--role", f"v{i + 1}", "--key", f"{i}.bls", "--account-key", f"{i}.account",
                           "--beacon-share-file", f"{i}.share"]
        return args + ["--role", "gateway", "--gateway", f"{HOST}:{self.ui[i - 4]}",
                       "--explorer", "--explorer-network", "network.json", "--certificates", CERTIFICATES]

    def start(self, i):
        c = Child(self.binary, self.root, self.passwords[i], self.args(i))
        self.nodes[i] = c

        def ready():
            self.alive()
            try:
                return rpc(self.rpc[i], "eth_chainId") == hex(ID)
            except OSError:
                c.read(.2)
                return False
        wait(ready, 60, f"startup {i}")
        check(rpc(self.rpc[i], "eth_getBlockByNumber", "0x0", False)["hash"] == self.pin["genesisHash"],
              "different genesis")
        print(f"node {i} RPC ready, genesis offset {int(time.time() - self.start_at)} s", flush=True)

    def alive(self):
        for i, c in self.nodes.items():
            c.read(0)
            if c.p.poll() is not None:
                out, err = c.result()
                raise RuntimeError(f"node {i} exited: {err[-500:]} {out[-500:]}")

    def stop(self, i):
        self.nodes.pop(i).close()

    def states(self):
        self.alive()
        return [url(self.metrics[i], "health") for i in self.nodes]

    def audit(self):
        for i, state in zip(self.nodes, self.states()):
            port = self.rpc[i]
            at = hex(state["finalized"])
            balances = [int(rpc(port, "eth_getStorageAt", account, key, at), 16)
                        for account, key in [(PROTOCOL, SUPPLY), (REWARDS, "0x0"), (PROTOCOL, MINTED)]]
            check(balances == [0, 0, 0], "unexpected issuance")
            health = self.probes[i].sample(
                state, int(rpc(port, "eth_chainId"), 16), rpc(port, "eth_getBlockByNumber", "0x0", False),
                rpc(port, "eth_getBlockByNumber", at, False), balances, int(time.time()), time.monotonic())
            check(not self.probes[i].incident, "unexpected probe incident")
            if state["finalized"] == 0:
                check(not health["ready"], "ready before finality")
            else:
                check(health["ready"], f"node {i} not ready: {health['status']}")
                beacon = rpc(port, "eth_call", {"to": PROTOCOL, "data": "0x989a3317" + "00" * 32}, at)
                if self.no_transactions:
                    check(beacon == "0x" + "00" * 64, "unexpected beacon transaction")
                else:
                    check(int(beacon[2:66], 16) > 0 and int(beacon[66:], 16) == 3, "beacon threshold not reached")

    def test_edge(self, i):
        edge = Edge((HOST, 0), self.probes[i].status, True, False, rpc_port=self.rpc[i], explorer_port=self.ui[i - 4])
        worker = threading.Thread(target=edge.serve_forever)
        worker.start()
        try:
            port = edge.server_address[1]
            check(url(port, "ready")["ready"], "public readiness")
            identity = url(port, "api/borg/identity")
            check(identity["name"] == "rehearsal", "public explorer")
            census = url(port, "api/nodes")
            peers = census["nodes"]
            public = {"peer", "country", "version", "seen", "direct", "local"}
            check(1 < census["total"] == len(peers) == len({p["peer"] for p in peers}) <= 6,
                  "inconsistent public census")
            check(sum(p["local"] for p in peers) == 1 and any(p["direct"] and not p["local"] for p in peers)
                  and all(set(p) == public and p["country"] is None for p in peers), "invalid peer disclosure")
            check(sum(r["count"] for r in census["countries"]) == len(peers), "incorrect country count")
            capacity = url(port, "api/borg/capacity?seconds=3600")
            check(capacity["genesis"] == identity["genesis"] and not capacity["quotes"]
                  and capacity["operators"] == 0 and capacity["benchmark"]["state"] == "disabled"
                  and capacity["usage"].get("total", {}).get("outputPerSecond") is None,
                  "unmeasured peers produced a quote or rate")
            print(f"gateway {i - 3}: {len(peers)} distinct peers, no location, price or throughput inferred",
                  flush=True)
            read = dict(id=1, jsonrpc="2.0", method="eth_chainId", params=[])
            check(matches_explorer(url(port, "api/status"), self.pin, CERTIFICATES),
                  "wrong Explorer chain or certificate address")
            code = dict(read, method="eth_getCode", params=[CERTIFICATES, hex(self.probes[i].last_height)])
            check(url(port, "rpc", code)["result"] == "0x", "expected no contract at the disposable address")
            check(url(port, "rpc", [read])[0]["result"] == hex(ID), "public RPC")
            for path, raw in (("rpc", [read, dict(read, method="borgchain_hostBlocks")]),
                              ("submit", dict(read, method="eth_sendRawTransaction", params=[self.tx])),
                              ("api/compute/host", read), ("api/upload", read), ("api/deal-index", read)):
                try:
                    url(port, path, raw)
                except urllib.error.HTTPError as e:
                    check(e.code == 403, "unexpected edge rejection")
                else:
                    raise RuntimeError("write bypassed filter")
        finally:
            edge.shutdown()
            worker.join()
            edge.server_close()

    def common_block(self):
        at = min(s["finalized"] for s in self.states())
        check(at > 0, "no finalized block")
        blocks = [rpc(self.rpc[i], "eth_getBlockByNumber", hex(at), False) for i in self.nodes]
        check(len({(b["hash"], b["stateRoot"]) for b in blocks}) == 1, "finalized divergence")
        print(f"{len(blocks)} nodes agree at {at}: {blocks[0]['hash']}", flush=True)
        return at

    # Info: (20270101 - Luphia) CM-03 No gateways, no transaction-serving endpoint or public chain.
    def direct_only(self):
        check(self.no_transactions, "direct-only exercise requires disabled transactions")
        self.provision()
        for i in range(4):
            self.start(i)
        self.audit()
        wait(lambda: all(s["direct_peers"] >= 2 for s in self.states()), 60, "cold direct peers")
        wait(lambda: min(s["finalized"] for s in self.states()) >= 3, 180, "first direct blocks")
        n = self.common_block()
        self.audit()
        self.stop(3)
        wait(lambda: min(s["finalized"] for s in self.states()) >= n+3, 135, "three-seat progress")
        self.common_block()
        self.stop(2)
        time.sleep(15)
        heights = [s["finalized"] for s in self.states()]
        time.sleep(28)
        check([s["finalized"] for s in self.states()] == heights, "two seats kept finalizing")
        n = self.common_block()
        self.rejoin((2, 3), n)
        print("PASS 4/3/2/4 without gateways", flush=True)

        # Info: (20270101 - Luphia) CM-03 Keep the original data and compare across a full stop.
        at = hex(self.common_block())
        prior = rpc(self.rpc[0], "eth_getBlockByNumber", at, False)
        high = max(s["finalized"] for s in self.states())
        self.close()
        self.rejoin(range(4), high)
        for port in self.rpc[:4]:
            block = rpc(port, "eth_getBlockByNumber", at, False)
            check((block["hash"], block["stateRoot"]) == (prior["hash"], prior["stateRoot"]),
                  "finalized history changed across restart")
        print("PASS collective restart with unchanged history and renewed finality", flush=True)

    def rejoin(self, returning, high):
        start = time.monotonic()
        for i in returning:
            self.start(i)
        check(set(self.nodes) == set(range(4)), "expected four validators without gateways")

        def reached():
            states = self.states()
            heights = [s["finalized"] for s in states]
            return (min(heights) >= high+2 and max(heights)-min(heights) <= 2
                    and all(s["direct_peers"] >= 2 for s in states))

        wait(lambda: all(s["direct_peers"] >= 2 for s in self.states()),
             max(0, 60 - (time.monotonic() - start)), "direct peers after outage")
        print(f"Direct paths restored in {time.monotonic()-start:.1f}s", flush=True)
        wait(reached, max(0, 180 - (time.monotonic() - start)), "direct finality")
        self.common_block()
        self.audit()
        print(f"Direct finality in {time.monotonic()-start:.1f}s", flush=True)

    def exercise(self):
        self.provision()
        self.start(0)
        self.run(0, *self.args(0), reject="already held")
        self.run(4, *self.args(4), "--key", "0.bls", reject="gateway cannot hold")
        self.stop(0)
        if self.no_transactions:
            ordinary = self.args(0)
            ordinary.remove("--no-transactions")
            self.run(0, *ordinary, reject="transaction-free rehearsal requires --no-transactions")
        for i in range(6):
            self.start(i)
        check(time.time() < self.start_at, "startup took too long for the pre-genesis check")
        check(all(s["finalized"] == 0 and s["phase"] == "pos" for s in self.states()), "early signing")
        self.audit()
        for port in self.ui:
            check(url(port, "api/borg/identity")["name"] == "rehearsal", "wrong explorer identity")
        wait(lambda: time.time() > self.start_at + 4, 95, "genesis time")
        if not self.no_transactions:
            txid = rpc(self.rpc[4], "eth_sendRawTransaction", self.tx)
        wait(lambda: min(s["finalized"] for s in self.states()) >= 4, 140, "first four blocks")
        n = self.common_block()
        if not self.no_transactions:
            receipts = [rpc(p, "eth_getTransactionReceipt", txid) for p in self.rpc]
            check(all(x and x["status"] == "0x1" and int(x["blockNumber"], 16) <= n for x in receipts),
                  "first free transaction did not finalize")
            check(len({x["blockHash"] for x in receipts}) == 1, "receipt divergence")
            for port in self.ui:
                result = url(port, f"api/borg/transactions?q={txid}")
                check(result["total"] == 1 and result["coverage"]["finalized"] >= n, "missing indexed transaction")
        self.audit()
        self.test_edge(4)
        self.test_edge(5)
        self.stop(3)
        wait(lambda: min(s["finalized"] for s in self.states()) >= n + 3, 135, "three-seat progress")
        self.common_block()
        self.stop(2)
        time.sleep(15)
        heights = [s["finalized"] for s in self.states()]
        time.sleep(28)
        check([s["finalized"] for s in self.states()] == heights, "two seats kept finalizing")
        n = self.common_block()
        recovery_start = time.monotonic()
        self.start(2)
        self.start(3)
        wait(lambda: min(s["finalized"] for s in self.states()) >= n + 2, 160, "recovery")
        print(f"Recovery to two new finalized blocks: {time.monotonic() - recovery_start:.1f}s", flush=True)
        at = self.common_block()
        # Info: (20261229 - Luphia) CM-02 / CM-07. Rebuild a non-signing follower from genesis.
        expected = rpc(self.rpc[4], "eth_getBlockByNumber", hex(at), False)
        self.stop(5)
        (self.root / "data5").rename(self.root / "offline-gateway")
        self.start(5)
        wait(lambda: min(s["finalized"] for s in self.states()) >= at, 160, "gateway resync")
        restored = rpc(self.rpc[5], "eth_getBlockByNumber", hex(at), False)
        check(all(restored[k] == expected[k] for k in ("hash", "stateRoot")), "recovery divergence")
        self.run(0, *self.args(0), reject="already held")
        final = self.common_block()
        if self.no_transactions:
            for port in self.rpc:
                for height in range(1, final + 1):
                    block = rpc(port, "eth_getBlockByNumber", hex(height), False)
                    check(block and block["transactions"] == [], f"nonempty rehearsal block {height}")
            print(f"PASS zero transactions through height {final} on all six nodes", flush=True)
        self.audit()
        print("PASS gateway rebuilt from genesis and duplicate signer rejected", flush=True)
        print("PASS encrypted seats, two non-signing gateways, 4/3/2/4 seats, same finalized state", flush=True)

    def close(self):
        for i in list(self.nodes):
            self.stop(i)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--no-transactions", action="store_true")
    parser.add_argument("--direct-only", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="borg-loopback-") as tmp:
        rehearsal = Rehearsal(args.binary.resolve(strict=True), Path(tmp), no_transactions=args.no_transactions)
        try:
            if args.direct_only:
                rehearsal.direct_only()
            else:
                rehearsal.exercise()
        except Exception:
            for i, node in rehearsal.nodes.items():
                out, err = node.result()
                print(i, out[-450:], err[-450:])
            raise
        finally:
            rehearsal.close()

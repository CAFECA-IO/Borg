#!/usr/bin/env python3
# Info: (20261220 - Luphia) Read-only independent observer. Exit 0 healthy, 1 freeze upgrades, 2 incident.
import argparse
from http.client import HTTPConnection, HTTPSConnection
import json
from pathlib import Path
import sys
import time
from urllib.parse import urlsplit
from runtime import PROTOCOL, REWARDS, SUPPLY, MINTED
from release import require


class Endpoint:
    def __init__(self, origin, local=False):
        parsed = urlsplit(origin)
        require(parsed.hostname and parsed.path in ("", "/") and not (parsed.query or parsed.fragment
                or parsed.username or parsed.password), "expected an origin without credentials")
        if local:
            require(parsed.hostname in ("127.0.0.1", "::1") and parsed.scheme == "http", "local observer only")
        else:
            require(parsed.scheme == "https", "external probe requires HTTPS")
        self.conn = HTTPConnection if local else HTTPSConnection
        self.host = parsed.hostname
        self.port = parsed.port
        self.path = "/" if local else "/rpc"

    def get(self, path, obj=None):
        conn = self.conn(self.host, self.port, timeout=5)
        try:
            conn.request("GET" if obj is None else "POST", path,
                         json.dumps(obj).encode() if obj is not None else None,
                         {"Content-Type": "application/json", "Connection": "close"})
            res = conn.getresponse()
            require(res.status == 200 or path == "/ready" and res.status == 503, "probe unavailable")
            data = res.read(4 * 1024 * 1024)
            return json.loads(data)
        finally:
            conn.close()

    def rpc(self, method, *params):
        return self.get(self.path, {"method": method, "params": params, "jsonrpc": "2.0", "id": 1})["result"]


def evidence(node, n):
    at = hex(n)
    b = node.rpc("eth_getBlockByNumber", at, False)
    supply, rewards, minted = [int(node.rpc("eth_getStorageAt", a, k, at), 16) for a, k in
                               ((PROTOCOL, SUPPLY), (REWARDS, "0x0"), (PROTOCOL, MINTED))]
    require(int(b["number"], 16) == n, "wrong requested height")
    return {"hash": b["hash"], "root": b["stateRoot"], "supply": str(supply),
            "rewards": str(rewards), "minted": str(minted)}


def compare(pin, local, health, gateways, utc):
    warnings, critical, observations = [], [], {}
    report = {"utc": utc, "chainId": pin["chainId"], "warnings": warnings, "critical": critical,
              "observations": observations}
    expected = pin["genesisHash"]
    try:
        stats = health.get("/health")
        if (stats["chain_id"] != pin["chainId"] or stats["phase"] != "pos"
                or local.rpc("eth_getBlockByNumber", "0x0", False)["hash"] != expected):
            critical.append("observer identity mismatch")
            return report
        n = stats["finalized"]
        if n == 0 or stats["peers"] < 1 or stats["head_age_secs"] >= 60:
            warnings.append("observer not current")
        if stats["head_age_secs"] >= 180:
            critical.append("no current observer block for 180 seconds")
    except Exception:
        warnings.append("observer unavailable")
        return report
    available = {"observer": local}
    for name, node in gateways.items():
        try:
            state = node.get("/ready")
            if state["status"] in {"identity_mismatch", "supply_mismatch", "finality_conflict", "stalled_critical"}:
                critical.append(name + " " + state["status"])
            if not state["ready"] or abs(utc - state["time"]) > 20:
                warnings.append(name + " not current")
                continue
            if state["role"] != name or state["chainId"] != pin["chainId"] or state["genesis"] != expected:
                critical.append(name + " identity mismatch")
                continue
            if abs(state["height"] - stats["finalized"]) > 2:
                warnings.append(name + " height gap")
            n = min(n, state["height"])
            available[name] = node
        except Exception:
            warnings.append(name + " unreachable")
    report["height"] = n
    for name, node in available.items():
        try:
            sample = evidence(node, n)
        except Exception:
            warnings.append(name + " missing proof")
            continue
        observations[name] = sample
        if sample["supply"] != sample["rewards"] or int(sample["supply"]) > int(sample["minted"]):
            critical.append(name + " unexpected issuance")
    if len({json.dumps(s, sort_keys=True) for s in observations.values()}) > 1:
        critical.append("finalized state divergence")
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pin", type=Path, required=True)
    parser.add_argument("--local-rpc", default="http://127.0.0.1:8555")
    parser.add_argument("--local-metrics", default="http://127.0.0.1:9017")
    parser.add_argument("--gw-a", required=True)
    parser.add_argument("--gw-b", required=True)
    args = parser.parse_args()
    gateways = {"gw-a": Endpoint(args.gw_a), "gw-b": Endpoint(args.gw_b)}
    require(gateways["gw-a"].host != gateways["gw-b"].host, "use two different gateways")
    report = compare(json.loads(args.pin.read_bytes()), Endpoint(args.local_rpc, True),
                     Endpoint(args.local_metrics, True), gateways, int(time.time()))
    print(json.dumps(report, sort_keys=True))
    return 2 if report["critical"] else 1 if report["warnings"] else 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
# Info: (20261220 - Luphia) Read-only independent observer. Exit 0 healthy, 1 freeze upgrades, 2 incident.
import argparse
from http.client import HTTPConnection, HTTPSConnection
import json
from pathlib import Path
import sys
import time
from urllib.parse import urlsplit
from gateway import strict, unique
from runtime import PROTOCOL, REWARDS, SUPPLY, MINTED, matches_checkpoint
from release import (FIXTURE_CHAINS, GATEWAYS, check_rotation_files, code_sha256, hexdigest,
                     is_word, read_lock, require, validate)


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
            return json.loads(data, object_pairs_hook=unique)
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


def matches_explorer(status, pin, contract):
    if status.get("chainId") != pin["chainId"] or status.get("genesis") != pin["genesisHash"]:
        return False
    cfg = status.get("certificates")
    if contract is None:
        return cfg is None
    return isinstance(cfg, dict) and str(cfg.get("contract")).lower() == contract.lower()


def compare(pin, local, health, gateways, utc, lock=None, *, lock_sha256=None, boundary=None):
    warnings, critical, observations = [], [], {}
    report = {"utc": utc, "chainId": pin["chainId"], "warnings": warnings, "critical": critical,
              "observations": observations}
    expected = pin["genesisHash"]
    contract = None
    resume = None
    if lock is not None:
        require(validate(lock)["pin"] == pin, "observer pin differs from release")
        contract = lock.get("certificates")
        resume = lock.get("resumeAfterRotation")
        if lock_sha256 is not None:
            require(hexdigest(lock_sha256), "invalid release digest")
            report["releaseSha256"] = lock_sha256
            report["gateways"] = {}
            if "rotationSha256" in lock:
                report["rotationSha256"] = lock["rotationSha256"]
    try:
        stats = health.get("/health")
        if (stats["chain_id"] != pin["chainId"] or stats["phase"] != "pos"
                or local.rpc("eth_getBlockByNumber", "0x0", False)["hash"] != expected):
            critical.append("observer identity mismatch")
            return report
        n = stats["finalized"]
        require(all(type(stats[k]) is int and 0 <= stats[k] < 2 ** 64
                    for k in ("finalized", "peers", "head_age_secs")), "invalid observer metrics")
        report["observerHealth"] = dict(height=n, peers=stats["peers"], headAgeSeconds=stats["head_age_secs"])
        if n == 0 or stats["peers"] < 1 or not 0 <= stats["head_age_secs"] < 60:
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
            if state["status"] in {"identity_mismatch", "supply_mismatch", "finality_conflict",
                                   "stalled_critical", "certificates_mismatch"}:
                critical.append(name + " " + state["status"])
            if (state["ready"] is not True or state["status"] != "ready"
                    or type(state["time"]) is not int or abs(utc - state["time"]) > 20
                    or type(state["height"]) is not int or not 0 < state["height"] < 2 ** 64):
                warnings.append(name + " not current")
                continue
            if state["role"] != name or state["chainId"] != pin["chainId"] or state["genesis"] != expected:
                critical.append(name + " identity mismatch")
                continue
            if lock is not None and lock_sha256 is not None:
                # Info: (20261231 - Luphia) CM-08 Catch stale readiness or an RPC route pointing to a different node.
                head = {k: state[k] for k in ("height", "blockHash", "stateRoot")}
                report["gateways"][name] = dict(head, submitEnabled=state.get("submitEnabled"))
                if (not is_word(head["blockHash"]) or not is_word(head["stateRoot"])
                        or not matches_checkpoint(node.rpc("eth_getBlockByNumber", hex(head["height"]), False), head)):
                    critical.append(name + " readiness block differs from RPC")
                if (state.get("releaseSha256") != lock_sha256
                        or state.get("rotationSha256") != lock.get("rotationSha256")):
                    critical.append(name + " release mismatch")
                if state.get("submitEnabled") is not lock["txEnabled"]:
                    problems = warnings if state.get("submitEnabled") is False else critical
                    problems.append(name + " submission policy mismatch")
            if abs(state["height"] - stats["finalized"]) > 2:
                warnings.append(name + " height gap")
            if lock is not None and not matches_explorer(node.get("/api/status"), pin, contract):
                critical.append(name + " explorer configuration differs from release")
            n = min(n, state["height"])
            available[name] = node
        except Exception:
            warnings.append(name + " unreachable")
    report["height"] = n
    if resume and n < resume["height"]:
        warnings.append("checkpoint not yet finalized by all nodes")
    for name, node in available.items():
        try:
            sample = evidence(node, n)
            if resume and n >= resume["height"]:
                anchor = node.rpc("eth_getBlockByNumber", hex(resume["height"]), False)
                if not matches_checkpoint(anchor, resume):
                    critical.append(name + " resume checkpoint mismatch")
            if contract:
                digest = code_sha256(node.rpc("eth_getCode", contract, hex(n)))
                if not digest:
                    critical.append(name + " certificates contract missing")
                elif digest != lock["certificatesCodeSha256"]:
                    critical.append(name + " certificates code differs from release")
                sample["certificatesCodeSha256"] = digest
        except Exception:
            warnings.append(name + " missing proof")
            continue
        observations[name] = sample
        if sample["supply"] != sample["rewards"] or not 0 <= int(sample["supply"]) <= int(sample["minted"]):
            critical.append(name + " unexpected issuance")
    if len({json.dumps(s, sort_keys=True) for s in observations.values()}) > 1:
        critical.append("finalized state divergence")
    # Info: (20261231 - Luphia) CM-07 Only propose public facts. No release, grant or write authorization is issued.
    if (not warnings and not critical and lock is not None and lock_sha256 and "rotationSha256" in lock
            and not lock["txEnabled"] and pin["chainId"] not in FIXTURE_CHAINS
            and type(boundary) is int and 0 < boundary < n and set(observations) == {"observer", *GATEWAYS}):
        proof = observations["observer"]
        if is_word(proof["hash"]) and is_word(proof["root"]):
            report["resumeCandidate"] = dict(closedLockSha256=lock_sha256, height=n, blockHash=proof["hash"],
                                              stateRoot=proof["root"])
        else:
            critical.append("invalid post-rotation checkpoint")
    return report


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--pin", type=Path, required=True)
    parser.add_argument("--release", type=Path)
    parser.add_argument("--lock-sha256")
    parser.add_argument("--local-rpc", default="http://127.0.0.1:8555")
    parser.add_argument("--local-metrics", default="http://127.0.0.1:9017")
    parser.add_argument("--gw-a", required=True)
    parser.add_argument("--gw-b", required=True)
    args = parser.parse_args()
    if (args.release is None) != (args.lock_sha256 is None):
        parser.error("--release and --lock-sha256 must be provided together")
    gateways = {"gw-a": Endpoint(args.gw_a), "gw-b": Endpoint(args.gw_b)}
    if gateways["gw-a"].host.rstrip(".") == gateways["gw-b"].host.rstrip("."):
        parser.error("use two different gateways")
    utc = int(time.time())
    try:
        pin = strict(args.pin.read_bytes())
        lock = read_lock(args.release, args.lock_sha256) if args.release is not None else None
        boundary = None
        require(isinstance(pin, dict) and type(pin.get("chainId")) is int and isinstance(pin.get("genesisHash"), str),
                "invalid observer pin")
        if lock is not None:
            require(lock["pin"] == pin, "observer pin differs from release")
            if "rotationSha256" in lock:
                boundary = check_rotation_files(args.release.parent, lock)
            if "rehearsalOrigins" in lock:
                require(lock["rehearsalOrigins"] == {"gw-a": args.gw_a, "gw-b": args.gw_b},
                        "gateway origins differ from release")
    except (OSError, ValueError, TypeError):
        print(json.dumps(dict(utc=utc, critical=["invalid observer pin or release lock"], warnings=[], observations={})))
        return 2
    report = compare(pin, Endpoint(args.local_rpc, True), Endpoint(args.local_metrics, True), gateways, utc, lock,
                     lock_sha256=args.lock_sha256, boundary=boundary)
    print(json.dumps(report, sort_keys=True))
    return 2 if report["critical"] else 1 if report["warnings"] else 0


if __name__ == "__main__":
    sys.exit(main())

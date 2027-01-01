#!/usr/bin/env python3
# Info: (20270101 - Luphia) CM-01 NET-2. Review only, no cloud calls or signing credentials.
import argparse
import hashlib
import ipaddress
import json
from pathlib import Path
import re
from urllib.parse import urlsplit

from gateway import strict
from release import ROLES, hexdigest, service_limits

COSTS = ("validators", "gateways", "directIps", "storageAndBackup", "egress", "monitoring",
         "witness", "verification", "taxAndOther")
CHECKS = ("repoAccess", "isolatedRehearsal", "placement", "machineUnlock", "signerFencing",
          "backupRestore", "externalSync", "onCall", "permanentTpmLoss", "oldSeatRejected",
          "snapshotRollback", "privateColdPull", "gatewayFailover", "witnessFailover", "directQuic")
REGIONS = {"ap-northeast-1", "ap-northeast-2", "ap-northeast-3"}


def template():
    def entry(role):
        node = dict(project=None, runner=None, host=None, failureDomain=None, volume=None,
                    cpuCores=None, memoryBytes=None, otherCpuMillis=None, otherMemoryBytes=None,
                    serialVerification=None, tpm=None, disk=None, otherMiB=None, scratchMiB=None,
                    initialMiB=None, dailyMiB=None, capacityMiB=None, recoveryContact=None)
        if role.startswith("v"):
            node.update(subnet=None, publicIPv4=None, forwardedUdp=None)
        else:
            node["httpsOrigin"] = None
        return node
    return dict(releaseSha256=None, nodes={role: entry(role) for role in ROLES},
                observer=dict(outsideCaloud=None, failureDomain=None, contact=None),
                witness=dict(storageId=None, regions=[], strong=None,
                             sites=[dict(host=None, failureDomain=None, region=None) for _ in range(2)]),
                evidenceSha256=dict.fromkeys(CHECKS),
                cost=dict(currency=None, monthlyLimitMinor=None, overlapMinor=None,
                          monthlyMinor=dict.fromkeys(COSTS)))


def canonical(x):
    return x.strip().casefold() if isinstance(x, str) else ""


def quantity(x):
    return type(x) is int and x >= 0


def capacity(records, errors):
    # Info: (20270101 - Luphia) CM-01 Count each baseline once across every role and network.
    hosts, disks, runners = {}, {}, {}
    for net, record in enumerate(records):
        for role in ROLES:
            row = record["nodes"].get(role, {})
            tag = ("concurrent " if net else "") + role
            host, disk, runner, domain = (canonical(row.get(k)) for k in
                                          ("host", "disk", "runner", "failureDomain"))
            if not all((host, disk, runner, domain)):
                errors.append(tag + " missing physical placement")
                continue
            if runners.setdefault(runner, host) != host:
                errors.append(tag + " inconsistent runner identity")
            fields = [row.get(k) for k in ("cpuCores", "memoryBytes", "otherCpuMillis",
                                            "otherMemoryBytes", "capacityMiB", "otherMiB",
                                            "initialMiB", "dailyMiB", "scratchMiB")]
            if not all(map(quantity, fields)) or not min(fields[0], fields[1], fields[4]):
                errors.append(tag + " missing capacity measurements")
                continue
            cores, ram, other_cpu, other_mem, total, existing, initial, growth, scratch = fields
            if row.get("serialVerification") is not True or row.get("tpm") is not True:
                errors.append(tag + " needs TPM and serialized verification")
            baseline = (runner, domain, cores, ram, other_cpu, other_mem)
            h = hosts.setdefault(host, dict(base=baseline, roles=[], cpu=other_cpu, mem=other_mem,
                                            verifyCpu=0, verifyRam=0))
            if h["base"] != baseline:
                errors.append(tag + " inconsistent host measurements")
            cpu, mib = service_limits(role)
            h["cpu"] += cpu
            h["mem"] += mib << 20
            h["roles"].append(tag)
            h["verifyCpu"] = max(h["verifyCpu"], cpu)
            h["verifyRam"] = max(h["verifyRam"], mib << 20)
            d = disks.setdefault(disk, dict(base=(host, total, existing), roles=[], used=existing))
            if d["base"] != (host, total, existing):
                errors.append(tag + " inconsistent disk measurements")
            d["roles"].append(tag)
            d["used"] += initial + 90*growth + scratch
    peaks = []
    for h in hosts.values():
        _, _, cores, ram, _, _ = h["base"]
        cpu, memory = h["cpu"] + h["verifyCpu"], h["mem"] + h["verifyRam"]
        # Info: (20270101 - Luphia) CM-01 Match the integer order in caloud_core::placement.
        cpu_cap, mem_cap = cores*900, ram//100*90
        peaks.append(dict(roles=h["roles"], peakCpuMillis=cpu, allocCpuMillis=cpu_cap,
                          peakMemoryBytes=memory, allocMemoryBytes=mem_cap))
        if cpu > cpu_cap or memory > mem_cap:
            errors.append("+".join(h["roles"]) + " insufficient host capacity including verification")
    for d in disks.values():
        if d["used"]*10 > d["base"][1]*7:
            errors.append("+".join(d["roles"]) + " disk exceeds 70% within 90 days")
    return peaks


def context_digest(data):
    # Info: (20270101 - Luphia) CM-01 Bind all receipts to one reviewed deployment, without circular hashes.
    scope = {k: v for k, v in data.items() if k != "evidenceSha256"}
    return hashlib.sha256(json.dumps(scope, sort_keys=True, separators=(",", ":"),
                                     allow_nan=False).encode("ascii")).hexdigest()


def evidence_matches(directory, key, digest, context):
    if not directory or directory.is_symlink():
        return False
    path = directory / (key + ".json")
    try:
        if path.is_symlink() or not path.is_file() or not 0 < path.stat().st_size <= 16 << 20:
            return False
        with path.open("rb") as stream:
            raw = stream.read((16 << 20) + 1)
        if len(raw) > 16 << 20 or hashlib.sha256(raw).hexdigest() != digest:
            return False
        proof = strict(raw)
        return (isinstance(proof, dict) and proof.get("check") == key and proof.get("status") == "passed"
                and proof.get("contextSha256") == context)
    except (OSError, ValueError, RecursionError):
        return False


def assess(data, evidence_dir=None, *, preparing=False):
    errors = []

    def check(ok, label):
        if not ok:
            errors.append(label)
        return ok

    def unique(rows, name):
        values = [canonical(r.get(name)) for r in rows]
        check(all(values) and len(set(values)) == len(rows), "missing or shared " + name)

    nodes = data["nodes"]
    check(set(nodes) == set(ROLES), "need exactly six projects")
    seats = [nodes.get(k, {}) for k in ROLES[:4]]
    gateways = [nodes.get(k, {}) for k in ROLES[4:]]
    for key in ("project", "volume"):
        unique(seats + gateways, key)
    for key in ("runner", "host", "failureDomain"):
        unique(seats, key)
        unique(gateways, key)
    unique(seats, "publicIPv4")
    domains = set()
    for role in ROLES:
        row = nodes.get(role, {})
        check(canonical(row.get("recoveryContact")), role + " missing recoveryContact")
        if role.startswith("v"):
            check(canonical(row.get("subnet")), role + " missing subnet")
            try:
                address = ipaddress.IPv4Address(str(row.get("publicIPv4")))
                check(address.is_global and not address.is_multicast, role + " non-public direct IP")
            except ValueError:
                errors.append(role + " invalid direct IP")
            check(row.get("forwardedUdp") == 4720, role + " UDP 4720 forwarding")
        else:
            origin = urlsplit(str(row.get("httpsOrigin")))
            if check(canonical(row.get("httpsOrigin")) and not any(c.isspace() for c in row["httpsOrigin"])
                     and origin.scheme == "https" and origin.hostname and "." in origin.hostname
                     and not (origin.username or origin.password or origin.fragment or origin.query)
                     and origin.path in ("", "/") and origin.port in (None, 443), role + " HTTPS"):
                domains.add(origin.hostname.rstrip("."))
    check(len(domains) == 2, "need distinct gateway domains")
    witness = data.get("witness", {})
    sites = witness.get("sites", [])
    check(len(sites) == 2 and canonical(witness.get("storageId")) and witness.get("strong") is True
          and len(witness.get("regions", [])) == 3 and set(witness["regions"]) == REGIONS,
          "two independent witness sites and three strong replicas required")
    for key in ("host", "failureDomain", "region"):
        unique(sites, key)
    check(all(s.get("region") in REGIONS for s in sites), "invalid witness region")
    check(not ({canonical(s.get("host")) for s in sites} &
               {canonical(s.get("host")) for s in seats+gateways}), "witness on application host")
    observer = data["observer"]
    check(observer.get("outsideCaloud") is True and canonical(observer.get("contact"))
          and canonical(observer.get("failureDomain")) and all(
              canonical(observer["failureDomain"]) != canonical(row.get("failureDomain"))
              for row in seats + gateways + sites), "independent observer")
    if not preparing:
        check(hexdigest(data.get("releaseSha256")), "missing locked release")
        context = context_digest(data)
        hashes = set()
        for key in CHECKS:
            digest = data["evidenceSha256"].get(key)
            if not check(hexdigest(digest), "missing evidence for " + key):
                continue
            check(digest not in hashes, "reused evidence for " + key)
            hashes.add(digest)
            check(evidence_matches(evidence_dir, key, digest, context), "unverified evidence for " + key)
    peaks = capacity([data], errors)
    cost = data["cost"]
    check(re.fullmatch("[A-Z]{3}", str(cost.get("currency"))), "currency")
    fees = [cost["monthlyMinor"].get(k) for k in COSTS]
    cap, overlap = cost.get("monthlyLimitMinor"), cost.get("overlapMinor")
    total = None
    if check(set(cost["monthlyMinor"]) == set(COSTS) and all(map(quantity, fees + [cap, overlap]))
             and sum(fees) > 0, "incomplete or negative costs"):
        total = sum(fees)
        check(total + overlap <= cap, "over budget including rehearsal")
    return dict(complete=not errors, errors=errors, monthlyMinor=total, hosts=peaks,
                peakMonthMinor=total+overlap if total is not None else None)


def assess_concurrent(primary, other, evidence_dir=None, concurrent_evidence=None):
    report = assess(primary, evidence_dir)
    second = assess(other, concurrent_evidence)
    report["errors"].extend(f"concurrent: {issue}" for issue in second["errors"])
    if not report["errors"]:
        def values(record, key):
            rows = record["nodes"]
            if key == "httpsOrigin":
                return {urlsplit(rows[r][key]).hostname.rstrip(".").casefold() for r in ROLES[4:]}
            roles = ROLES[:4] if key == "publicIPv4" else ROLES
            return {canonical(rows[r][key]) for r in roles}

        for key in ("project", "volume", "publicIPv4", "httpsOrigin"):
            if values(primary, key) & values(other, key):
                report["errors"].append("networks share " + key)
        if canonical(primary["witness"]["storageId"]) == canonical(other["witness"]["storageId"]):
            report["errors"].append("networks share witness storage")
        for a, b in ((primary, other), (other, primary)):
            for site in a["witness"]["sites"]:
                if canonical(site["host"]) in values(b, "host"):
                    report["errors"].append("witness on concurrent application host")
        report["hosts"] = capacity([primary, other], report["errors"])
        costs = [record["cost"] for record in (primary, other)]
        if any(costs[0][key] != costs[1][key] for key in ("currency", "monthlyLimitMinor")):
            report["errors"].append("need a common currency and budget")
            report["monthlyMinor"] = report["peakMonthMinor"] = None
        else:
            for key in ("monthlyMinor", "peakMonthMinor"):
                report[key] += second[key]
            if report["peakMonthMinor"] > costs[0]["monthlyLimitMinor"]:
                report["errors"].append("combined peak month over budget")
    report["complete"] = not report["errors"]
    return report


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--template", action="store_true")
    mode.add_argument("--check", type=Path)
    mode.add_argument("--context", type=Path, help="compute the NET-2 context before collecting evidence")
    parser.add_argument("--evidence-dir", type=Path)
    parser.add_argument("--concurrent", type=Path, help="second NET-2 worksheet under one budget")
    parser.add_argument("--concurrent-evidence", type=Path)
    args = parser.parse_args()
    if args.template:
        if args.concurrent or args.evidence_dir or args.concurrent_evidence:
            parser.error("--template takes no worksheet inputs")
        print(json.dumps(template(), indent=2))
        return 0
    try:
        if args.context:
            print(context_digest(strict(args.context.read_bytes())))
            return 0
        primary = strict(args.check.read_bytes())
        if args.concurrent:
            result = assess_concurrent(primary, strict(args.concurrent.read_bytes()),
                                       args.evidence_dir, args.concurrent_evidence)
        else:
            result = assess(primary, args.evidence_dir)
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        parser.error("invalid NET-2 worksheet")
    print(json.dumps(result, indent=2))
    return 0 if result["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

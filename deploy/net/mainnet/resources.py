#!/usr/bin/env python3
# Info: (20261220 - Luphia) Offline NET-2 worksheet. Never provision, query Caloud or authorize signing.
import argparse
import ipaddress
import json
from pathlib import Path
import re
from urllib.parse import urlsplit

from gateway import strict
from release import ROLES, hexdigest

COSTS = ("validators", "gateways", "directIps", "storageAndBackup", "egress", "monitoring")
CHECKS = ("repoAccess", "isolatedRehearsal", "placement", "machineUnlock", "signerFencing",
          "backupRestore", "externalSync", "onCall", "permanentTpmLoss", "oldSeatRejected",
          "snapshotRollback", "privateColdPull", "gatewayFailover")


def template():
    def entry(role):
        node = dict(project=None, runner=None, host=None, failureDomain=None, volume=None,
                    initialMiB=None, dailyMiB=None, capacityMiB=None, recoveryContact=None)
        if role.startswith("v"):
            node.update(subnet=None, publicIPv4=None, forwardedUdp=None)
        else:
            node["httpsOrigin"] = None
        return node
    return dict(nodes={role: entry(role) for role in ROLES},
                observer=dict(outsideCaloud=None, failureDomain=None, contact=None),
                evidenceSha256=dict.fromkeys(CHECKS),
                cost=dict(currency=None, monthlyLimitMinor=None, overlapMinor=None,
                          monthlyMinor=dict.fromkeys(COSTS)))


def assess(data):
    errors, warnings = [], []

    def check(ok, label):
        if not ok:
            errors.append(label)
        return ok

    def present(x):
        return isinstance(x, str) and bool(x.strip())

    def quantity(x):
        return type(x) is int and x >= 0

    def unique(rows, name):
        values = [r.get(name) for r in rows]
        check(all(map(present, values)) and len({v.strip().casefold() for v in values}) == len(rows),
              "missing or shared " + name)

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
        for key in ("runner", "failureDomain", "recoveryContact"):
            check(present(row.get(key)), role + " missing " + key)
        sizes = [row.get(k) for k in ("initialMiB", "dailyMiB", "capacityMiB")]
        if check(all(map(quantity, sizes)) and sizes[2] > 0, role + " disk measurements"):
            initial, daily, capacity = sizes
            if (initial + 90*daily)*10 > 7*capacity:
                warnings.append(role + " disk below 90 days plus 30% free space")
        if role.startswith("v"):
            check(present(row.get("subnet")), role + " missing subnet")
            try:
                address = ipaddress.IPv4Address(str(row.get("publicIPv4")))
                check(address.is_global and not address.is_multicast, role + " non-public direct IP")
            except ValueError:
                errors.append(role + " invalid direct IP")
            check(row.get("forwardedUdp") == 4720, role + " UDP 4720 forwarding")
        else:
            origin = urlsplit(str(row.get("httpsOrigin")))
            if check(present(row.get("httpsOrigin")) and not any(c.isspace() for c in row["httpsOrigin"])
                     and origin.scheme == "https" and origin.hostname and "." in origin.hostname
                     and not (origin.username or origin.password or origin.fragment or origin.query)
                     and origin.path in ("", "/") and origin.port in (None, 443), role + " HTTPS"):
                domains.add(origin.hostname.rstrip("."))
    check(len(domains) == 2, "need distinct gateway domains")
    observer = data["observer"]
    check(observer.get("outsideCaloud") is True and present(observer.get("contact"))
          and present(observer.get("failureDomain")) and all(
              observer["failureDomain"].strip().casefold() != str(row.get("failureDomain")).strip().casefold()
              for row in seats + gateways), "independent observer")
    for key in CHECKS:
        check(hexdigest(data["evidenceSha256"].get(key)), "missing evidence for " + key)
    cost = data["cost"]
    check(re.fullmatch("[A-Z]{3}", str(cost.get("currency"))), "currency")
    fees = [cost["monthlyMinor"].get(k) for k in COSTS]
    cap, overlap = cost.get("monthlyLimitMinor"), cost.get("overlapMinor")
    total = None
    if check(set(cost["monthlyMinor"]) == set(COSTS) and all(map(quantity, fees + [cap, overlap])),
             "incomplete or negative costs"):
        total = sum(fees)
        check(total + overlap <= cap, "over budget including rehearsal")
    return dict(complete=not errors, warnings=warnings, errors=errors, monthlyMinor=total,
                peakMonthMinor=total+overlap if total is not None else None)


def assess_concurrent(primary, other):
    report = assess(primary)
    second = assess(other)
    for key in ("warnings", "errors"):
        report[key].extend(f"concurrent: {issue}" for issue in second[key])
    if not report["errors"]:
        def values(record, key):
            rows = record["nodes"]
            if key == "httpsOrigin":
                return {urlsplit(rows[r][key]).hostname.rstrip(".").casefold() for r in ROLES[4:]}
            roles = ROLES[:4] if key == "publicIPv4" else ROLES
            return {rows[r][key].strip().casefold() for r in roles}

        for key in ("project", "volume", "publicIPv4", "httpsOrigin"):
            if values(primary, key) & values(other, key):
                report["errors"].append("networks share " + key)
    report["complete"] = not report["errors"]
    return report


def main():
    parser = argparse.ArgumentParser()
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--template", action="store_true")
    mode.add_argument("--check", type=Path)
    parser.add_argument("--concurrent", type=Path, help="check simultaneous use against a second NET-2 worksheet")
    args = parser.parse_args()
    if args.template and args.concurrent:
        parser.error("--concurrent requires --check")
    if args.template:
        print(json.dumps(template(), indent=2))
        return 0
    try:
        primary = strict(args.check.read_bytes())
        result = assess_concurrent(primary, strict(args.concurrent.read_bytes())) if args.concurrent else assess(primary)
    except (OSError, ValueError, TypeError, KeyError, AttributeError):
        parser.error("invalid NET-2 worksheet")
    print(json.dumps(result, indent=2))
    return 0 if result["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())

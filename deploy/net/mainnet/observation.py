#!/usr/bin/env python3
# Info: (20261220 - Luphia) Reduce local observation timings to public counters without sending requests.
import argparse
from collections import Counter
import json
from pathlib import Path
import re
import sys
import time

from release import require

PROFILE = "borg-decode-1024-128-c1-v1"
WINDOW = 60
TTL = 300
PUBLIC = {"chainId", "genesis", "height", "blockHash", "profile", "start", "end", "rows"}
RESOURCE = {"operator", "resource", "model", "revision", "tokenizer", "attempts"}
ATTEMPT = {"id", "startMs", "endMs", "ok", "retry", "input", "cached", "output"}


def identifier(value, length=64):
    require(isinstance(value, str) and re.fullmatch(fr"0x[0-9a-fA-F]{{{length}}}", value)
            and int(value, 16) != 0, "expected a nonzero hexadecimal identifier")
    return value.lower()


def fields(item, expected):
    require(isinstance(item, dict) and set(item) == expected, "missing or unexpected observation fields")


def unique(pairs):
    require(len(pairs) == len(dict(pairs)), "duplicate JSON field")
    return dict(pairs)


def load(path, limit):
    with path.open("rb") as source:
        data = source.read(limit + 1)
    require(len(data) <= limit, "input exceeds size limit")
    return json.loads(data, object_pairs_hook=unique)


def reduce_trace(trace, network, finalized_hash, now):
    fields(trace, PUBLIC)
    require(isinstance(network, dict) and type(network.get("chainId")) is int
            and network["chainId"] == trace["chainId"] and type(trace["chainId"]) is int
            and 0 < trace["chainId"] < 2**53
            and identifier(network.get("genesisHash")) == identifier(trace["genesis"])
            and identifier(trace["blockHash"]) == identifier(finalized_hash)
            and type(trace["height"]) is int and 0 < trace["height"] < 2**53, "wrong network or finalized block")
    start, end = trace["start"], trace["end"]
    require(trace["profile"] == PROFILE and type(start) is int and type(end) is int
            and end - start == WINDOW and 0 <= now - end < TTL, "invalid profile, window or freshness")
    require(isinstance(trace["rows"], list) and 1 <= len(trace["rows"]) <= 4096, "invalid sample count")
    seen, devices, operators = set(), set(), set()
    rows, stats = [], Counter()
    for row in trace["rows"]:
        fields(row, RESOURCE)
        device, owner = identifier(row["resource"]), identifier(row["operator"], 40)
        require(device not in devices and owner not in operators, "duplicate resource or operator")
        devices.add(device)
        operators.add(owner)
        model = row["model"]
        require(isinstance(model, str) and model.strip() and model.isprintable()
                and len(model.encode()) <= 256, "invalid model")
        require(isinstance(row["attempts"], list) and row["attempts"], "missing attempt history")
        previous, count, started = 0, 0, False
        for a in row["attempts"]:
            fields(a, ATTEMPT)
            request = identifier(a["id"])
            require(request not in seen, "duplicate attempt")
            seen.add(request)
            require(all(type(a[k]) is int and a[k] >= 0 for k in ("startMs", "endMs", "input", "cached", "output"))
                    and type(a["ok"]) is bool and type(a["retry"]) is bool, "invalid attempt data")
            begin, finish = a["startMs"], a["endMs"]
            require(previous <= begin < finish <= now * 1000 + 999, "overlap or unsorted timing")
            previous = finish
            started |= start * 1000 <= begin < end * 1000
            if begin < start * 1000 or finish > end * 1000:
                stats["outsideWindow"] += 1
            elif a["retry"]:
                stats["retries"] += 1
            elif not a["ok"]:
                stats["failed"] += 1
            elif (a["input"], a["cached"], a["output"]) != (1024, 0, 128):
                stats["wrongWorkload"] += 1
            else:
                stats["completed"] += 1
                count += 1
        require(started, "resource was not tested during the window")
        rows.append(dict(operator=owner, resource=device, model=model, revision=identifier(row["revision"]),
                         tokenizer=identifier(row["tokenizer"]), completed=count))
    return {**trace, "rows": rows}, dict(stats)


def main():
    parser = argparse.ArgumentParser(description="Summarize a local, authorized 60 s Explorer trace")
    parser.add_argument("--trace", required=True, type=Path)
    parser.add_argument("--network", required=True, type=Path)
    parser.add_argument("--finalized-hash", required=True)
    args = parser.parse_args()
    try:
        report, stats = reduce_trace(load(args.trace, 64 << 20), load(args.network, 65536),
                                     args.finalized_hash, int(time.time()))
        encoded = json.dumps(report, ensure_ascii=False, separators=(",", ":"))
        require(len(encoded.encode()) + 256 < 2 << 20, "report too large for signing")
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))
    print(json.dumps(stats), file=sys.stderr)
    print(encoded)


if __name__ == "__main__":
    main()

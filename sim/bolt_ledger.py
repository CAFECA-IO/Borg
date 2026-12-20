"""Info: (20261220 - Luphia) Integer reference for BOLT-1. Run python3 -m sim.bolt_ledger."""

import argparse
import json
from pathlib import Path

BOLT = 10**18
OUTPUT = Path(__file__).resolve().parents[1] / "chain" / "fixtures" / "bolt-ledger.json"


def work(shares, proposals, votes, weight, eligible):
    assert len({len(v) for v in (shares, proposals, votes, weight, eligible)}) == 1
    return [
        dict(seat=n, proposals=p, votes=v, weight=w, eligible=ok)
        for n, p, v, w, ok in zip(shares, proposals, votes, weight, eligible)
    ]


def split(amount, scores):
    total = sum(scores)
    if not total:
        return [0] * len(scores), amount, 0
    paid = [amount * score // total for score in scores]
    return paid, 0, amount - sum(paid)


def settlement(name, regen, think, rows, cap=2400 * BOLT, bps=2000):
    budget = regen // 20
    available = min(cap, budget)
    proposals = available * bps // 10_000
    a, missing_a, dust_a = split(proposals, [x["proposals"] if x["eligible"] else 0 for x in rows])
    b, missing_b, dust_b = split(
        available - proposals,
        [x["votes"] * x["weight"] if x["eligible"] else 0 for x in rows],
    )
    paid = [x + y for x, y in zip(a, b)]
    assert sum(paid) + missing_a + missing_b + dust_a + dust_b == available
    for i, x in enumerate(rows):
        x["paid"] = str(paid[i])
    return dict(
        case=name, seats=rows, proposalBps=bps,
        **{k: str(v) for k, v in dict(
            regen=regen, think=think, cap=cap, budget=budget, paid=sum(paid),
            excess=budget-available, unissued=missing_a+missing_b, rounding=dust_a+dust_b,
            training=regen*13//100+budget-available, subsidy=regen*2//100,
        ).items()},
    )


def generate():
    all_ok = [True] * 4
    normal = lambda: work([1, 2, 3, 4], [3600]*4, [14400]*4, [1]*4, all_ok)
    changed = lambda: work([3, 4, 5, 6], [314, 9, 123, 24], [399, 207, 344, 89], [4, 2, 3, 1], [True, False, True, True])
    cases = [
        settlement("normal", 4800*BOLT, 25*BOLT, normal()),
        settlement("zero-release", 0, 0, normal()),
        settlement("turnover", 4800*BOLT+311, 25*BOLT, changed()),
        settlement("votes-only", 4800*BOLT+311, 25*BOLT, changed(), bps=0),
        settlement("cap", 96000*BOLT, 0, normal()),
        settlement("no-votes", 4800*BOLT, 0, work([1,2,3,4],[1,2,4,0],[0]*4,[1]*4,all_ok)),
        settlement("no-work", 4800*BOLT, 0, work([1,2,3,4],[0]*4,[0]*4,[1]*4,all_ok)),
        settlement("one-wei", 20, 0, normal()),
    ]
    assert cases[0]["paid"] == str(240*BOLT)
    assert all(x["paid"] == str(60*BOLT) for x in cases[0]["seats"])
    assert cases[2]["seats"][1]["paid"] == "0"
    assert cases[4]["excess"] == str(2400*BOLT)
    assert cases[5]["unissued"] == str(192*BOLT)
    assert cases[7]["rounding"] == "1"
    return json.dumps(dict(unit="wei", vectors=cases), indent=2)+"\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    text = generate()
    if args.write:
        OUTPUT.parent.mkdir(parents=True,exist_ok=True)
        OUTPUT.write_text(text,encoding="utf-8")
    if OUTPUT.read_text(encoding="utf-8") != text:
        raise SystemExit("BOLT fixtures differ from the independent reference")
    print(f"{len(json.loads(text)['vectors'])} BOLT ledger vectors agree")


if __name__ == "__main__":
    main()

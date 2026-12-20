"""Info: (20261220 - Luphia) Offline P2/P3 rule comparisons. No consensus or payout side effects."""

from __future__ import annotations

from collections import Counter
from dataclasses import dataclass, field
from fractions import Fraction
import json

from .bolt_ledger import BOLT, settlement, split, work


@dataclass(frozen=True)
class Candidate:
    validator: str
    owner: str | None
    stake: int


def candidates(entries):
    if len({x.validator for x in entries}) != len(entries):
        raise ValueError("duplicate validator")
    if any(not x.validator or type(x.stake) is not int or x.stake < 0 for x in entries):
        raise ValueError("bad stake")
    return [x for x in entries if x.stake >= 64 * BOLT]


@dataclass
class Handover:
    phase: str = "bootstrap"
    days: int = 0
    previous: int | None = None

    def observe(self, epoch, supply, entries):
        if self.previous is not None and epoch <= self.previous:
            raise ValueError("need increasing finalized epochs")
        if self.phase == "pos":
            self.previous = epoch
            return self.phase
        ratio, minimum, owners, divisor, duration, target = (
            (5, 21, 7, 3, 14, "mixed") if self.phase == "bootstrap"
            else (15, 64, 21, 5, 30, "pos")
        )
        live = candidates(entries)
        by_owner = Counter()
        for x in live:
            by_owner[x.owner or None] += x.stake
        total = sum(by_owner.values())
        ok = (0 < total <= supply and 100 * total >= ratio * supply
              and len(live) >= minimum and len(by_owner) >= owners
              and max(by_owner.values()) * divisor <= total)
        if self.previous is None or epoch != self.previous + 1:
            self.days = 0
        self.previous = epoch
        self.days = self.days + 1 if ok else 0
        if self.days >= duration:
            self.phase, self.days = target, 0
        return self.phase


def early_distribution(validator_budget, cap, entries):
    if min(validator_budget, cap) < 0:
        raise ValueError("negative budget")
    active = candidates(entries)
    early = validator_budget // 2 if active else 0
    public, _, dust = split(early, [x.stake for x in active])
    seats = min(validator_budget - early, cap)
    return dict(public=dict(zip((x.validator for x in active), public)),
                seats=seats, training=validator_budget - early - seats, unissued=dust)


def comparison():
    # Info: (20261220 - Luphia) Identical participation trace and seats under both proposals.
    scenarios = {}
    for name, proposals, votes in [
        ("uniform", [3600]*4, [14400]*4),
        ("uneven-proposals", [3900, 3300, 3600, 3600], [14400]*4),
        ("half-offline", [4200, 4200, 4200, 1800], [14400]*3+[7200]),
        ("offline", [4800]*3+[0], [14400]*3+[0]),
    ]:
        scenarios[name] = {}
        for bps in (0, 2000):
            rows = work([1, 2, 3, 4], proposals, votes, [1]*4, [True]*4)
            result = settlement(name, 4800*BOLT, 25*BOLT, rows, bps=bps)
            values = [int(x["paid"]) for x in result["seats"]]
            scenarios[name][bps] = dict(paidWei=[str(x) for x in values],
                                        maxShareBps=10000*max(values)//sum(values),
                                        lastShortfallWei=str(60*BOLT-values[-1]),
                                        dustWei=result["rounding"])
    return scenarios


def selection_probability(stake, total, seats):
    # Info: (20261220 - Luphia) Independent weighted draws with replacement, before any work is paid.
    if not 0 <= stake <= total or total <= 0 or seats < 1:
        raise ValueError("invalid committee inputs")
    return 1 - Fraction(total - stake, total)**seats


@dataclass(frozen=True)
class Contribution:
    group: str
    commit_order: int
    authors: tuple[tuple[str, int], ...]
    reproducibility: int
    novelty: int
    gain: int | None
    licensed: bool
    verified: bool
    contaminated: bool = False
    fraud: bool = False

    def score(self):
        if not self.licensed or not self.verified or self.contaminated or self.fraud:
            return None
        if not self.group or self.commit_order < 0:
            raise ValueError("missing canonical group or commit order")
        if (sum(x[1] for x in self.authors) != 10000
                or len(dict(self.authors)) != len(self.authors)
                or any(not key or value <= 0 for key, value in self.authors)):
            raise ValueError("invalid agreed author shares")
        gain = 0 if self.gain is None else self.gain
        if any(x not in (0, 1, 2) for x in (self.reproducibility, self.novelty, gain)):
            raise ValueError("invalid rating")
        return 3*self.reproducibility + 3*self.novelty + 4*gain


@dataclass(frozen=True)
class Assessment:
    # Info: (20261220 - Luphia) Rates are in basis points. Observers and rights are pre-verified inputs.
    units: int
    adopted: bool
    leaked: bool
    old: int
    new: int
    target: int
    independent_reports: tuple[tuple[str, int], ...]


@dataclass
class Awards:
    trainer: int
    reviewers: int
    data: dict
    retained: int
    claimed: set = field(default_factory=set, init=False)

    def claim(self, group, author, *, objections_closed):
        key = (group, author)
        if not objections_closed or key in self.claimed or not self.data.get(key):
            raise ValueError("claim unavailable")
        self.claimed.add(key)
        return self.data[key]


def awards(pool, committed, reserved, preservation, proof, entries):
    available = pool - committed - reserved - preservation
    if min(available, committed, reserved, preservation) < 0:
        raise ValueError("unfunded budget")
    reports = dict(proof.independent_reports)
    rates = [proof.old, proof.new, *reports.values()]
    if any(type(x) is not int or not 0 <= x <= 10000 for x in rates):
        raise ValueError("invalid error rate")
    if (not proof.adopted or proof.leaked or proof.units < 50_000 or proof.target <= 0
            or proof.old <= proof.new or len(reports) < 3 or not all(reports)
            or len(reports) != len(proof.independent_reports)
            or max(reports.values()) - min(reports.values()) > 200
            or not min(reports.values()) <= proof.new <= max(reports.values())):
        return Awards(0, 0, {}, available)
    released = min(available, available*(proof.old-proof.new)*10000//(proof.old*proof.target))
    trainer, budget, reviewers = released//2, released*4//10, released//10
    groups = {}
    order = set()
    for item in sorted(entries, key=lambda x: x.commit_order):
        score = item.score()
        if score is None:
            continue
        if item.commit_order in order:
            raise ValueError("ambiguous commitment order")
        order.add(item.commit_order)
        groups.setdefault(item.group, (item.authors, score))
    gross, _, _ = split(budget, [x[1] for x in groups.values()])
    data = {}
    for (group, (authors, _)), amount in zip(groups.items(), gross):
        for author, bps in authors:
            share = amount*bps//10000
            if share:
                data[group, author] = share
    return Awards(trainer, reviewers, data, available-trainer-reviewers-sum(data.values()))


if __name__ == "__main__":
    print(json.dumps(dict(
        proposalComparison=comparison(),
        smallCandidate=dict(stake=64, total=64000, draws=512,
                            inclusionBps=int(selection_probability(64, 64000, 512)*10000)),
    ), indent=2))

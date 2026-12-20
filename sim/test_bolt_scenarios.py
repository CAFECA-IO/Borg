"""Info: (20261220 - Luphia) Adversarial fixtures for the staged BOLT payout proposals."""

from dataclasses import replace
import unittest

from .bolt_scenarios import (
    Assessment, BOLT, Candidate, Contribution, Handover, awards, comparison,
    early_distribution, selection_probability,
)


def validators(n, owners):
    return [Candidate(str(i), f"owner-{i % owners}", 64*BOLT) for i in range(n)]


class Participation(unittest.TestCase):
    def test_streaks_need_consecutive_eligible_snapshots(self):
        state = Handover()
        a = validators(21, 7)
        for day in range(13):
            self.assertEqual(state.observe(day, 26_880*BOLT, a), "bootstrap")
        self.assertEqual(state.days, 13)
        self.assertEqual(state.observe(13, 26_880*BOLT+1, a), "bootstrap")
        self.assertEqual(state.days, 0)
        for day in range(14, 28):
            state.observe(day, 26_880*BOLT, a)
        self.assertEqual(state.phase, "mixed")
        b = validators(64, 21)
        for day in range(28, 57):
            self.assertEqual(state.observe(day, 26_880*BOLT, b), "mixed")
        state.observe(58, 26_880*BOLT, b)
        self.assertEqual(state.days, 1)
        for day in range(59, 88):
            state.observe(day, 26_880*BOLT, b)
        self.assertEqual(state.phase, "pos")
        self.assertEqual(state.observe(88, 0, []), "pos")
        with self.assertRaises(ValueError):
            state.observe(88, 0, [])

    def test_owner_concentration_minimum_and_duplicates(self):
        a = validators(21, 7)
        state = Handover()
        for day, rows in enumerate([
            validators(21, 6),
            [replace(v, owner=None) for v in a],
            [replace(a[0], stake=1000*BOLT)] + a[1:],
            [replace(a[0], stake=64*BOLT-1)] + a[1:],
        ]):
            state.observe(day, 24_000*BOLT, rows)
            self.assertEqual(state.days, 0)
        with self.assertRaises(ValueError):
            state.observe(4, 24_000*BOLT, a + [a[0]])

    def test_early_half_is_reserved_before_cap(self):
        a = validators(2, 2)
        a[1] = replace(a[1], stake=3*a[1].stake)
        result = early_distribution(8000*BOLT, 2400*BOLT, a)
        self.assertEqual(result, dict(public={"0": 1000*BOLT, "1": 3000*BOLT},
                                      training=1600*BOLT, seats=2400*BOLT, unissued=0))
        self.assertEqual(early_distribution(240*BOLT, 2400*BOLT, [])["seats"], 240*BOLT)
        self.assertEqual(early_distribution(7, 9, a)["unissued"], 1)

    def test_work_split_preserves_inclusion_probability(self):
        result = comparison()
        self.assertEqual(result["uniform"][0], result["uniform"][2000])
        self.assertGreater(result["uneven-proposals"][2000]["maxShareBps"], 2500)
        self.assertGreater(int(result["half-offline"][2000]["lastShortfallWei"]), 0)
        self.assertEqual(result["offline"][2000]["paidWei"][-1], "0")
        self.assertEqual(selection_probability(1, 2, 2)*4, 3)


class Adoption(unittest.TestCase):
    def setUp(self):
        self.proof = Assessment(50_000, True, False, 2000, 1800, 2000,
                                (("a", 1800), ("b", 1700), ("c", 1900)))
        self.entries = [
            Contribution(str(i), i, (("writer", 10000),), 2, 2, 2, True, True)
            for i in range(100)
        ]

    def run_round(self, proof=None, entries=None):
        return awards(11000*BOLT, 600*BOLT, 300*BOLT, 100*BOLT, proof or self.proof,
                      self.entries if entries is None else entries)

    def test_improvement_and_single_claim(self):
        r = self.run_round()
        self.assertEqual((r.trainer, sum(r.data.values()), r.reviewers, r.retained),
                         (2500*BOLT, 2000*BOLT, 500*BOLT, 5000*BOLT))
        with self.assertRaises(ValueError):
            r.claim("1", "writer", objections_closed=False)
        self.assertEqual(r.claim("1", "writer", objections_closed=True), 20*BOLT)
        with self.assertRaises(ValueError):
            r.claim("1", "writer", objections_closed=True)

    def test_no_release_on_invalid_or_unresolved_input(self):
        for change in [
            dict(units=49999), dict(adopted=False), dict(leaked=True), dict(target=0),
            dict(old=0), dict(old=1800), dict(old=1700),
            dict(independent_reports=(("a", 1800), ("a", 1800), ("b", 1800))),
            dict(independent_reports=(("a", 1800), ("b", 1699), ("c", 1900))),
        ]:
            with self.subTest(change=change):
                r = self.run_round(replace(self.proof, **change))
                self.assertEqual((r.retained, r.data), (10000*BOLT, {}))

    def test_deduplicate_and_exclude_invalid_sources(self):
        first = replace(self.entries[0], authors=(("writer", 7500), ("other", 2500)))
        entries = [replace(first, commit_order=101, authors=(("copy", 10000),)), first,
                   replace(self.entries[1], licensed=False), replace(self.entries[2], fraud=True),
                   replace(self.entries[3], contaminated=True), replace(self.entries[4], verified=False)]
        self.assertEqual(self.run_round(entries=entries).data,
                         {("0", "writer"): 1500*BOLT, ("0", "other"): 500*BOLT})
        zero = replace(first, novelty=0, gain=None, reproducibility=0)
        self.assertEqual(self.run_round(entries=[zero]).retained, 7000*BOLT)

    def test_release_and_rounding_never_exceed_available_funds(self):
        proof = replace(self.proof, target=100)
        self.assertEqual(self.run_round(proof).retained, 0)
        with self.assertRaises(ValueError):
            awards(100, 60, 30, 11, proof, self.entries)
        for available in range(121):
            r = awards(available, 0, 0, 0, proof, self.entries[:3])
            self.assertGreaterEqual(r.retained, 0)
            self.assertEqual(r.trainer+r.reviewers+sum(r.data.values())+r.retained, available)


if __name__ == "__main__":
    unittest.main()

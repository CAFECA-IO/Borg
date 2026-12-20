# Info: (20261220 - Luphia) Offline counters, redaction and signing with a temporary observer.
from copy import deepcopy
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time
import unittest

import observation
from rehearse import Rehearsal

BASE = Path(__file__).resolve().parent
BINARY = Path(os.environ.get("BORG_TEST_BINARY", BASE.parents[2] / "chain/target/debug/borg-chain")).resolve()


def h(i):
    return f"0x{i:064x}"


def attempt(index, **overrides):
    return dict(dict(id=h(index), startMs=index * 1000, endMs=index * 1000 + 900, ok=True,
                     retry=False, input=1024, cached=0, output=128), **overrides)


class ObservationTests(unittest.TestCase):
    def setUp(self):
        self.network = dict(name="rehearsal", chainId=99432002, genesisHash=h(101))
        self.sample = dict(operator="0x" + "ab" * 20, resource=h(50), revision=h(51), tokenizer=h(52),
                           model="example-8b", attempts=[attempt(100), attempt(101)])
        self.trace = dict(chainId=99432002, genesis=h(101), height=12, blockHash=h(102),
                          profile=observation.PROFILE, start=100, end=160, rows=[self.sample])

    def reduce(self, trace=None, now=161):
        return observation.reduce_trace(trace or self.trace, self.network, h(102), now)

    def test_only_whole_fresh_work_within_the_same_window(self):
        self.sample["attempts"] = [
            attempt(99, endMs=100100), attempt(101), attempt(102, ok=False), attempt(103, retry=True),
            attempt(104, cached=1), attempt(105, output=127), attempt(106, input=256),
            attempt(107), attempt(159, endMs=160001),
        ]
        self.trace["rows"].append(dict(self.sample, resource=h(53), operator="0x" + "cd" * 20,
                                       attempts=[attempt(110, ok=False)]))
        report, stats = self.reduce()
        self.assertEqual(stats, dict(outsideWindow=2, failed=2, retries=1, wrongWorkload=3, completed=2))
        self.assertEqual([row["completed"] for row in report["rows"]], [2, 0])
        self.assertNotIn("attempts", json.dumps(report))
        self.assertNotIn(h(110), json.dumps(report))
        self.assertEqual(set(report["rows"][0]), observation.RESOURCE - {"attempts"} | {"completed"})

    def test_conflicts_and_private_fields_fail_closed(self):
        for change in (dict(start=99), dict(end=159), dict(height=0), dict(genesis=h(99)),
                       dict(blockHash=h(202)), dict(chainId=1), dict(profile="uncontrolled"),
                       dict(rows=[]), dict(rows=[dict(self.sample, ip="internal")])):
            with self.assertRaises(ValueError):
                self.reduce(dict(self.trace, **change))
        for bad in (dict(startMs=100001), dict(startMs=200000), dict(id=h(100)), dict(ok=1),
                    dict(prompt="private"), dict(output=True), dict(cached=-1)):
            with self.assertRaises(ValueError):
                self.reduce(dict(self.trace, rows=[dict(self.sample, attempts=[attempt(100), attempt(101, **bad)])]))
        for change in (dict(operator="0x" + "cc"*20), dict(resource=h(54))):
            with self.assertRaises(ValueError):
                self.reduce(dict(self.trace, rows=[self.sample, dict(self.sample, **change, attempts=[attempt(115)])]))
        for now in (159, 460):
            with self.assertRaises(ValueError):
                self.reduce(now=now)
        with self.assertRaises(ValueError):
            observation.unique([("ok", False), ("ok", True)])

    def test_cli_output_round_trips_through_the_encrypted_observer(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Rehearsal(BINARY, Path(tmp))
            key = run.run(0, "account-new", "--out", "observer.json")
            network = dict(self.network, observer=re.search(r"address\s+(0x[0-9a-fA-F]{40})", key)[1])
            run.write("network.json", network)
            trace = deepcopy(self.trace)
            delta = int(time.time()) - 161
            for field in ("start", "end"):
                trace[field] += delta
            for a in trace["rows"][0]["attempts"]:
                a["startMs"] += delta * 1000
                a["endMs"] += delta * 1000
            run.write("private.json", trace)
            result = subprocess.run([sys.executable, BASE / "observation.py", "--trace", "private.json",
                                     "--network", "network.json", "--finalized-hash", h(102)],
                                    cwd=tmp, check=True, capture_output=True, timeout=10)
            self.assertEqual(json.loads(result.stderr), {"completed": 2})
            run.write("report.json", json.loads(result.stdout))
            signed = json.loads(run.run(0, "sign-benchmark", "--report", "report.json",
                                        "--observer-key", "observer.json"))
            self.assertEqual(signed["report"]["rows"][0]["completed"], 2)
            run.write("signed.json", signed)
            checked = json.loads(run.run(0, "verify-benchmark", "--report", "signed.json",
                                         "--network", "network.json", "--finalized-hash", h(102)))
            self.assertEqual(checked["signedRows"], 1)
            self.assertEqual(checked["observer"].lower(), network["observer"].lower())

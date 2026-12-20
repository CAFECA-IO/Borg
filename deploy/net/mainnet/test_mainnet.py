# Info: (20261220 - Luphia) Run against a local Borg build. Tests never load an operator identity.
import contextlib
from hashlib import sha256
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

import gateway
import release
import resources
import runtime
import watch

BASE = Path(__file__).resolve().parent
GENESIS = BASE.parents[2] / "chain" / "genesis"
BINARY = Path(os.environ.get("BORG_TEST_BINARY", str(GENESIS.parent / "target/debug/borg-chain"))).resolve()
PIN = json.loads((GENESIS / "borg-rehearsal.pin.json").read_bytes())


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.tmp = Path(directory.name)

    def test_validation_never_needs_the_production_volume(self):
        for role in release.ROLES:
            env = dict(CALOUD_ENV="verify", BORG_ROLE=role)
            edge, child, probe = runtime.service(env, self.tmp / "missing", BINARY, ("127.0.0.1", 0), GENESIS)
            with edge:
                self.assertIsNone(child)
                self.assertIsNone(probe)
                self.assertFalse(edge.gateway or edge.submit)
                self.assertTrue(edge.state()["live"])
                self.assertFalse(edge.state()["ready"])
        self.assertFalse(list(self.tmp.iterdir()))
        for stage in ("preview", "staging", "", "pr"):
            with self.assertRaises(ValueError):
                runtime.service(dict(CALOUD_ENV=stage))

    def test_gateway_commands_never_request_signing_keys(self):
        keys = self.tmp / "keys"
        keys.mkdir()
        for file in ("peer.json", "password.seal"):
            (keys / file).touch()
        for role in release.ROLES:
            cmd = runtime.command(self.tmp, role)
            self.assertNotIn("--plain", cmd)
            self.assertNotIn("--bootnode", cmd)
            self.assertIn("127.0.0.1:8555", cmd)
            if role.startswith("gw-"):
                self.assertIn("--explorer", cmd)
                self.assertFalse(set(cmd) & {"--key", "--account-key", "--beacon-share-file"})
            else:
                self.assertEqual(cmd.count("--key"), 1)
                self.assertNotIn("--explorer", cmd)
        (keys / "bls.json").touch()
        with self.assertRaises(ValueError):
            runtime.command(self.tmp, "gw-b")

    def test_public_release_locked_to_binary_network_image_and_specific_volume(self):
        public = self.tmp / "public"
        public.mkdir()
        manifest = public / "manifest.json"
        shutil.copyfile(GENESIS / "borg-rehearsal.manifest.json", manifest)
        (public / "pin.json").write_text(json.dumps(PIN))
        network = dict(chainId=PIN["chainId"], name="rehearsal", genesisHash=PIN["genesisHash"])
        (public / "network.json").write_text(json.dumps(network))
        subprocess.run([BINARY, "mainnet", "build", "--chain-id", str(PIN["chainId"]),
                        "--manifest", manifest, "--out", public / "genesis.json"],
                       check=True, stdout=subprocess.DEVNULL)
        digest = sha256(b"local test fixture").hexdigest()
        lock = dict(version=1, network="rehearsal", releaseTag="borg-rehearsal-test",
                    sourceCommit=digest[:40], image=release.IMAGE + digest, txEnabled=False,
                    binarySha256=release.sha(BINARY), manifestSha256=release.sha(manifest),
                    networkSha256=release.sha(public / "network.json"), pin=PIN,
                    reviewers=["fixture-a", "fixture-b"], approvalRecordSha256=digest)
        (public / "release.json").write_text(json.dumps(lock))
        env = dict(CALOUD_ENV="production", BORG_ROLE="gw-a", BORG_LOCK_SHA256=release.sha(public / "release.json"),
                   BORG_IMAGE_SHA256=digest, CALOUD_COMMIT=digest[-40:])
        approval = dict(commit=env["CALOUD_COMMIT"], lockSha256=env["BORG_LOCK_SHA256"], role="gw-a")
        (self.tmp / "approved.json").write_text(json.dumps(approval))
        self.assertEqual(runtime.check_inputs(env, self.tmp, BINARY)[0], lock)
        for name, wrong in [("BORG_ROLE", "v1"), ("CALOUD_COMMIT", digest[:40]),
                            ("BORG_LOCK_SHA256", ""), ("BORG_IMAGE_SHA256", "latest")]:
            with self.assertRaises(ValueError):
                runtime.check_inputs({**env, name: wrong}, self.tmp, BINARY)
        for edit in (dict(releaseTag="main"), dict(reviewers=["x", " X"]), dict(txEnabled=1),
                     dict(pin=dict(PIN, chainId=28222)), dict(image="latest"),
                     dict(sourceCommit="main"), dict(network="mainnet", releaseTag="borg-mainnet-1")):
            with self.assertRaises(ValueError):
                release.verify(BINARY, public, {**lock, **edit})
        for edit in (dict(name="mainnet"), dict(chainId=PIN["chainId"] + 1), dict(genesisHash="0x" + digest),
                     dict(observer="0x" + "0" * 40), dict(observer="0x01"), dict(unexpected="private")):
            (public / "network.json").write_text(json.dumps({**network, **edit}))
            with self.assertRaises(ValueError):
                release.verify(BINARY, public, {**lock, "networkSha256": release.sha(public / "network.json")})
        network["observer"] = "0x" + digest[:40]
        (public / "network.json").write_text(json.dumps(network))
        release.verify(BINARY, public, {**lock, "networkSha256": release.sha(public / "network.json")})
        (public / "network.json").write_text("{}")
        with self.assertRaises(ValueError):
            runtime.check_inputs(env, self.tmp, BINARY)

    def test_six_templates_are_isolated_and_rendered_including_verify(self):
        digest = sha256(b"local test fixture").hexdigest()
        release.render(self.tmp, digest, digest)
        for role in release.ROLES:
            for filename, text in release.templates(role).items():
                self.assertEqual((BASE / role / ".caloud" / filename).read_text(), text)
            d = self.tmp / role / ".caloud"
            text = (d / "compose.yml").read_text()
            for banned in ("external:", "name:", "devices:", "ports:", "privileged", "--key", "PASSWORD", "latest"):
                self.assertNotIn(banned, text)
            self.assertIn("chain-" + role + ":/data", text)
            self.assertIn(release.IMAGE + digest, text)
            self.assertEqual((d / "verify.yml").read_text().splitlines()[-1], 'smoke: ["/live", "/preflight"]')
            if shutil.which("docker"):
                for stage in ("verify", "production"):
                    env = dict(os.environ, CALOUD_ENV=stage, CALOUD_COMMIT=digest[:40])
                    out = subprocess.run(["docker", "compose", "-p", stage + "-" + role, "-f", d / "compose.yml",
                                          "config", "--format", "json"], env=env, check=True, stdout=subprocess.PIPE)
                    compose = json.loads(out.stdout)
                    vol = compose["volumes"]["chain-" + role]
                    self.assertEqual(vol["name"], f"{stage}-{role}_chain-{role}")
                    self.assertEqual(compose["services"]["node"]["environment"]["CALOUD_ENV"], stage)


class ResourceTests(unittest.TestCase):
    def test_blank_resource_record_cannot_clear_net2(self):
        result = resources.assess(resources.template())
        self.assertFalse(result["complete"])
        self.assertIsNone(result["monthlyMinor"])
        self.assertIn("missing evidence for machineUnlock", result["errors"])

    def test_fault_domains_cost_and_capacity(self):
        record = resources.template()
        for i, role in enumerate(release.ROLES):
            row = record["nodes"][role]
            row.update(project=role, runner=role, host=role, failureDomain=role, volume=role,
                       recoveryContact="operator", initialMiB=10, dailyMiB=1, capacityMiB=143)
            if i < 4:
                row.update(subnet=role, publicIPv4=f"11.0.0.{i+1}", forwardedUdp=4720)
            else:
                row.update(httpsOrigin="https://"+role+".example.org")
        record.update(observer=dict(outsideCaloud=True, failureDomain="outside", contact="on-call"),
                      evidenceSha256={k: sha256(k.encode()).hexdigest() for k in resources.CHECKS},
                      cost=dict(currency="TWD", monthlyLimitMinor=700, overlapMinor=100,
                                monthlyMinor=dict.fromkeys(resources.COSTS, 100)))
        report = resources.assess(record)
        self.assertEqual(report, dict(complete=True, monthlyMinor=600, peakMonthMinor=700,
                                      errors=[], warnings=[]))
        record["cost"]["monthlyLimitMinor"] = 699
        record["nodes"]["v1"].update(publicIPv4="11.0.0.2", failureDomain="v2", capacityMiB=142)
        record["nodes"]["gw-b"]["host"] = "gw-a"
        record["observer"]["failureDomain"] = "v3"
        report = resources.assess(record)
        self.assertFalse(report["complete"])
        self.assertEqual(len(report["warnings"]), 1)
        for group in ("host", "failureDomain", "publicIPv4"):
            self.assertIn("missing or shared " + group, report["errors"])
        self.assertIn("independent observer", report["errors"])
        self.assertIn("over budget including rehearsal", report["errors"])


class EdgeTests(unittest.TestCase):
    def test_cannot_smuggle_writes_in_batches(self):
        read = dict(jsonrpc="2.0", id=1, method="eth_getLogs", params=[{}])
        tx = dict(read, method="eth_sendRawTransaction", params=["0x0201"])
        allowed = lambda path, v: gateway.authorize(path, json.dumps(v).encode())
        self.assertTrue(allowed("/submit", tx))
        self.assertFalse(allowed("/submit", [tx]))
        self.assertFalse(allowed("/submit", dict(tx, params=["0xABC"])))
        self.assertTrue(allowed("/rpc", [read] * 16))
        for case in ([read] * 17, [], [read, tx], tx, dict(read, method="eth_sign"),
                     dict(read, method="eth_newMethod"), [read, dict(read, method="borgchain_hostBlocks")]):
            self.assertFalse(allowed("/rpc", case))
        for invalid in (b'{"id":0,"id":1}', b'{"method":"eth_getLogs","method":"eth_sign"}', b"NaN"):
            with self.assertRaises(ValueError):
                gateway.authorize("/rpc", invalid)
        self.assertFalse(gateway.authorize("/rpc", b" " * (gateway.BODY_LIMIT + 1)))
        limit = gateway.Budget(2, 10)
        self.assertEqual([limit.take() for _ in range(3)], [True, True, False])

    def test_status_times_out_and_incidents_latch(self):
        redirect = contextlib.redirect_stdout(io.StringIO())
        redirect.__enter__()
        self.addCleanup(redirect.__exit__, None, None, None)
        p = runtime.Probe("v1", PIN, 100)

        def sample(height, t, balances=(0, 0, 0), h="good"):
            return p.sample(dict(head=height, finalized=height, chain_id=PIN["chainId"], phase="pos",
                                 head_age_secs=1, peers=3), PIN["chainId"],
                            dict(hash=PIN["genesisHash"], stateRoot=PIN["stateRoot"]),
                            dict(number=hex(height), hash=h, stateRoot="root"), balances, t, t)["status"]

        self.assertEqual(sample(0, 90), "waiting_genesis")
        self.assertEqual(sample(0, 100), "waiting_progress")
        self.assertEqual(sample(1, 105), "ready")
        self.assertEqual(sample(1, 165), "stalled")
        self.assertEqual(sample(1, 285), "stalled_critical")
        self.assertEqual(sample(2, 286), "ready")
        self.assertEqual(sample(2, 287, h="wrong"), "finality_conflict")
        self.assertEqual(sample(3, 288), "finality_conflict")
        self.assertEqual(sample(4, 289, (100, 100, 0)), "supply_mismatch")
        self.assertFalse(p.status()["ready"])

    def test_external_observer_compares_the_same_finalized_height(self):
        class Node:
            def __init__(self, name, height):
                self.name = name
                self.height = height
                self.root = "root"

            def get(self, path):
                if path == "/health":
                    return dict(chain_id=PIN["chainId"], phase="pos", finalized=self.height, peers=3, head_age_secs=1)
                return dict(role=self.name, status="ready", ready=True, time=100, height=self.height,
                            chainId=PIN["chainId"], genesis=PIN["genesisHash"])

            def rpc(self, method, *args):
                if method == "eth_getStorageAt":
                    return "0x0"
                return dict(hash=PIN["genesisHash"] if args[0] == "0x0" else "hash",
                            stateRoot=self.root, number=args[0])

        observer = Node("local", 50)
        gates = {"gw-a": Node("gw-a", 49), "gw-b": Node("gw-b", 51)}
        report = watch.compare(PIN, observer, observer, gates, 100)
        self.assertEqual(report["height"], 49)
        self.assertEqual(report["warnings"] + report["critical"], [])
        gates["gw-a"].root = "conflict"
        self.assertTrue(watch.compare(PIN, observer, observer, gates, 100)["critical"])
        self.assertTrue(watch.compare(PIN, observer, observer, gates, 180)["warnings"])

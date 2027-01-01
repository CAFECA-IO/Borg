# Info: (20261231 - Luphia) CM-04, CM-07 Isolated gateway, handoff and independent observer regression tests.
import contextlib
from hashlib import sha256
from http.client import HTTPConnection
import io
import json
from pathlib import Path
import tempfile
import threading
import unittest
from unittest.mock import patch
from uuid import uuid4

import gateway
import release
import runtime
import watch
from test_mainnet import PIN


def digest(value):
    return sha256(value.encode()).hexdigest()


ORIGINS = {"gw-a": "https://a.example.org", "gw-b": "https://b.example.org"}
CHAIN = dict(PIN, chainId=99432003)
BOUNDARY = 14400
BLOCK = "0x" + digest("block")
ROOT = "0x" + digest("root")
PROPOSAL = "0x" + digest("proposal")
PEERS = [f"/ip4/11.0.0.{i}/udp/4720/quic-v1/p2p/peer{i}" for i in range(1, 5)]
CLOSED = dict(version=1, network="rehearsal", releaseTag="borg-rehearsal-closed",
              sourceCommit=digest("source")[:40], image=release.IMAGE + digest("image"),
              binarySha256=digest("binary"), manifestSha256=digest("manifest"), networkSha256=digest("network"),
              txEnabled=False, pin=CHAIN, reviewers=["one", "two"], approvalRecordSha256=digest("review"),
              rehearsalOrigins=ORIGINS, rotationSha256=digest("certificate"))


def checkpoint(lock_hash):
    return dict(closedLockSha256=lock_hash, height=BOUNDARY + 2, blockHash=BLOCK, stateRoot=ROOT)


def reopen(closed, proof):
    return dict(closed, releaseTag="borg-rehearsal-resume", txEnabled=True, resumeAfterRotation=proof,
                approvalRecordSha256=digest("resume review"))


class RecoveryTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.public = self.root / "public"
        self.public.mkdir()
        self.node = self.root / "node"
        self.node.mkdir()
        self.binary = self.root / "binary"
        self.binary.write_bytes(b"binary")
        self.rotation = self.public / "rotation.json"
        self.rotation.write_text(json.dumps(dict(proposal=dict(height=BOUNDARY))))
        self.origin = self.public / "rotation-closed.json"
        self.lockfile = self.public / "release.json"
        manifest = self.public / "manifest.json"
        manifest.write_text(json.dumps(dict(bootnodes=PEERS, timestamp=100)))
        network = self.public / "network.json"
        network.write_text(json.dumps(dict(name="rehearsal", chainId=CHAIN["chainId"], genesisHash=CHAIN["genesisHash"])))
        genesis = self.public / "genesis.json"
        genesis.write_bytes(b"genesis")
        pin = dict(CHAIN, sha256="0x" + release.sha(genesis))
        (self.public / "pin.json").write_text(json.dumps(pin))
        self.closed = dict(CLOSED, rotationSha256=release.sha(self.rotation), pin=pin,
                           networkSha256=release.sha(network), manifestSha256=release.sha(manifest))
        self.origin.write_text(json.dumps(self.closed))
        self.proof = checkpoint(release.sha(self.origin))
        self.open = reopen(self.closed, self.proof)
        self.lockfile.write_text(json.dumps(self.open))
        self.env = dict(BORG_ROLE="gw-a", CALOUD_ENV="production", BORG_IMAGE_SHA256=digest("image"),
                        BORG_LOCK_SHA256=release.sha(self.lockfile), CALOUD_COMMIT=digest("config")[:40])
        self.approval = dict(role="gw-a", lockSha256=self.env["BORG_LOCK_SHA256"], commit=self.env["CALOUD_COMMIT"])
        (self.root / "approved.json").write_text(json.dumps(self.approval))
        # Info: (20261231 - Luphia) The real Rust certificate CLI, including signatures, is tested in mainnet.rs.
        self.inspection = dict(height=BOUNDARY, digest=PROPOSAL, bootnodes=list(PEERS))
        mocks = contextlib.ExitStack()
        self.addCleanup(mocks.close)
        builder = mocks.enter_context(patch("release.subprocess.run"))
        builder.return_value.stdout = json.dumps(pin).encode()
        mocks.enter_context(patch("release.inspect_rotation", return_value=self.inspection))

    def test_matching_closed_lock_and_new_approval_are_both_required(self):
        for lock in (self.open, self.closed):
            self.assertEqual(release.check_rotation_files(self.public, release.validate(lock)), BOUNDARY)
        for edit in (dict(image=release.IMAGE + digest("other")), dict(sourceCommit=digest("new")[:40]),
                     dict(approvalRecordSha256=self.closed["approvalRecordSha256"]),
                     dict(releaseTag=self.closed["releaseTag"]), dict(reviewers=["one", " ONE "]),
                     dict(manifestSha256=digest("other")), dict(networkSha256=digest("new")),
                     dict(pin=dict(CHAIN, chainId=99432004)), dict(binarySha256=digest("new")),
                     dict(rehearsalOrigins={**ORIGINS, "gw-a": "https://c.example.org"}),
                     dict(certificates="0x" + "ab" * 20, certificatesCodeSha256=digest("contract")),
                     dict(rotationSha256=digest("other")), dict(txEnabled=False)):
            with self.subTest(edit=edit), self.assertRaises(ValueError):
                release.check_rotation_files(self.public, release.validate(dict(self.open, **edit)))
        for proof in (None, {}, dict(self.proof, height=BOUNDARY), dict(self.proof, height=True),
                      dict(self.proof, closedLockSha256=digest("wrong")), dict(self.proof, height=2 ** 64),
                      dict(self.proof, blockHash="0x" + "0" * 64), dict(self.proof, stateRoot=1),
                      dict(self.proof, extra="unreviewed")):
            with self.subTest(proof=proof), self.assertRaises(ValueError):
                release.check_rotation_files(self.public, release.validate(reopen(self.closed, proof)))
        missing = dict(self.open)
        del missing["rotationSha256"]
        with self.assertRaises(ValueError):
            release.validate(missing)
        with self.assertRaises(ValueError):
            release.validate(dict(self.closed, txEnabled=True))
        self.origin.rename(self.root / "old")
        with self.assertRaises(ValueError):
            release.check_rotation_files(self.public, self.open)
        self.origin.symlink_to(self.root / "old")
        with self.assertRaises(ValueError):
            release.check_rotation_files(self.public, self.open)

    def test_resume_requires_the_locally_installed_rotation_and_new_deployment(self):
        marker = self.node / "rotation.pin"
        release.verify(self.binary, self.public, self.closed, node=self.node)
        for value in (None, b"short", bytes.fromhex(digest("other"))):
            if value:
                marker.write_bytes(value)
            with self.assertRaisesRegex(ValueError, "installed rotation"):
                runtime.check_inputs(self.env, self.root, self.binary)
        marker.write_bytes(bytes.fromhex(PROPOSAL[2:]))
        self.assertEqual(runtime.check_inputs(self.env, self.root, self.binary)[0], self.open)
        for key, old in (("BORG_LOCK_SHA256", release.sha(self.origin)), ("CALOUD_COMMIT", digest("old")[:40])):
            with self.assertRaises(ValueError):
                runtime.check_inputs({**self.env, key: old}, self.root, self.binary)
        policy = self.node / "no-transactions.pin"
        policy.touch()
        with self.assertRaisesRegex(ValueError, "transaction-free"):
            runtime.check_inputs(self.env, self.root, self.binary)
        policy.unlink()
        marker.rename(self.root / "marker")
        marker.symlink_to(self.root / "marker")
        with self.assertRaisesRegex(ValueError, "linked rotation"):
            runtime.check_inputs(self.env, self.root, self.binary)
        marker.unlink()
        self.rotation.unlink()
        with self.assertRaisesRegex(ValueError, "rotation file"):
            runtime.check_inputs(self.env, self.root, self.binary)

    def test_mainnet_recovery_retains_the_closed_profile_without_rehearsal_origins(self):
        closed = dict(self.closed, network="mainnet", releaseTag="borg-mainnet-closed")
        del closed["rehearsalOrigins"]
        self.origin.write_text(json.dumps(closed))
        proof = checkpoint(release.sha(self.origin))
        opened = dict(reopen(closed, proof), releaseTag="borg-mainnet-reopened")
        self.assertEqual(release.check_rotation_files(self.public, release.validate(opened)), BOUNDARY)
        for lock in (dict(opened, rehearsalOrigins=ORIGINS), dict(closed, txEnabled=True),
                     dict(opened, network="rehearsal", releaseTag="borg-rehearsal-open")):
            with self.assertRaises(ValueError):
                release.check_rotation_files(self.public, release.validate(lock))

    def test_cannot_revert_to_an_ordinary_release_after_rotation(self):
        self.rotation.unlink()
        (self.node / "rotation.pin").write_bytes(bytes.fromhex(PROPOSAL[2:]))
        ordinary = dict(self.closed, txEnabled=True)
        del ordinary["rotationSha256"]
        with self.assertRaisesRegex(ValueError, "installed rotation"):
            release.verify(self.binary, self.public, ordinary, node=self.node)

    def test_locked_rehearsal_origins_and_public_quic_are_mandatory_for_full_profile(self):
        for chain_id in release.FIXTURE_CHAINS:
            for lock in (self.closed, self.open):
                with self.assertRaises(ValueError):
                    release.validate(dict(lock, pin=dict(CHAIN, chainId=chain_id)))
        for origins in (None, {}, {"gw-a": ORIGINS["gw-a"]}, {**ORIGINS, "v1": "https://v.example.org"}):
            with self.assertRaises(ValueError):
                release.validate(dict(self.closed, rehearsalOrigins=origins))
        for origin in (ORIGINS["gw-a"], "http://b.example.org", "https://b.example.org/path", "https://b:443",
                       "https://b.example.org:443", "https://b.EXAMPLE.org", "https://b.example.org.",
                       "https://user@b.example.org", "https://127.0.0.1", "https://b..example", "https://-b.example"):
            with self.assertRaises(ValueError):
                release.validate(dict(self.closed, rehearsalOrigins={**ORIGINS, "gw-b": origin}))
        with self.assertRaises(ValueError):
            release.validate(dict(self.closed, network="mainnet", releaseTag="borg-mainnet-test"))
        for invalid in (PEERS[1], PEERS[0].replace("11.0", "127.0"), PEERS[0].replace("4720", "4721")):
            self.inspection["bootnodes"][0] = invalid
            with self.assertRaises(ValueError):
                release.verify(self.binary, self.public, self.closed)
        self.inspection.update(height=BOUNDARY + 1, bootnodes=PEERS)
        with self.assertRaisesRegex(ValueError, "rotation height"):
            release.verify(self.binary, self.public, self.closed)

    def test_cli_prep_is_private_and_only_a_locked_profile_can_publish(self):
        runners = {r: str(uuid4()) for r in release.ROLES}
        runners.update({"gw-a": runners["v1"], "gw-b": runners["v2"]})
        path = self.root / "runners.json"
        path.write_text(json.dumps(runners))
        base = ["release", "--runners", str(path)]
        prep = ["--prepare", "rehearsal", "--image-sha256", self.env["BORG_IMAGE_SHA256"]]
        active = ["--public-dir", str(self.public), "--binary", str(self.binary), "--lock-sha256"]
        flag = ["--full-rehearsal"]
        for stage, args, public, short in (("prep", prep + flag, False, False), ("default", prep, False, True),
                                           ("closed", active, True, False), ("open", active, True, False),
                                           ("private", active, False, True)):
            if args is active:
                lock = dict(self.open if stage == "open" else self.closed)
                if not public:
                    del lock["rehearsalOrigins"]
                self.lockfile.write_text(json.dumps(lock))
                args = active + [release.sha(self.lockfile)]
            out = self.root / ("render-" + stage)
            with patch("sys.argv", base + args + ["--out", str(out)]):
                release.main()
            for role in release.ROLES:
                text = (out / role / ".caloud/compose.yml").read_text()
                mode = "ready" if public and role in release.GATEWAYS else "private"
                self.assertIn("x-caloud-http: " + mode, text)
                self.assertIn("x-caloud-runner: " + runners[role], text)
                reduced = short and role in ("v1", "v2")
                self.assertIn("cpus: " + ("0.5" if reduced or role in release.GATEWAYS else "0.75"), text)
                self.assertIn("mem_limit: 1g", text)
                self.assertNotIn("ports:", text)
        for args in (active + [release.sha(self.lockfile)], ["--prepare", "mainnet"] + prep[2:]):
            with patch("sys.argv", base + args + flag + ["--out", str(self.root / "bad")]), \
                    contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                release.main()
            self.assertFalse((self.root / "bad").exists())

    def test_runtime_retains_rotation_flags_and_never_assigns_a_public_validator(self):
        keys = self.root / "keys"
        keys.mkdir()
        for file in ("peer.json", "password.seal"):
            (keys / file).touch()
        (self.node / "rotation.pin").write_bytes(bytes.fromhex(PROPOSAL[2:]))
        for lock in (self.closed, self.open):
            self.lockfile.write_text(json.dumps(lock))
            for role in release.ROLES:
                env = dict(self.env, BORG_ROLE=role, BORG_LOCK_SHA256=release.sha(self.lockfile))
                approval = dict(self.approval, role=role, lockSha256=env["BORG_LOCK_SHA256"])
                (self.root / "approved.json").write_text(json.dumps(approval))
                with patch("runtime.subprocess.Popen") as spawn:
                    edge, _, probe = runtime.service(env, self.root, self.binary, ("127.0.0.1", 0))
                    with edge:
                        command = spawn.call_args.args[0]
                        self.assertEqual(command[command.index("--rotation") + 1], self.rotation)
                        self.assertEqual(command[command.index("--rotation-sha256") + 1], "0x" + lock["rotationSha256"])
                        self.assertNotIn("--no-transactions", command)
                        self.assertEqual(edge.private, role not in release.GATEWAYS)
                        self.assertEqual(edge.rehearsal_host, ORIGINS[role][8:] if role in ORIGINS else None)
                        self.assertEqual(edge.submit, role in ORIGINS and lock["txEnabled"])
                        self.assertEqual(probe.resume, lock.get("resumeAfterRotation"))

    def test_observer_refuses_swapped_origins_before_network_access(self):
        args = ["watch", "--pin", str(self.public / "pin.json"), "--release", str(self.lockfile),
                "--lock-sha256", self.env["BORG_LOCK_SHA256"], "--gw-a", ORIGINS["gw-b"], "--gw-b", ORIGINS["gw-a"]]
        with patch("sys.argv", args), patch("watch.compare") as compare, contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(watch.main(), 2)
            compare.assert_not_called()


class Node:
    def __init__(self, role, height, lock):
        self.height = height
        self.ready = dict(role=role, ready=True, status="ready", time=100, height=height, chainId=CHAIN["chainId"],
                          blockHash=BLOCK, stateRoot=ROOT,
                          genesis=CHAIN["genesisHash"], releaseSha256=digest("lock"), submitEnabled=lock["txEnabled"],
                          rotationSha256=lock["rotationSha256"])
        self.blocks = {"0x0": dict(hash=CHAIN["genesisHash"], stateRoot=CHAIN["stateRoot"])}
        self.seen = []

    def get(self, path):
        if path == "/health":
            return dict(chain_id=CHAIN["chainId"], phase="pos", finalized=self.height, head=self.height,
                        head_age_secs=1, peers=3, direct_peers=3)
        if path == "/api/status":
            return dict(chainId=CHAIN["chainId"], genesis=CHAIN["genesisHash"])
        return self.ready

    def rpc(self, method, *args):
        if method == "eth_getStorageAt":
            return "0x0"
        if method == "eth_chainId":
            return hex(CHAIN["chainId"])
        if method != "eth_getBlockByNumber":
            raise ValueError(method)
        self.seen.append(args[0])
        return self.blocks.get(args[0], dict(hash=BLOCK, stateRoot=ROOT, number=args[0]))


class ObservationTests(unittest.TestCase):
    def setUp(self):
        self.proof = checkpoint(digest("lock"))
        self.height = self.proof["height"]
        self.observer = Node("observer", self.height + 1, CLOSED)
        self.gateways = {g: Node(g, self.height + i, CLOSED) for i, g in enumerate(release.GATEWAYS)}

    def report(self, lock=CLOSED, boundary=BOUNDARY):
        return watch.compare(CHAIN, self.observer, self.observer, self.gateways, 100, lock,
                             lock_sha256=digest("lock"), boundary=boundary)

    def test_only_three_current_and_matching_closed_endpoints_yield_public_evidence(self):
        report = self.report()
        self.assertEqual(report["resumeCandidate"], self.proof)
        self.assertEqual(report["releaseSha256"], self.proof["closedLockSha256"])
        self.assertEqual(report["rotationSha256"], CLOSED["rotationSha256"])
        self.assertFalse(report["gateways"]["gw-a"]["submitEnabled"])
        self.assertEqual(report["observerHealth"], dict(height=self.observer.height, peers=3, headAgeSeconds=1))
        for edit in (dict(peers=0), dict(peers=True), dict(head_age_secs=60), dict(head_age_secs=-1)):
            with patch.object(self.observer, "get", return_value=dict(self.observer.get("/health"), **edit)):
                stale = self.report()
                self.assertTrue(stale["warnings"])
                self.assertNotIn("resumeCandidate", stale)
        self.assertNotIn("resumeCandidate", self.report(boundary=self.height))
        self.assertNotIn("resumeCandidate", self.report(boundary=None))
        for edit in (dict(time=79), dict(height=BOUNDARY), dict(role="gw-a"), dict(ready=False), dict(ready="true"),
                     dict(status="waiting_checkpoint"), dict(height=self.height + 4), dict(submitEnabled=True),
                     dict(blockHash=ROOT), dict(stateRoot=BLOCK),
                     dict(submitEnabled=None), dict(rotationSha256=digest("other")), dict(releaseSha256=digest("old"))):
            with patch.dict(self.gateways["gw-b"].ready, edit):
                self.assertNotIn("resumeCandidate", self.report())
        for node in (self.observer, *self.gateways.values()):
            with patch.object(node, "rpc", side_effect=OSError):
                self.assertNotIn("resumeCandidate", self.report())
            with patch.dict(node.blocks, {hex(self.height): dict(hash=BLOCK, stateRoot=BLOCK, number=hex(self.height))}):
                report = self.report()
                self.assertNotIn("resumeCandidate", report)
                self.assertIn("finalized state divergence", report["critical"])
        del self.gateways["gw-b"]
        self.assertNotIn("resumeCandidate", self.report())

    def test_resumed_observer_rechecks_the_pinned_past_block_and_emergency_stop(self):
        lock = reopen(CLOSED, self.proof)
        for node in self.gateways.values():
            node.ready.update(height=self.height + 2, submitEnabled=True)
        self.assertNotIn("resumeCandidate", self.report(lock))
        self.assertFalse(self.report(lock)["warnings"])
        self.assertFalse(self.report(lock)["critical"])
        self.gateways["gw-a"].ready["submitEnabled"] = False
        self.assertIn("gw-a submission policy mismatch", self.report(lock)["warnings"])
        self.observer.blocks[hex(self.height)] = dict(number=hex(self.height), hash=ROOT, stateRoot=ROOT)
        self.assertIn("observer resume checkpoint mismatch", self.report(lock)["critical"])

    def test_probe_waits_for_local_confirmation_and_latches_finality_conflicts(self):
        node = self.gateways["gw-a"]
        for bad in (None, dict(number="0x1"), dict(hash=ROOT), dict(stateRoot=BLOCK)):
            probe = runtime.Probe("gw-a", CHAIN, 0, resume=self.proof, rotation=CLOSED["rotationSha256"],
                                  lock_sha256=digest("lock"))
            anchor = hex(self.height)
            block = dict(number=anchor, hash=BLOCK, stateRoot=ROOT)
            node.blocks[anchor] = dict(block, **(bad or {}))
            with patch("runtime.request") as request, patch("runtime.rpc", side_effect=node.rpc), \
                    contextlib.redirect_stdout(io.StringIO()):
                expected = "finality_conflict" if bad else "ready"
                for offset, status in ((-2, "waiting_progress"), (-1, "waiting_checkpoint"), (0, expected), (1, expected)):
                    node.height = self.height + offset
                    request.return_value = 200, "", json.dumps(node.get("/health")).encode()
                    probe.refresh()
                    current = probe.status()
                    self.assertEqual(current["status"], status)
                    self.assertEqual(current["ready"], status == "ready")
                    self.assertEqual(current["rotationSha256"], CLOSED["rotationSha256"])
                    self.assertEqual(current["releaseSha256"], digest("lock"))
                    if offset == 0:
                        node.blocks[anchor] = block

    def test_restarting_above_checkpoint_reads_the_historical_block(self):
        node = self.observer
        probe = runtime.Probe("v1", CHAIN, 0, resume=self.proof)
        with patch("runtime.request") as request, patch("runtime.rpc", side_effect=node.rpc), \
                contextlib.redirect_stdout(io.StringIO()):
            block = dict(number=hex(self.height), hash=BLOCK, stateRoot=ROOT)
            for value, status in ((None, "waiting_progress"), (None, "waiting_checkpoint"), (block, "ready"),
                                  (None, "waiting_checkpoint"), (block, "ready"),
                                  (dict(block, stateRoot=BLOCK), "finality_conflict"), (block, "finality_conflict")):
                node.blocks[hex(self.height)] = value
                request.return_value = 200, "", json.dumps(node.get("/health")).encode()
                probe.refresh()
                self.assertEqual(probe.status()["status"], status)
                self.assertEqual(probe.status()["ready"], status == "ready")
                node.height += 1
        self.assertEqual(node.seen.count(hex(self.height)), 7)


class RoutingTests(unittest.TestCase):
    HEADERS = [("Host", "a.example.org"), ("X-Forwarded-Host", "a.example.org"), ("X-Forwarded-Proto", "https")]

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.stop = Path(tmp.name) / "stop-transactions"
        self.state = dict(live=True, ready=True, status="ready")
        proxy = patch("gateway.request", return_value=(200, "application/json", b'{"result":"ok"}'))
        self.upstream = proxy.start()
        self.addCleanup(proxy.stop)

    def start(self, *, private=False, submit=True, is_gateway=True):
        host = "a.example.org" if is_gateway and not private else None
        edge = gateway.Edge(("127.0.0.1", 0), lambda: self.state, is_gateway, submit,
                            rehearsal_host=host, private=private, stop_file=self.stop)
        thread = threading.Thread(target=edge.serve_forever, args=(0.02,), daemon=True)
        thread.start()
        self.addCleanup(edge.server_close)
        self.addCleanup(thread.join, 3)
        self.addCleanup(edge.shutdown)
        self.port = edge.server_port

    def send(self, path, headers=HEADERS):
        data = None
        if path in ("/rpc", "/submit"):
            write = path == "/submit"
            data = json.dumps(dict(method="eth_sendRawTransaction" if write else "eth_chainId",
                                   params=["0x0201"] if write else [], id=1, jsonrpc="2.0")).encode()
        conn = HTTPConnection("127.0.0.1", self.port, timeout=3)
        try:
            conn.putrequest("POST" if data else "GET", path, skip_host=True)
            for k, v in headers:
                conn.putheader(k, v)
            if data:
                conn.putheader("Content-Type", "application/json")
                conn.putheader("Content-Length", str(len(data)))
            conn.endheaders(data)
            response = conn.getresponse()
            return response.status, json.loads(response.read())
        finally:
            conn.close()

    def test_both_proxy_headers_and_the_correct_host_are_required(self):
        self.start()
        internal = [("Host", "127.0.0.1")]
        for path in ("/live", "/preflight", "/ready"):
            self.assertEqual(self.send(path, internal)[0], 200)
        for headers in (internal, self.HEADERS[:2], self.HEADERS[1:], self.HEADERS + self.HEADERS[:1],
                        self.HEADERS + self.HEADERS[1:], [("Host", "b.example.org")] + self.HEADERS[1:],
                        self.HEADERS[:2] + [("X-Forwarded-Proto", "http")],
                        self.HEADERS[:1] + [("X-Forwarded-Host", "b.example.org")] + self.HEADERS[2:]):
            for path in ("/", "/rpc", "/submit"):
                self.assertEqual(self.send(path, headers)[0], 403)
        self.upstream.assert_not_called()
        self.assertEqual(self.send("/", [("Host", "a.example.org:443")] + self.HEADERS[1:])[0], 200)
        self.assertEqual(self.send("/rpc")[0], 200)
        self.assertEqual(self.send("/submit")[0], 200)

    def test_private_profile_rejects_proxy_requests(self):
        self.start(private=True)
        self.assertEqual(self.send("/ready")[0], 403)
        self.assertEqual(self.send("/submit")[0], 403)
        self.assertEqual(self.send("/rpc", [("Host", "127.0.0.1")])[0], 200)
        self.start(is_gateway=False)
        for path in ("/preflight", "/live", "/ready"):
            self.assertEqual(self.send(path, [("Host", "node")])[0], 200)
            self.assertEqual(self.send(path)[0], 403)
        self.assertEqual(self.send("/submit", [("Host", "node")])[0], 403)

    def test_unready_or_stopped_gateway_cannot_forward_writes(self):
        self.start()
        self.state["ready"] = False
        self.assertFalse(self.send("/ready")[1]["submitEnabled"])
        self.assertEqual(self.send("/submit")[0], 503)
        self.state["ready"] = True
        self.assertTrue(self.send("/ready")[1]["submitEnabled"])
        self.stop.touch()
        self.assertEqual(self.send("/submit")[0], 403)
        self.stop.unlink()
        self.assertFalse(self.send("/ready")[1]["submitEnabled"])
        self.assertEqual(self.send("/submit")[0], 403)
        self.upstream.assert_not_called()
        self.assertEqual(self.send("/rpc")[0], 200)

    def test_stop_during_request_validation_prevents_upstream_write(self):
        self.start()
        authorize = gateway.authorize

        def stop(path, raw):
            self.stop.touch()
            return authorize(path, raw)

        with patch("gateway.authorize", side_effect=stop):
            self.assertEqual(self.send("/submit")[0], 403)
        self.upstream.assert_not_called()

    def test_dangling_stop_file_and_failed_checks_suppress_submissions(self):
        self.stop.symlink_to(self.stop.parent / "missing")
        self.start()
        self.stop.unlink()
        self.assertEqual(self.send("/submit")[0], 403)
        self.start()
        with patch.object(Path, "lstat", side_effect=PermissionError):
            self.assertEqual(self.send("/submit")[0], 403)
        self.assertFalse(self.send("/ready")[1]["submitEnabled"])
        self.upstream.assert_not_called()

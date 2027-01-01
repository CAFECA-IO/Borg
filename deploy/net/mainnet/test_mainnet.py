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
from unittest.mock import patch

import gateway
import release
import resources
import runtime
import watch

BASE = Path(__file__).resolve().parent
GENESIS = BASE.parents[2] / "chain" / "genesis"
BINARY = Path(os.environ.get("BORG_TEST_BINARY", str(GENESIS.parent / "target/debug/borg-chain"))).resolve()
PIN = json.loads((GENESIS / "borg-rehearsal.pin.json").read_bytes())
CERT_CODE = "0x60016001"
CERT_DIGEST = sha256(bytes.fromhex(CERT_CODE[2:])).hexdigest()


class ReleaseTests(unittest.TestCase):
    # Info: (20261231 - Luphia) CM-07
    def test_sandbox_claim(self):
        with patch.object(runtime, "tpm_challenge", side_effect=lambda op, nonce: nonce if op == b"L" else b""):
            runtime.claim_sandbox()
        with patch.object(runtime, "tpm_challenge", return_value=b"old"):
            with self.assertRaises(ValueError):
                runtime.claim_sandbox()

    def test_revocation_fails_closed(self):
        with patch.object(runtime, "tpm_challenge", side_effect=[b"ok", b"other", OSError()]):
            runtime.check_authorization(b"ok", b"sealed")
            with self.assertRaises(ValueError):
                runtime.check_authorization(b"ok", b"sealed")
            with self.assertRaises(OSError):
                runtime.check_authorization(b"ok", b"sealed")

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
                self.assertTrue(edge.private)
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

    def fixture(self, role="gw-a", **options):
        public = self.tmp / "public"
        public.mkdir(exist_ok=True)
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
        lock.update(options)
        (public / "release.json").write_text(json.dumps(lock))
        env = dict(CALOUD_ENV="production", BORG_ROLE=role, BORG_LOCK_SHA256=release.sha(public / "release.json"),
                   BORG_IMAGE_SHA256=digest, CALOUD_COMMIT=digest[-40:])
        approval = dict(commit=env["CALOUD_COMMIT"], lockSha256=env["BORG_LOCK_SHA256"], role=role)
        (self.tmp / "approved.json").write_text(json.dumps(approval))
        return public, env, lock, network

    # Info: (20261231 - Luphia) CM-07 Recovery certificates cannot be substituted on the volume.
    def test_rotation_requires_exact_release_digest(self):
        public, env, lock, _ = self.fixture()
        certificate = public / "rotation.json"
        certificate.write_bytes(b'{"proposal":{"height":14400}}')
        with self.assertRaises(ValueError):
            runtime.check_inputs(env, self.tmp, BINARY)
        locked = dict(lock, rotationSha256=release.sha(certificate))
        # Info: (20261231 - Luphia) CM-07 A pinned but incomplete certificate is rejected by the real node.
        with self.assertRaises(subprocess.CalledProcessError):
            release.verify(BINARY, public, locked)
        with self.assertRaises(ValueError):
            release.validate(dict(locked, txEnabled=True))
        certificate.write_bytes(b"changed")
        with self.assertRaises(ValueError):
            release.verify(BINARY, public, locked)

    # Info: (20261231 - Luphia) CM-07 Pin the whole isolated chain, including the gateway processes.
    def test_transaction_free_mode_is_scoped_to_the_closed_drill(self):
        _, env, lock, _ = self.fixture()
        keys = self.tmp / "keys"
        keys.mkdir()
        for file in ("peer.json", "password.seal"):
            (keys / file).touch()
        for role in release.ROLES:
            for chain_id, enabled, expected in [(99432002, False, True), (99432001, False, False),
                                                (99432002, True, False)]:
                policy = dict(lock, pin=dict(lock["pin"], chainId=chain_id), txEnabled=enabled)
                checked = policy, {"timestamp": 0}
                with patch("runtime.check_inputs", return_value=checked), patch("runtime.subprocess.Popen") as spawn:
                    edge, _, _ = runtime.service(dict(env, BORG_ROLE=role), self.tmp, BINARY, ("127.0.0.1", 0))
                    with edge:
                        self.assertEqual("--no-transactions" in spawn.call_args.args[0], expected)
                        self.assertEqual(edge.submit, enabled and role.startswith("gw-"))

    def test_public_release_locked_to_binary_network_image_and_specific_volume(self):
        public, env, lock, network = self.fixture()
        digest = env["BORG_IMAGE_SHA256"]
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

    def test_only_the_approved_contract_reaches_both_gateways(self):
        contract = "0x" + "af" * 20
        public, env, lock, _ = self.fixture(certificates=contract, certificatesCodeSha256=CERT_DIGEST, txEnabled=True)
        keys = self.tmp / "keys"
        keys.mkdir()
        for file in ("peer.json", "password.seal"):
            (keys / file).touch()
        (self.tmp / "stop-transactions").touch()
        for role in release.ROLES:
            env["BORG_ROLE"] = role
            (self.tmp / "approved.json").write_text(json.dumps(
                dict(commit=env["CALOUD_COMMIT"], lockSha256=env["BORG_LOCK_SHA256"], role=role)))
            # Info: (20261228 - Luphia) Verify real public inputs before blocking all child processes.
            checked = runtime.check_inputs(env, self.tmp, BINARY)
            with patch("runtime.check_inputs", return_value=checked), patch("runtime.subprocess.Popen") as spawn:
                edge, _, probe = runtime.service(env, self.tmp, BINARY, ("127.0.0.1", 0))
                with edge:
                    spawn.assert_called_once()
                    self.assertEqual(probe.certificates, (contract, CERT_DIGEST) if edge.gateway else None)
                    args = spawn.call_args.args[0]
                    self.assertIn("--seal", args)
                    self.assertFalse(edge.submit)
                    self.assertEqual(edge.gateway, role.startswith("gw-"))
                    if edge.gateway:
                        self.assertEqual(args[args.index("--certificates") + 1], contract)
                    else:
                        self.assertNotIn("--certificates", args)
        for invalid in ("", "0x01", "0x" + "0" * 40, contract + "1", 1, None, "--plain"):
            with self.assertRaises(ValueError):
                release.validate(dict(lock, certificates=invalid))
        (public / "release.json").write_text(json.dumps(dict(lock, certificates="0x" + "cd" * 20)))
        with self.assertRaisesRegex(ValueError, "digest mismatch"):
            runtime.check_inputs(env, self.tmp, BINARY)

    def test_observer_checks_the_pinned_contract_and_finalized_code(self):
        contract = "0x" + "ab" * 20
        _, _, lock, _ = self.fixture(certificates=contract, certificatesCodeSha256=CERT_DIGEST)

        class Node:
            code = CERT_CODE
            configured = contract

            def __init__(self, name):
                self.name = name

            def get(self, path):
                if path == "/health":
                    return dict(chain_id=PIN["chainId"], phase="pos", finalized=7, peers=3, head_age_secs=1)
                if path == "/api/status":
                    return dict(chainId=PIN["chainId"], genesis=PIN["genesisHash"],
                                certificates=dict(contract=self.configured) if self.configured else None)
                return dict(role=self.name, status="ready", ready=True, time=100, height=6,
                            chainId=PIN["chainId"], genesis=PIN["genesisHash"])

            def rpc(self, method, *args):
                if method == "eth_getCode":
                    self.observed = args
                    return self.code
                if method == "eth_getStorageAt":
                    return "0x0"
                return dict(hash=PIN["genesisHash"] if args[0] == "0x0" else "hash",
                            stateRoot=PIN["stateRoot"], number=args[0])

        observer = Node("local")
        gates = {name: Node(name) for name in ("gw-a", "gw-b")}

        def compare():
            return watch.compare(PIN, observer, observer, gates, 100, lock)

        report = compare()
        self.assertEqual(report["critical"] + report["warnings"], [])
        for node in (observer, *gates.values()):
            self.assertEqual(node.observed, (contract, "0x6"))
        for wrong in (None, "0x" + "cd" * 20):
            gates["gw-b"].configured = wrong
            self.assertIn("gw-b explorer configuration differs from release", compare()["critical"])
        gates["gw-b"].configured = contract
        observer.code = "0x"
        self.assertIn("observer certificates contract missing", compare()["critical"])
        observer.code = "0x6002"
        self.assertIn("finalized state divergence", compare()["critical"])
        for gate in gates.values():
            gate.code = observer.code
        wrong = compare()["critical"]
        self.assertNotIn("finalized state divergence", wrong)
        self.assertEqual(sum("certificates code differs from release" in x for x in wrong), 3)

    def test_certificate_lock_requires_a_matching_runtime_digest_and_chain(self):
        _, _, lock, _ = self.fixture()
        contract = "0x" + "ab" * 20
        for edit in (dict(certificates=contract), dict(certificatesCodeSha256=CERT_DIGEST),
                     dict(certificates=contract, certificatesCodeSha256="latest"),
                     dict(network="mainnet", releaseTag="borg-mainnet-1"),
                     dict(pin=dict(PIN, chainId=28222)), dict(version=True)):
            with self.assertRaises(ValueError):
                release.validate(dict(lock, **edit))
        artifact = json.loads((GENESIS.parent / "contracts/out/Certificates.json").read_bytes())
        code = artifact["deployedBytecode"]
        digest = sha256(bytes.fromhex(code[2:])).hexdigest()
        self.assertEqual(release.code_sha256(code), digest)
        release.validate(dict(lock, certificates=contract, certificatesCodeSha256=digest))
        self.assertIsNone(release.code_sha256("0x"))
        for bad in ("", None, "0x1", "0x00 aa", "0xgg"):
            with self.assertRaises(ValueError):
                release.code_sha256(bad)

    def test_gateway_is_not_ready_until_approved_code_is_finalized(self):
        contract = "0x" + "ab" * 20
        probe = runtime.Probe("gw-a", PIN, 100, certificates=(contract, CERT_DIGEST))
        stats = dict(head=5, finalized=4, chain_id=PIN["chainId"], phase="pos", head_age_secs=1, peers=4, direct_peers=3)
        called = []

        def rpc(method, *args):
            if method == "eth_getStorageAt":
                return "0x0"
            if method == "eth_chainId":
                return hex(PIN["chainId"])
            if method == "eth_getCode":
                called.append(args)
                return code
            if args[0] == "0x0":
                return dict(hash=PIN["genesisHash"], stateRoot=PIN["stateRoot"])
            return dict(number=args[0], hash=args[0], stateRoot="root")

        with patch("runtime.rpc", side_effect=rpc), patch("runtime.request") as request, \
                contextlib.redirect_stdout(io.StringIO()):
            for code, status in [("0x", "waiting_progress"), ("0x", "certificates_mismatch"),
                                 ("0x6002", "certificates_mismatch"), (CERT_CODE, "ready")]:
                request.return_value = 200, "", json.dumps(stats).encode()
                probe.refresh()
                self.assertEqual(called[-1], (contract, hex(stats["finalized"])))
                self.assertEqual(probe.status()["status"], status)
                self.assertEqual(probe.status()["ready"], status == "ready")
                stats["head"] += 1
                stats["finalized"] += 1

    def test_observer_rejects_incomplete_or_inconsistent_inputs_before_network_access(self):
        public, env, _, _ = self.fixture()
        base = ["watch", "--pin", str(public / "pin.json"), "--gw-a", "https://a.example.org",
                "--gw-b", "https://b.example.org"]
        extra = ["--release", str(public / "release.json"), "--lock-sha256", env["BORG_LOCK_SHA256"]]
        with patch("watch.compare") as compare:
            for args in (base + extra[:2], base + extra[2:], base[:-1] + ["https://A.EXAMPLE.ORG.:443"]):
                with patch("sys.argv", args), contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit):
                    watch.main()
            for raw, digest in ((json.dumps(PIN), sha256(b"wrong lock").hexdigest()),
                                (json.dumps(dict(PIN, chainId=2)), extra[-1]),
                                ('{"chainId":2,' + json.dumps(PIN)[1:], extra[-1])):
                (public / "pin.json").write_text(raw)
                with patch("sys.argv", base + extra[:-1] + [digest]), contextlib.redirect_stdout(io.StringIO()) as out:
                    self.assertEqual(watch.main(), 2)
                    self.assertTrue(json.loads(out.getvalue())["critical"])
            compare.assert_not_called()

    def test_duplicate_release_fields_and_approval_fields_are_rejected(self):
        public, env, lock, _ = self.fixture()
        raw = b'{"txEnabled":true,' + json.dumps(lock).encode()[1:]
        (public / "release.json").write_bytes(raw)
        with self.assertRaisesRegex(ValueError, "duplicate key"):
            release.read_lock(public / "release.json", sha256(raw).hexdigest())
        (public / "release.json").write_text(json.dumps(lock))
        approval = self.tmp / "approved.json"
        approval.write_bytes(b'{"role":"v1",' + approval.read_bytes()[1:])
        with self.assertRaisesRegex(ValueError, "duplicate key"):
            runtime.check_inputs(env, self.tmp, BINARY)

    def test_empty_deployment_variables_never_start_a_signer(self):
        digest = sha256(b"role").hexdigest()
        env = dict(CALOUD_ENV="production", CALOUD_COMMIT=digest[:40], BORG_ROLE="v1",
                   BORG_LOCK_SHA256=digest, BORG_IMAGE_SHA256=digest)
        with patch("runtime.subprocess.Popen") as spawn:
            for key in env:
                for fields in (dict(env, **{key: ""}), {k: v for k, v in env.items() if k != key}):
                    with self.subTest(key=key), self.assertRaises(ValueError):
                        runtime.service(fields, self.tmp / "absent", BINARY)
            spawn.assert_not_called()

    def test_prepare_owns_only_fresh_volumes_and_cannot_sign(self):
        digest = sha256(b"prepare").hexdigest()
        env = dict(CALOUD_ENV="production", CALOUD_COMMIT=digest[:40], BORG_IMAGE_SHA256=digest)
        with patch("runtime.subprocess.Popen") as spawn:
            for role in release.ROLES:
                root = self.tmp / role
                root.mkdir(mode=0o700)
                fields = dict(env, BORG_ROLE=role)
                for _ in range(2):
                    edge, child, probe = runtime.service(fields, root, BINARY, ("127.0.0.1", 0), prepare="rehearsal")
                    with edge:
                        self.assertIsNone(child)
                        self.assertIsNone(probe)
                        self.assertTrue(edge.state()["live"])
                        self.assertTrue(edge.private)
                        self.assertFalse(edge.state()["ready"] or edge.gateway or edge.submit)
                self.assertEqual({p.name for p in root.iterdir()}, {"keys", "public", "prepared.json"})
                for d in ("keys", "public"):
                    self.assertEqual((root / d).stat().st_mode & 0o777, 0o700)
                with self.assertRaises(ValueError):
                    runtime.service(fields, root, BINARY)
                for change in (dict(BORG_ROLE="gw-b" if role == "v1" else "v1"), dict(CALOUD_COMMIT=digest[-40:]),
                               dict(BORG_LOCK_SHA256=digest), dict(CALOUD_ENV="staging")):
                    with self.assertRaises(ValueError):
                        runtime.prepare_volume({**fields, **change}, root, "rehearsal")
                with self.assertRaises(ValueError):
                    runtime.prepare_volume(fields, root, "mainnet")
                (root / "keys/peer.json").write_text("sentinel")
                with self.assertRaises(ValueError):
                    runtime.prepare_volume(fields, root, "rehearsal")
                self.assertEqual((root / "keys/peer.json").read_text(), "sentinel")
            spawn.assert_not_called()

    def test_preparation_does_not_claim_used_or_linked_directories(self):
        digest = sha256(b"prepare").hexdigest()
        env = dict(CALOUD_ENV="production", CALOUD_COMMIT=digest[:40], BORG_IMAGE_SHA256=digest, BORG_ROLE="v1")
        target = self.tmp / "existing"
        target.mkdir(mode=0o700)
        link = self.tmp / "linked"
        link.symlink_to(target)
        with self.assertRaises(ValueError):
            runtime.prepare_volume(env, link, "mainnet")
        self.assertFalse(list(target.iterdir()))
        (target / "node").mkdir()
        with self.assertRaises(ValueError):
            runtime.prepare_volume(env, target, "mainnet")
        self.assertEqual(list(target.iterdir()), [target / "node"])
    def test_prepared_volume_requires_its_own_approval_and_network(self):
        digest = sha256(b"prepare").hexdigest()
        setup = dict(CALOUD_ENV="production", CALOUD_COMMIT=digest[:40],
                     BORG_IMAGE_SHA256=digest, BORG_ROLE="gw-a")
        runtime.prepare_volume(setup, self.tmp, "rehearsal")
        _, fields, lock, _ = self.fixture()
        marker = self.tmp / "prepared.json"
        record = gateway.strict(marker.read_bytes())
        self.assertNotEqual(setup["CALOUD_COMMIT"], fields["CALOUD_COMMIT"])
        self.assertEqual(runtime.check_inputs(fields, self.tmp, BINARY)[0], lock)
        for edit in (dict(role="gw-b"), dict(network="mainnet")):
            marker.write_text(json.dumps(dict(record, **edit)))
            with self.assertRaisesRegex(ValueError, "another role or network"):
                runtime.check_inputs(fields, self.tmp, BINARY)
        for bad in (None, {}, dict(record, image="latest"), dict(record, prepareCommit="")):
            marker.write_text(json.dumps(bad))
            with self.assertRaisesRegex(ValueError, "invalid preparation marker"):
                runtime.check_inputs(fields, self.tmp, BINARY)
        marker.write_text(json.dumps(record))
        approval = self.tmp / "approved.json"
        original = approval.rename(self.tmp / "other-approval.json")
        for linked in (False, True):
            if linked:
                approval.symlink_to(original)
            with self.assertRaisesRegex(ValueError, "missing or linked approval"):
                runtime.check_inputs(fields, self.tmp, BINARY)

    def test_reject_drafts_and_preserve_existing_outputs(self):
        target = self.tmp / "roles"
        digest = sha256(b"release").hexdigest()
        for image, lock in [(release.DRAFT_DIGEST, release.DRAFT_LOCK), (digest, release.DRAFT_LOCK),
                            ("0" * 64, digest), (digest, digest.upper())]:
            with self.assertRaises(ValueError):
                release.publish(target, image, lock)
            self.assertFalse(target.exists())
        # Info: (20261228 - Luphia) CM-05. A late write failure must not leave a usable subset.
        real_open = Path.open

        def interrupted(path, *args, **kwargs):
            if path == target / "v2/.caloud/compose.yml":
                raise OSError("interrupted")
            return real_open(path, *args, **kwargs)

        with patch.object(Path, "open", interrupted), self.assertRaisesRegex(OSError, "interrupted"):
            release.publish(target, digest, digest)
        self.assertFalse(target.exists())
        target.mkdir()
        (target / "keep").touch()
        with self.assertRaises(FileExistsError):
            release.publish(target, digest, digest)
        self.assertTrue((target / "keep").exists())

    # Info: (20261231 - Luphia) CM-01
    def test_shared_rehearsal_keeps_verification_capacity(self):
        ids = {role: f"12345678-1234-4234-8234-{i % 4:012d}" for i, role in enumerate(release.ROLES)}
        digest = sha256(b"fixture").hexdigest()
        release.render(self.tmp, digest, digest, runners=ids, isolated=True)
        for role in ids:
            text = (self.tmp / role / ".caloud/compose.yml").read_text()
            self.assertIn("x-caloud-http: private", text)
            self.assertIn("cpus: " + ("0.75" if role in ("v3", "v4") else "0.5"), text)

    def test_runner_assignments(self):
        ids = {role: f"12345678-1234-4234-8234-{i:012d}" for i, role in enumerate(release.ROLES)}
        for bad in ({}, dict(ids, v1=ids["v3"]), dict(ids, v1="auto"), dict(ids, **{"gw-b": ids["gw-a"]})):
            with self.assertRaises(ValueError):
                release.placement(bad)
        digest = sha256(b"fixture").hexdigest()
        release.render(self.tmp, digest, prepare="rehearsal", runners=ids)
        for role, runner in ids.items():
            self.assertIn("x-caloud-runner: " + runner, (self.tmp / role / ".caloud/compose.yml").read_text())

    def test_six_templates_are_isolated_and_rendered_including_verify(self):
        digest = sha256(b"local test fixture").hexdigest()
        release.render(self.tmp, digest, digest)
        for role in release.ROLES:
            self.assertFalse(list((BASE / role / ".caloud").glob("*.yml")))
            for filename, text in release.templates(role).items():
                self.assertEqual((BASE / role / ".caloud" / filename).read_text(), text)
            d = self.tmp / role / ".caloud"
            text = (d / "compose.yml").read_text()
            for banned in ("external:", "name:", "devices:", "ports:", "privileged", "--key", "PASSWORD", "latest"):
                self.assertNotIn(banned, text)
            mode = "private" if role.startswith("v") else "ready"
            self.assertIn("x-caloud-http: " + mode, text)
            preparation = release.templates(role, digest, prepare="rehearsal")["compose.yml"]
            self.assertIn("x-caloud-http: private", preparation)
            for config in (preparation, text):
                self.assertIn("mem_limit: 1g", config)
                self.assertIn("cpus: " + ("0.75" if role.startswith("v") else "0.5"), config)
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

    @unittest.skipUnless(shutil.which("docker"), "requires Docker Compose")
    def test_compose_can_parse_rendered_projects_with_no_lifecycle_variables(self):
        digest = sha256(b"local release").hexdigest()
        # Info: (20261228 - Luphia) Keep all lifecycle checks isolated from the real engine.
        socket = self.tmp / "missing.sock"
        clean = dict(PATH=os.environ["PATH"], HOME=os.environ["HOME"], DOCKER_HOST="unix://" + str(socket))
        for prepare in (None, "rehearsal"):
            root = self.tmp / (prepare or "release")
            if prepare:
                release.render(root, digest, prepare=prepare)
            else:
                release.render(root, digest, digest)
            for role in release.ROLES:
                source = root / role / ".caloud/compose.yml"
                compose = ["docker", "compose", "-p", "check-" + role, "--env-file", os.devnull, "-f", source]
                for action in (["ps", "-a"], ["--dry-run", "stop"], ["--dry-run", "start"], ["--dry-run", "down", "-v"]):
                    result = subprocess.run(compose + action, env=clean, capture_output=True, timeout=15, text=True)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertNotRegex(result.stderr, r"\bCALOUD_(ENV|COMMIT)\b")
                    # Info: (20261228 - Luphia) Compose 5.1.3 can resolve the service and find no container before dialing.
                    empty_start = (action == ["--dry-run", "start"]
                                   and result.stderr.strip() == 'service "node" has no container to start')
                    self.assertTrue(socket.name in result.stderr or empty_start, (role, action, result.stderr))
                for extra in ({}, {"CALOUD_COMMIT": digest[:40]}, {"CALOUD_ENV": "production"}):
                    config = subprocess.check_output(compose + ["config", "--format", "json"], env={**clean, **extra})
                    node = json.loads(config)["services"]["node"]
                    fields = node["environment"]
                    self.assertEqual(node["image"], release.IMAGE + digest)
                    for key in ("CALOUD_ENV", "CALOUD_COMMIT"):
                        self.assertEqual(fields[key], extra.get(key, ""))
                    if prepare:
                        self.assertEqual(node["command"], ["prepare", prepare])
                        self.assertNotIn("BORG_LOCK_SHA256", fields)
                    with self.assertRaises(ValueError):
                        runtime.service(fields, self.tmp / "missing", BINARY, prepare=prepare)


class ResourceTests(unittest.TestCase):
    def setUp(self):
        evidence = tempfile.TemporaryDirectory()
        self.addCleanup(evidence.cleanup)
        self.evidence = Path(evidence.name)

    def test_blank_resource_record_cannot_clear_net2(self):
        result = resources.assess(resources.template())
        self.assertFalse(result["complete"])
        self.assertIsNone(result["monthlyMinor"])
        self.assertIn("missing evidence for machineUnlock", result["errors"])

    # Info: (20261231 - Luphia) CM-07 A successful restart is not a permanent-loss drill.
    def test_recovery_evidence_is_independent_of_restart(self):
        for key in ("permanentTpmLoss", "oldSeatRejected", "snapshotRollback", "privateColdPull", "gatewayFailover"):
            record = self.worksheet()
            del record["evidenceSha256"][key]
            self.assertIn("missing evidence for " + key, resources.assess(record)["errors"])

    def bind(self, record, directory):
        context = resources.context_digest(record)
        for key in resources.CHECKS:
            proof = directory / (key + ".json")
            proof.write_text(json.dumps(dict(check=key, status="passed", contextSha256=context)))
            record["evidenceSha256"][key] = release.sha(proof)

    def worksheet(self):
        record = resources.template()
        for i, role in enumerate(release.ROLES):
            row = record["nodes"][role]
            row.update(project=role, runner=role, host=role, failureDomain=role, volume=role,
                       recoveryContact="operator", initialMiB=10, dailyMiB=1, capacityMiB=143,
                       cpuCores=4, memoryBytes=8 << 30, otherCpuMillis=0, otherMemoryBytes=0,
                       tpm=True, serialVerification=True, disk=role, otherMiB=0, scratchMiB=0)
            if i < 4:
                row.update(subnet=role, publicIPv4=f"11.0.0.{i+1}", forwardedUdp=4720)
            else:
                row.update(httpsOrigin="https://"+role+".example.org")
        record.update(observer=dict(outsideCaloud=True, failureDomain="outside", contact="on-call"),
                      witness=dict(storageId="primary", strong=True, regions=sorted(resources.REGIONS),
                                   sites=[dict(host=r, region=r, failureDomain=r)
                                          for r in sorted(resources.REGIONS)[:2]]),
                      releaseSha256="ab"*32,
                      cost=dict(currency="TWD", monthlyLimitMinor=2000, overlapMinor=100,
                                monthlyMinor=dict.fromkeys(resources.COSTS, 100)))
        self.bind(record, self.evidence)
        return record

    def test_release_must_match_effective_bootnodes_and_lock(self):
        record = self.worksheet()
        peers = [f"/ip4/11.0.0.{n}/udp/4720/quic-v1/p2p/id{n}" for n in range(1, 5)]
        release.admit_release(record, "ab"*32, peers)
        with self.assertRaisesRegex(ValueError, "release mismatch"):
            release.admit_release(record, "cd"*32, peers)
        with self.assertRaisesRegex(ValueError, "address mismatch"):
            release.admit_release(record, "ab"*32, peers[::-1])

    def test_failed_mislabelled_and_stale_receipts_are_rejected(self):
        record = self.worksheet()
        valid = self.evidence / "directQuic.json"
        for change in (dict(status="failed"), dict(check="other"), dict(contextSha256="ab"*32)):
            self.bind(record, self.evidence)
            valid.write_text(json.dumps(dict(json.loads(valid.read_bytes()), **change)))
            record["evidenceSha256"]["directQuic"] = release.sha(valid)
            self.assertIn("unverified evidence for directQuic", resources.assess(record, self.evidence)["errors"])
        self.bind(record, self.evidence)
        record["releaseSha256"] = "bc"*32
        self.assertFalse(resources.assess(record, self.evidence)["complete"])

    def test_simultaneous_networks_cannot_reuse_addresses_or_persistent_resources(self):
        one, two = self.worksheet(), self.worksheet()
        concurrent = self.evidence / "other"
        concurrent.mkdir()

        def both():
            self.bind(one, self.evidence)
            self.bind(two, concurrent)
            return resources.assess_concurrent(one, two, self.evidence, concurrent)

        conflicts = both()
        self.assertFalse(conflicts["complete"])
        for key in ("project", "volume", "publicIPv4", "httpsOrigin"):
            self.assertIn("networks share " + key, conflicts["errors"])
        for i, (role, row) in enumerate(two["nodes"].items()):
            row.update(project="other-" + role, volume="other-" + role, disk="other-" + role)
            if role.startswith("v"):
                row.update(publicIPv4=f"11.0.1.{i+1}")
            else:
                row.update(httpsOrigin="https://" + role + ".other.example.org")
        two["witness"]["storageId"] = "secondary"
        self.assertTrue(both()["complete"], both())
        self.assertEqual(both()["peakMonthMinor"], 2000)
        one["cost"]["monthlyLimitMinor"] = two["cost"]["monthlyLimitMinor"] = 1999
        self.assertIn("combined peak month over budget", both()["errors"])
        two["cost"]["currency"] = "USD"
        self.assertIsNone(both()["peakMonthMinor"])
        two["nodes"]["gw-a"]["httpsOrigin"] = "https://GW-B.EXAMPLE.ORG.:443/"
        self.assertIn("networks share httpsOrigin", both()["errors"])
        self.assertFalse(resources.assess_concurrent(one, resources.template())["complete"])

    # Info: (20261229 - Luphia) CM-01. Two DNS names alone cannot prove isolation.
    def test_gateway_placement(self):
        for key in ("runner", "host", "failureDomain"):
            record = self.worksheet()
            record["nodes"]["gw-b"][key] = " GW-A "
            self.assertIn("missing or shared " + key, resources.assess(record)["errors"])

    def test_fault_domains_cost_and_capacity(self):
        record = self.worksheet()
        report = resources.assess(record, self.evidence)
        self.assertTrue(report["complete"], report)
        self.assertEqual((report["monthlyMinor"], report["peakMonthMinor"]), (900, 1000))
        record["cost"]["monthlyLimitMinor"] = 999
        record["nodes"]["v1"].update(publicIPv4="11.0.0.2", failureDomain="v2", capacityMiB=142)
        record["nodes"]["gw-b"]["host"] = "gw-a"
        record["observer"]["failureDomain"] = "v3"
        report = resources.assess(record)
        self.assertFalse(report["complete"])
        self.assertIn("v1 disk exceeds 70% within 90 days", report["errors"])
        for group in ("host", "failureDomain", "publicIPv4"):
            self.assertIn("missing or shared " + group, report["errors"])
        self.assertIn("independent observer", report["errors"])
        self.assertIn("over budget including rehearsal", report["errors"])


    # Info: (20270101 - Luphia) CM-01 Four 2-core hosts have no room for both standard gateways.
    def test_realistic_headroom_and_physical_disks(self):
        for first in range(1, 5):
            for second in range(1, 5):
                if first == second:
                    continue
                record = self.worksheet()
                nodes = record["nodes"]
                for row in nodes.values():
                    row.update(cpuCores=2, memoryBytes=4 << 30)
                nodes["v4"].update(otherCpuMillis=250, otherMemoryBytes=512 << 20)
                for role, number in (("gw-a", first), ("gw-b", second)):
                    seat = nodes["v"+str(number)]
                    for k in ("host", "runner", "failureDomain", "otherCpuMillis", "otherMemoryBytes", "disk"):
                        nodes[role][k] = seat[k]
                report = resources.assess(record, self.evidence)
                self.assertFalse(report["complete"])
                self.assertEqual(sum("insufficient host capacity" in e for e in report["errors"]), 2)
                self.assertEqual(sum("disk exceeds" in e for e in report["errors"]), 2)
                for row in nodes.values():
                    row.update(cpuCores=4, memoryBytes=8 << 30, capacityMiB=300)
                self.bind(record, self.evidence)
                self.assertTrue(resources.assess(record, self.evidence)["complete"])
                nodes["v1"]["serialVerification"] = False
                self.assertFalse(resources.assess(record, self.evidence)["complete"])

    def test_unverifiable_or_reused_evidence_and_shared_witness(self):
        record = self.worksheet()
        self.assertFalse(resources.assess(record)["complete"])
        self.assertTrue(resources.assess(record, preparing=True)["complete"])
        (self.evidence / "directQuic.json").write_bytes(b"changed")
        report = resources.assess(record, self.evidence)
        self.assertIn("unverified evidence for directQuic", report["errors"])
        record["witness"]["sites"][0]["host"] = "V1"
        record["witness"]["strong"] = False
        record["evidenceSha256"]["machineUnlock"] = record["evidenceSha256"]["placement"]
        report = resources.assess(record, self.evidence)
        for error in ("witness on application host", "reused evidence for machineUnlock",
                      "two independent witness sites and three strong replicas required"):
            self.assertIn(error, report["errors"])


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

        def sample(height, t, balances=(0, 0, 0), h="good", direct=3):
            return p.sample(dict(head=height, finalized=height, chain_id=PIN["chainId"], phase="pos",
                                 head_age_secs=1, peers=3, direct_peers=direct), PIN["chainId"],
                            dict(hash=PIN["genesisHash"], stateRoot=PIN["stateRoot"]),
                            dict(number=hex(height), hash=h, stateRoot="root"), balances, t, t)["status"]

        self.assertEqual(sample(0, 90), "waiting_genesis")
        self.assertEqual(sample(0, 100), "waiting_progress")
        self.assertEqual(sample(1, 105), "ready")
        for invalid in (None, 0, 1, True, 4):
            self.assertEqual(sample(1, 106, direct=invalid), "insufficient_direct_peers")
        self.assertEqual(sample(1, 107, direct=2), "ready")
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

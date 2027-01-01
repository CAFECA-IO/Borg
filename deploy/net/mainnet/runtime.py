#!/usr/bin/env python3
# Info: (20261220 - Luphia) Verify an isolated public fixture or supervise one explicitly armed role.
import json
import os
from pathlib import Path
import signal
import socket
import hmac
import subprocess
import sys
import tempfile
import threading
import time

from gateway import Edge, EXPLORER, METRICS, RPC, request, rpc, strict
from release import IMAGE, ROLES, code_sha256, empty_rehearsal, hexdigest, https_host, read_lock, require, verify

BASE = Path(__file__).resolve().parent
BINARY = Path("/usr/local/bin/borg-chain")
DATA = Path("/data")
PROTOCOL = "0x000000000000000000000000000000000000b046"
REWARDS = "0xb017000000000000000000000000000000000003"
# Info: (20261220 - Luphia) Keccak-256 of the protocol namespace followed by one zero byte.
SUPPLY = "0x910751bcf31288b3621e169630120f482db47bf46d1767bf37b5905fe53f1817"
MINTED = "0x4dfe6202bb95d32e047a970508adc5aa995733d4d6878a689d654c190011aba2"


def now():
    return int(time.time())


def matches_checkpoint(block, checkpoint):
    return (isinstance(block, dict) and block.get("number") == hex(checkpoint["height"])
            and block.get("hash") == checkpoint["blockHash"] and block.get("stateRoot") == checkpoint["stateRoot"])


class Probe:
    def __init__(self, role, pin, timestamp, *, certificates=None, resume=None, rotation=None, lock_sha256=None):
        self.role, self.pin, self.timestamp = role, pin, timestamp
        self.certificates = certificates
        self.resume, self.rotation = resume, rotation
        self.lock_sha256 = lock_sha256
        self.last_height = None
        self.last_hash = None
        self.progress = None
        self.first = None
        self.incident = None
        self.current = dict(live=False, ready=False, status="starting")
        self.sampled = 0

    def status(self):
        if time.monotonic() - self.sampled > 20:
            return dict(live=False, ready=False, status="probe_timeout")
        return self.current

    def sample(self, metrics, chain_id, genesis, block, balances, utc, clock, *, contract_digest=None,
               checkpoint_block=None):
        n = metrics["finalized"]
        if not (chain_id == metrics["chain_id"] == self.pin["chainId"]
                and genesis["hash"] == self.pin["genesisHash"] and genesis["stateRoot"] == self.pin["stateRoot"]
                and metrics["phase"] == "pos" and int(block["number"], 16) == n):
            self.incident = "identity_mismatch"
        if self.last_height is not None and (n < self.last_height or n == self.last_height
                                             and block["hash"] != self.last_hash):
            self.incident = "finality_conflict"
        # Info: (20261231 - Luphia) CM-07 Check local evidence on every poll, including after an earlier success.
        confirmed = self.resume is None
        if self.resume is not None and n >= self.resume["height"]:
            anchor = block if n == self.resume["height"] else checkpoint_block
            confirmed = matches_checkpoint(anchor, self.resume)
            if anchor is not None and not confirmed:
                self.incident = "finality_conflict"
        supply, rewards, minted = balances
        if supply != rewards or not 0 <= supply <= minted:
            self.incident = "supply_mismatch"
        if self.last_height is not None and n > self.last_height:
            self.progress = clock
        self.last_height, self.last_hash = n, block["hash"]
        if self.first is None and utc >= self.timestamp:
            self.first = clock
        elapsed = int(clock - (self.progress if self.progress is not None else
                              self.first if self.first is not None else clock))
        before = utc < self.timestamp
        lag = metrics["head"] - n
        # Info: (20270101 - Luphia) CM-03 Other peers and stale sockets cannot satisfy direct quorum.
        direct = metrics.get("direct_peers")
        if self.incident:
            status = self.incident
        elif before:
            status = "waiting_genesis"
        elif elapsed >= 180:
            status = "stalled_critical"
        elif elapsed >= 60:
            status = "stalled"
        elif self.progress is None or n == 0:
            status = "waiting_progress"
        elif not confirmed:
            status = "waiting_checkpoint"
        elif not 0 <= lag <= 2 or metrics["head_age_secs"] >= 60 or metrics["peers"] == 0:
            status = "behind"
        elif type(direct) is not int or not 2 <= direct <= (3 if self.role.startswith("v") else 4):
            status = "insufficient_direct_peers"
        elif self.certificates and contract_digest != self.certificates[1]:
            status = "certificates_mismatch"
        else:
            status = "ready"
        old = self.current.get("status")
        self.current = dict(live=True, ready=status == "ready", status=status, role=self.role, time=utc,
                            chainId=chain_id, genesis=genesis["hash"], height=n, blockHash=block["hash"],
                            stateRoot=block["stateRoot"], supply=str(supply), minted=str(minted),
                            lag=lag, directPeers=direct, stalledSeconds=elapsed)
        if self.rotation:
            self.current["rotationSha256"] = self.rotation
        if self.lock_sha256:
            self.current["releaseSha256"] = self.lock_sha256
        self.sampled = clock
        if status != old:
            print(json.dumps(self.current), flush=True)
        return self.current

    def refresh(self):
        try:
            code, _, body = request(METRICS, "/health", timeout=2)
            require(code == 200, "metrics unavailable")
            metrics = json.loads(body)
            at = hex(metrics["finalized"])
            balances = [int(rpc("eth_getStorageAt", account, key, at), 16)
                        for account, key in [(PROTOCOL, SUPPLY), (REWARDS, "0x0"), (PROTOCOL, MINTED)]]
            digest = code_sha256(rpc("eth_getCode", self.certificates[0], at)) if self.certificates else None
            anchor = None
            if self.resume is not None and metrics["finalized"] > self.resume["height"]:
                anchor = rpc("eth_getBlockByNumber", hex(self.resume["height"]), False)
            self.sample(metrics, int(rpc("eth_chainId"), 16), rpc("eth_getBlockByNumber", "0x0", False),
                        rpc("eth_getBlockByNumber", at, False), balances, now(), time.monotonic(),
                        contract_digest=digest, checkpoint_block=anchor)
        except Exception as exc:
            if self.current.get("status") != "unavailable":
                print(json.dumps(dict(status="unavailable", reason=type(exc).__name__)), flush=True)
            self.current = dict(live=False, ready=False, status="unavailable")
            self.sampled = time.monotonic()


def preflight(binary=BINARY, fixtures=BASE / "fixture"):
    with tempfile.TemporaryDirectory(prefix="verify-public-") as tmp:
        manifest, pin = fixtures / "borg-rehearsal.manifest.json", fixtures / "borg-rehearsal.pin.json"
        expected = json.loads(pin.read_bytes())
        new = Path(tmp) / "genesis.json"
        built = subprocess.run([binary, "mainnet", "build", "--manifest", manifest,
                                "--chain-id", str(expected["chainId"]), "--out", new],
                               check=True, stdout=subprocess.PIPE, timeout=45)
        require(json.loads(built.stdout) == expected, "rehearsal rebuild mismatch")
        subprocess.run([binary, "mainnet", "verify", "--manifest", manifest, "--pin", pin,
                        "--genesis", new], check=True, stdout=subprocess.DEVNULL, timeout=45)
        return {"live": True, "ready": False, "status": "verified_public_fixture"}


def command(data, role, binary=BINARY, *, certificates=None):
    require(role in ROLES, "invalid role")
    public = data / "public"
    keys = data / "keys"
    node = data / "node"
    args = [binary, "--seal", keys / "password.seal", "validator", "--manifest", public / "manifest.json",
            "--genesis", public / "genesis.json", "--release-pin", public / "pin.json",
            "--node-key", keys / "peer.json", "--datadir", node, "--p2p-port", "4720",
            "--rpc", f"127.0.0.1:{RPC}", "--metrics", f"127.0.0.1:{METRICS}", "--role"]
    if role.startswith("v"):
        args.extend([role, "--key", keys / "bls.json", "--account-key", keys / "account.json",
                     "--beacon-share-file", keys / "beacon.json"])
    else:
        require({p.name for p in keys.iterdir()} == {"peer.json", "password.seal"}, "unexpected gateway keys")
        args.extend(["gateway", "--gateway", f"127.0.0.1:{EXPLORER}", "--explorer", "--archive",
                     "--explorer-network", public / "network.json"])
        if certificates is not None:
            args.extend(["--certificates", certificates])
        geo = data / "geo" / "dbip-country-lite.csv.gz"
        if geo.is_file():
            args.extend(["--geoip", geo])
    return args


def deployment_role(env):
    require(env.get("CALOUD_ENV") == "production", "only production environments may run a pinned release")
    role = env.get("BORG_ROLE")
    require(role in ROLES, "invalid role")
    require(hexdigest(env.get("CALOUD_COMMIT"), 40), "unresolved deployment commit")
    require(hexdigest(env.get("BORG_IMAGE_SHA256")), "unresolved image digest")
    return role


def prepare_volume(env, data, network):
    role = deployment_role(env)
    require(network in ("rehearsal", "mainnet") and "BORG_LOCK_SHA256" not in env,
            "preparation cannot use a release lock")
    require(data.is_dir() and not data.is_symlink() and data.stat().st_uid == os.geteuid()
            and data.stat().st_mode & 0o077 == 0, "need a private, owned data volume")
    marker = data / "prepared.json"
    record = dict(role=role, network=network, prepareCommit=env["CALOUD_COMMIT"], image=env["BORG_IMAGE_SHA256"])
    dirs = ("keys", "public")
    if not any(data.iterdir()):
        for name in dirs:
            (data / name).mkdir(mode=0o700)
        with marker.open("x", encoding="utf-8") as out:
            json.dump(record, out, sort_keys=True)
    else:
        require({p.name for p in data.iterdir()} == {*dirs, marker.name}
                and not marker.is_symlink() and marker.is_file() and strict(marker.read_bytes()) == record,
                "volume is not empty or belongs to another preparation")
        for name in dirs:
            path = data / name
            require(not path.is_symlink() and path.is_dir() and not any(path.iterdir())
                    and path.stat().st_uid == os.geteuid() and path.stat().st_mode & 0o077 == 0,
                    "volume already provisioned or unsafe")
    return dict(live=True, ready=False, status="prepared", role=role, network=network)


def check_inputs(env, data, binary):
    role = deployment_role(env)
    require(hexdigest(env.get("BORG_LOCK_SHA256")), "unresolved release digest")
    public = data / "public"
    lock = read_lock(public / "release.json", env["BORG_LOCK_SHA256"])
    require(isinstance(lock, dict) and lock.get("image") == IMAGE + env["BORG_IMAGE_SHA256"], "different image")
    marker = data / "prepared.json"
    require(not marker.is_symlink(), "invalid preparation marker")
    if marker.exists():
        require(marker.is_file(), "invalid preparation marker")
        record = strict(marker.read_bytes())
        require(isinstance(record, dict) and set(record) == {"role", "network", "prepareCommit", "image"}
                and hexdigest(record["prepareCommit"], 40) and hexdigest(record["image"]),
                "invalid preparation marker")
        require(record["role"] == role and record["network"] == lock["network"],
                "volume prepared for another role or network")
    approval_path = data / "approved.json"
    require(approval_path.is_file() and not approval_path.is_symlink(), "missing or linked approval")
    approval = strict(approval_path.read_bytes())
    require(approval == {"role": role, "commit": env["CALOUD_COMMIT"], "lockSha256": env["BORG_LOCK_SHA256"]},
            "volume does not authorize this role and deployed commit")
    manifest = verify(binary, public, lock, node=data / "node")
    return lock, manifest


def service(env, data=DATA, binary=BINARY, listen=("0.0.0.0", 8080), fixtures=BASE / "fixture", *, prepare=None):
    if env.get("CALOUD_ENV") == "verify":
        state = preflight(binary, fixtures)
        return Edge(listen, lambda: state), None, None
    if prepare is not None:
        state = prepare_volume(env, data, prepare)
        return Edge(listen, lambda: state), None, None
    lock, manifest = check_inputs(env, data, binary)
    role = env["BORG_ROLE"]
    gateway = role.startswith("gw-")
    certificates = None
    if gateway and "certificates" in lock:
        certificates = (lock["certificates"], lock["certificatesCodeSha256"])
    probe = Probe(role, lock["pin"], manifest["timestamp"], certificates=certificates,
                  resume=lock.get("resumeAfterRotation"), rotation=lock.get("rotationSha256"),
                  lock_sha256=env["BORG_LOCK_SHA256"])
    public = {"/genesis/" + name: (data / "public" / name).read_bytes()
              for name in ("manifest.json", "genesis.json", "pin.json")}
    args = command(data, role, binary, certificates=lock.get("certificates"))
    # Info: (20261231 - Luphia) CM-07 A closed rehearsal also suppresses the protocol sidecar on validators.
    if empty_rehearsal(lock):
        args.append("--no-transactions")
    if "rotationSha256" in lock:
        args.extend(["--rotation", data / "public" / "rotation.json",
                     "--rotation-sha256", "0x" + lock["rotationSha256"]])
    host = None
    if gateway and "rehearsalOrigins" in lock:
        host = https_host(lock["rehearsalOrigins"][role])
    edge = Edge(listen, probe.status, gateway, lock["txEnabled"], public,
                stop_file=data / "stop-transactions", rehearsal_host=host,
                private=lock["network"] == "rehearsal" and host is None)
    # Info: (20261220 - Luphia) No password variable, interactive prompt or plaintext fallback.
    try:
        child = subprocess.Popen(args, stdin=subprocess.DEVNULL,
                                 env={"PATH": os.defpath, "RUST_LOG": "info", "BORG_CALOUD_SEAL": "1"})
    except Exception:
        edge.server_close()
        raise
    return edge, child, probe


# Info: (20261229 - Luphia) CM-07 Check a disposable challenge, never read the signing password.
def tpm_challenge(op, payload):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as sock:
        sock.settimeout(8)
        sock.connect("/run/caloud-tpm/broker.sock")
        sock.sendall(op + b" " + payload.hex().encode() + b"\n")
        with sock.makefile("rb") as stream:
            reply = stream.readline(16386)
    require(reply.endswith(b"\n") and 1 < len(reply) <= 16385, "TPM broker unavailable")
    return bytes.fromhex(reply.decode("ascii"))


# Info: (20261231 - Luphia) CM-07 Require a host fence before opening a production volume.
def claim_sandbox():
    nonce = os.urandom(32)
    require(hmac.compare_digest(tpm_challenge(b"L", nonce), nonce), "TPM sandbox not exclusive")


def check_authorization(challenge, sealed):
    require(hmac.compare_digest(tpm_challenge(b"U", sealed), challenge), "TPM authorization lost")


def main():
    if sys.argv[1:] == ["live"]:
        require(request(8080, "/live", timeout=3)[0] == 200, "not live")
        return
    args = sys.argv[1:]
    require(not args or len(args) == 2 and args[0] == "prepare" and args[1] in ("mainnet", "rehearsal"),
            "unexpected arguments")
    stop = threading.Event()
    for sig in (signal.SIGINT, signal.SIGTERM):
        signal.signal(sig, lambda *_: stop.set())
    monitored = not args and os.environ.get("CALOUD_ENV") == "production"
    if monitored:
        claim_sandbox()
        challenge = os.urandom(32)
        sealed = tpm_challenge(b"S", challenge)
        check_authorization(challenge, sealed)
        next_check = time.monotonic() + 10
    edge, child, probe = service(os.environ, prepare=args[1] if args else None)
    handler = threading.Thread(target=edge.serve_forever, daemon=True)
    handler.start()
    try:
        while not stop.is_set():
            if child:
                require(child.poll() is None, "node stopped")
                edge.submissions_allowed()
                if monitored and time.monotonic() >= next_check:
                    check_authorization(challenge, sealed)
                    next_check = time.monotonic() + 10
                probe.refresh()
            stop.wait(5)
    finally:
        edge.shutdown()
        edge.server_close()
        if child and child.poll() is None:
            child.send_signal(signal.SIGINT)
            child.wait(timeout=40)


if __name__ == "__main__":
    main()

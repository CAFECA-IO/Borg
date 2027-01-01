#!/usr/bin/env python3
# Info: (20261220 - Luphia) Render six reviewable Caloud project roots. No platform calls or keys.
import argparse
import hashlib
import ipaddress
import json
from pathlib import Path
import re
import subprocess
import shutil
from uuid import UUID
from gateway import strict

ROOT = Path(__file__).resolve().parent
ROLES = ("v1", "v2", "v3", "v4", "gw-a", "gw-b")
IMAGE = "ghcr.io/cafeca-io/borg-mainnet@sha256:"
DRAFT_DIGEST = "${BORG_IMAGE_SHA256:?render_an_approved_release}"
DRAFT_LOCK = "${BORG_LOCK_SHA256:?render_an_approved_release}"
FIXTURE_CHAINS = (99432001, 99432002)
GATEWAYS = ROLES[4:]


def require(value, message):
    if not value:
        raise ValueError(message)


def sha(path):
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def hexdigest(value, length=64):
    return isinstance(value, str) and bool(re.fullmatch(f"[0-9a-f]{{{length}}}", value)) and len(set(value)) > 1


def is_address(value):
    return (isinstance(value, str) and re.fullmatch(r"0x[0-9a-fA-F]{40}", value) is not None
            and int(value, 16) != 0)


def is_word(value):
    return isinstance(value, str) and value.startswith("0x") and hexdigest(value[2:])


def https_host(origin):
    # Info: (20261231 - Luphia) CM-04 The origin is a canonical DNS name on port 443, never a URL prefix.
    require(isinstance(origin, str) and origin.startswith("https://"), "expected HTTPS origin")
    host = origin[8:]
    labels = host.split(".")
    require(len(host) <= 253 and len(labels) >= 2 and not labels[-1].isdigit()
            and all(re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", s) for s in labels),
            "expected a lowercase DNS origin without credentials, port or path")
    return host


def empty_rehearsal(lock):
    return lock["network"] == "rehearsal" and lock["pin"]["chainId"] == 99432002 and not lock["txEnabled"]


def code_sha256(code):
    require(isinstance(code, str) and re.fullmatch(r"0x(?:[0-9a-fA-F]{2})*", code),
            "invalid runtime bytecode")
    return hashlib.sha256(bytes.fromhex(code[2:])).hexdigest() if code != "0x" else None


def validate(lock):
    keys = {"version", "network", "releaseTag", "sourceCommit", "image", "binarySha256",
            "manifestSha256", "networkSha256", "pin", "reviewers", "approvalRecordSha256", "txEnabled"}
    certificates = {"certificates", "certificatesCodeSha256"}
    options = {"rotationSha256", "resumeAfterRotation", "rehearsalOrigins"}
    require(isinstance(lock, dict) and set(lock) - options in (keys, keys | certificates)
            and type(lock["version"]) is int and lock["version"] == 1, "unexpected release schema")
    if "certificates" in lock:
        require(is_address(lock["certificates"]) and hexdigest(lock["certificatesCodeSha256"]),
                "invalid certificates contract or code digest")
    require(lock["network"] in ("mainnet", "rehearsal"), "invalid network")
    require(type(lock["txEnabled"]) is bool, "transaction permission must be explicit")
    require(isinstance(lock["releaseTag"], str)
            and re.fullmatch(r"borg-(?:mainnet|rehearsal)-[a-zA-Z0-9._-]{1,90}", lock["releaseTag"])
            and lock["releaseTag"].startswith("borg-" + lock["network"] + "-"), "invalid protected release tag")
    require(hexdigest(lock["sourceCommit"], 40), "missing source SHA")
    require(isinstance(lock["image"], str) and lock["image"].startswith(IMAGE)
            and hexdigest(lock["image"][len(IMAGE):]), "expected image digest")
    for k in ("binarySha256", "manifestSha256", "networkSha256", "approvalRecordSha256"):
        require(hexdigest(lock[k]), "missing " + k)
    reviewers = lock["reviewers"]
    require(isinstance(reviewers, list) and len(reviewers) == 2
            and all(isinstance(x, str) and x.strip() for x in reviewers)
            and reviewers[0].strip().casefold() != reviewers[1].strip().casefold(), "two reviewers required")
    pin = lock["pin"]
    require(isinstance(pin, dict) and set(pin) == {"chainId", "genesisHash", "stateRoot", "sha256"}
            and type(pin["chainId"]) is int and 1 < pin["chainId"] < 2 ** 53, "invalid pin")
    # Info: (20261228 - Luphia) The independent observer also validates the lock without running the genesis builder.
    require(pin["chainId"] not in (1337, 8017, 8018, 28221, 28222, 31337), "reserved chain")
    if lock["network"] == "mainnet":
        require(pin["chainId"] not in FIXTURE_CHAINS, "rehearsal chain")
    for k in ("genesisHash", "stateRoot", "sha256"):
        require(is_word(pin[k]), "invalid " + k)
    if "rehearsalOrigins" in lock:
        origins = lock["rehearsalOrigins"]
        require(lock["network"] == "rehearsal" and pin["chainId"] not in FIXTURE_CHAINS
                and isinstance(origins, dict) and set(origins) == set(GATEWAYS)
                and len({https_host(origin) for origin in origins.values()}) == 2,
                "need a dedicated rehearsal chain and two different HTTPS gateways")
    if "rotationSha256" in lock:
        require(hexdigest(lock["rotationSha256"]), "invalid rotation digest")
    # Info: (20261231 - Luphia) CM-07 A normal write approval cannot also authorize the initial handoff.
    require(("resumeAfterRotation" in lock) == ("rotationSha256" in lock and lock["txEnabled"]),
            "resume approval required only for a rotated release accepting transactions")
    if "resumeAfterRotation" in lock:
        resume = lock["resumeAfterRotation"]
        require(pin["chainId"] not in FIXTURE_CHAINS and isinstance(resume, dict)
                and set(resume) == {"closedLockSha256", "height", "blockHash", "stateRoot"}
                and hexdigest(resume["closedLockSha256"])
                and type(resume["height"]) is int and 0 < resume["height"] < 2 ** 64
                and is_word(resume["blockHash"]) and is_word(resume["stateRoot"]),
                "invalid post-rotation checkpoint or fixture chain")
    return lock


def read_lock(path, expected):
    require(not path.is_symlink() and path.is_file() and path.stat().st_size <= 64 * 1024,
            "invalid or linked release lock")
    raw = path.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == expected, "release digest mismatch")
    return validate(strict(raw))


def check_rotation_files(files, lock):
    rotation = files / "rotation.json"
    require(not rotation.is_symlink(), "linked rotation certificate")
    if "rotationSha256" not in lock:
        require(not rotation.exists(), "unapproved rotation certificate")
        return
    require(rotation.is_file() and rotation.stat().st_size <= 2_200_000, "invalid rotation file")
    raw = rotation.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == lock["rotationSha256"], "rotation digest mismatch")
    certificate = strict(raw)
    proposal = certificate.get("proposal") if isinstance(certificate, dict) else None
    require(isinstance(proposal, dict) and type(proposal.get("height")) is int and 0 < proposal["height"] < 2 ** 64,
            "invalid rotation boundary")
    if "resumeAfterRotation" not in lock:
        return proposal["height"]
    resume = lock["resumeAfterRotation"]
    closed = read_lock(files / "rotation-closed.json", resume["closedLockSha256"])
    # Info: (20261231 - Luphia) Keep the whole reviewed deployment fixed across the write-only transition.
    expected = dict(closed, txEnabled=True, resumeAfterRotation=resume,
                    **{k: lock[k] for k in ("releaseTag", "reviewers", "approvalRecordSha256")})
    require(not closed["txEnabled"] and expected == lock
            and closed["releaseTag"] != lock["releaseTag"]
            and closed["approvalRecordSha256"] != lock["approvalRecordSha256"],
            "resume requires the matching closed release and a fresh review")
    require(proposal["height"] < resume["height"], "checkpoint must follow the rotation")
    return proposal["height"]


def inspect_rotation(binary, files, lock):
    checked = subprocess.run([binary, "bootstrap", "inspect-rotation", "--manifest", files / "manifest.json",
                              "--genesis", files / "genesis.json", "--release-pin", files / "pin.json",
                              "--rotation", files / "rotation.json", "--rotation-sha256",
                              "0x" + lock["rotationSha256"]], check=True, stdout=subprocess.PIPE, timeout=45)
    result = strict(checked.stdout)
    require(isinstance(result, dict) and is_word(result.get("digest"))
            and type(result.get("height")) is int and result["height"] > 0, "invalid rotation inspection")
    return result


def check_public_peers(bootnodes):
    require(isinstance(bootnodes, list) and len(bootnodes) == 4, "need four QUIC bootnodes")
    ips = set()
    for bootnode in bootnodes:
        match = re.fullmatch(r"/ip4/([0-9.]+)/udp/4720/quic-v1/p2p/[a-zA-Z0-9]+", bootnode)
        require(match, "expected QUIC/4720")
        ip = ipaddress.IPv4Address(match[1])
        require(ip.is_global and not ip.is_multicast and ip not in ips, "need four distinct public IPv4s")
        ips.add(ip)


def verify(binary, files, lock, *, node=None):
    validate(lock)
    boundary = check_rotation_files(files, lock)
    manifest = files / "manifest.json"
    genesis = files / "genesis.json"
    pin = files / "pin.json"
    require(sha(binary) == lock["binarySha256"], "binary mismatch")
    require(sha(manifest) == lock["manifestSha256"], "manifest mismatch")
    require(sha(genesis) == lock["pin"]["sha256"][2:], "genesis mismatch")
    require(sha(files / "network.json") == lock["networkSha256"], "observer or network mismatch")
    network = strict((files / "network.json").read_bytes())
    require(isinstance(network, dict)
            and set(network) <= {"name", "chainId", "genesisHash", "observer"}
            and network.get("name") == lock["network"]
            and type(network.get("chainId")) is int and network["chainId"] == lock["pin"]["chainId"]
            and network.get("genesisHash") == lock["pin"]["genesisHash"], "wrong explorer profile")
    if "observer" in network:
        observer = network["observer"]
        require(is_address(observer), "invalid observer")
    expected = strict(pin.read_bytes())
    require(expected == lock["pin"], "pin mismatch")
    rebuilt = subprocess.run([binary, "mainnet", "verify", "--manifest", manifest, "--genesis", genesis,
                              "--pin", pin], check=True, stdout=subprocess.PIPE, timeout=45)
    require(json.loads(rebuilt.stdout) == expected, "rebuild mismatch")
    release = strict(manifest.read_bytes())
    rotation = inspect_rotation(binary, files, lock) if "rotationSha256" in lock else None
    if rotation:
        require(boundary == rotation["height"], "rotation height mismatch")
    if lock["network"] == "mainnet" or "rehearsalOrigins" in lock:
        check_public_peers(release["bootnodes"])
        if rotation:
            check_public_peers(rotation["bootnodes"])
    if node is not None:
        require(not node.is_symlink(), "linked node directory")
        marker = node / "rotation.pin"
        require(not marker.is_symlink(), "linked rotation pin")
        if marker.exists() or "resumeAfterRotation" in lock:
            require(rotation and marker.is_file() and marker.stat().st_size == 32
                    and marker.read_bytes() == bytes.fromhex(rotation["digest"][2:]),
                    "missing or conflicting installed rotation")
        policy = node / "no-transactions.pin"
        require(not policy.is_symlink() and (empty_rehearsal(lock) or not policy.exists()),
                "transaction-free volume cannot change mode")
    return release


# Info: (20270101 - Luphia) CM-01 Keep NET-2 and the rendered production limits together.
def service_limits(role, short_shared=False):
    require(role in ROLES, "unknown role")
    return (500 if role in GATEWAYS or short_shared else 750), 1024


def templates(role, image=DRAFT_DIGEST, digest=DRAFT_LOCK, *, prepare=None, isolated=False, shared=False,
              full_rehearsal=False):
    require(role in ROLES, "unknown role")
    require(not full_rehearsal or (isolated and prepare in (None, "rehearsal")),
            "full rehearsal requires an isolated network")
    if prepare is None:
        require((image, digest) == (DRAFT_DIGEST, DRAFT_LOCK) or hexdigest(image) and hexdigest(digest),
                "incomplete release lock")
        command = ""
        approval = f'      BORG_LOCK_SHA256: "{digest}"\n'
    else:
        require(prepare in ("rehearsal", "mainnet") and hexdigest(image) and digest == DRAFT_LOCK,
                "preparation needs a pinned image and no release lock")
        command = f'    command: ["prepare", "{prepare}"]\n'
        approval = ""
    volume = "chain-" + role
    short = isolated and not full_rehearsal
    private = prepare is not None or role not in GATEWAYS or short
    cpu_millis, memory = service_limits(role, short and shared)
    cpus = cpu_millis / 1000
    # Info: (20261228 - Luphia) Runner may stop a rendered project without deployment variables. Only runtime authorizes startup.
    compose = f"""# Info: (20261220 - Luphia) Keep this volume local to the Caloud environment.
x-caloud-tpm: required
x-caloud-http: {"private" if private else "ready"}
services:
  node:
    image: "{IMAGE}{image}"
{command}    restart: unless-stopped
    stop_grace_period: 60s
    mem_limit: {memory // 1024}g
    cpus: {cpus}
    environment:
      CALOUD_ENV: "${{CALOUD_ENV:-}}"
      CALOUD_COMMIT: "${{CALOUD_COMMIT:-}}"
      BORG_ROLE: "{role}"
{approval}      BORG_IMAGE_SHA256: "{image}"
    expose: ["8080"]
    volumes: ["{volume}:/data"]
    healthcheck:
      test: ["CMD", "python3", "/opt/borg/runtime.py", "live"]
      interval: 15s
      timeout: 5s
      retries: 3
      start_period: 90s
volumes:
  {volume}: {{}}
"""
    smoke = """# Info: (20261220 - Luphia) The verification process rebuilds public inputs without starting a signer.
smoke: ["/live", "/preflight"]
"""
    # Info: (20261228 - Luphia) CM-05. Drafts must never be auto-discovered as runnable projects.
    suffix = ".example" if image == DRAFT_DIGEST else ""
    return {"compose.yml" + suffix: compose, "verify.yml" + suffix: smoke}


# Info: (20261229 - Luphia) CM-01. Require explicit placement in the release CLI.
def placement(rows):
    require(isinstance(rows, dict) and set(rows) == set(ROLES), "need six runner assignments")
    require(all(isinstance(v, str) and str(UUID(v)) == v and UUID(v).int for v in rows.values()),
            "expected canonical runner UUIDs")
    for group in (ROLES[:4], ROLES[4:]):
        require(len({rows[r] for r in group}) == len(group), "shared runner in role group")
    return rows


def render(root, image, digest=DRAFT_LOCK, *, prepare=None, runners=None, isolated=False, full_rehearsal=False):
    require(hexdigest(image), "render requires a pinned image")
    # Info: (20261231 - Luphia) CM-01 Reserve a verification slot only on shared rehearsal hosts.
    isolated = isolated or prepare == "rehearsal"
    shared = set()
    if runners is not None:
        placement(runners)
        shared = {runners[r] for r in ROLES[4:]}
    plans = {role: templates(role, image, digest, prepare=prepare, isolated=isolated, full_rehearsal=full_rehearsal,
                             shared=bool(runners and runners[role] in shared)) for role in ROLES}
    if runners is not None:
        for role, files in plans.items():
            files["compose.yml"] = f"x-caloud-runner: {runners[role]}\n" + files["compose.yml"]
    require(not any((root / role).exists() or (root / role).is_symlink() for role in ROLES),
            "refusing to overwrite role directory")
    for role, files in plans.items():
        d = root / role / ".caloud"
        d.mkdir(parents=True, exist_ok=True)
        for name, text in files.items():
            with (d / name).open("x", encoding="utf-8") as out:
                out.write(text)


def publish(out, image, digest=DRAFT_LOCK, *, prepare=None, runners=None, isolated=False, full_rehearsal=False):
    out.mkdir(parents=True, exist_ok=False)
    try:
        render(out, image, digest, prepare=prepare, runners=runners, isolated=isolated, full_rehearsal=full_rehearsal)
    except BaseException:
        # Info: (20261228 - Luphia) CM-05. Only remove the fresh output owned by this invocation.
        shutil.rmtree(out)
        raise


def admit_release(sheet, digest, bootnodes):
    require(sheet.get("releaseSha256") == digest, "NET-2 release mismatch")
    check_public_peers(bootnodes)
    require([sheet["nodes"][role]["publicIPv4"] for role in ROLES[:4]]
            == [address.split("/")[2] for address in bootnodes], "NET-2 address mismatch")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--public-dir", type=Path)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--lock-sha256")
    parser.add_argument("--prepare", choices=("rehearsal", "mainnet"),
                        help="render a non-signing preparation stage for empty volumes")
    parser.add_argument("--full-rehearsal", action="store_true",
                        help="use full CPU only for --prepare rehearsal, never publish a route")
    parser.add_argument("--image-sha256")
    parser.add_argument("--runners", type=Path, required=True)
    parser.add_argument("--resources", type=Path, help="approved NET-2 worksheet for mainnet")
    parser.add_argument("--evidence-dir", type=Path, help="independent operational evidence")
    args = parser.parse_args()
    if args.full_rehearsal and args.prepare != "rehearsal":
        parser.error("--full-rehearsal is only for --prepare rehearsal; use locked rehearsalOrigins for deployment")
    runners = placement(strict(args.runners.read_bytes()))
    def admit(preparing):
        from resources import assess
        require(args.resources, "mainnet requires NET-2 placement")
        sheet = strict(args.resources.read_bytes())
        require(assess(sheet, args.evidence_dir, preparing=preparing)["complete"], "NET-2 admission failed")
        require({k: row["runner"] for k, row in sheet["nodes"].items()} == runners,
                "NET-2 runner mismatch")
        return sheet

    if args.prepare:
        if args.prepare == "mainnet":
            admit(True)
        if (not hexdigest(args.image_sha256)
                or any(v is not None for v in (args.public_dir, args.binary, args.lock_sha256))):
            parser.error("--prepare requires --image-sha256 and no release inputs")
        publish(args.out, args.image_sha256, prepare=args.prepare, runners=runners, full_rehearsal=args.full_rehearsal)
        return
    if not (args.public_dir and args.binary and args.lock_sha256) or args.image_sha256 is not None:
        parser.error("release requires --public-dir, --binary and --lock-sha256")
    lockfile = args.public_dir / "release.json"
    lock = read_lock(lockfile, args.lock_sha256)
    binary = args.binary.resolve(strict=True)
    manifest = verify(binary, args.public_dir, lock)
    if lock["network"] == "mainnet":
        active = (inspect_rotation(binary, args.public_dir, lock)
                  if "rotationSha256" in lock else manifest)
        admit_release(admit(False), args.lock_sha256, active["bootnodes"])
    publish(args.out, lock["image"][len(IMAGE):], args.lock_sha256, runners=runners,
            isolated=lock["network"] == "rehearsal", full_rehearsal="rehearsalOrigins" in lock)


if __name__ == "__main__":
    main()

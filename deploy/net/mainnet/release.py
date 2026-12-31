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


def code_sha256(code):
    require(isinstance(code, str) and re.fullmatch(r"0x(?:[0-9a-fA-F]{2})*", code),
            "invalid runtime bytecode")
    return hashlib.sha256(bytes.fromhex(code[2:])).hexdigest() if code != "0x" else None


def validate(lock):
    keys = {"version", "network", "releaseTag", "sourceCommit", "image", "binarySha256",
            "manifestSha256", "networkSha256", "pin", "reviewers", "approvalRecordSha256", "txEnabled"}
    certificates = {"certificates", "certificatesCodeSha256"}
    if isinstance(lock,dict) and "rotationSha256" in lock:
        require(hexdigest(lock["rotationSha256"]) and lock.get("txEnabled") is False,
                "rotation must be pinned with transactions disabled")
        keys.add("rotationSha256")
    require(isinstance(lock, dict) and set(lock) in (keys, keys | certificates)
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
        require(pin["chainId"] not in (99432001, 99432002), "rehearsal chain")
    for k in ("genesisHash", "stateRoot", "sha256"):
        require(isinstance(pin[k], str) and pin[k].startswith("0x") and hexdigest(pin[k][2:]), "invalid " + k)
    return lock


def read_lock(path, expected):
    raw = path.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == expected, "release digest mismatch")
    return validate(strict(raw))


def verify(binary, files, lock):
    validate(lock)
    rotation = files / "rotation.json"
    require(not rotation.is_symlink(), "linked rotation certificate")
    if "rotationSha256" in lock:
        require(rotation.is_file() and rotation.stat().st_size <= 2_200_000
                and sha(rotation) == lock["rotationSha256"], "rotation digest mismatch")
    else:
        require(not rotation.exists(), "unapproved rotation certificate")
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
    if lock["network"] == "mainnet":
        ips = set()
        for bootnode in release["bootnodes"]:
            match = re.fullmatch(r"/ip4/([0-9.]+)/udp/4720/quic-v1/p2p/[a-zA-Z0-9]+", bootnode)
            require(match, "expected QUIC/4720")
            ip = ipaddress.IPv4Address(match[1])
            require(ip.is_global and not ip.is_multicast and ip not in ips, "need four distinct public IPv4s")
            ips.add(ip)
    return release


def templates(role, image=DRAFT_DIGEST, digest=DRAFT_LOCK, *, prepare=None, isolated=False, shared=False):
    require(role in ROLES, "unknown role")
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
    # Info: (20261228 - Luphia) Runner may stop a rendered project without deployment variables. Only runtime authorizes startup.
    compose = f"""# Info: (20261220 - Luphia) Keep this volume local to the Caloud environment.
x-caloud-tpm: required
x-caloud-http: {"private" if prepare or isolated or role.startswith("v") else "ready"}
services:
  node:
    image: "{IMAGE}{image}"
{command}    restart: unless-stopped
    stop_grace_period: 60s
    mem_limit: 1g
    cpus: {0.75 if role.startswith("v") and not (isolated and shared) else 0.5}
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


def render(root, image, digest=DRAFT_LOCK, *, prepare=None, runners=None, isolated=False):
    require(hexdigest(image), "render requires a pinned image")
    # Info: (20261231 - Luphia) CM-01 Reserve a verification slot only on shared rehearsal hosts.
    isolated = isolated or prepare == "rehearsal"
    shared = set()
    if runners is not None:
        placement(runners)
        shared = {runners[r] for r in ROLES[4:]}
    plans = {role: templates(role, image, digest, prepare=prepare, isolated=isolated,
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


def publish(out, image, digest=DRAFT_LOCK, *, prepare=None, runners=None, isolated=False):
    out.mkdir(parents=True, exist_ok=False)
    try:
        render(out, image, digest, prepare=prepare, runners=runners, isolated=isolated)
    except BaseException:
        # Info: (20261228 - Luphia) CM-05. Only remove the fresh output owned by this invocation.
        shutil.rmtree(out)
        raise


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--public-dir", type=Path)
    parser.add_argument("--binary", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--lock-sha256")
    parser.add_argument("--prepare", choices=("rehearsal", "mainnet"),
                        help="render a non-signing preparation stage for empty volumes")
    parser.add_argument("--image-sha256")
    parser.add_argument("--runners", type=Path, required=True)
    args = parser.parse_args()
    runners = placement(strict(args.runners.read_bytes()))
    if args.prepare:
        if (not hexdigest(args.image_sha256)
                or any(v is not None for v in (args.public_dir, args.binary, args.lock_sha256))):
            parser.error("--prepare requires --image-sha256 and no release inputs")
        publish(args.out, args.image_sha256, prepare=args.prepare, runners=runners)
        return
    if not (args.public_dir and args.binary and args.lock_sha256) or args.image_sha256 is not None:
        parser.error("release requires --public-dir, --binary and --lock-sha256")
    lockfile = args.public_dir / "release.json"
    lock = read_lock(lockfile, args.lock_sha256)
    verify(args.binary.resolve(strict=True), args.public_dir, lock)
    publish(args.out, lock["image"][len(IMAGE):], args.lock_sha256, runners=runners, isolated=lock["network"] == "rehearsal")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
# Info: (20261220 - Luphia) Render six reviewable Caloud project roots. No platform calls or keys.
import argparse
import hashlib
import ipaddress
import json
from pathlib import Path
import re
import subprocess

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


def validate(lock):
    keys = {"version", "network", "releaseTag", "sourceCommit", "image", "binarySha256",
            "manifestSha256", "networkSha256", "pin", "reviewers", "approvalRecordSha256", "txEnabled"}
    require(set(lock) == keys and lock["version"] == 1, "unexpected release schema")
    require(lock["network"] in {"mainnet", "rehearsal"}, "invalid network")
    require(type(lock["txEnabled"]) is bool, "transaction permission must be explicit")
    require(re.fullmatch(r"borg-(?:mainnet|rehearsal)-[a-zA-Z0-9._-]{1,90}", lock["releaseTag"])
            and lock["releaseTag"].startswith("borg-" + lock["network"] + "-"), "invalid protected release tag")
    require(hexdigest(lock["sourceCommit"], 40), "missing source SHA")
    require(lock["image"].startswith(IMAGE) and hexdigest(lock["image"][len(IMAGE):]), "expected image digest")
    for k in ("binarySha256", "manifestSha256", "networkSha256", "approvalRecordSha256"):
        require(hexdigest(lock[k]), "missing " + k)
    reviewers = lock["reviewers"]
    require(isinstance(reviewers, list) and len(reviewers) == 2
            and all(isinstance(x, str) and x.strip() for x in reviewers)
            and reviewers[0].strip().casefold() != reviewers[1].strip().casefold(), "two reviewers required")
    pin = lock["pin"]
    require(set(pin) == {"chainId", "genesisHash", "stateRoot", "sha256"}
            and type(pin["chainId"]) is int and 1 < pin["chainId"] < 2 ** 53, "invalid pin")
    for k in ("genesisHash", "stateRoot", "sha256"):
        require(pin[k].startswith("0x") and hexdigest(pin[k][2:]), "invalid " + k)
    return lock


def verify(binary, files, lock):
    validate(lock)
    manifest = files / "manifest.json"
    genesis = files / "genesis.json"
    pin = files / "pin.json"
    require(sha(binary) == lock["binarySha256"], "binary mismatch")
    require(sha(manifest) == lock["manifestSha256"], "manifest mismatch")
    require(sha(genesis) == lock["pin"]["sha256"][2:], "genesis mismatch")
    require(sha(files / "network.json") == lock["networkSha256"], "observer or network mismatch")
    network = json.loads((files / "network.json").read_bytes())
    require(isinstance(network, dict)
            and set(network) <= {"name", "chainId", "genesisHash", "observer"}
            and network.get("name") == lock["network"]
            and type(network.get("chainId")) is int and network["chainId"] == lock["pin"]["chainId"]
            and network.get("genesisHash") == lock["pin"]["genesisHash"], "wrong explorer profile")
    if "observer" in network:
        observer = network["observer"]
        require(isinstance(observer, str) and re.fullmatch(r"0x[0-9a-fA-F]{40}", observer)
                and int(observer, 16) != 0, "invalid observer")
    expected = json.loads(pin.read_bytes())
    require(expected == lock["pin"], "pin mismatch")
    rebuilt = subprocess.run([binary, "mainnet", "verify", "--manifest", manifest, "--genesis", genesis,
                              "--pin", pin], check=True, stdout=subprocess.PIPE, timeout=45)
    require(json.loads(rebuilt.stdout) == expected, "rebuild mismatch")
    release = json.loads(manifest.read_bytes())
    if lock["network"] == "mainnet":
        require(expected["chainId"] not in (99432001, 99432002), "rehearsal chain")
        ips = set()
        for address in release["bootnodes"]:
            match = re.fullmatch(r"/ip4/([0-9.]+)/udp/4720/quic-v1/p2p/[a-zA-Z0-9]+", address)
            require(match, "expected QUIC/4720")
            ip = ipaddress.IPv4Address(match[1])
            require(ip.is_global and not ip.is_multicast and ip not in ips, "need four distinct public IPv4s")
            ips.add(ip)
    return release


def templates(role, image=DRAFT_DIGEST, digest=DRAFT_LOCK):
    require(role in ROLES, "unknown role")
    require((image, digest) == (DRAFT_DIGEST, DRAFT_LOCK) or hexdigest(image) and hexdigest(digest),
            "incomplete release lock")
    volume = "chain-" + role
    compose = f"""# Info: (20261220 - Luphia) Keep this volume local to the Caloud environment.
services:
  node:
    image: "{IMAGE}{image}"
    restart: unless-stopped
    stop_grace_period: 60s
    environment:
      CALOUD_ENV: "${{CALOUD_ENV:?Caloud_environment_required}}"
      CALOUD_COMMIT: "${{CALOUD_COMMIT:?Caloud_commit_required}}"
      BORG_ROLE: "{role}"
      BORG_LOCK_SHA256: "{digest}"
      BORG_IMAGE_SHA256: "{image}"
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
    return {"compose.yml": compose, "verify.yml": smoke}


def render(root, image=DRAFT_DIGEST, digest=DRAFT_LOCK):
    for role in ROLES:
        d = root / role / ".caloud"
        d.mkdir(parents=True, exist_ok=True)
        for name, text in templates(role, image, digest).items():
            with (d / name).open("x", encoding="utf-8") as out:
                out.write(text)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--public-dir", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--lock-sha256", required=True)
    args = parser.parse_args()
    lockfile = args.public_dir / "release.json"
    require(sha(lockfile) == args.lock_sha256, "approval fingerprint mismatch")
    lock = json.loads(lockfile.read_bytes())
    verify(args.binary.resolve(strict=True), args.public_dir, lock)
    args.out.mkdir(parents=True, exist_ok=False)
    render(args.out, lock["image"][len(IMAGE):], args.lock_sha256)


if __name__ == "__main__":
    main()

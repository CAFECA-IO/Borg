#!/usr/bin/env python3
"""Renames the Boltchain fork to BorgChain, completely (owner decisions 2026-12-05,
docs/decisions/2026-12-05-borgchain.md). Run from `chain/`; idempotent.

- The chain and its packages: Boltchain/boltchain/BOLTCHAIN -> BorgChain/borgchain/BORGCHAIN,
  `bolt-<x>` / `bolt_<x>` crates -> `borgchain-<x>` / `borgchain_<x>`, the node binary
  `borgchain`. Wire names too: domain-separation tags (`borgchain/vote/v2`…), signed texts,
  p2p topics (`/borgchain/<chain id>/…`), RPC methods (`borgchain_*`), metrics (`borgchain_*`),
  environment variables (`BORGCHAIN_*`), the vault and art tags and files.
- The native token BOLT is nanite: `BOLT` -> `NANITE` in code, "nanite" in text; `…Bolt` /
  `…_bolt` / `…_BOLT` names -> `…Nanite` / `…_nanite` / `…_NANITE`; WBOLT -> WNANITE.
- The PoW function RandomBOLT -> RandomBORG.

Not touched: `third_party/`, `UPSTREAM.md`, `PATCHES.md`, `patches/`, links to the upstream
project (CAFECA-IO/Boltchain), base64 data (images), binary files.
Changing wire names, tags and the contracts needs a new genesis: the old network cannot follow.
"""
import os, re, sys

SKIP_DIRS = {"target", "third_party", ".git", "node_modules"}
SKIP_FILES = {"UPSTREAM.md", "PATCHES.md", "rename-borgchain.py", "Cargo.lock"}
TEXT_EXT = (".rs", ".sol", ".md", ".html", ".js", ".mjs", ".ts", ".sh", ".nix", ".yml", ".yaml",
            ".toml", ".json", ".txt", ".service", ".svg", ".css")
CODE_EXT = (".rs", ".sol", ".js", ".mjs", ".ts", ".html")
KEEP = [r"CAFECA-IO/Boltchain", r"github\.com/cafeca/boltchain", r"data:[a-z/+]+;base64,[A-Za-z0-9+/=]+"]

def protect(s):
    keep = {}
    def sub(m):
        tok = f"\x00K{len(keep)}\x00"
        keep[tok] = m.group(0)
        return tok
    for k in KEEP:
        s = re.sub(k, sub, s)
    return s, keep

def restore(s, keep):
    for tok, k in keep.items():
        s = s.replace(tok, k)
    return s

def token_word(line, code):
    """Standalone BOLT: an identifier in code, the word 'nanite' in strings, comments and text."""
    out, i = [], 0
    for m in re.finditer(r"\bBOLT\b", line):
        before = line[:m.start()]
        in_text = not code
        if code:
            stripped = re.sub(r'\\.', '', before)
            quotes = stripped.count('"') + stripped.count('`')
            in_text = quotes % 2 == 1 or "//" in before or before.lstrip().startswith(("*", "///", "#"))
        out.append(line[i:m.start()])
        out.append("nanite" if in_text else "NANITE")
        i = m.end()
    out.append(line[i:])
    return "".join(out)

def rename(s, code):
    s, keep = protect(s)
    s = re.sub(r"\b([Rr]andom)BOLT\b", r"\1BORG", s)
    s = re.sub(r"\b([Rr]andom)Bolt\b", r"\1Borg", s)
    s = s.replace("randombolt", "randomborg")
    s = s.replace("BOLTCHAIN", "BORGCHAIN").replace("Boltchain", "BorgChain").replace("boltchain", "borgchain")
    for a, b in [("bolt-vault", "borgchain-vault"), ("bolt_vault", "borgchain_vault"),
                 ("bolt-art", "borgchain-art"), ("bolt_art", "borgchain_art"),
                 ("BoltPrecompiles", "BorgPrecompiles"), ("BoltVerify", "BorgChainVerify"),
                 ("/bolt/", "/borgchain/"), ("WBOLT", "WNANITE"), ("wbolt", "wnanite")]:
        s = s.replace(a, b)
    s = re.sub(r"\bBOLT_(?=[A-Z*])", "BORGCHAIN_", s)         # Info: (20261219 - Luphia) environment variables
    s = s.replace("\\nbolt_", "\\nborgchain_")                  # Info: (20261219 - Luphia) metrics text after a newline
    s = re.sub(r"\bbolt_(?=[A-Za-z{*])", "borgchain_", s)      # Info: (20261219 - Luphia) RPC methods, metrics, crates
    s = re.sub(r"_bolt_", "_nanite_", s)
    s = re.sub(r"\bbolt(?=[A-Z][a-z])", "nanite", s)              # Info: (20261219 - Luphia) boltFmt -> naniteFmt
    s = s.replace('"bolt_"', '"borgchain_"')
    s = re.sub(r"_BOLT\b", "_NANITE", s)
    s = re.sub(r"_bolt\b", "_nanite", s)
    s = re.sub(r"([a-z0-9])Bolt\b", r"\1Nanite", s)
    s = re.sub(r"\bbolts\b", "nanite", s)
    s = "\n".join(token_word(l, code) for l in s.split("\n"))
    s = re.sub(r"\bBolt\b", "BorgChain", s)
    s = re.sub(r"\bbolt\b", "nanite", s)
    return restore(s, keep)

FILE_RENAMES = [
    ("crates/node/src/explorer/vault/bolt_vault.js", "crates/node/src/explorer/vault/borgchain_vault.js"),
    ("crates/node/src/explorer/vault/bolt_vault_bg.wasm", "crates/node/src/explorer/vault/borgchain_vault_bg.wasm"),
    ("deploy/testnet/boltchain.service", "deploy/testnet/borgchain.service"),
    ("crates/pow/src/randombolt.rs", "crates/pow/src/randomborg.rs"),
]

changed = []
for root, dirs, files in os.walk("."):
    dirs[:] = [d for d in dirs if d not in SKIP_DIRS]
    if root.startswith("./patches"):
        continue
    for f in files:
        p = os.path.join(root, f)
        if f in SKIP_FILES or not (f.endswith(TEXT_EXT) or f == "Dockerfile"):
            continue
        try:
            s = open(p, encoding="utf-8").read()
        except UnicodeDecodeError:
            continue
        t = rename(s, f.endswith(CODE_EXT))
        if t != s:
            open(p, "w", encoding="utf-8").write(t)
            changed.append(p)
for a, b in FILE_RENAMES:
    if os.path.exists(a) and not os.path.exists(b):
        os.rename(a, b)
        changed.append(f"{a} -> {b}")
print("\n".join(sorted(changed)))
print(f"{len(changed)} files", file=sys.stderr)

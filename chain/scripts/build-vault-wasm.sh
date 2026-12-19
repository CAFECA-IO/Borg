#!/bin/sh
# Info: (20261219 - Luphia) Rebuilds borgchain-vault for the explorer's compute page (crates/node/src/explorer/vault/).
# Info: (20261219 - Luphia) Needs the wasm32-unknown-unknown target and wasm-bindgen-cli at the version in Cargo.lock.
set -e
cd "$(dirname "$0")/.."
cargo build -p borgchain-vault --release --target wasm32-unknown-unknown --features wasm
# Info: (20261219 - Luphia) --out-name keeps the file names the explorer serves (borgchain_vault.js, borgchain_vault_bg.wasm).
wasm-bindgen --target web --no-typescript --out-name borgchain_vault --out-dir crates/node/src/explorer/vault \
  target/wasm32-unknown-unknown/release/borgchain_vault.wasm
ls -l crates/node/src/explorer/vault

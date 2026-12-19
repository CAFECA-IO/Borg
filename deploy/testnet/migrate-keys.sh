#!/bin/sh
# Info: (20261219 - Luphia) 把這台機器的測試網金鑰改成 keystore，密碼封存在本機 TPM（PLAN §11.5）。
# Info: (20261219 - Luphia)   migrate-keys.sh                 建立 keys/password.seal 與各 keystore（明文檔保留）
# Info: (20261219 - Luphia)   migrate-keys.sh --remove-plain  節點以 keystore 正常運作後，刪除明文金鑰檔
# Info: (20261219 - Luphia) 需要 borg 使用者能讀寫 /dev/tpmrm0（tss 群組）。
set -e
cd ~/borgnet
B=bin/borg-chain
S="--seal keys/password.seal"
if [ "$1" = "--remove-plain" ]; then
  for k in keys/bls-*.ks.json; do
    p=${k%.ks.json}.json
    [ -f "$p" ] && shred -u "$p"
  done
  [ -f keys/account.json ] && [ -f keys/account.key ] && shred -u keys/account.key
  [ -f keys/beacon.json ] && for f in keys/beacon-share keys/share-* keys/beacon-deal.json; do [ -f "$f" ] && shred -u "$f"; done
  for n in platform issuer; do [ -f keys/$n.json ] && [ -f keys/$n.key ] && shred -u keys/$n.key; done
  ls -l keys
  exit 0
fi
[ -f keys/password.seal ] || $B seal-password --out keys/password.seal
for k in keys/bls-*.json; do
  case $k in *.ks.json) continue;; esac
  o=${k%.json}.ks.json
  [ -f "$o" ] || $B $S keys encrypt --key "$k" --out "$o"
done
[ -f keys/account.json ] || $B $S encrypt-key --in keys/account.key --out keys/account.json
[ -f keys/beacon-share ] && [ ! -f keys/beacon.json ] && $B $S encrypt-key --in keys/beacon-share --out keys/beacon.json --beacon
for n in platform issuer; do
  [ -f keys/$n.key ] && [ ! -f keys/$n.json ] && $B $S encrypt-key --in keys/$n.key --out keys/$n.json
done
chmod 600 keys/node.key
ls -l keys

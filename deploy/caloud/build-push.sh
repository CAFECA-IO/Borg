#!/bin/sh
# Info: (20261219 - Luphia) 建立並推送 Caloud 用的映像（linux/amd64）。執行檔與創世檔要先放進 node/、drone/（見 README.md）。
# Info: (20261219 - Luphia) 用法：先 `docker login ghcr.io`（GitHub 帳號、權杖要有 write:packages），再 ./build-push.sh [標籤]
# Info: (20261219 - Luphia) 只換 drone 時：ONLY=drone ./build-push.sh c048（node/ 不必有執行檔與創世檔）
# Info: (20261219 - Luphia) 推送後到 GitHub 的 Packages 把 borg-node、borg-drone 設成 Public，Caloud 才拉得到。
set -e
TAG=${1:-c045}
REPO=${REPO:-ghcr.io/cafeca-io}
cd "$(dirname "$0")"
ONLY=${ONLY:-}
NODE="node/borg-chain node/genesis.json node/bootnodes.txt node/dbip-country-lite.csv.gz"
DRONE="drone/droned drone/borg drone/tool drone/git-remote-borg"
case "$ONLY" in node) FILES=$NODE ;; drone) FILES=$DRONE ;; *) FILES="$NODE $DRONE" ;; esac
for f in $FILES; do
  [ -f "$f" ] || { echo "missing $f"; exit 1; }
done
# Info: (20261219 - Luphia) drone 重算 token 數用的模型 tokenizer（repo 的 assets/tokenizer/qwen35）
if [ "$ONLY" != node ]; then
  rm -rf drone/tokenizer && mkdir -p drone/tokenizer && cp ../../assets/tokenizer/qwen35/* drone/tokenizer/
fi
[ "$ONLY" = drone ] || docker buildx build --platform linux/amd64 -t "$REPO/borg-node:$TAG" node --push
[ "$ONLY" = node ] || docker buildx build --platform linux/amd64 -t "$REPO/borg-drone:$TAG" drone --push
echo "pushed $TAG (${ONLY:-node and drone})"

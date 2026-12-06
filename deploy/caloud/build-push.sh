#!/bin/sh
# 建立並推送 Caloud 用的映像（linux/amd64）。執行檔與創世檔要先放進 node/、drone/（見 README.md）。
# 用法：先 `docker login ghcr.io`（GitHub 帳號、權杖要有 write:packages），再 ./build-push.sh [標籤]
# 推送後到 GitHub 的 Packages 把 borg-node、borg-drone 設成 Public，Caloud 才拉得到。
set -e
TAG=${1:-c045}
REPO=${REPO:-ghcr.io/cafeca-io}
cd "$(dirname "$0")"
for f in node/borg-chain node/genesis.json node/bootnodes.txt drone/droned drone/borg drone/tool drone/git-remote-borg; do
  [ -f "$f" ] || { echo "missing $f"; exit 1; }
done
docker buildx build --platform linux/amd64 -t "$REPO/borg-node:$TAG" node --push
docker buildx build --platform linux/amd64 -t "$REPO/borg-drone:$TAG" drone --push
echo "pushed $REPO/borg-node:$TAG and $REPO/borg-drone:$TAG"

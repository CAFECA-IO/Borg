#!/bin/sh
# Info: (20261219 - Luphia) 建立並推送節點映像（linux/amd64）。先把 linux x86_64 的執行檔放進這個目錄：
# Info: (20261219 - Luphia)   cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31 -p borg-locutus --bin locutusd --example mock_backend
# Info: (20261219 - Luphia)   cp target/x86_64-unknown-linux-gnu/release/locutusd deploy/locutus/
# Info: (20261219 - Luphia)   cp target/x86_64-unknown-linux-gnu/release/examples/mock_backend deploy/locutus/mock-backend
# Info: (20261219 - Luphia) 用法：先 `docker login ghcr.io`（GitHub 帳號、權杖要有 write:packages），再 ./build-push.sh [標籤]
# Info: (20261219 - Luphia) 換 Strata 的版本：STRATA_IMAGE=ghcr.io/niko1221/strata:<版本>-cuda13@sha256:<摘要> ./build-push.sh <新標籤>
# Info: (20261219 - Luphia) 推送後到 GitHub 的 Packages 把 borg-locutus 設成 Public，Caloud 才拉得到。
set -e
TAG=${1:-l007}
REPO=${REPO:-ghcr.io/cafeca-io}
cd "$(dirname "$0")"
REV=$(git rev-parse --verify HEAD)
for f in locutusd mock-backend; do
  [ -f "$f" ] || { echo "missing $f"; exit 1; }
done
set -- --platform linux/amd64 --build-arg LOCUTUS_TAG="$TAG" --build-arg LOCUTUS_REV="$REV" -t "$REPO/borg-locutus:$TAG"
[ -z "${STRATA_IMAGE:-}" ] || set -- "$@" --build-arg STRATA_IMAGE="$STRATA_IMAGE"
docker buildx build "$@" . --push
echo "pushed $REPO/borg-locutus:$TAG"

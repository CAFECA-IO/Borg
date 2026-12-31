#!/bin/sh
# Info: (20261219 - Luphia) 建立並推送節點映像（linux/amd64）。先把 linux x86_64 的執行檔放進這個目錄：
# Info: (20261219 - Luphia)   cargo zigbuild --release --target x86_64-unknown-linux-gnu.2.31 -p borg-locutus --bin locutusd --example mock_backend
# Info: (20261219 - Luphia)   cp target/x86_64-unknown-linux-gnu/release/locutusd deploy/locutus/
# Info: (20261219 - Luphia)   cp target/x86_64-unknown-linux-gnu/release/examples/mock_backend deploy/locutus/mock-backend
# Info: (20261219 - Luphia) 用法：先 `docker login ghcr.io`（GitHub 帳號、權杖要有 write:packages），再 ./build-push.sh [標籤]
# Info: (20261219 - Luphia) 換 Strata 的版本：STRATA_IMAGE=ghcr.io/niko1221/strata:<版本>-cuda13@sha256:<摘要> ./build-push.sh <新標籤>
# Info: (20261219 - Luphia) 推送後到 GitHub 的 Packages 把 borg-locutus 設成 Public，Caloud 才拉得到。
set -e
TAG=${1:-l009}
REPO=${REPO:-ghcr.io/cafeca-io}
cd "$(dirname "$0")"
REV=$(git rev-parse --verify HEAD)
files=locutusd
if [ "$TAG" != l010 ]; then files="locutusd mock-backend"; fi
for f in $files; do
  [ -f "$f" ] || { echo "missing $f"; exit 1; }
done
set -- --platform linux/amd64 --build-arg LOCUTUS_TAG="$TAG" --build-arg LOCUTUS_REV="$REV" -t "$REPO/borg-locutus:$TAG"
[ -z "${STRATA_IMAGE:-}" ] || set -- "$@" --build-arg STRATA_IMAGE="$STRATA_IMAGE"
# Info: (20261226 - Luphia) 可重用本機已核對的封裝，無快取時由 Dockerfile 下載固定版本。
cache=../../target/locutus/qwen-0.1.94
# Info: (20261231 - Luphia) l010 使用官方內附的 DeepSeek 引擎，不載入舊版 Qwen 套件。
if [ "$TAG" = l010 ]; then
  set -- "$@" -f Dockerfile.deepseek
elif [ -f "$cache/qwen.tar.gz" ]; then
  if command -v sha256sum >/dev/null 2>&1; then
    digest=$(sha256sum "$cache/qwen.tar.gz")
  else
    digest=$(shasum -a 256 "$cache/qwen.tar.gz")
  fi
  if [ "${digest%% *}" = "80857f3009a51ae515d605a5e7c7d200246c5d2b5669547b8d017c656a12c324" ]; then
    set -- "$@" --build-context "engine=$cache"
  else
    echo "locutus: ignoring invalid Qwen archive cache" >&2
  fi
fi
docker buildx build "$@" . --push
echo "pushed $REPO/borg-locutus:$TAG"

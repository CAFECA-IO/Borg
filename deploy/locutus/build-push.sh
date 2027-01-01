#!/bin/sh
# Info: (20270101 - Luphia) 從倉庫根目錄編譯 DeepSeek 節點。舊版 Qwen 另需 mock-backend，詳見 README。
# Info: (20270101 - Luphia)   cargo zigbuild --locked --release --target x86_64-unknown-linux-gnu.2.31 -p borg-locutus --bin locutusd
# Info: (20270101 - Luphia)   install -m 0755 target/x86_64-unknown-linux-gnu/release/locutusd deploy/locutus/locutusd
# Info: (20261219 - Luphia) 用法：先 `docker login ghcr.io`（GitHub 帳號、權杖要有 write:packages），再 ./build-push.sh [標籤]
# Info: (20261219 - Luphia) 換 Strata 的版本：STRATA_IMAGE=ghcr.io/niko1221/strata:<版本>-cuda13@sha256:<摘要> ./build-push.sh <新標籤>
# Info: (20261219 - Luphia) 推送後到 GitHub 的 Packages 把 borg-locutus 設成 Public，Caloud 才拉得到。
set -e
TAG=${1:-l013}
REPO=${REPO:-ghcr.io/cafeca-io}
cd "$(dirname "$0")"
REV=$(git rev-parse --verify HEAD)
# Info: (20270101 - Luphia) DeepSeek 單獨封裝，不得誤用 Qwen 或測試後端。
case "$TAG" in
  l010|l011|l012|l013) files=locutusd; dockerfile=Dockerfile.deepseek ;;
  *) files="locutusd mock-backend"; dockerfile=Dockerfile ;;
esac
for f in $files; do
  [ -f "$f" ] || { echo "missing $f"; exit 1; }
done
set -- --platform linux/amd64 --build-arg LOCUTUS_TAG="$TAG" --build-arg LOCUTUS_REV="$REV" -t "$REPO/borg-locutus:$TAG"
[ -z "${STRATA_IMAGE:-}" ] || set -- "$@" --build-arg STRATA_IMAGE="$STRATA_IMAGE"
# Info: (20261226 - Luphia) 可重用本機已核對的封裝，無快取時由 Dockerfile 下載固定版本。
cache=../../target/locutus/qwen-0.1.94
if [ "$dockerfile" = Dockerfile.deepseek ]; then
  set -- "$@" -f "$dockerfile"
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

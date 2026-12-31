#!/bin/sh
# Info: (20261219 - Luphia) 供應平台的 Locutus 節點（locutusd＋後端）的啟動流程。設定全部來自環境變數（README.md）：
# Info: (20261219 - Luphia)   LOCUTUS_HUB                 集線器位址（ws:// 或 wss://），必填
# Info: (20261219 - Luphia)   LOCUTUS_HUB_NAME            集線器自稱的名稱；不設的話是 LOCUTUS_HUB 的主機名稱，名稱不符時節點不簽
# Info: (20261219 - Luphia)   LOCUTUS_MODEL               模型預設檔 id（presets/<id>.sh），必填
# Info: (20261219 - Luphia)   LOCUTUS_KEYSTORE_PASSWORD   節點金鑰 keystore 的密碼（至少 16 個字元），必填；只交給 locutusd
# Info: (20261219 - Luphia)   LOCUTUS_SLOTS（2）、LOCUTUS_CONTEXT（262144）、LOCUTUS_VRAM_MB、LOCUTUS_REASONING（low）、
# Info: (20261219 - Luphia)   LOCUTUS_TIMEOUT_S（1800）、LOCUTUS_STOP_GRACE_S（30）
# Info: (20261219 - Luphia)   LOCUTUS_PIN=1               只下載並印出各檔案的 sha256（填預設檔用），不啟動
# Info: (20261219 - Luphia) 狀態都在 LOCUTUS_DATA（/data）：node/（key.json、meter.json、locutus.toml）、models/<預設檔>/，以及後端自己的資料。
# Info: (20261219 - Luphia) 以 root 啟動時（Strata 的映像需要 root 用 GPU 與鎖定記憶體），locutusd 改以使用者 locutus 執行。
set -eu
DATA=${LOCUTUS_DATA:-/data}
PRESETS=${LOCUTUS_PRESETS:-/opt/locutus/presets}
BACKEND_URL=http://127.0.0.1:8080/v1
die() { echo "locutus: $*" >&2; exit 1; }
# Info: (20261219 - Luphia) 健康檢查看這個檔案（healthcheck.sh）：setup 期間（下載、核對、產生金鑰）與載入模型期間都算正常
rm -f /tmp/locutusd.pid /tmp/backend.pid /tmp/locutus.ready
echo setup > /tmp/locutus.phase
num() { case "$2" in ''|*[!0-9]*) die "$1 must be a number, got '$2'" ;; esac; }

HUB=${LOCUTUS_HUB:-}; MODEL=${LOCUTUS_MODEL:-}
[ -n "$HUB" ] || die "LOCUTUS_HUB is required"
[ -n "$MODEL" ] || die "LOCUTUS_MODEL is required"
case "$HUB" in ws://*|wss://*) ;; *) die "LOCUTUS_HUB must start with ws:// or wss://" ;; esac
case "$HUB${LOCUTUS_HUB_NAME:-}" in *[!A-Za-z0-9:/._?=\&%~+-]*) die "LOCUTUS_HUB or LOCUTUS_HUB_NAME has characters that are not allowed" ;; esac
case "$MODEL" in *[!a-z0-9._-]*|.*) die "LOCUTUS_MODEL '$MODEL' is not a preset id" ;; esac
SLOTS=${LOCUTUS_SLOTS:-2}; CONTEXT=${LOCUTUS_CONTEXT:-262144}
REASONING=${LOCUTUS_REASONING:-low}; TIMEOUT=${LOCUTUS_TIMEOUT_S:-1800}; GRACE=${LOCUTUS_STOP_GRACE_S:-30}
num LOCUTUS_SLOTS "$SLOTS"; num LOCUTUS_CONTEXT "$CONTEXT"; num LOCUTUS_TIMEOUT_S "$TIMEOUT"; num LOCUTUS_STOP_GRACE_S "$GRACE"
[ "$SLOTS" -ge 1 ] || die "LOCUTUS_SLOTS must be at least 1"
case "$REASONING" in none|low|medium|high) ;; *) die "LOCUTUS_REASONING must be none, low, medium or high" ;; esac

# Info: (20261219 - Luphia) 預設檔：不在清單就失敗，不自動換別的
[ -f "$PRESETS/$MODEL.sh" ] || die "no preset '$MODEL' (have: $(ls "$PRESETS" | sed 's/\.sh$//' | tr '\n' ' '))"
PRESET_MODEL_DIR="$DATA/models/$MODEL"; PRESET_FILES=""; PRESET_VISION=false; PRESET_MAX_CONTEXT=0; PRESET_MIN_VRAM_MB=0; PRESET_READY_MATCH=""
. "$PRESETS/$MODEL.sh"
case "$PRESET_READY_MATCH" in *\'*) die "preset $MODEL: PRESET_READY_MATCH must not contain a single quote" ;; esac
[ "$PRESET_MAX_CONTEXT" -eq 0 ] || [ "$CONTEXT" -le "$PRESET_MAX_CONTEXT" ] \
  || die "LOCUTUS_CONTEXT $CONTEXT is more than $MODEL supports ($PRESET_MAX_CONTEXT)"

# Info: (20261219 - Luphia) 顯示記憶體上限：LOCUTUS_VRAM_MB → CALOUD_GPU_MEMORY_MB → 整張卡
CARD_MB=""
if command -v nvidia-smi >/dev/null 2>&1; then
  CARD_MB=$(nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits 2>/dev/null | head -1 | tr -dc 0-9) || CARD_MB=""
fi
VRAM_MB=${LOCUTUS_VRAM_MB:-${CALOUD_GPU_MEMORY_MB:-$CARD_MB}}
if [ "$PRESET_MIN_VRAM_MB" -gt 0 ]; then
  [ -n "$VRAM_MB" ] || die "$MODEL needs a GPU: no LOCUTUS_VRAM_MB, no CALOUD_GPU_MEMORY_MB and nvidia-smi shows no card"
  num LOCUTUS_VRAM_MB "$VRAM_MB"
  [ "$VRAM_MB" -ge "$PRESET_MIN_VRAM_MB" ] \
    || die "$MODEL needs $PRESET_MIN_VRAM_MB MB of GPU memory, the limit is $VRAM_MB MB (no automatic downgrade)"
  echo "locutus: GPU reservation $VRAM_MB MiB (card ${CARD_MB:-unknown} MiB)"
  # Info: (20270101 - Luphia) dsv41 自行決定顯存使用量，禁止以部分卡配額啟動。排程容量可略高於驅動可見值。
  if [ "$MODEL" = deepseek-v4.1-flash-1214 ]; then
    allocation=${CALOUD_GPU_MEMORY_MB:-$VRAM_MB}
    num CALOUD_GPU_MEMORY_MB "$allocation"
    [ -n "$CARD_MB" ] && [ "$CARD_MB" -gt 0 ] || die "cannot verify exclusive GPU reservation"
    [ "$allocation" -ge "$CARD_MB" ] && [ "$VRAM_MB" -ge "$CARD_MB" ] \
      || die "DeepSeek requires an exclusive GPU: remove x-caloud.gpu_memory and partial LOCUTUS_VRAM_MB"
  fi
fi

# Info: (20261219 - Luphia) 權重：不在 volume 才下載（可續傳），核對 sha256；模型的 sha256 是檔案清單的雜湊（README.md）
# Info: (20261231 - Luphia) 新版 Strata 會搬移舊版模型目錄，直接使用目的地以避免重複下載。節點金鑰留在原處。
mkdir -p "$PRESET_MODEL_DIR"
# Info: (20261226 - Luphia) 先以固定清單計算版本，實際權重全部通過校驗後才啟動後端。
phase() {
  [ -n "${LOCUTUS_STARTUP_FILE:-}" ] || return 0
  printf '%s\n' "$1" > "$LOCUTUS_STARTUP_FILE.next"
  mv "$LOCUTUS_STARTUP_FILE.next" "$LOCUTUS_STARTUP_FILE"
}
prepare_files() {
  if command -v preset_check_space >/dev/null 2>&1; then preset_check_space; fi
  OLDIFS=$IFS; IFS='
'
  for line in $PRESET_FILES; do
    IFS=$OLDIFS
    # shellcheck disable=SC2086
    set -- $line
    name=$1; want=$2; url=$3; f="$PRESET_MODEL_DIR/$name"
    case "$name" in */*|.*) die "preset $MODEL: bad file name '$name'" ;; esac
    if [ ! -f "$f" ]; then
      phase weights_download
      echo "locutus: downloading $name"
      curl -fL --retry 5 --retry-delay 10 -C - -o "$f.part" "$url" || die "download of $name failed (it resumes on the next start)"
      mv "$f.part" "$f"
    fi
    phase weights_verify
    got=$(sha256sum "$f" | cut -d' ' -f1)
    if [ "${LOCUTUS_PIN:-}" = 1 ]; then
      echo "$name $got $url"
    elif [ "$want" = TODO ]; then
      die "preset $MODEL: no sha256 pinned for $name yet (run once with LOCUTUS_PIN=1 and fill presets/$MODEL.sh)"
    elif [ "$got" != "$want" ]; then
      die "$f: sha256 is $got, expected $want; not starting (delete the file to download it again)"
    fi

    IFS='
'
  done
  IFS=$OLDIFS
}
unset LOCUTUS_STARTUP_FILE
if [ "${LOCUTUS_PIN:-}" = 1 ]; then prepare_files; exit 0; fi
MANIFEST=$(printf '%s\n' "$PRESET_FILES" | awk 'NF { print $1, $2 }')
if [ -n "$MANIFEST" ]; then
  MODEL_SHA=$(printf '%s\n' "$MANIFEST" | LC_ALL=C sort | sha256sum | cut -d' ' -f1)
else
  MODEL_SHA=$(printf %s "$MODEL" | sha256sum | cut -d' ' -f1)   # Info: (20261219 - Luphia) 沒有檔案的預設檔（mock）
fi

# Info: (20261219 - Luphia) locutusd 的身分：root 啟動而且有使用者 locutus 時降權，節點的檔案歸它
NODE_DIR="$DATA/node"
mkdir -p "$NODE_DIR"
AS=""
if [ "$(id -u)" = 0 ] && id locutus >/dev/null 2>&1 && command -v setpriv >/dev/null 2>&1; then
  chown -R locutus "$NODE_DIR"
  AS="setpriv --reuid locutus --regid $(id -g locutus) --init-groups"
fi
# Info: (20261219 - Luphia) 後端的金鑰：每次啟動隨機產生，只有後端與 locutusd 知道
BACKEND_KEY=$(od -An -N24 -tx1 /dev/urandom | tr -d ' \n')
( umask 077; printf %s "$BACKEND_KEY" > /tmp/backend.key )

# Info: (20261219 - Luphia) 節點金鑰：v3 keystore；第一次啟動產生。密碼只在這個環境變數裡，不寫進任何檔案
pw=${LOCUTUS_KEYSTORE_PASSWORD:-}
[ "${#pw}" -ge 16 ] || die "LOCUTUS_KEYSTORE_PASSWORD is required (at least 16 characters)"
unset pw
{
  echo 'key_file = "key.json"'
  echo 'password_env = "LOCUTUS_KEYSTORE_PASSWORD"'
  echo 'listen = []'
  echo "model = \"$MODEL\""
  echo "model_sha256 = \"$MODEL_SHA\""
  echo "backend_url = \"$BACKEND_URL\""
  echo "backend_model = \"${PRESET_BACKEND_MODEL:-$MODEL}\""
  echo "reasoning_effort = \"$REASONING\""
  echo "vision = $PRESET_VISION"
  echo 'meter_file = "meter.json"'
  echo "timeout_s = $TIMEOUT"
  echo '[platform]'
  echo "url = \"$HUB\""
  [ -z "${LOCUTUS_HUB_NAME:-}" ] || echo "hub = \"$LOCUTUS_HUB_NAME\""
  echo "slots = $SLOTS"
  echo "context = $CONTEXT"
  echo 'formats = ["openai", "anthropic"]'
  echo 'wait_ready = true'
  # Info: (20261219 - Luphia) TOML 的單引號字串不解讀內容，值裡可以有雙引號（例如 "id"）
  [ -z "$PRESET_READY_MATCH" ] || echo "ready_match = '$PRESET_READY_MATCH'"
  echo "stop_grace_s = $GRACE"
} > "$NODE_DIR/locutus.toml"
# Info: (20261219 - Luphia) 每次啟動都印出節點地址：管理者要把它登錄到平台後臺
ADDR=$($AS locutusd init --config "$NODE_DIR/locutus.toml") || die "could not create or open the node key"
echo "locutus: node $(echo "$ADDR" | sed -n 's/^address //p') (register this address with the platform)"
echo "locutus: model $MODEL sha256 $MODEL_SHA, $SLOTS slot(s), context $CONTEXT"

# Info: (20261226 - Luphia) 啟動階段只回報白名單代碼。引擎使用映像內固定元件，禁止使用線上更新來源。
export SLOTS CONTEXT VRAM_MB CARD_MB DATA MODEL BACKEND_KEY
START_DIR=$(mktemp -d)
chmod 755 "$START_DIR"
export LOCUTUS_STARTUP_FILE="$START_DIR/stage"
phase weights_verify
export LOCUTUS_SCHEMA=0
unset LOCUTUS_ENGINE_VERSION
if [ "$MODEL" = qwen4-35b-a3b ] || [ "$MODEL" = deepseek-v4.1-flash-1214 ]; then
  PY=/opt/strata/terminal/python/bin/python3
  set --
  if [ "$MODEL" = deepseek-v4.1-flash-1214 ]; then set -- --deepseek; fi
  export STRATA_COMPONENTS_DIR=/opt/strata/components STRATA_UPDATE_FEED=/opt/locutus/offline
  phase engine_check
  LOCUTUS_ENGINE_VERSION=$("$PY" /opt/locutus/verify-engine.py "$@") || die "unexpected engine for $MODEL"
  "$PY" /opt/locutus/verify-schema.py "$@" || die "Strata schema or tool validation unavailable"
  export LOCUTUS_ENGINE_VERSION LOCUTUS_SCHEMA=1
  echo "locutus: verified $MODEL engine $LOCUTUS_ENGINE_VERSION, JSON Schema self-test passed"
fi
# Info: (20261226 - Luphia) 保留 Strata 的輸出和 PID，從實際啟動事件更新階段，不把日誌傳給平台。
mkfifo "$START_DIR/output"
(
  unset LOCUTUS_KEYSTORE_PASSWORD BACKEND_KEY
  loading=0
  while IFS= read -r line; do
    printf '%s\n' "$line"
    [ -f "$LOCUTUS_STARTUP_FILE" ] || continue
    # Info: (20261227 - Luphia) 引擎準備資料時還會檢查模型檔，僅真正開始啟動引擎才算載入。
    case "$line" in
      *"Starting the engine"*|*"loading the model"*|*"Loading the model"*) phase model_loading; loading=1 ;;
      *) if [ "$loading" = 0 ]; then
           case "$line" in
             *"Downloading the engine"*) phase engine_download ;;
             *"Checking the engine"*|*"Test-starting the engine"*) phase engine_check ;;
             *"Checking that the model files"*|*"checking them:"*|*"Preparing Qwen"*|*"Preparing DeepSeek"*) phase model_prepare ;;
           esac
         fi ;;
    esac
  done
) < "$START_DIR/output" &
(
  unset LOCUTUS_KEYSTORE_PASSWORD
  prepare_files
  phase engine_check
  preset_start
) >"$START_DIR/output" 2>&1 &
BACKEND=$!
LOCUTUS_BACKEND_KEY=$BACKEND_KEY $AS locutusd run --config "$NODE_DIR/locutus.toml" &
NODE=$!
unset BACKEND_KEY
unset LOCUTUS_KEYSTORE_PASSWORD
echo "$NODE" > /tmp/locutusd.pid
echo "$BACKEND" > /tmp/backend.pid
echo run > /tmp/locutus.phase

# Info: (20261219 - Luphia) SIGTERM：locutusd 先收尾（進行中的請求最多等 LOCUTUS_STOP_GRACE_S 秒），再停後端
stop() {
  trap '' TERM INT
  kill -TERM "$NODE" 2>/dev/null || true
  wait "$NODE" 2>/dev/null || true
  kill -TERM "$BACKEND" 2>/dev/null || true
  wait "$BACKEND" 2>/dev/null || true
  exit 0
}
trap stop TERM INT

n=0
while :; do
  sleep 2 & wait $! || true
  if ! kill -0 "$BACKEND" 2>/dev/null; then
    echo "locutus: the backend exited; stopping so the container restarts" >&2
    if command -v preset_on_exit >/dev/null 2>&1; then preset_on_exit >&2 || true; fi
    kill -TERM "$NODE" 2>/dev/null || true; wait "$NODE" 2>/dev/null || true
    exit 1
  fi
  if ! kill -0 "$NODE" 2>/dev/null; then
    echo "locutus: locutusd exited" >&2
    kill -TERM "$BACKEND" 2>/dev/null || true
    exit 1
  fi
  # Info: (20261219 - Luphia) 後端第一次回應時在 log 記一行（就緒仍須通過模型與健康探測）
  if [ ! -f /tmp/locutus.ready ] && curl -fs -m 3 -o /dev/null \
      -H "Authorization: Bearer $(cat /tmp/backend.key 2>/dev/null)" "$BACKEND_URL/models"; then
    rm -f "$LOCUTUS_STARTUP_FILE"
    : > /tmp/locutus.ready
    echo "locutus: backend ready"
  fi
  # Info: (20261219 - Luphia) 每分鐘看一次顯示記憶體有沒有超過上限
  n=$((n + 1))
  if [ $((n % 30)) -eq 0 ] && [ -n "${VRAM_MB:-}" ] && command -v nvidia-smi >/dev/null 2>&1; then
    used=$(nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits 2>/dev/null | head -1 | tr -dc 0-9) || used=""
    if [ -n "$used" ] && [ "$used" -gt "$VRAM_MB" ]; then
      echo "locutus: WARNING GPU card usage $used MiB exceeds reservation $VRAM_MB MiB" >&2
    fi
  fi
done

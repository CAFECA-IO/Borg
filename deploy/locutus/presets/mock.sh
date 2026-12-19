# Info: (20261219 - Luphia) 假的後端（examples/mock_backend.rs）：不需要 GPU、不下載。給平台測試集線器用，不是模型。
PRESET_VISION=false
PRESET_MAX_CONTEXT=1048576
PRESET_MIN_VRAM_MB=0
PRESET_READY_MATCH=loaded
PRESET_FILES=""
preset_start() { export MOCK_API_KEY="$BACKEND_KEY"; exec mock-backend 127.0.0.1:8080; }

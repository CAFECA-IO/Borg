# Info: (20261219 - Luphia) Qwen4-35B-A3B，Strata 的 Ultra 檔（引擎 strata-q4-lite）。
# Info: (20261219 - Luphia) 權重來自 Hugging Face 的 strata-engine/Qwen4-35B-A3B-Strata，固定在 2026-12-10 的版本 7075570a；
# Info: (20261219 - Luphia) sha256 取自 Hugging Face 記錄的 LFS 雜湊，下載後由 entry.sh 核對。合計約 50.2 GB。
# Info: (20261219 - Luphia) - Ultra：28.08 GB，專家權重全部放進顯示記憶體（建議 32 GB 以上的卡）。
# Info: (20261219 - Luphia) - PLE-Q8_0：21.76 GB 的 n-gram 嵌入表，放主機記憶體、不佔顯示記憶體（主機記憶體不夠時改用 11.52 GB 的 PLE-Q4）。
# Info: (20261219 - Luphia) - MTP：0.38 GB 的草稿層，加快輸出、不改變答案。
# Info: (20261219 - Luphia) - tokenizer 的四個檔案（約 13 MB）：MODEL_PATH 指定自己的檔案時，Strata 不會自己下載 tokenizer，
# Info: (20261219 - Luphia)   沒有它就停在「could not be prepared for the engine」（l003 實測）。放在權重旁邊，Strata 會找到並核對它固定的 sha256。
#
# ToDo: (20261219 - Luphia) 尚未在機器上驗證（docs/AIHUB-LOCUTUS-PLAN.md §4.3）：
# Info: (20261219 - Luphia) - MODEL_PATH 指到這個資料夾時 Strata 是否還要另外下載東西（例如 tokenizer）；
# Info: (20261219 - Luphia) - STRATA_SET 的 vram-reserve-mib 是否經 `launch --set` 生效、40 GB 上限下的實際用量；
# Info: (20261219 - Luphia) - CONTEXT 是每個槽位還是合計；PRESET_MIN_VRAM_MB 是估計值。
HF=https://huggingface.co/strata-engine/Qwen4-35B-A3B-Strata/resolve/7075570aadec5c33168c9295521d032bc2b83c48
PRESET_BACKEND_MODEL=qwen4-35b-a3b-ultra  # Info: (20261220 - Luphia) Strata model_key("Ultra")，查詢與推論共用
PRESET_VISION=false          # Info: (20261219 - Luphia) Strata 有 Qwen4 的看圖檔（Vision.strata），驗證後再開
PRESET_MAX_CONTEXT=524288    # Info: (20261219 - Luphia) .strata 檔位的上限
PRESET_MIN_VRAM_MB=30000     # Info: (20261219 - Luphia) 估計：專家 23.27 GiB 加緩衝與上下文
PRESET_READY_MATCH='"id"'    # Info: (20261219 - Luphia) /v1/models 列出模型才算載入完成
# Info: (20261219 - Luphia) 每行：檔名 sha256 網址
PRESET_FILES="Qwen4-35B-A3B-Ultra.strata 63c6473c4e561457590e9b209ad6b0366011a60fdec12f6d74781e2bb2205438 $HF/Qwen4-35B-A3B-Ultra.strata
Qwen4-35B-A3B-PLE-Q8_0.gguf d40e5a44c5859d1a9c215c219feb1108d212898f8f3b74565703e3147d7bbf56 $HF/Qwen4-35B-A3B-PLE-Q8_0.gguf
Qwen4-35B-A3B-MTP.strata a88c15d27b271bb379ff03755c49bea761d5c17ec55ddb0b3ef36e1a3eebcbc2 $HF/Qwen4-35B-A3B-MTP.strata
tokenizer.json acfb8b5f1aefe5b6705cb33f4bd82e0525efcd6c26658f26a15397696983262e $HF/tokenizer/tokenizer.json
tokenizer_config.json 316eca8075beddb07a7b31357de252d0a208b9e550d44ec723459e46c8dafda9 $HF/tokenizer/tokenizer_config.json
chat_template.jinja 33d8fe1cbc49b3320af4afe54b00b9cb14dbf26745e2284fa601bbf46eb958e0 $HF/tokenizer/chat_template.jinja
generation_config.json fd7aeda4b1c5c23c80381ab32a06bde66a1da9a0266a3ae75eff7395c83a09fc $HF/tokenizer/generation_config.json"
# Info: (20261219 - Luphia) 後端結束時 entry.sh 呼叫：印出 Strata 安裝紀錄的結尾（真正的原因只寫在這個檔案裡，不在容器的輸出）
preset_on_exit() {
  f="$DATA/state/strata/launch/docker.setup.log"
  [ -f "$f" ] || return 0
  echo "locutus: last lines of $f:"
  tail -n 60 "$f" | grep -vF -f /tmp/backend.key | sed 's/^/  strata-setup: /'
}
preset_start() {
  # Info: (20261219 - Luphia) 顯示記憶體上限：整張卡扣掉上限，其餘保留不用
  set_args=${LOCUTUS_STRATA_SET:-}
  if [ -n "${CARD_MB:-}" ] && [ -n "${VRAM_MB:-}" ] && [ "$CARD_MB" -gt "$VRAM_MB" ]; then
    set_args="vram-reserve-mib=$((CARD_MB - VRAM_MB)) $set_args"
  fi
  # Info: (20261219 - Luphia) Strata 映像自己的啟動流程（strata launch --no-tui；SIGTERM 時卸載模型、釋出顯示記憶體）。
  # Info: (20261219 - Luphia) 它在容器內聽所有位址，所以一定帶金鑰：這次啟動隨機產生的 BACKEND_KEY。
  export MODEL_PATH="$DATA/models/$MODEL" PARALLEL="$SLOTS" API_KEY="$BACKEND_KEY" STRATA_SET="$set_args"
  export FAMILY=qwen4-35b-a3b MODEL=Ultra VISION=off DRAFTING=auto TUNE=skip PORT=8080
  exec /opt/strata/entrypoint.sh run
}

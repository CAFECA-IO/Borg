# Info: (20261231 - Luphia) Strata 0.2.47 直接載入五個 IQ1_S 分片與 IQ4_NL Engram，第一個分片含 tokenizer。
HF=https://huggingface.co/ISTA-DASLab/DeepSeek-V4.1-Flash-1214-GSQ-RCO-GGUF/resolve/02631ea947c2548e52b520d72a8fe63d43804bf5
PRESET_BACKEND_MODEL=deepseek-v4.1-flash-gsq-rco-iq1_s
PRESET_VISION=false
PRESET_MAX_CONTEXT=1048576
PRESET_MIN_VRAM_MB=12288
PRESET_READY_MATCH='"id"'
PRESET_MODEL_DIR="$DATA/Strata-data/models/$MODEL"
PRESET_FILES="DeepSeek-V4.1-Flash-1214-Engram-IQ4_NL.gguf ddac0174e07f396ddf1933e651b6e595681cadee1bb8719179ccae79fd3c214a $HF/DeepSeek-V4.1-Flash-1214-Engram-IQ4_NL.gguf
DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00001-of-00005.gguf ff517301221edbf118db71da53ac416d99e2b0de1222eab9d75d633e1b44e3f2 $HF/DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00001-of-00005.gguf
DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00002-of-00005.gguf 57b587cdfea6fcb396cd8935a9accc7d696a062d7cf8c90e1861d28b364a806e $HF/DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00002-of-00005.gguf
DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00003-of-00005.gguf 5579211f9f7efe8cbdeac62a7ddf322b614a2600f0dffb8a740be216036e30fe $HF/DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00003-of-00005.gguf
DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00004-of-00005.gguf 888a290b3c3462187c3bd5ea44bc19c90c54f9e8decd8ebe8dad27ce1ec2e564 $HF/DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00004-of-00005.gguf
DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00005-of-00005.gguf d7b32ac2e780d6fe4ccd9785c41d380df6c7b003d7d737f4f72c301152a15db8 $HF/DeepSeek-V4.1-Flash-1214-GSQ-RCO-IQ1_S-00005-of-00005.gguf"

# Info: (20261231 - Luphia) 只計尚未下載的位元組，保留 4 GiB 給 tokenizer、日誌與節點狀態。
preset_check_space() {
  need=214435721541
  for line in $(printf '%s\n' "$PRESET_FILES" | awk '{print $1}'); do
    path="$PRESET_MODEL_DIR/$line"
    if [ -f "$path" ]; then
      need=$((need - $(stat -c %s "$path")))
    elif [ -f "$path.part" ]; then
      need=$((need - $(stat -c %s "$path.part")))
    fi
  done
  free_kib=$(df -Pk "$PRESET_MODEL_DIR" | awk 'END {print $4}')
  required_kib=$(( (need + 1023) / 1024 + 4194304 ))
  [ "$free_kib" -ge "$required_kib" ] || die "DeepSeek requires $required_kib KiB free on /data; found $free_kib KiB"
}

preset_start() {
  export MODEL_PATH="$PRESET_MODEL_DIR" PARALLEL="$SLOTS" API_KEY="$BACKEND_KEY"
  export PRESET=locutus-deepseek-1214 FAMILY=deepseek41 MODEL=GSQ-RCO-IQ1_S
  export VISION=off DRAFTING=off TUNE=skip PORT=8080
  exec /opt/strata/entrypoint.sh run
}

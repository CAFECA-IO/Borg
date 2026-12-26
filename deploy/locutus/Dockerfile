# Info: (20261219 - Luphia) 供應平台的 Locutus 節點：locutusd＋Strata（docs/AIHUB-LOCUTUS-PLAN.md）。
# Info: (20261219 - Luphia) 基底是 Strata 官方的 CUDA 13 映像（引擎、Terminal 與它自己的啟動流程；主機驅動要 580 以上），以摘要固定版本。
# Info: (20261219 - Luphia) 執行檔（locutusd、mock-backend）由 build-push.sh 放進這個目錄；建置階段不碰 GPU。
ARG STRATA_IMAGE=ghcr.io/niko1221/strata:0.2.33-cuda13@sha256:1b6c3a92b298cbb8a5dc1fcbb60c0b949262795d7f2b6ef622c7d2d7e7c582a5
FROM ${STRATA_IMAGE}
ARG LOCUTUS_TAG
ARG LOCUTUS_REV
LABEL org.opencontainers.image.version="$LOCUTUS_TAG" org.opencontainers.image.revision="$LOCUTUS_REV"
ENV LOCUTUS_TAG=$LOCUTUS_TAG LOCUTUS_REV=$LOCUTUS_REV
RUN command -v curl >/dev/null || (apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
  && rm -rf /var/lib/apt/lists/*)
COPY locutusd mock-backend /usr/local/bin/
COPY entry.sh healthcheck.sh /opt/locutus/
COPY presets /opt/locutus/presets
# Info: (20261219 - Luphia) Strata 的映像以 root 執行（GPU 裝置與鎖定記憶體）；locutusd 由 entry.sh 降為使用者 locutus
RUN chmod +x /usr/local/bin/locutusd /usr/local/bin/mock-backend /opt/locutus/entry.sh /opt/locutus/healthcheck.sh \
  && useradd --uid 10001 --create-home locutus
VOLUME /data
# Info: (20261219 - Luphia) 存活檢查：下載與載入期間也是 healthy（healthcheck.sh）；就緒看節點有沒有連上集線器
HEALTHCHECK --interval=30s --timeout=10s --start-period=30s --retries=3 CMD ["/opt/locutus/healthcheck.sh"]
STOPSIGNAL SIGTERM
ENTRYPOINT ["/usr/bin/tini", "--", "/opt/locutus/entry.sh"]
CMD []

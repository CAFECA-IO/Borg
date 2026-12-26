# Info: (20261219 - Luphia) 供應平台的 Locutus 節點：locutusd＋Strata（docs/AIHUB-LOCUTUS-PLAN.md）。
# Info: (20261219 - Luphia) 基底是 Strata 官方的 CUDA 13 映像（引擎、Terminal 與它自己的啟動流程；主機驅動要 580 以上），以摘要固定版本。
# Info: (20261219 - Luphia) 執行檔（locutusd、mock-backend）由 build-push.sh 放進這個目錄；建置階段不碰 GPU。
ARG STRATA_IMAGE=ghcr.io/niko1221/strata:0.2.33-cuda13@sha256:1b6c3a92b298cbb8a5dc1fcbb60c0b949262795d7f2b6ef622c7d2d7e7c582a5
FROM python:3.12-slim@sha256:df5f432ededef71dda688441d1e57f631b2427541ac6cce5cf65da41745d3f76 AS schema
COPY schema.lock /tmp/schema.lock
RUN python -m pip install --disable-pip-version-check --no-cache-dir --require-hashes --only-binary=:all: --target=/schema -r /tmp/schema.lock

# Info: (20261226 - Luphia) 官方 v0.2.44 清單指定的 Qwen CUDA 13 元件。僅在建置時下載並驗證，執行時不追蹤 latest。
FROM scratch AS engine
ADD --checksum=sha256:80857f3009a51ae515d605a5e7c7d200246c5d2b5669547b8d017c656a12c324 https://github.com/Niko1221/Strata/releases/download/v0.2.42/strata-q4-lite-0.1.94-linux-x86_64-cuda-cuda13.tar.gz /qwen.tar.gz

FROM ${STRATA_IMAGE}
COPY verify-engine.py /opt/locutus/
RUN --mount=type=bind,from=engine,source=/qwen.tar.gz,target=/tmp/qwen.tar.gz \
    mkdir -p /opt/locutus/offline && /opt/strata/terminal/python/bin/python3 /opt/locutus/verify-engine.py /tmp/qwen.tar.gz
COPY --from=schema /schema/ /opt/strata/terminal/python/lib/python3.12/site-packages/
COPY verify-schema.py /opt/locutus/
RUN /opt/strata/terminal/python/bin/python3 /opt/locutus/verify-schema.py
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

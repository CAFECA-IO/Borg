# Info: (20261219 - Luphia) Borg drone（droned）。容器就是邊界（PLAN §10.6：Linux 以外或容器內不用 borg-sandbox），所以 exec.sandbox = false。
# Info: (20261219 - Luphia) 執行檔在 Ubuntu 24.04（glibc 2.39）建置；bookworm 只有 2.36，c048 起改用 trixie（2.41）。
# Info: (20261219 - Luphia) 執行檔由 build-push.sh 放進這個目錄。
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl git python3 procps \
  && rm -rf /var/lib/apt/lists/*
COPY droned borg tool git-remote-borg /usr/local/bin/
COPY drone.sh /opt/borg/drone.sh
# Info: (20261219 - Luphia) 模型自己的 tokenizer：drone 以它重算付給 Locutus 的 token 數（build-push.sh 從 assets/tokenizer/qwen35 放進來）
COPY tokenizer /opt/borg/tokenizer
ENV BORG_TOKENIZER=/opt/borg/tokenizer
RUN chmod +x /usr/local/bin/droned /usr/local/bin/borg /usr/local/bin/tool /usr/local/bin/git-remote-borg /opt/borg/drone.sh
VOLUME /data
ENTRYPOINT ["/opt/borg/drone.sh"]

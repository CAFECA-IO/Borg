# Info: (20261219 - Luphia) BorgChain 測試網的跟隨節點（不驗證）：對外提供 JSON-RPC（8555）與區塊瀏覽器（8556）。
# Info: (20261219 - Luphia) 執行檔與創世檔由 build-push.sh 放進這個目錄。
FROM debian:trixie-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY borg-chain /usr/local/bin/borg-chain
COPY genesis.json bootnodes.txt node.sh dbip-country-lite.csv.gz /opt/borg/
RUN chmod +x /usr/local/bin/borg-chain /opt/borg/node.sh
VOLUME /data
EXPOSE 8555 8556
ENTRYPOINT ["/opt/borg/node.sh"]

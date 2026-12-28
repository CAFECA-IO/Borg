# Info: (20261220 - Luphia) Supply a reviewed Python slim base pinned by digest and the matching Linux binary.
ARG BORG_RUNTIME
FROM ${BORG_RUNTIME}
WORKDIR /opt/borg
COPY --from=binary /borg-chain /usr/local/bin/borg-chain
COPY --from=genesis /borg-rehearsal.manifest.json /borg-rehearsal.pin.json /opt/borg/fixture/
COPY runtime.py gateway.py release.py /opt/borg/
RUN chmod 0555 /usr/local/bin/borg-chain && mkdir -m 0700 /data && chown 65532:65532 /data \
    && python3 -c "import runtime; runtime.preflight()"
ENV PYTHONDONTWRITEBYTECODE=1
USER 65532:65532
EXPOSE 8080
ENTRYPOINT ["python3","/opt/borg/runtime.py"]

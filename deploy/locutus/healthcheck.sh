#!/bin/sh
# 就緒：後端回應 /v1/models（帶這次啟動的金鑰），而且 locutusd 還在。
curl -fs -m 5 -o /dev/null -H "Authorization: Bearer $(cat /tmp/backend.key 2>/dev/null)" http://127.0.0.1:8080/v1/models || exit 1
kill -0 "$(cat /tmp/locutusd.pid 2>/dev/null)" 2>/dev/null

#!/bin/sh
# Info: (20261219 - Luphia) 存活檢查：下載權重與載入模型期間也回報正常，部署不會因為等待逾時而失敗。流程壞了才不正常。
# Info: (20261219 - Luphia) 這不是就緒判斷：節點啟動中連集線器回報進度，仍不派送，log 這時有一行 "locutus: backend ready"。
case "$(cat /tmp/locutus.phase 2>/dev/null)" in
  setup) exit 0 ;;   # Info: (20261219 - Luphia) 核對設定、下載與核對權重、產生金鑰
  run)               # Info: (20261219 - Luphia) 後端與 locutusd 都還在（後端可能還在載入模型）
    kill -0 "$(cat /tmp/backend.pid 2>/dev/null)" 2>/dev/null \
      && kill -0 "$(cat /tmp/locutusd.pid 2>/dev/null)" 2>/dev/null ;;
  *) exit 1 ;;
esac

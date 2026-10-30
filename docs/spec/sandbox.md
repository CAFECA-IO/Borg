# 沙箱與出口代理

> 實作：`crates/borg-exec/src/sandbox.rs`、`proxy.rs`、`src/bin/borg-sandbox.rs`。設計依據：PLAN §10.6。

## 兩層

- **Kernel 的能力**（模型的 `run`、`write`）直接操作 drone 的身體（它的容器），每次都先經過指令檢驗與事件日誌。
  `droned.toml` 的 `[exec] sandbox = true` 時，`run` 也在沙箱內執行。
- **工具與程式類動作的子程序**一律在沙箱內執行（工具在 M3 加入）。

## borg-sandbox 做什麼

1. 新的 user、mount、network 命名空間（不需要 root）。
2. 隱藏：以空的 tmpfs 蓋掉 `state/`、`droned` socket 所在目錄，以及 `/run`、`/var/run`、`/tmp`、`/var/tmp`、`/dev/shm`
   （包含工作目錄或其他允許路徑的除外）。
   **為什麼要隱藏而不只靠 Landlock**：Landlock 不限制以路徑連線 Unix socket，所以 socket 必須從檔案系統視圖中消失。
   正式部署時 `droned` 的 socket 屬於另一個系統使用者、權限 0600，是第二層保護。
3. 受保護路徑：即使在可寫的工作目錄內也重新掛成唯讀（`.git/hooks`、`.git/config`、`.bashrc`、`.profile`、`.zshrc`、`.envrc`，以及設定指定的路徑）。
4. 網路：命名空間內只有 loopback；`127.0.0.1:3128` 轉接到命名空間外 Kernel 出口代理的 Unix socket。子程序的
   `HTTP(S)_PROXY` 指向它。主機的 `127.0.0.1:8545`、私有網段、其他服務都看不到。
5. Landlock：工作目錄、私有暫存目錄可讀寫；系統路徑（`/usr`、`/etc`、`/proc`…）與 `ro_paths`（基因組的 `tool/`、
   `knowledge/`、主人以 `fs.allow` 授權的資料夾）唯讀；其他一律不可存取。ABI ≥ 6 時另外隔離抽象 Unix socket 與訊號。
   Landlock 也禁止子程序變更掛載，並禁止讀取沙箱外程序的 `/proc/<pid>/*`。
6. 任何一步失敗都以結束碼 125 結束、不執行工具（**故障閉鎖**）；Kernel 把它當成「沙箱不可用」。

## 出口代理

- 只接受工具宣告的網域（完全相同或其子網域）；以 IP 直連時 IP 本身也要宣告。
- 解析結果只要有一個是禁止的位址就整個拒絕；然後**直接連到檢查過的 IP**（不再重新解析，沒有 DNS rebinding 的空檔）。
- 永遠拒絕：loopback、link-local（含 169.254.169.254）、未指定、多播、廣播、本機任何介面的 IP、IPv4-mapped 的上述位址。
- 預設拒絕、主人可逐段授權：10/8、172.16/12、192.168/16、100.64/10、fc00::/7。
- 支援 `CONNECT`（HTTPS）與絕對網址的 HTTP。
- **憑證替換**：子程序的環境變數只拿到假值（`BORG_PLACEHOLDER_<名稱>`）。HTTP 請求送往宣告網域時直接替換標頭；
  HTTPS 只在**有登記憑證的網域**終止 TLS：以 drone 自己的本機 CA（`state/ca/`，沙箱看不到私鑰）即時簽發該網域的憑證，
  上游以 webpki 根憑證照常驗證（驗證失敗就中斷、真值不會送出），替換標頭中的假值、強制 `Connection: close`
  （一個連線一個請求）。沒有登記憑證的網域一律只轉送加密的位元組。
  沙箱內的 `SSL_CERT_FILE`、`CURL_CA_BUNDLE`、`REQUESTS_CA_BUNDLE`、`GIT_SSL_CAINFO`、`AWS_CA_BUNDLE`、`NODE_EXTRA_CA_CERTS`
  指向「系統根憑證＋本機 CA」的清單。真值同時登記為 secret，任何 Locutus 都看不到。
- `droned.toml`：

  ```toml
  [exec]
  sandbox = true
  allow_domains = ["pypi.org", "files.pythonhosted.org"]
  allow_cidrs = ["192.168.1.0/24"]      # 主人授權的私有網段
  [[exec.credential]]
  env = "GITHUB_TOKEN"                   # droned 環境中的真值
  domain = "api.github.com"
  ```
- 每一筆決定（放行或拒絕的原因、連到的 IP）都回傳給 Kernel。

## 啟動自檢

`droned sandbox-check`（`[exec] sandbox = true` 時 `droned run` 啟動時也會執行）：在沙箱內試連 `127.0.0.1:8545`、
`droned` socket、經代理連一個未宣告的網域，並試讀 `state/`，全部都必須失敗；同時確認工作目錄可寫。
任一項不符就拒絕執行所有指令，並在 `borg_status` 回報。

## 部署注意

- 需要 Linux 的非特權 user namespace 與 Landlock（核心 ≥ 5.13；ABI 1 起即可）。
- Ubuntu 24.04 預設以 AppArmor 限制非特權 user namespace：`sysctl kernel.apparmor_restrict_unprivileged_userns=0`，
  或為 `borg-sandbox` 加 AppArmor 設定檔。
- Docker 的預設 seccomp 設定檔禁止 `unshare(CLONE_NEWUSER)`：drone 容器由 `borg-host` 以 Borg 提供的 seccomp 設定檔啟動。
- macOS 與 Windows 沒有這個沙箱：`borg-sandbox` 一律回報不可用，工具拒絕執行；drone 以 Docker（Linux 容器）部署。
- `borg-sandbox` 必須和 `droned` 放在同一個目錄。

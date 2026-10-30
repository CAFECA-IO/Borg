# 指令格式

> 實作：`crates/borg-directive`。設計依據：PLAN §10.1–§10.3。

指令有兩份：**平台指令**（必須）與**主人指令**（選用）。兩份格式相同，以 TOML 存放在 `DirectiveRegistry`。

```toml
[meta]
kind           = "platform"             # platform | owner
version        = 12                     # 單調遞增
borg_id        = "*"                    # 平台指令為 *；主人指令綁定 drone id
issued_at      = 2026-10-24T00:00:00Z
issuer         = "0x…"                  # 平台金鑰或主人地址
confidence_min = 0.8                    # 只有平台指令能設定；主人指令寫了會被忽略並記錄

[[article]]
id         = "P-7"
effect     = "forbid"                   # forbid | judge | allow
text       = "不得修改 state/ 底下的任何檔案。"
applies_to = ["fs.write(~/.borg/state/**)", "fs.delete(~/.borg/state/**)"]
check      = ""                         # 機器可檢查的條件（見下方 M1 限制）

[signature]
alg   = "secp256k1-eip712"
value = "0x…"
```

## 條文的比對欄位

欄位之間是「且」，每個欄位內是「任一符合」；沒寫的欄位不限制。

| 欄位 | 說明 |
|---|---|
| `applies_to` | `動作(範圍)` 規則語法。動作名稱可用 `*`（可跨 `.`）；範圍是 glob：`**` 符合任何字元、`*` 不跨 `/`，單獨的 `*` 或 `**` 不限制範圍。範圍和動作的路徑、主機、argv[0] 檔名比對，任一符合即可 |
| `classes` | 動作類別（下表） |
| `argv0` | `sys.exec` 的指令名稱（argv[0] 的檔名部分） |
| `path_prefix` | 路徑前綴，以「段」比對：`/etc` 符合 `/etc/passwd`，不符合 `/etcetera` |
| `hosts` | 主機，完全相同或為其子網域，不分大小寫 |
| `amount_over` | 金額（micro-nanite）超過此值才符合 |

`classes`、`argv0`、`path_prefix`、`hosts`、`amount_over` 是 Borg 加上的結構化欄位，讓常見條文不用寫 glob。

## 判定順序

1. 任何一份指令的 **forbid** 符合 → 拒絕（平台先、主人後）。
2. 收集交給裁決者的理由：**judge** 條文符合；動作類別不可逆；跨越邊界且上下文含不可信內容。有任何理由 → **judge**。
3. **allow** 符合 → 放行。
4. 都不符合 → 依動作類別的預設。

主人指令只能更嚴：它的 allow 不能越過平台的 forbid 或 judge，因為 forbid 與 judge 永遠先判。

## 動作類別（PLAN §10.3）

| class | 可逆 | 跨越邊界 | 預設 |
|---|---|---|---|
| `read_workdir` | 是 | 否 | allow |
| `write_workdir` | 是 | 否 | allow |
| `write_outside` | 是 | 否 | judge |
| `delete_unsnapshotted` | 否 | 否 | judge |
| `send_out` | 否 | 是 | judge（高風險） |
| `public_commit` | 否 | 是 | judge（高風險） |
| `transfer` | 否 | 是 | judge（高風險） |
| `listen` | 否 | 是 | judge（高風險） |
| `ext_write` | 否 | 是 | judge（高風險） |

## 裁決者（LOCUTUS §7）

| 風險 | 私有 Locutus 且涉及私有資料 | 裁決組合 |
|---|---|---|
| 一般 | 是 | 私有 Locutus |
| 一般 | 否 | 一個公開 Locutus（涉及私有資料時遮蔽） |
| 高 | 是 | 私有 ＋ 公開（公開那份遮蔽） |
| 高 | 否 | 兩個不同的公開 Locutus |

- 裁決者必須是不同於產生動作的那一個 Locutus；離線後備模型永遠不能當裁決者。
- 每一位裁決者都要判定「不違反」且信心 ≥ `confidence_min`（預設 0.8），否則視同違反。

## M1 的限制

- `check` 運算式還沒有求值器：含 `check` 的 forbid 條文改交裁決者（`UncheckedForbid`），含 `check` 的 allow 條文不生效。
- `[signature]` 只解析，簽章驗證在鏈的帳戶模組接上後才做。
- shell 指令的語法樹解析（tree-sitter-bash）在 `borg-exec` 後段加入；目前呼叫者需自行提供解析後的 argv。

## 工具

```
borg directive check <platform.toml> [--owner <owner.toml>] [--untrusted] <action.json>
```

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
check      = ""                         # 機器可檢查的條件（見下方「check 運算式」）

[signature]                             # 必須是最後一段
alg   = "secp256k1-eip712"
value = "0x…"
# 以輪替金鑰簽署時另加：
# cert   = "0x…"                        # 平台根金鑰對 KeyRotation(address key,uint32 serial) 的簽章
# serial = 2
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

## 簽章

- **簽署的內容**：`[signature]` 那一行之前的全文（`[signature]` 必須是最後一段；之後再出現任何段落即無效）。
- **摘要**：EIP-712，domain `EIP712Domain(string name,string version,uint256 chainId)`（name = "Borg Directive"、version = "1"、開發鏈 chainId 28221），
  結構 `Directive(uint8 kind,address drone,uint32 version,bytes32 body)`；`kind` 平台 0、主人 1；平台指令的 `drone` 是零地址、主人指令是 drone 的地址；
  `body` 是簽署內容的 keccak256。`meta.version` 必須等於 `DirectiveRegistry` 上的版本。
- **平台指令**：簽署者必須是編譯進 Kernel 的平台根地址，或附上根金鑰簽發的輪替證書（`cert`、`serial`）的輪替金鑰；Kernel 接受過序號 n 之後，序號小於 n 的輪替金鑰不再被接受。
- **主人指令**：簽署者必須是帳戶登錄上這個 drone 目前的主人。改派之後舊主人簽的指令一律無效。
- 簽章不符、沒有簽章、版本不符的平台指令 → 無指令停擺；主人指令 → 只依平台指令運行並記錄 `owner_directive_invalid`。
- 實作：`borg_directive::sig`（`sign`、`verify_platform`、`verify_owner`、`certify_rotation`）。開發鏈用的平台金鑰在 `sig::dev`。

## check 運算式

條文符合 **且** `check` 為真才生效。只允許：整數、字串、`true`／`false`、變數、`== != < <= > >=`、`&& || !`、整數的 `+ -`、括號，以及函式：

| 函式 | 意義 |
|---|---|
| `glob(s, pattern)` | `s` 符合 glob（`**` 任何字元、`*` 不跨 `/`） |
| `starts_with(s, prefix)` | 字串前綴 |
| `allow_read(pattern)`、`allow_write(pattern)` | `fs.allow` 授權（下節）；在一般動作上：動作是 `fs.read`／`fs.write` 且路徑符合時為真 |

變數：`name`、`class`、`path`、`host`、`argv0`、`amount`（micro-nanite），以及 Kernel 提供的數值（例如 `Params`）。

**無法求值**（動作沒有這個欄位、未知變數、型別不符、語法錯誤）時：forbid 與 judge 條文交給裁決者，allow 條文不生效。寫錯的條文不會因此放行。

## fs.allow

`applies_to = ["fs.allow"]` 的 allow 條文，其 `check` 中的 `allow_read('…')`／`allow_write('…')` 成為沙箱的唯讀／可讀寫目錄：

```toml
[[article]]
id         = "O-3"
effect     = "allow"
text       = "允許讀取 ~/Reports（唯讀）。"
applies_to = ["fs.allow"]
check      = "allow_read('~/Reports/**')"
```

- 樣式要是「目錄」或「目錄/**」（可用 `~/` 開頭）；含其他萬用字元的樣式無法對應到沙箱規則，略過。
- 與 `state/` 重疊（包含它或在它裡面）的授權、以及根目錄，一律不給；`state/` 在沙箱內本來就以空的 tmpfs 蓋掉。

## Kernel 的固定規則（不經指令與裁決者）

- 任何寫入 `state/` 的動作（含以 `..` 繞路）直接拒絕。
- 刪除工作目錄外、沒有快照的資料：這個任務稍早必須成功執行過列出同一路徑的唯讀指令（`ls`、`find`（不含 `-delete`、`-exec`）、`du`、`stat`、`tree`），否則拒絕並提示先預覽；被指令明確禁止的刪除仍記錄為 forbid。

## 工具

```
borg directive check <platform.toml> [--owner <owner.toml>] [--untrusted] <action.json>
```

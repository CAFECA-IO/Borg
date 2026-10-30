# 上游來源

`chain/` 是 [CAFECA-IO/Boltchain](https://github.com/CAFECA-IO/Boltchain) 的副本：

| 項目 | 值 |
|---|---|
| commit | `d20ba76e8d72b12707f155cf9bdaedbdc7ad5ab6`（Explorer: redesigned inference market） |
| 複製日期 | 2026-10-31 |
| 未複製 | `.git`、`.github`（上游 CI 不在 Borg 執行；Borg 的 CI 有自己的 chain 工作） |

Borg 自己的程式：`crates/borg-protocol`（協定模組）、`crates/borg-node`（`borg-chain` 執行檔）。
對上游檔案的修改見 `PATCHES.md`，完整差異在 `patches/borg.diff`。

## 合併上游

```sh
# 在上游的新 commit 上重新套用 Borg 的修改
git -C /path/to/Boltchain archive <commit> | tar x -C /tmp/bolt-new
cd /tmp/bolt-new && patch -p1 < /path/to/Borg/chain/patches/borg.diff
# 衝突只會出現在 PATCHES.md 列出的檔案；解決後把結果複製回 chain/（保留 crates/borg-*），
# 重新產生 patches/borg.diff，更新本檔的 commit，執行 cargo test --workspace。
```

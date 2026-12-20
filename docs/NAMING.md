# 名稱對照：SinoBee → Borg

> 2026-10-30。專案改名為 Borg，連領域名詞一起改成 Borg 風格（Hive 保留）。`docs/` 下的設計文件都已依這張表轉換；轉換腳本的規則與本表一致。

## 系統與節點

| 舊名 | 新名 | 說明 |
|---|---|---|
| SinoBee | **Borg** | 整個系統與專案 |
| SinoBee.ai | Borg 平台 | 平台與主控台 |
| 蜜蜂 | **drone** | 一般節點（個體）；v0.51 起已稱 drone |
| Locutus | Locutus | 推論節點，不變 |
| 蜂群 | **Collective** | 集體 |
| 蜂群大模型 | **Collective 模型** | |
| bee-lm | **drone-lm** | drone 日常思考用的模型 |
| SinoBee 鏈 | BorgChain | 2026-12-05 起的正式名稱（之前稱「Borg 鏈」）；程式碼以 Boltchain 為上游，fork 內的套件改名 `borgchain`、`borgchain-*`（`docs/decisions/2026-12-05-borgchain.md`） |

## 經濟與社群

| 舊名 | 新名 | 程式與參數 |
|---|---|---|
| honey | **BOLT** | 原生幣種的單位，「48 BOLT」（2026-12-14 起；之前稱 nanite）。程式、參數、合約與命令列裡的名稱仍是 `nanite`／`NANITE`，設計文件也還沒改（`docs/decisions/2026-12-14-bolt-unit.md`） |
| 生命費 | **再生費** | `life.fee` → `regen.fee`、`life.death` → `regen.death`；`Life` 合約 → `Regen` |
| 生命模組 | 再生模組 | |
| 新生期 | **成熟期** | `life.newborn` → `regen.maturation` |
| 新生預支 | 成熟期預支 | `life.newborn_credit` → `regen.maturation_credit` |
| 育種 | **同化** | `Breeding` → `Assimilation`；`bee_breed*` → `borg_assimilate*` |
| Hive | Hive | 保留 |
| Comb（鏈上版本控制） | **Vinculum** | `comb.*` → `vinculum.*`；`git-remote-sinobee` → `git-remote-borg` |

## 治理

| 舊名 | 新名 | 程式 |
|---|---|---|
| 憲章（平台憲章、持有者憲章） | **指令**（平台指令、持有者指令） | `CharterRegistry` → `DirectiveRegistry`；`charter-check.md` → `directive-check.md`；`charter.confidence_min` → `directive.confidence_min` |
| 違憲 | 違反指令 | |
| 持有者指令（持有者下的命令） | **持有者命令** | 為了不與「持有者指令」（原持有者憲章）混淆 |
| drone 的所有權角色 | **持有者（Owner）** | Explorer 沿用 `owner`、`ownerId`、`/borg/owner/<地址>` 與 `/api/borg/owner/<地址>` |
| 參與案件投票的角色 | **陪審（Juror）** | Explorer 沿用案件列表路徑 `/borg/jury` |
| 平台、宿主、雇主 | 不變 | |

## 程式與路徑

| 舊名 | 新名 |
|---|---|
| `sinobee-rs`（workspace） | `borg` |
| `bee-*` crate | `borg-*`；`bee-charter` → `borg-directive`、`bee-comb` → `borg-vinculum` |
| `beed`（常駐程式） | **`droned`** |
| `bee`（CLI） | **`borg`** |
| `bee_*` RPC 方法 | `borg_*` |
| `/sinobee/rpc/1.0`、`/sinobee/locutus/1` | `/borg/rpc/1.0`、`/borg/locutus/1` |
| `bee.toml` | `drone.toml` |
| `~/.sinobee/` | `~/.borg/` |
| `sinobee-host` | `borg-host` |
| `sinobee/drone`（映像） | `borg/drone` |

## 文件

| 舊（Claude 專案文件） | 新（`docs/`） |
|---|---|
| `SinoBee-RUST-REBUILD-PLAN.md` | `design/PLAN.md` |
| `SinoBee-CHAIN-DESIGN.md` | `design/CHAIN.md` |
| `SinoBee-HIVE-DESIGN.md` | `design/HIVE.md` |
| `SinoBee-LOCUTUS-DESIGN.md` | `design/LOCUTUS.md` |
| `SinoBee-DRONE-DESIGN.md` | `design/DRONE.md` |
| `SinoBee-PARAMS.md` | `design/PARAMS.md` |
| `SinoBee-SIM-REGRESSION.md` | `design/SIM-REGRESSION.md` |
| `SinoBee-CHANGELOG.md` | `design/CHANGELOG.md` |
| `SinoBee-FORESIGHT-DESIGN.md`、`SinoBee-PEER-TRUST-DESIGN.md` | `design/FORESIGHT.md`、`design/PEER-TRUST.md` |
| `SinoBee-REF-*.md`、`SinoBee-SIM-community.md`、`SinoBee-SIM-foresight.md` | `reference/` |
| 已被取代的提案與審視 | `history/` |

舊的 Python 版仍是 SinoBee（`SinoBee-ARCHITECTURE.md`），在 Borg 的 M7 之前持續維運。

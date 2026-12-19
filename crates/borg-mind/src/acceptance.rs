//! Info: (20261219 - Luphia)
//! 驗收檢查（PLAN §6.1「驗收檢查」，v0.59；`docs/decisions/2026-11-23-acceptance-checks.md`）：理解目的時
//! 每項驗收條件附驗證方法，在動手前寫好；清單由 Kernel 保管（`Stage` 事件 `acceptance`），宣告完成前由
//! Kernel 執行。
//!
//! | `verify` | 意思 | 由誰判定 |
//! |---|---|---|
//! | `command` | 一行檢查指令，在任務工作目錄執行，結束碼 0 = 通過 | Kernel 經行動管線在沙箱執行 |
//! | `look` | 先以 `tool shot` 產生截圖 `shot`，再以 `look` 依 `check` 判讀 | 視覺 Locutus |
//! | `review` | 無法機器驗證，`why` 寫理由 | 獨立審查 |

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const COMMAND: &str = "command";
pub const LOOK: &str = "look";
pub const REVIEW: &str = "review";

/// Info: (20261219 - Luphia) 修改驗收清單時，理由至少幾個字元。
pub const MIN_REASON: usize = 8;
/// Info: (20261219 - Luphia) 清單最多幾項。
pub const MAX_ITEMS: usize = 10;

/// Info: (20261219 - Luphia) 一項驗收條件與它的驗證方法。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub item: String,
    #[serde(default)]
    pub verify: String,
    /// Info: (20261219 - Luphia) `command`：檢查指令；`look`：判讀要點。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub check: String,
    /// Info: (20261219 - Luphia) `look`：工作目錄內的截圖檔。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shot: String,
    /// Info: (20261219 - Luphia) `review`：為什麼不能機器驗證。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

/// Info: (20261219 - Luphia) 一次修改。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub step: u32,
    pub reason: String,
}

/// Info: (20261219 - Luphia) Kernel 保管的驗收清單（`Stage` 事件 `acceptance` 的內容）。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub items: Vec<Item>,
    /// Info: (20261219 - Luphia) 每項最近一次的結果：空字串（未驗）、`pass`、`fail`。
    #[serde(default)]
    pub status: Vec<String>,
    #[serde(default)]
    pub revisions: Vec<Revision>,
}

impl Record {
    pub fn new(items: Vec<Item>) -> Record {
        let status = vec![String::new(); items.len()];
        Record {
            items,
            status,
            revisions: vec![],
        }
    }

    pub fn encode(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn decode(s: &str) -> Option<Record> {
        serde_json::from_str(s).ok()
    }

    /// Info: (20261219 - Luphia) 有 Kernel 能執行的檢查（`command` 或 `look`）。
    pub fn gated(&self) -> bool {
        gated(&self.items)
    }

    /// Info: (20261219 - Luphia) 放進上下文的驗收清單（每項的驗證方法與最近的結果）。
    pub fn render(&self) -> String {
        let mut t = String::from(
            "驗收清單（Kernel 保管；宣告完成時 Kernel 先執行這些檢查，有一項不過就退回）：",
        );
        for (i, it) in self.items.iter().enumerate() {
            let how = match it.verify.as_str() {
                COMMAND => format!("檢查指令 `{}`", it.check),
                LOOK => format!(
                    "截圖 {}（以 `tool shot` 產生），再以 look 看：{}",
                    it.shot, it.check
                ),
                _ => format!("獨立審查（{}）", it.why),
            };
            let st = match self.status.get(i).map(String::as_str) {
                Some("pass") => "；上次：通過",
                Some("fail") => "；上次：失敗",
                _ => "",
            };
            t.push_str(&format!("\n{}. {}：{how}{st}", i + 1, it.item));
        }
        t.push_str(&format!(
            "\n需要改清單時用 revise_acceptance，附正當理由（至少 {MIN_REASON} 個字）；不能改到沒有可執行的檢查。"
        ));
        t
    }
}

pub fn gated(items: &[Item]) -> bool {
    items
        .iter()
        .any(|i| i.verify == COMMAND || i.verify == LOOK)
}

/// Info: (20261219 - Luphia) 從模型的 JSON 取出驗收清單：每項可以是字串（舊格式，沒有驗證方法）或物件。
pub fn from_value(v: &Value) -> Vec<Item> {
    let Some(a) = v.as_array() else {
        return vec![];
    };
    a.iter()
        .take(MAX_ITEMS)
        .filter_map(|x| match x {
            Value::String(s) => Some(Item {
                item: s.trim().to_owned(),
                ..Default::default()
            }),
            Value::Object(_) => {
                let s = |k: &str| x[k].as_str().unwrap_or("").trim().to_owned();
                Some(Item {
                    item: s("item"),
                    verify: s("verify").to_lowercase(),
                    check: s("check"),
                    shot: s("shot"),
                    why: s("why"),
                })
            }
            _ => None,
        })
        .filter(|i| !i.item.is_empty())
        .collect()
}

/// Info: (20261219 - Luphia) 恆真或沒有檢查任何東西的指令。
pub fn trivial(check: &str) -> bool {
    let c = check.trim().trim_end_matches(';').trim();
    if c.is_empty() || matches!(c, "true" | ":" | "exit 0" | "/bin/true" | "/usr/bin/true") {
        return true;
    }
    let tail = c.replace(' ', "");
    if tail.ends_with("||true")
        || tail.ends_with("||:")
        || tail.ends_with(";true")
        || tail.ends_with(";exit0")
    {
        return true;
    }
    let first = c.split_whitespace().next().unwrap_or("");
    (first == "echo" || first == "printf") && !c.contains(['|', '&', ';', '>'])
}

/// Info: (20261219 - Luphia) 沒有截圖工具時，`look` 項目降級為 `review`（交付摘要註明「畫面未檢查」）。
pub fn degrade(items: Vec<Item>, screenshot: bool) -> Vec<Item> {
    if screenshot {
        return items;
    }
    items
        .into_iter()
        .map(|i| {
            if i.verify == LOOK {
                Item {
                    verify: REVIEW.into(),
                    why: format!(
                        "沒有截圖工具，畫面未檢查（原本要看 {}：{}）",
                        i.shot, i.check
                    ),
                    ..i
                }
            } else {
                i
            }
        })
        .collect()
}

/// Info: (20261219 - Luphia) 不合規則的地方（空的表示可以用）。沒有截圖工具時先以 [`degrade`] 把 `look` 改成 `review`。
pub fn problems(items: &[Item]) -> Vec<String> {
    let mut out = Vec::new();
    if items.is_empty() {
        out.push("沒有驗收條件".into());
    }
    for (n, i) in items.iter().enumerate() {
        let n = n + 1;
        match i.verify.as_str() {
            COMMAND if trivial(&i.check) => out.push(format!(
                "第 {n} 項的檢查指令是空的或恆真，驗不到「{}」",
                i.item
            )),
            COMMAND => {}
            LOOK => {
                if i.shot.is_empty() || i.check.is_empty() {
                    out.push(format!("第 {n} 項 look 要寫截圖檔 shot 與判讀要點 check"));
                } else if i.shot.starts_with('/') || i.shot.contains("..") {
                    out.push(format!("第 {n} 項的截圖要在任務工作目錄內"));
                }
            }
            REVIEW if i.why.is_empty() => {
                out.push(format!("第 {n} 項 review 要寫為什麼不能以指令或截圖驗證"))
            }
            REVIEW => {}
            "" => out.push(format!("第 {n} 項沒有驗證方法（verify）")),
            v => out.push(format!(
                "第 {n} 項的 verify「{v}」不是 command、look 或 review"
            )),
        }
    }
    if !items.is_empty() && !gated(items) {
        out.push("至少一項要用 command 或 look 驗證".into());
    }
    out
}

/// Info: (20261219 - Luphia) 規則不過的項目改為 `review`（第二次仍不合規則時，Kernel 照用其餘的檢查）。
pub fn salvage(items: Vec<Item>) -> Vec<Item> {
    items
        .into_iter()
        .map(|i| {
            let bad = match i.verify.as_str() {
                COMMAND => trivial(&i.check),
                LOOK => {
                    i.shot.is_empty()
                        || i.check.is_empty()
                        || i.shot.starts_with('/')
                        || i.shot.contains("..")
                }
                REVIEW => false,
                _ => true,
            };
            if bad {
                Item {
                    verify: REVIEW.into(),
                    why: if i.why.is_empty() {
                        "驗證方法不合規則，改由獨立審查".into()
                    } else {
                        i.why.clone()
                    },
                    check: String::new(),
                    shot: String::new(),
                    ..i
                }
            } else {
                i
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn items_are_parsed_and_checked() {
        let v = json!([
            {"item":"按空白鍵時往上飛","verify":"command","check":"node test/flap.test.js"},
            {"item":"文字不重疊","verify":"look","shot":"shots/start.png","check":"分數與標題是否重疊"},
            {"item":"手感自然","verify":"review","why":"主觀感受"},
            "舊格式的條件"
        ]);
        let items = from_value(&v);
        assert_eq!(items.len(), 4);
        let p = problems(&items);
        assert_eq!(p, vec!["第 4 項沒有驗證方法（verify）".to_string()]);
        assert!(problems(&items[..3]).is_empty());
        // Info: (20261219 - Luphia) 恆真的檢查、只有 review
        for c in ["true", "echo ok", "exit 0;", "node t.js || true", ""] {
            assert!(trivial(c), "{c}");
        }
        for c in [
            "test -s index.html",
            "node t.js",
            "grep -q canvas index.html",
            "echo x | grep -q x",
        ] {
            assert!(!trivial(c), "{c}");
        }
        let only_review = vec![items[2].clone()];
        assert!(problems(&only_review)
            .iter()
            .any(|x| x.contains("至少一項")));
        // Info: (20261219 - Luphia) 沒有截圖工具：look 降級
        let d = degrade(items[..3].to_vec(), false);
        assert_eq!(d[1].verify, REVIEW);
        assert!(d[1].why.contains("畫面未檢查"));
        assert!(gated(&d));
        // Info: (20261219 - Luphia) 不合規則的改為 review
        let s = salvage(vec![Item {
            item: "x".into(),
            verify: COMMAND.into(),
            check: "true".into(),
            ..Default::default()
        }]);
        assert_eq!(s[0].verify, REVIEW);
    }

    #[test]
    fn the_record_round_trips_and_renders_status() {
        let mut r = Record::new(from_value(&json!([
            {"item":"有 index.html","verify":"command","check":"test -s index.html"},
            {"item":"手感","verify":"review","why":"主觀"}
        ])));
        r.status[0] = "fail".into();
        r.revisions.push(Revision {
            step: 3,
            reason: "改用 node 測試".into(),
        });
        let back = Record::decode(&r.encode()).unwrap();
        assert_eq!(back, r);
        let t = r.render();
        assert!(t.contains("1. 有 index.html：檢查指令 `test -s index.html`；上次：失敗"));
        assert!(t.contains("2. 手感：獨立審查（主觀）"));
        assert!(r.gated());
    }
}

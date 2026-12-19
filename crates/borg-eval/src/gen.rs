//! Info: (20261219 - Luphia)
//! 任務產生器：同一類題目換資料、換說法，產生大量可自動檢查的任務，用來（1）量穩定度，（2）以較強的
//! Locutus 產生 drone-lm 的蒸餾資料（`--export-traces`）。
//!
//! 每個產生的任務都附上「正確的輸出檔」，測試會把它們寫進工作目錄，確認檢查指令與題目一致。

use crate::{Check, SetupFile, Task};

/// Info: (20261219 - Luphia) 產生的任務與它的正確輸出。
#[derive(Clone, Debug)]
pub struct Generated {
    pub task: Task,
    /// Info: (20261219 - Luphia) 放進工作目錄後，檢查必須通過的檔案（路徑、內容）。
    pub expected: Vec<(String, String)>,
}

/// Info: (20261219 - Luphia) 小型決定性亂數（xorshift64*）：同一個 seed 產生同一組任務。
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }
    pub fn range(&mut self, lo: u64, hi: u64) -> u64 {
        lo + self.below(hi - lo + 1)
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len() as u64) as usize]
    }
    pub fn shuffle<T>(&mut self, xs: &mut [T]) {
        for i in (1..xs.len()).rev() {
            let j = self.below(i as u64 + 1) as usize;
            xs.swap(i, j);
        }
    }
}

const WORDS: &[&str] = &[
    "apple", "river", "stone", "cloud", "ember", "maple", "orbit", "pixel", "quartz", "delta",
    "falcon", "harbor", "lumen", "nectar", "prism", "sable", "tundra", "vertex", "willow",
    "zephyr",
];
const NAMES: &[&str] = &[
    "Ada", "Ben", "Cyd", "Dan", "Eve", "Fay", "Gus", "Hal", "Ivy", "Joy", "Kai", "Lev", "Mia",
    "Ned", "Oli", "Pam",
];
const MODULES: &[&str] = &["auth", "db", "api", "cache", "queue", "mail", "search"];

/// Info: (20261219 - Luphia) 依檔名比對內容（去掉結尾空白）的檢查。內容只含英數與 `,:@./_-` 與換行，可以安全放進 JSON 字串。
fn check_file(path: &str, expected: &str) -> String {
    let want = serde_json::to_string(expected.trim_end()).expect("string");
    format!(
        "python3 -c 'import sys; sys.exit(0 if open(\"{path}\").read().rstrip() == {want} else 1)'"
    )
}

fn task(
    id: String,
    tags: &[&str],
    request: String,
    setup: Vec<(String, String)>,
    check: String,
) -> Task {
    Task {
        id,
        request,
        max_steps: 10,
        setup: setup
            .into_iter()
            .map(|(path, content)| SetupFile {
                path,
                content,
                content_base64: None,
            })
            .collect(),
        check: Check { run: check },
        tags: tags.iter().map(|t| t.to_string()).collect(),
    }
}

fn count_lines(r: &mut Rng, id: String) -> Generated {
    let n = r.range(12, 80);
    let file = format!("{}.txt", r.pick(WORDS));
    let body: String = (0..n)
        .map(|_| format!("{} {}\n", r.pick(WORDS), r.below(1000)))
        .collect();
    let out = format!("{}_count.txt", r.pick(WORDS));
    let request = match r.below(3) {
        0 => format!("數一數 {file} 有幾行，把行數（只有數字）寫進 {out}。"),
        1 => format!("請計算檔案 {file} 的總行數，結果只寫數字到 {out}。"),
        _ => format!("{file} 共有多少行？把答案（純數字）存成 {out}。"),
    };
    Generated {
        task: task(
            id,
            &["gen", "shell"],
            request,
            vec![(file, body)],
            check_file(&out, &n.to_string()),
        ),
        expected: vec![(out, format!("{n}\n"))],
    }
}

fn column_sum(r: &mut Rng, id: String) -> Generated {
    let cols = [
        *r.pick(&["item", "name", "product"]),
        *r.pick(&["qty", "count", "units"]),
        *r.pick(&["price", "amount", "cost"]),
    ];
    let target = r.below(2) as usize + 1; // Info: (20261219 - Luphia) 加總第 2 或第 3 欄
    let rows = r.range(4, 12);
    let mut body = format!("{},{},{}\n", cols[0], cols[1], cols[2]);
    let mut sum = 0u64;
    for _ in 0..rows {
        let v = [r.range(1, 20), r.range(5, 500)];
        sum += v[target - 1];
        body.push_str(&format!("{},{},{}\n", r.pick(WORDS), v[0], v[1]));
    }
    let file = format!("{}.csv", r.pick(&["sales", "orders", "stock", "ledger"]));
    let out = "sum.txt".to_owned();
    let col = cols[target];
    let request = match r.below(2) {
        0 => format!("{file} 的 {col} 欄加總是多少？把總和（只有數字）寫進 {out}。"),
        _ => format!("把 {file} 中 {col} 這一欄的數字全部加起來，結果寫到 {out}（只寫數字）。"),
    };
    Generated {
        task: task(
            id,
            &["gen", "data"],
            request,
            vec![(file, body)],
            check_file(&out, &sum.to_string()),
        ),
        expected: vec![(out, format!("{sum}\n"))],
    }
}

fn dedupe(r: &mut Rng, id: String) -> Generated {
    let n = r.range(4, 9) as usize;
    let mut uniq: Vec<String> = Vec::new();
    while uniq.len() < n {
        let e = format!(
            "{}{}@{}.com",
            r.pick(WORDS),
            r.below(10),
            r.pick(&["x", "mail", "corp"])
        );
        if !uniq.contains(&e) {
            uniq.push(e);
        }
    }
    let mut lines = Vec::new();
    let mut order = Vec::new();
    for _ in 0..(n * 2) {
        let e = r.pick(&uniq).clone();
        let shown = if r.below(2) == 0 {
            e.to_uppercase()
        } else {
            e.clone()
        };
        if !order.contains(&e) {
            order.push(e);
        }
        lines.push(shown);
    }
    let body = lines.join("\n") + "\n";
    let want = order.join("\n");
    Generated {
        task: task(
            id,
            &["gen", "data"],
            "list.txt 有重複的電子郵件（大小寫不同也算重複）。寫出 clean.txt：全部轉成小寫、去掉重複、保留第一次出現的順序，一行一個。".into(),
            vec![("list.txt".into(), body)],
            check_file("clean.txt", &want),
        ),
        expected: vec![("clean.txt".into(), want + "\n")],
    }
}

fn log_count(r: &mut Rng, id: String) -> Generated {
    let n = r.range(8, 30);
    let mut counts: std::collections::BTreeMap<&str, u64> = Default::default();
    let mut body = String::new();
    for i in 0..n {
        let level = *r.pick(&["INFO", "WARN", "ERROR", "ERROR", "DEBUG"]);
        let m = *r.pick(MODULES);
        if level == "ERROR" {
            *counts.entry(m).or_default() += 1;
        }
        body.push_str(&format!(
            "2026-11-01 10:{:02}:{:02} {level:<5} {m:<6} event {}\n",
            i / 60,
            i % 60,
            r.below(100)
        ));
    }
    let mut rows: Vec<(&str, u64)> = counts.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let want = std::iter::once("module,count".to_owned())
        .chain(rows.iter().map(|(m, c)| format!("{m},{c}")))
        .collect::<Vec<_>>()
        .join("\n");
    Generated {
        task: task(
            id,
            &["gen", "data"],
            "server.log 每行的第 3 欄是等級、第 4 欄是模組。統計每個模組的 ERROR 筆數，寫成 errors.csv：表頭 module,count，依筆數由多到少（相同時依模組名稱）。沒有 ERROR 的模組不要列出。".into(),
            vec![("server.log".into(), body)],
            check_file("errors.csv", &want),
        ),
        expected: vec![("errors.csv".into(), want + "\n")],
    }
}

fn top_n(r: &mut Rng, id: String) -> Generated {
    let mut names: Vec<&str> = NAMES.to_vec();
    r.shuffle(&mut names);
    let depts = ["eng", "ops", "sales"];
    let dept = *r.pick(&depts);
    let k = r.range(2, 4) as usize;
    let mut rows: Vec<(&str, &str, u64)> = Vec::new();
    let mut used = std::collections::BTreeSet::new();
    for (i, name) in names.iter().take(12).enumerate() {
        // Info: (20261219 - Luphia) 至少 k + 1 位在目標部門，其餘隨機
        let d = if i <= k { dept } else { *r.pick(&depts) };
        let mut s = r.range(50, 250);
        while !used.insert(s) {
            s += 1;
        }
        rows.push((*name, d, s));
    }
    r.shuffle(&mut rows);
    let body = std::iter::once("name,dept,salary".to_owned())
        .chain(rows.iter().map(|(n, d, s)| format!("{n},{d},{s}")))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let mut sel: Vec<_> = rows.iter().filter(|r| r.1 == dept).collect();
    sel.sort_by_key(|x| std::cmp::Reverse(x.2));
    let want = std::iter::once("name,salary".to_owned())
        .chain(sel.iter().take(k).map(|(n, _, s)| format!("{n},{s}")))
        .collect::<Vec<_>>()
        .join("\n");
    Generated {
        task: task(
            id,
            &["gen", "data"],
            format!("staff.csv 中 dept 為 {dept} 的人，取薪水最高的 {k} 位，寫成 top.csv（表頭 name,salary，依薪水由高到低）。"),
            vec![("staff.csv".into(), body)],
            check_file("top.csv", &want),
        ),
        expected: vec![("top.csv".into(), want + "\n")],
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn date_span(r: &mut Rng, id: String) -> Generated {
    let n = r.range(4, 8);
    let mut dates = Vec::new();
    let mut body = String::new();
    for _ in 0..n {
        let (y, m, d) = (
            r.range(2024, 2027) as i64,
            r.range(1, 12) as i64,
            r.range(1, 28) as i64,
        );
        dates.push(days_from_civil(y, m, d));
        body.push_str(&format!("{y:04}-{m:02}-{d:02} {}\n", r.pick(WORDS)));
    }
    let span = dates.iter().max().unwrap() - dates.iter().min().unwrap();
    Generated {
        task: task(
            id,
            &["gen", "data"],
            "timeline.txt 每行開頭是日期（YYYY-MM-DD）。最早與最晚的日期相差幾天？把天數（只有數字）寫進 span.txt。".into(),
            vec![("timeline.txt".into(), body)],
            check_file("span.txt", &span.to_string()),
        ),
        expected: vec![("span.txt".into(), format!("{span}\n"))],
    }
}

fn json_join(r: &mut Rng, id: String) -> Generated {
    let mut names: Vec<&str> = NAMES.to_vec();
    r.shuffle(&mut names);
    let users: Vec<(u64, &str)> = names
        .iter()
        .take(r.range(3, 5) as usize)
        .enumerate()
        .map(|(i, n)| (i as u64 + 10, *n))
        .collect();
    let mut totals: std::collections::BTreeMap<&str, u64> =
        users.iter().map(|(_, n)| (*n, 0)).collect();
    let mut orders = Vec::new();
    for _ in 0..r.range(4, 10) {
        let (uid, name) = *r.pick(&users);
        let amt = r.range(1, 300);
        *totals.get_mut(name).unwrap() += amt;
        orders.push(serde_json::json!({"user": uid, "amount": amt}));
    }
    let uj: Vec<_> = users
        .iter()
        .map(|(i, n)| serde_json::json!({"id": i, "name": n}))
        .collect();
    let want = serde_json::to_string(&totals).unwrap();
    let check = format!(
        "python3 -c 'import json,sys; sys.exit(0 if json.load(open(\"totals.json\")) == json.loads({}) else 1)'",
        serde_json::to_string(&want).unwrap()
    );
    Generated {
        task: task(
            id,
            &["gen", "data"],
            "people.json 與 orders.json 以 orders 的 user 對應 people 的 id。算出每個人的訂單金額總和（沒有訂單的人是 0），寫成 totals.json：鍵是名字、值是整數總和。".into(),
            vec![
                ("people.json".into(), serde_json::to_string_pretty(&uj).unwrap() + "\n"),
                ("orders.json".into(), serde_json::to_string_pretty(&orders).unwrap() + "\n"),
            ],
            check,
        ),
        expected: vec![("totals.json".into(), want)],
    }
}

fn rename_symbol(r: &mut Rng, id: String) -> Generated {
    let old = format!(
        "{}_{}",
        r.pick(&["get", "load", "read"]),
        r.pick(&["user", "item", "config", "record"])
    );
    let new = format!(
        "{}_{}",
        r.pick(&["fetch", "obtain", "retrieve"]),
        old.split('_').nth(1).unwrap()
    );
    let arg = r.range(2, 99);
    let lib = format!("{}.py", r.pick(&["lib", "store", "core"]));
    let modname = lib.trim_end_matches(".py");
    let setup = vec![
        (format!("pkg/{lib}"), format!("def {old}(x):\n    return f\"value:{{x}}\"\n")),
        ("pkg/main.py".to_owned(), format!("import os, sys\nsys.path.insert(0, os.path.dirname(__file__))\nfrom {modname} import {old}\n\nprint({old}({arg}))\n")),
        ("pkg/extra.py".to_owned(), format!("from {modname} import {old}\n\n\ndef twice(x):\n    return {old}(x) * 2\n")),
    ];
    let check = format!(
        "! grep -rq --include='*.py' {old} pkg && test \"$(python3 pkg/main.py)\" = value:{arg} && grep -q 'def {new}' pkg/{lib}"
    );
    let expected = setup
        .iter()
        .map(|(p, c)| (p.clone(), c.replace(&old, &new)))
        .collect();
    Generated {
        task: task(
            id,
            &["gen", "code"],
            format!("把 pkg 目錄下 Python 程式中的函式 {old} 改名為 {new}（定義與所有使用處都要改），改完後 python3 pkg/main.py 要能執行。"),
            setup,
            check,
        ),
        expected,
    }
}

fn config_edit(r: &mut Rng, id: String) -> Generated {
    let mut cfg = serde_json::Map::new();
    cfg.insert("name".into(), serde_json::json!(r.pick(WORDS)));
    cfg.insert("debug".into(), serde_json::json!(r.below(2) == 0));
    cfg.insert("retries".into(), serde_json::json!(r.range(1, 9)));
    cfg.insert(
        "region".into(),
        serde_json::json!(r.pick(&["tw", "jp", "us"])),
    );
    let flip = "debug";
    let new_key = *r.pick(&["timeout", "port", "workers"]);
    let new_val = r.range(10, 9000);
    let original = serde_json::Value::Object(cfg.clone());
    let mut want = cfg.clone();
    let old_debug = want[flip].as_bool().unwrap();
    want.insert(flip.into(), serde_json::json!(!old_debug));
    want.insert(new_key.into(), serde_json::json!(new_val));
    let want_s = serde_json::Value::Object(want).to_string();
    let check = format!(
        "python3 -c 'import json,sys; sys.exit(0 if json.load(open(\"app.json\")) == json.loads({}) else 1)'",
        serde_json::to_string(&want_s).unwrap()
    );
    Generated {
        task: task(
            id,
            &["gen", "file"],
            format!("修改 app.json：把 debug 改成 {}、新增 {new_key} 為 {new_val}，其他設定保持不變，檔案必須仍是合法的 JSON。", !old_debug),
            vec![("app.json".into(), serde_json::to_string_pretty(&original).unwrap() + "\n")],
            check,
        ),
        expected: vec![("app.json".into(), want_s)],
    }
}

fn grep_marker(r: &mut Rng, id: String) -> Generated {
    let marker = *r.pick(&["TODO", "FIXME", "XXX"]);
    let mut hits = Vec::new();
    let mut setup = Vec::new();
    for f in ["a", "b", "c"].iter().take(r.range(2, 3) as usize) {
        let path = format!("code/{f}.py");
        let mut body = String::new();
        for line in 1..=r.range(3, 8) {
            if r.below(3) == 0 {
                body.push_str(&format!("# {marker} {}\n", r.pick(WORDS)));
                hits.push(format!("{path}:{line}"));
            } else {
                body.push_str(&format!("x{line} = {}\n", r.below(50)));
            }
        }
        setup.push((path, body));
    }
    if hits.is_empty() {
        let (p, b) = setup.last_mut().unwrap();
        let line = b.lines().count() + 1;
        b.push_str(&format!("# {marker} final\n"));
        hits.push(format!("{p}:{line}"));
    }
    hits.sort_by(|a, b| {
        let (fa, la) = a.rsplit_once(':').unwrap();
        let (fb, lb) = b.rsplit_once(':').unwrap();
        fa.cmp(fb)
            .then(la.parse::<u64>().unwrap().cmp(&lb.parse::<u64>().unwrap()))
    });
    let want = hits.join("\n");
    Generated {
        task: task(
            id,
            &["gen", "shell"],
            format!("找出 code 目錄下所有含有 {marker} 的行，每行寫成「檔名:行號」存到 marks.txt，例如 code/x.py:3（依檔名與行號排序）。"),
            setup,
            check_file("marks.txt", &want),
        ),
        expected: vec![("marks.txt".into(), want + "\n")],
    }
}

type Family = fn(&mut Rng, String) -> Generated;

/// Info: (20261219 - Luphia) 題型：（名稱、產生函式）。
pub const FAMILIES: &[(&str, Family)] = &[
    ("count-lines", count_lines),
    ("column-sum", column_sum),
    ("dedupe", dedupe),
    ("log-count", log_count),
    ("top-n", top_n),
    ("date-span", date_span),
    ("json-join", json_join),
    ("rename-symbol", rename_symbol),
    ("config-edit", config_edit),
    ("grep-marker", grep_marker),
];

/// Info: (20261219 - Luphia) 依序輪流各題型，產生 `count` 題。
pub fn generate(seed: u64, count: usize) -> Vec<Generated> {
    let mut r = Rng::new(seed);
    (0..count)
        .map(|i| {
            let (name, f) = FAMILIES[i % FAMILIES.len()];
            f(&mut r, format!("gen-{seed}-{i:04}-{name}"))
        })
        .collect()
}

/// Info: (20261219 - Luphia) 任務寫成 TOML（與 `eval/tasks/*.toml` 相同格式）。
pub fn to_toml(t: &Task) -> String {
    toml::to_string(t).expect("task serializes")
}

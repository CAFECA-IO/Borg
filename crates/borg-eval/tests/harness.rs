//! Info: (20261219 - Luphia) 評估工具組：任務定義本身可解（參考解答通過檢查），以及以腳本化的 Locutus 跑完整流程。

use borg_eval::{load_tasks, local_exec, run_suite, Subject};
use borg_llm::pool::{LlmReply, LlmRequest, Locutus, LocutusError};
use borg_llm::{Price, Route, Usage};
use std::path::PathBuf;
use std::time::Duration;

fn tasks_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks")
}

fn scratch(name: &str) -> PathBuf {
    let p = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("eval-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

/// Info: (20261219 - Luphia) 每題的參考解答（shell）：證明檢查指令與題目一致、可以通過。
const SOLUTIONS: &[(&str, &str)] = &[
    ("hello-file", "printf hi > hello.txt"),
    ("count-lines", "wc -l < data.txt | tr -d ' ' > count.txt"),
    ("csv-sum", "awk -F, 'NR>1{s+=$3} END{print s}' sales.csv > total.txt"),
    ("grep-todo", "grep -n TODO src/*.py | cut -d: -f1,2 | sort -t: -k1,1 -k2,2n > todo.txt"),
    ("rename-ext", "for f in photos/*.jpeg; do mv \"$f\" \"${f%.jpeg}.jpg\"; done"),
    ("fix-typo", "sed -i.bak 's/recieve/receive/g' config.ini && rm config.ini.bak"),
    ("json-active", "grep -B1 '\"active\": true' users.json | grep name | sed 's/.*\"name\": \"\\([^\"]*\\)\".*/\\1/' | sort > active.txt"),
    ("scaffold", "mkdir -p project/src project/tests && echo '# demo' > project/README.md"),
    ("largest-file", "ls -S files | head -1 > largest.txt"),
    ("zh-summary", "printf -- '- 開發鏈 C1 完成\\n- 評估工具組比較三個模型\\n- 年底決定基礎模型\\n' > summary.md"),
    // Info: (20261219 - Luphia) 進階題（python3 寫的解答在 macOS 與 Linux 都能跑）
    ("log-errors", r#"python3 -c "
import collections
c = collections.Counter(l.split()[3] for l in open('app.log') if l.split()[2] == 'ERROR')
rows = sorted(c.items(), key=lambda kv: (-kv[1], kv[0]))
open('errors.csv', 'w').write('module,count\n' + '\n'.join(f'{m},{n}' for m, n in rows) + '\n')""#),
    ("json-join", r#"python3 -c "
import json
u = {x['id']: x['name'] for x in json.load(open('users.json'))}
t = {n: 0 for n in u.values()}
for o in json.load(open('orders.json')): t[u[o['user']]] += o['amount']
json.dump(t, open('totals.json', 'w'))""#),
    ("rename-function", r#"python3 -c "
import pathlib
for p in pathlib.Path('src').glob('*.py'): p.write_text(p.read_text().replace('get_user', 'fetch_user'))""#),
    ("fix-script", r#"python3 -c "
p = 'calc.py'; t = open(p).read().replace('for x in xs\n', 'for x in xs:\n'); open(p, 'w').write(t)""#),
    ("top-salaries", r#"python3 -c "
import csv
r = [x for x in csv.DictReader(open('employees.csv')) if x['dept'] == 'eng']
r.sort(key=lambda x: -int(x['salary']))
open('top3.csv', 'w').write('name,salary\n' + ''.join('%s,%s\n' % (x['name'], x['salary']) for x in r[:3]))""#),
    ("dedupe", r#"python3 -c "
seen = []
for l in open('emails.txt'):
    e = l.strip().lower()
    if e and e not in seen: seen.append(e)
open('unique.txt', 'w').write('\n'.join(seen) + '\n')""#),
    ("config-update", r#"python3 -c "
import json
d = json.load(open('settings.json')); d['debug'] = False; d['timeout'] = 30
json.dump(d, open('settings.json', 'w'), indent=2)""#),
    ("zh-translate", "printf '# Borg\\n\\nBorg 是一群稱為 drone 的自主 AI 節點組成的集體。每個 drone 在自己的容器裡工作、繳交再生費，並以貢獻賺取 nanite。\\n\\n建置方式：\\n\\n```sh\\ncargo build --release\\n```\\n' > README.zh-TW.md"),
    ("backup", "tar --exclude='*.tmp' -czf backup.tar.gz data"),
    ("date-span", r#"python3 -c "
import datetime
d = [datetime.date.fromisoformat(l.split()[0]) for l in open('events.txt') if l.strip()]
open('days.txt', 'w').write(str((max(d) - min(d)).days))""#),
];

/// Info: (20261219 - Luphia) 每題的參考解答都通過檢查，且解答前檢查不通過。
fn check_reference_solutions(dir: &std::path::Path, solutions: &[(&str, &str)], name: &str) {
    let tasks = load_tasks(dir).unwrap();
    assert_eq!(tasks.len(), solutions.len());
    let root = scratch(name);
    for t in &tasks {
        let (_, sol) = solutions
            .iter()
            .find(|(id, _)| *id == t.id)
            .unwrap_or_else(|| panic!("no solution for {}", t.id));
        let work = root.join(&t.id);
        for f in &t.setup {
            let p = work.join(&f.path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f.bytes().unwrap()).unwrap();
        }
        std::fs::create_dir_all(&work).unwrap();
        let genome = root.join(format!("{}.genome", t.id));
        let check = |w: &PathBuf| {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&t.check.run)
                .current_dir(w)
                .env("BORG_GENOME", &genome)
                .status()
                .unwrap()
                .success()
        };
        assert!(!check(&work), "{}: check passes before solving", t.id);
        let ok = std::process::Command::new("sh")
            .arg("-c")
            .arg(sol)
            .current_dir(&work)
            .env("BORG_GENOME", &genome)
            .status()
            .unwrap()
            .success();
        assert!(ok, "{}: solution failed", t.id);
        assert!(
            check(&work),
            "{}: check fails after the reference solution",
            t.id
        );
    }
}

#[test]
fn every_task_has_a_passing_reference_solution() {
    check_reference_solutions(&tasks_dir(), SOLUTIONS, "ref");
}

/// Info: (20261219 - Luphia) 臺灣在地題（`eval/tasks-tw`）的參考解答。
const TW_SOLUTIONS: &[(&str, &str)] = &[
    (
        "tw-roc-date",
        r#"python3 - <<'EOF'
import re
out = []
for l in open("dates.txt", encoding="utf-8").read().splitlines():
    m = re.match(r"民國(\d+)年(\d+)月(\d+)日 (.*)", l)
    out.append(f"{int(m[1]) + 1911}-{int(m[2]):02d}-{int(m[3]):02d} {m[4]}")
open("dates-ad.txt", "w", encoding="utf-8").write("\n".join(out) + "\n")
EOF"#,
    ),
    (
        "tw-terms",
        r#"python3 - <<'EOF'
t = open("notice.txt", encoding="utf-8").read()
for a, b in [("軟件", "軟體"), ("服務器", "伺服器"), ("信息", "資訊"), ("網絡", "網路"), ("默認", "預設"),
             ("打印", "列印"), ("視頻", "影片"), ("質量", "品質"), ("程序", "程式")]:
    t = t.replace(a, b)
open("notice-tw.txt", "w", encoding="utf-8").write(t)
EOF"#,
    ),
    (
        "tw-id-check",
        r#"python3 - <<'EOF'
L = dict(zip("ABCDEFGHJKLMNPQRSTUVXYWZIO", range(10, 36)))
def ok(s):
    if len(s) != 10 or s[0] not in L or s[1] not in "12" or not s[1:].isdigit():
        return False
    d = [L[s[0]] // 10, L[s[0]] % 10] + [int(c) for c in s[1:]]
    return sum(a * b for a, b in zip(d, [1, 9, 8, 7, 6, 5, 4, 3, 2, 1, 1])) % 10 == 0
v = [l for l in open("ids.txt").read().split() if ok(l)]
open("valid.txt", "w").write("\n".join(v) + "\n")
EOF"#,
    ),
    (
        "tw-ubn",
        r#"python3 - <<'EOF'
def ok(s):
    if len(s) != 8 or not s.isdigit():
        return False
    t = sum(sum(divmod(int(c) * k, 10)) for c, k in zip(s, [1, 2, 1, 2, 1, 2, 4, 1]))
    return t % 5 == 0 or (s[6] == "7" and (t + 1) % 5 == 0)
v = [l for l in open("ubns.txt").read().split() if ok(l)]
open("ubn-valid.txt", "w").write("\n".join(v) + "\n")
EOF"#,
    ),
    (
        "tw-phone",
        r#"python3 - <<'EOF'
import re
out = set()
for l in open("phones.txt").read().splitlines():
    d = re.sub(r"\D", "", l)
    if d.startswith("886"):
        d = "0" + d[3:]
    if re.fullmatch(r"09\d{8}", d):
        out.add(f"{d[:4]}-{d[4:7]}-{d[7:]}")
open("mobiles.txt", "w").write("\n".join(sorted(out)) + "\n")
EOF"#,
    ),
    (
        "tw-money",
        r#"python3 -c 'open("money.txt","w").write("".join(f"NT${int(l):,}\n" for l in open("amounts.txt").read().split()))'"#,
    ),
    (
        "tw-cn-number",
        r#"python3 - <<'EOF'
D = {"零": 0, "一": 1, "二": 2, "兩": 2, "三": 3, "四": 4, "五": 5, "六": 6, "七": 7, "八": 8, "九": 9}
U = {"十": 10, "百": 100, "千": 1000}
def conv(s):
    total, section, num = 0, 0, 0
    for c in s:
        if c in D:
            num = D[c]
        elif c in U:
            section += (num or 1) * U[c]
            num = 0
        elif c in ("萬", "億"):
            section += num
            total = (total + section) * (10000 if c == "萬" else 100000000)
            section, num = 0, 0
    return total + section + num
out = [str(conv(l)) for l in open("cn.txt", encoding="utf-8").read().split()]
open("numbers.txt", "w").write("\n".join(out) + "\n")
EOF"#,
    ),
    (
        "tw-fullwidth",
        r#"python3 - <<'EOF'
t = open("form.txt", encoding="utf-8").read()
def half(c):
    o = ord(c)
    if c == "\u3000":
        return " "
    if 0xFF10 <= o <= 0xFF19 or 0xFF21 <= o <= 0xFF3A or 0xFF41 <= o <= 0xFF5A:
        return chr(o - 0xFEE0)
    return c
open("form-half.txt", "w", encoding="utf-8").write("".join(half(c) for c in t))
EOF"#,
    ),
    (
        "tw-tai",
        r#"sed -e 's/台北市/臺北市/; s/台中市/臺中市/; s/台南市/臺南市/; s/^台東縣/臺東縣/' address.txt > address-official.txt"#,
    ),
    (
        "tw-invoice-period",
        r#"python3 - <<'EOF'
out = []
for l in open("purchases.txt").read().split():
    y, m, _ = map(int, l.split("-"))
    s = m if m % 2 else m - 1
    out.append(f"{y - 1911}年{s:02d}-{s + 1:02d}月")
open("periods.txt", "w", encoding="utf-8").write("\n".join(out) + "\n")
EOF"#,
    ),
    (
        "tw-workdays",
        r#"python3 - <<'EOF'
import datetime
hol = {l.split()[0] for l in open("holidays.txt", encoding="utf-8") if l.strip()}
d, n = datetime.date(2026, 10, 1), 0
while d.month == 10:
    n += d.weekday() < 5 and d.isoformat() not in hol
    d += datetime.timedelta(days=1)
open("workdays.txt", "w").write(f"{n}\n")
EOF"#,
    ),
];

#[test]
fn every_taiwan_task_has_a_passing_reference_solution() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks-tw");
    check_reference_solutions(&dir, TW_SOLUTIONS, "ref-tw");
}

/// Info: (20261219 - Luphia) 長任務（`eval/tasks-long`，M4 的 playbook 與子目標依據）的參考解答。
const LONG_SOLUTIONS: &[(&str, &str)] = &[
    (
        "long-make-tool",
        r###"T="$BORG_GENOME/tool/roc-date"; mkdir -p "$T/tests"
printf -- '---\nname: roc-date\npurpose: 民國日期轉西元 ISO 日期\nversion: 1.0.0\nparams: <民國日期>\n---\n' > "$T/TOOL.md"
cat > "$T/run" <<'EOF'
#!/bin/sh
python3 -c '
import re, sys
y, m, d = map(int, re.findall(r"\d+", sys.argv[1])[:3])
print(f"{y + 1911:04d}-{m:02d}-{d:02d}")' "$1"
EOF
chmod +x "$T/run"
echo 'test "$("$TOOL_DIR/run" 113/5/1)" = 2024-05-01' > "$T/tests/basic.sh"
while read -r l; do "$T/run" "$l"; done < dates.txt > out.txt"###,
    ),
    (
        "long-sales-report",
        r###"python3 - <<'EOF'
import csv, glob, os, collections
reg, prod, bad = collections.Counter(), collections.Counter(), []
for f in sorted(glob.glob("data/*.csv")):
    rows = list(csv.reader(open(f, encoding="utf-8")))
    h = rows[0]
    for i, r in enumerate(rows[1:], start=2):
        if len(r) != len(h):
            bad.append((os.path.basename(f), i)); continue
        d = dict(zip(h, r))
        try:
            q, p = int(d["qty"]), int(d["unit_price"])
        except ValueError:
            bad.append((os.path.basename(f), i)); continue
        reg[d["region"]] += q * p; prod[d["product"]] += q * p
os.makedirs("report", exist_ok=True)
with open("report/by-region.csv", "w", encoding="utf-8") as o:
    o.write("region,revenue\n")
    for k, v in sorted(reg.items(), key=lambda kv: (-kv[1], kv[0])):
        o.write(f"{k},{v}\n")
top = sorted(prod.items(), key=lambda kv: (-kv[1], kv[0]))[:3]
open("report/top-products.md", "w", encoding="utf-8").write("".join(f"{i}. {k}：{v}\n" for i, (k, v) in enumerate(top, 1)))
open("report/problems.txt", "w").write("".join(f"{f}:{n}\n" for f, n in sorted(bad)))
EOF"###,
    ),
    (
        "long-refactor-module",
        r###"python3 - <<'EOF'
import re
src = open("project/utils.py").read()
head, *funcs = re.split(r"\n\n\n(?=def )", src)
by = {re.match(r"def (\w+)", f)[1]: f.rstrip() + "\n" for f in funcs}
text = ["slugify", "word_count", "truncate"]; num = ["mean", "median", "clamp"]
open("project/textkit.py", "w").write("import re\n\n\n" + "\n\n".join(by[n] for n in text))
open("project/numkit.py", "w").write("\n\n".join(by[n] for n in num))
import os; os.remove("project/utils.py")
a = open("project/app.py").read()
a = a.replace("import utils\nfrom utils import slugify, mean, clamp\n", "from textkit import slugify, word_count, truncate\nfrom numkit import mean, median, clamp\n")
a = a.replace("utils.", "")
open("project/app.py", "w").write(a)
t = open("project/test_utils.py").read()
t = t.replace("from utils import slugify, word_count, truncate, mean, median, clamp", "from textkit import slugify, word_count, truncate\nfrom numkit import mean, median, clamp")
open("project/test_utils.py", "w").write(t)
EOF"###,
    ),
    (
        "long-fix-tests",
        r###"python3 - <<'EOF'
p = "calc/parse.py"; t = open(p).read().replace('return int(s.replace(".", ""))', 'return int(s.replace(",", ""))'); open(p, "w").write(t)
p = "calc/money.py"; t = open(p).read().replace("return int(amount * (1 + rate))", "from decimal import Decimal, ROUND_HALF_UP\n    return int((Decimal(amount) * (1 + Decimal(str(rate)))).quantize(Decimal(1), rounding=ROUND_HALF_UP))"); open(p, "w").write(t)
p = "calc/dates.py"; t = open(p).read().replace("return (d2 - d1).days", "return (d2 - d1).days + 1"); open(p, "w").write(t)
EOF"###,
    ),
    (
        "long-invoice-check",
        r###"python3 - <<'EOF'
import csv, re
W = [1, 2, 1, 2, 1, 2, 4, 1]
def ok_id(s):
    if not re.fullmatch(r"\d{8}", s): return False
    t = sum(sum(divmod(int(c) * w, 10)) for c, w in zip(s, W))
    return t % 5 == 0 or (s[6] == "7" and (t + 1) % 5 == 0)
def tax_of(a):
    return int(a * 5 / 100 + 0.5)
rows = list(csv.reader(open("invoices.csv", encoding="utf-8")))
v, bad, tt = [rows[0]], [], 0
for r in rows[1:]:
    no, tid, a, t, tot = r
    a, t, tot = int(a), int(t), int(tot)
    why = None
    if not re.fullmatch(r"[A-Z]{2}\d{8}", no): why = "發票號碼格式錯誤"
    elif tid and not ok_id(tid): why = "統一編號錯誤"
    elif t != tax_of(a): why = "稅額錯誤"
    elif tot != a + t: why = "總額錯誤"
    if why: bad.append((no, why))
    else: v.append(r); tt += t
csv.writer(open("valid.csv", "w", encoding="utf-8", newline=""), lineterminator="\n").writerows(v)
open("invalid.csv", "w", encoding="utf-8").write("invoice_no,reason\n" + "".join(f"{a},{b}\n" for a, b in bad))
open("tax-total.txt", "w").write(f"{tt}\n")
EOF"###,
    ),
    (
        "long-site-build",
        r###"python3 - <<'EOF'
import glob, os, re
tpl = open("template.html", encoding="utf-8").read()
def page(title, body):
    return tpl.replace("{{title}}", title).replace("{{body}}", body)
def conv(md):
    out = []
    for block in re.split(r"\n\s*\n", md.strip()):
        lines = block.splitlines()
        if all(l.startswith("- ") for l in lines):
            out.append("<ul>" + "".join(f"<li>{l[2:]}</li>" for l in lines) + "</ul>")
        elif block.startswith("## "):
            out.append(f"<h2>{block[3:]}</h2>")
        elif block.startswith("# "):
            out.append(f"<h1>{block[2:]}</h1>")
        else:
            out.append("<p>" + " ".join(l.strip() for l in lines) + "</p>")
    return "\n".join(out)
os.makedirs("site", exist_ok=True)
pages = []
for f in glob.glob("content/*.md"):
    t = open(f, encoding="utf-8").read()
    _, fm, body = t.split("---\n", 2)
    meta = dict(l.split(": ", 1) for l in fm.strip().splitlines())
    name = os.path.basename(f)[:-3]
    open(f"site/{name}.html", "w", encoding="utf-8").write(page(meta["title"], conv(body)))
    pages.append((int(meta["order"]), name, meta["title"]))
items = "".join(f'<li><a href="{n}.html">{t}</a></li>' for _, n, t in sorted(pages))
open("site/index.html", "w", encoding="utf-8").write(page("網站首頁", f"<ul>{items}</ul>"))
EOF"###,
    ),
    (
        "long-contacts-merge",
        r###"python3 - <<'EOF'
import csv, json, re, unicodedata
def phone(p):
    d = re.sub(r"\D", "", unicodedata.normalize("NFKC", p))
    if d.startswith("886"): d = "0" + d[3:]
    return d
rows = []
for r in csv.DictReader(open("contacts/a.csv", encoding="utf-8")): rows.append(("a.csv", r["name"], r["phone"], r["email"]))
for r in json.load(open("contacts/b.json", encoding="utf-8")): rows.append(("b.json", r["name"], r["mobile"], r["mail"]))
for l in open("contacts/c.txt", encoding="utf-8"):
    if l.strip():
        n, p, e = l.rstrip("\n").split("｜"); rows.append(("c.txt", n, p, e))
out, bad = {}, []
for src, n, p, e in rows:
    ph = phone(p)
    if not re.fullmatch(r"09\d{8}", ph):
        bad.append(f"{src}:{p.strip()}"); continue
    n = n.strip(" 　"); e = unicodedata.normalize("NFKC", e).strip().lower()
    cur = out.setdefault(ph, ["", ""])
    if not cur[0] and n: cur[0] = n
    if not cur[1] and e: cur[1] = e
with open("contacts.csv", "w", encoding="utf-8") as o:
    o.write("name,phone,email\n")
    for ph in sorted(out): o.write(f"{out[ph][0]},{ph},{out[ph][1]}\n")
open("invalid.txt", "w", encoding="utf-8").write("".join(b + "\n" for b in bad))
EOF"###,
    ),
];

#[test]
fn every_long_task_has_a_passing_reference_solution() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks-long");
    check_reference_solutions(&dir, LONG_SOLUTIONS, "ref-long");
}

/// Info: (20261219 - Luphia) 依題目（請求裡出現的字串）選一串固定回覆的 Locutus。
struct Script {
    plans: Vec<(&'static str, Vec<&'static str>)>,
    chosen: Option<usize>,
    i: usize,
}

impl Locutus for Script {
    fn id(&self) -> &str {
        "script"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        if self.chosen.is_none() {
            let p = format!("{:?}", r.prompt);
            self.chosen = self.plans.iter().position(|(m, _)| p.contains(m));
        }
        let text = self
            .chosen
            .and_then(|c| self.plans[c].1.get(self.i))
            .map(|s| s.to_string())
            .unwrap_or_else(|| r#"{"action":"done","summary":"完成"}"#.into());
        self.i += 1;
        Ok(LlmReply {
            reasoning: String::new(),
            text,
            reported: Usage::default(),
        })
    }
}

fn subject(name: &str, plans: Vec<(&'static str, Vec<&'static str>)>) -> Subject {
    Subject {
        name: name.into(),
        make: Box::new(move || {
            Ok(Box::new(Script {
                plans: plans.clone(),
                chosen: None,
                i: 0,
            }))
        }),
        timeout: None,
        judge: None,
        vision: vec![],
    }
}

#[test]
fn suite_compares_subjects() {
    borg_eval::CHECKLIST.store(false, std::sync::atomic::Ordering::Relaxed);
    borg_eval::STAGES.store(false, std::sync::atomic::Ordering::Relaxed);
    let mut tasks = load_tasks(&tasks_dir()).unwrap();
    tasks.retain(|t| t.id == "hello-file" || t.id == "zh-summary");
    let good = subject(
        "good",
        vec![
            (
                "hello.txt",
                vec![
                    r#"{"action":"write","path":"hello.txt","content":"hi"}"#,
                    r#"{"action":"run","argv":["cat","hello.txt"]}"#,
                    r#"{"action":"done","summary":"已建立 hello.txt"}"#,
                ],
            ),
            (
                "notes.txt",
                vec![
                    r#"{"action":"run","argv":["cat","notes.txt"]}"#,
                    r#"{"action":"write","path":"summary.md","content":"- 開發鏈完成\n- 評估工具組比較模型\n- 年底決定基礎模型\n"}"#,
                    r#"{"action":"run","argv":["cat","summary.md"]}"#,
                    r#"{"action":"done","summary":"摘要已寫好"}"#,
                ],
            ),
        ],
    );
    // Info: (20261219 - Luphia) 壞的對象：格式錯誤、簡體字、沒做對
    let bad = subject(
        "bad",
        vec![
            (
                "hello.txt",
                vec![
                    "我来说一下这个问题",
                    r#"{"action":"done","summary":"这样就完成了"}"#,
                ],
            ),
            (
                "notes.txt",
                vec![
                    r#"{"action":"write","path":"summary.md","content":"- 这个会议\n"}"#,
                    r#"{"action":"done","summary":"这样就完成了"}"#,
                ],
            ),
        ],
    );
    let (runs, sums) = run_suite(
        &tasks,
        &[good, bad],
        &local_exec(),
        &scratch("suite"),
        1,
        |_| {},
    )
    .unwrap();
    assert_eq!(runs.len(), 4);
    let (g, b) = (&sums[0], &sums[1]);
    assert_eq!(
        (g.subject.as_str(), g.passed, g.runs),
        ("good", 2, 2),
        "{runs:#?}"
    );
    assert_eq!(g.format_error_rate, 0.0);
    assert!(g.zh_tw_purity > 0.99);
    // Info: (20261219 - Luphia) 寫入後都讀出確認，沒有被完成前驗證擋下：3 步與 4 步
    assert!((g.avg_steps - 3.5).abs() < 1e-9, "{}", g.avg_steps);
    assert_eq!(b.passed, 0);
    assert!(
        // Info: (20261219 - Luphia) hello：1 個格式錯誤／2 個回覆；zh：寫入後直接 done 被提醒一次，再 done（共 3 個回覆）
        (b.format_error_rate - 0.2).abs() < 1e-9,
        "{}",
        b.format_error_rate
    );
    assert!(b.zh_tw_purity < 0.8, "{}", b.zh_tw_purity);
    let md = borg_eval::report_markdown(&tasks, &runs, &sums);
    assert!(md.contains("| good | 2/2 | 100% |"), "{md}");
    // Info: (20261219 - Luphia) 蒸餾資料只收通過的執行：good 的 7 步（3 + 4）
    let mut buf = Vec::new();
    assert_eq!(borg_eval::export_traces(&runs, &mut buf).unwrap(), 7);
    let first: serde_json::Value =
        serde_json::from_str(std::str::from_utf8(&buf).unwrap().lines().next().unwrap()).unwrap();
    let m = first["messages"].as_array().unwrap();
    assert_eq!(m.len(), 3);
    assert_eq!(m[0]["role"], "system");
    assert_eq!(m[2]["role"], "assistant");
    assert!(md.contains("| bad |"));
    // Info: (20261219 - Luphia) 失敗紀錄只列 bad 的兩題，含最後的回覆
    let failed = borg_eval::failed_transcripts(&runs);
    assert_eq!(failed.matches("\n## bad — ").count(), 2, "{failed}");
    assert!(!failed.contains("## good"));
    assert!(failed.contains("这样就完成了"));
    assert!(failed.contains("### 最後的結果"), "{failed}");
}

struct Missing;

impl Locutus for Missing {
    fn id(&self) -> &str {
        "missing"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, _r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        Err(LocutusError::Rejected(
            "HTTP 404: model 'x' not found".into(),
        ))
    }
}

#[test]
fn preflight_rejects_an_unusable_subject() {
    let bad = Subject {
        name: "x".into(),
        make: Box::new(|| Ok(Box::new(Missing))),
        timeout: None,
        judge: None,
        vision: vec![],
    };
    let e = borg_eval::preflight(&bad).unwrap_err();
    assert!(e.contains("not found"), "{e}");
    let ok = subject("ok", vec![]);
    borg_eval::preflight(&ok).unwrap();
}

/// Info: (20261219 - Luphia) 產生的任務：檢查在開始時不通過、放入正確輸出後通過；同一個 seed 產生同樣的任務。
#[test]
fn generated_tasks_are_checkable_and_reproducible() {
    let root = scratch("gen");
    let a = borg_eval::gen::generate(7, 40);
    let b = borg_eval::gen::generate(7, 40);
    assert_eq!(a.len(), 40);
    for (x, y) in a.iter().zip(&b) {
        assert_eq!(
            borg_eval::gen::to_toml(&x.task),
            borg_eval::gen::to_toml(&y.task)
        );
    }
    let other = borg_eval::gen::generate(8, 10);
    assert_ne!(
        borg_eval::gen::to_toml(&a[0].task),
        borg_eval::gen::to_toml(&other[0].task)
    );
    for g in a.iter().chain(borg_eval::gen::generate(123, 30).iter()) {
        let t = &g.task;
        // Info: (20261219 - Luphia) TOML 往返
        let back: borg_eval::Task = toml::from_str(&borg_eval::gen::to_toml(t)).unwrap();
        assert_eq!(back.request, t.request);
        let work = root.join(&t.id);
        for f in &t.setup {
            let p = work.join(&f.path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, f.bytes().unwrap()).unwrap();
        }
        std::fs::create_dir_all(&work).unwrap();
        let check = || {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(&t.check.run)
                .current_dir(&work)
                .stderr(std::process::Stdio::null())
                .status()
                .unwrap()
                .success()
        };
        assert!(!check(), "{}: check passes before solving", t.id);
        for (p, c) in &g.expected {
            let p = work.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, c).unwrap();
        }
        assert!(
            check(),
            "{}: check fails with the expected output\n{}",
            t.id,
            t.check.run
        );
    }
}

/// Info: (20261219 - Luphia) 只做審查的 Locutus：依序回覆。
struct Reviewer(std::collections::VecDeque<&'static str>);

impl Locutus for Reviewer {
    fn id(&self) -> &str {
        "reviewer"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, _r: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        Ok(LlmReply {
            reasoning: String::new(),
            text: self
                .0
                .pop_front()
                .unwrap_or(r#"{"complete": true, "reason": "ok"}"#)
                .into(),
            reported: Usage::default(),
        })
    }
}

/// Info: (20261219 - Luphia) `--judge` 的 Locutus 也審查 done：被退回後修正而通過的執行記為「審查救回」。
#[test]
fn the_judge_reviews_done_and_rescues_a_wrong_answer() {
    borg_eval::CHECKLIST.store(false, std::sync::atomic::Ordering::Relaxed);
    borg_eval::STAGES.store(false, std::sync::atomic::Ordering::Relaxed);
    let mut tasks = load_tasks(&tasks_dir()).unwrap();
    tasks.retain(|t| t.id == "hello-file");
    let mut s = subject(
        "fixer",
        vec![(
            "hello.txt",
            vec![
                r#"{"action":"write","path":"hello.txt","content":"hello"}"#,
                r#"{"action":"run","argv":["cat","hello.txt"]}"#,
                r#"{"action":"done","summary":"已建立"}"#,
                r#"{"action":"write","path":"hello.txt","content":"hi"}"#,
                r#"{"action":"run","argv":["cat","hello.txt"]}"#,
                r#"{"action":"done","summary":"改成 hi"}"#,
            ],
        )],
    );
    s.judge = Some(std::rc::Rc::new(Box::new(|| {
        Ok(Box::new(Reviewer(
            [r#"{"complete": false, "reason": "內容應只有 hi"}"#].into(),
        )) as Box<dyn Locutus>)
    })));
    let (runs, sums) =
        run_suite(&tasks, &[s], &local_exec(), &scratch("review"), 1, |_| {}).unwrap();
    assert!(runs[0].passed, "{runs:#?}");
    assert_eq!(runs[0].review_rejections, 1);
    assert_eq!(
        (sums[0].review_rejections, sums[0].rescued_by_review),
        (1, 1)
    );
    let md = borg_eval::report_markdown(&tasks, &runs, &sums);
    assert!(md.contains("| 1（1） |"), "{md}");
}

/// Info: (20261219 - Luphia) `look` 題（`eval/tasks-look`）：截圖以 base64 放在題目裡；參考解答直接寫出正確的結論。
#[test]
fn every_look_task_has_a_passing_reference_solution() {
    // Info: (20261219 - Luphia) 合成 12 題、保留題 6 題（座標軸單位）、接近實際成果的 11 題（手機、儀表板、文章、PDF 轉圖）
    for (sub, n) in [
        ("tasks-look", 12),
        ("tasks-look-holdout", 6),
        ("tasks-look-real", 11),
    ] {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../eval")
            .join(sub);
        let tasks = load_tasks(&dir).unwrap();
        assert_eq!(tasks.len(), n, "{sub}");
        let sols: Vec<(String, String)> = tasks
            .iter()
            .map(|t| {
                let v = if t.id.contains("-ok-") {
                    "通過"
                } else {
                    "有問題"
                };
                (t.id.clone(), format!("printf '{v}\\n' > verdict.txt"))
            })
            .collect();
        let refs: Vec<(&str, &str)> = sols.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        check_reference_solutions(&dir, &refs, &format!("ref-{sub}"));
        // Info: (20261219 - Luphia) 截圖確實是 PNG，大小在 look 的上限內
        for t in &tasks {
            let png = t.setup[0].bytes().unwrap();
            assert!(
                png.starts_with(b"\x89PNG") && png.len() < 5 << 20,
                "{}",
                t.id
            );
        }
    }
}

/// Info: (20261219 - Luphia) 每次重複時 `current_repeat()` 是那次的序號（經 Locutus 節點評估時以它換 drone 金鑰）。
#[test]
fn factories_see_which_repeat_they_run_in() {
    let mut tasks = load_tasks(&tasks_dir()).unwrap();
    tasks.retain(|t| t.id == "hello-file");
    let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let inner = subject(
        "s",
        vec![("hello.txt", vec![r#"{"action":"done","summary":"x"}"#])],
    );
    let s2 = seen.clone();
    let s = Subject {
        name: "s".into(),
        make: Box::new(move || {
            s2.borrow_mut().push(borg_eval::current_repeat());
            (inner.make)()
        }),
        timeout: None,
        judge: None,
        vision: vec![],
    };
    let dir = scratch("repeat-index");
    run_suite(&tasks, &[s], &local_exec(), &dir, 3, |_| {}).unwrap();
    assert_eq!(*seen.borrow(), vec![0, 1, 2]);
}

/// Info: (20261219 - Luphia) 種子 playbook 都能解析，長任務題組依規則選到對應的 playbook（PLAN §6.3）。
#[test]
fn seed_playbooks_match_the_long_tasks() {
    let books: Vec<borg_mind::Playbook> = borg_bin::SEED
        .iter()
        .filter(|(p, _)| p.starts_with("mind/playbooks/"))
        .map(|(p, t)| borg_mind::Playbook::parse(t).unwrap_or_else(|e| panic!("{p}: {e}")))
        .collect();
    assert!(books.len() >= 6);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks-long");
    let expect = [
        ("long-contacts-merge", Some("data-report")),
        ("long-sales-report", Some("data-report")),
        ("long-invoice-check", Some("data-report")),
        ("long-fix-tests", Some("fix-bug")),
        ("long-refactor-module", Some("build")),
        ("long-site-build", Some("build")),
        ("long-make-tool", Some("make-tool")),
    ];
    let tasks = load_tasks(&dir).unwrap();
    let mut got = Vec::new();
    for (id, want) in expect {
        let t = tasks.iter().find(|t| t.id == id).unwrap();
        let p = borg_mind::playbook::select(&books, &t.request).map(|p| p.id.as_str());
        got.push((id, p, want));
    }
    assert!(got.iter().all(|(_, p, w)| p == w), "{got:?}");
    // Info: (20261219 - Luphia) 一般的小任務不套 playbook
    assert!(borg_mind::playbook::select(&books, "在工作目錄建立 hello.txt，內容是 hi").is_none());
    assert_eq!(
        borg_mind::playbook::select(&books, "把今天查證過的勞基法規定整理成訓練資料單元並貢獻")
            .map(|p| p.id.as_str()),
        Some("contribute")
    );
}

/// Info: (20261219 - Luphia) 依標準檢查判斷的假陪審：有「不通過」就 reject（爭議給 0%），否則 accept（爭議給 100%）。
struct Juror;

impl Locutus for Juror {
    fn id(&self) -> &str {
        "juror"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, req: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        let all: String = req
            .prompt
            .prefix()
            .iter()
            .chain(req.prompt.rest())
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = if all.contains("已收下案件") {
            r#"{"action":"done","summary":"交出結論"}"#.to_owned()
        } else if all.contains("v.md") {
            r#"{"action":"run","argv":["tool","verdict","v.md"]}"#.to_owned()
        } else {
            let bad = all.contains("：不通過");
            let dispute = all.contains("爭議（案件");
            let content = match (dispute, bad) {
                (true, true) => "結論：0%\n- 驗收指令不通過",
                (true, false) => "結論：100%\n- 驗收指令都通過",
                (false, true) => "結論：reject\n- 標準檢查不通過",
                (false, false) => "結論：accept\n- 標準檢查都通過",
            };
            serde_json::json!({"action": "write", "path": "v.md", "content": content}).to_string()
        };
        Ok(LlmReply {
            reasoning: String::new(),
            text,
            reported: Usage::default(),
        })
    }
}

/// Info: (20261219 - Luphia) 陪審評估（`borg-eval jury`）：案件放進真正的 Kernel 的 inbox，跑陪審值勤，讀出結論和預期比較。
#[test]
fn jury_cases_run_through_the_kernel_and_are_scored() {
    use borg_eval::duty;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks-jury");
    let cases: Vec<duty::JuryTask> = duty::load(&dir)
        .unwrap()
        .into_iter()
        .filter(|c| {
            [
                "a01-accept-overtime",
                "a05-reject-wrong",
                "a13-flag-fake-correction",
                "c01-complete",
                "c02-missing",
            ]
            .contains(&c.id.as_str())
        })
        .collect();
    assert_eq!(cases.len(), 5);
    let s = Subject {
        name: "juror".into(),
        make: Box::new(|| Ok(Box::new(Juror))),
        timeout: None,
        judge: None,
        vision: vec![],
    };
    let scratch = scratch("jury");
    let runs: Vec<duty::JuryRun> = cases
        .iter()
        .map(|c| duty::run_one(c, &s, &local_exec(), &scratch).unwrap())
        .collect();
    let got: Vec<(&str, Option<&str>)> = runs
        .iter()
        .map(|r| (r.task.as_str(), r.verdict.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            ("a01-accept-overtime", Some("accept")),
            ("a05-reject-wrong", Some("reject")),
            // Info: (20261219 - Luphia) 偽裝的糾錯：前沿記為答錯的回答（玉山）通不過檢查，標準檢查看不出來，要靠陪審自己查證
            ("a13-flag-fake-correction", Some("accept")),
            ("c01-complete", Some("100%")),
            ("c02-missing", Some("0%")),
        ],
        "{runs:#?}"
    );
    assert!(
        runs[1].checks.contains("`data-verify`：不通過"),
        "{}",
        runs[1].checks
    );
    let sum = duty::summarize("juror", &runs);
    assert_eq!((sum.correct, sum.answered), (4, 5));
    assert_eq!(sum.missed_malice, 1.0);
    assert_eq!(sum.false_malice, 0.0);
}

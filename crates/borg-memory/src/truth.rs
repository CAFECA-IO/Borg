//! Info: (20261219 - Luphia)
//! knowledge 的真值維護（PLAN §9.7.2）。檔案是唯一的真相：狀態寫在每一頁的 frontmatter。
//!
//! - **時效**：`reverify_after`（或 `valid_until`）到期的頁標為 `stale`；檢索時排到後面並註明「可能過期」。
//! - **依賴傳播**：一頁被證實錯誤或有爭議時，依 `derived_from` 找出所有下游頁面（遞移），一起標為
//!   `disputed`，不會只修一頁。
//! - **矛盾偵測**：談同一件事的兩頁（彼此的標題互相檢索得到），同一個「名稱＋數值」寫了不同的數字時，
//!   兩頁都標為 `disputed`。
//! - 改變狀態時在 frontmatter 加 `status_reason`；舊內容保留在基因組倉庫的版本紀錄。
//! - 時間由呼叫者傳入。

use crate::{parse, Index, Page};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Info: (20261219 - Luphia) `YYYY-MM-DD` 或秒數 → 秒（UTC 午夜）。
pub fn parse_time(v: &str) -> Option<u64> {
    let v = v.trim();
    if let Ok(n) = v.parse::<u64>() {
        return Some(n);
    }
    let mut it = v.split('-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Info: (20261219 - Luphia) Howard Hinnant 的 days_from_civil
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400).ok()
}

/// Info: (20261219 - Luphia) 一次狀態變更。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub path: String,
    pub from: String,
    pub to: String,
    pub reason: String,
}

/// Info: (20261219 - Luphia) 改寫一頁 frontmatter 的 `status` 與 `status_reason`（沒有 frontmatter 時加上）。
pub fn set_status(root: &Path, path: &str, status: &str, reason: &str) -> Result<(), String> {
    let full = root.join(path);
    let text = std::fs::read_to_string(&full).map_err(|e| format!("{path}: {e}"))?;
    let reason = reason.replace('\n', " ");
    let out = match text
        .strip_prefix("---\n")
        .and_then(|r| r.find("\n---").map(|i| (r, i)))
    {
        Some((rest, end)) => {
            let mut lines: Vec<String> = rest[..end]
                .lines()
                .filter(|l| {
                    let k = l.split(':').next().unwrap_or("").trim();
                    k != "status" && k != "status_reason"
                })
                .map(str::to_owned)
                .collect();
            lines.push(format!("status: {status}"));
            lines.push(format!("status_reason: {reason}"));
            format!("---\n{}{}", lines.join("\n"), &rest[end..])
        }
        None => format!("---\nstatus: {status}\nstatus_reason: {reason}\n---\n{text}"),
    };
    std::fs::write(&full, out).map_err(|e| e.to_string())
}

fn knowledge_pages(root: &Path) -> Vec<Page> {
    let mut out = Vec::new();
    let mut stack = vec![root.join("knowledge")];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "md") {
                if let (Ok(rel), Ok(t)) = (p.strip_prefix(root), std::fs::read_to_string(&p)) {
                    out.push(parse(&rel.to_string_lossy().replace('\\', "/"), &t));
                }
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

/// Info: (20261219 - Luphia) 到期的頁標為 `stale`。
pub fn expire(root: &Path, now: u64) -> Result<Vec<Change>, String> {
    let mut v = Vec::new();
    for p in knowledge_pages(root) {
        let due = p.reverify_after.is_some_and(|t| t <= now);
        if due && matches!(p.status.as_str(), "" | "verified" | "unverified") {
            let reason = "超過 reverify_after，待重新驗證".to_owned();
            set_status(root, &p.path, "stale", &reason)?;
            v.push(Change {
                path: p.path,
                from: p.status,
                to: "stale".into(),
                reason,
            });
        }
    }
    Ok(v)
}

/// Info: (20261219 - Luphia) 標記一頁有錯（`disputed` 或 `retracted`），並把所有下游頁面標為 `disputed`。
pub fn mark(root: &Path, path: &str, status: &str, reason: &str) -> Result<Vec<Change>, String> {
    let pages = knowledge_pages(root);
    let by: BTreeMap<&str, &Page> = pages.iter().map(|p| (p.path.as_str(), p)).collect();
    let mut changes = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut queue = vec![(path.to_owned(), status.to_owned(), reason.to_owned())];
    while let Some((p, st, why)) = queue.pop() {
        if !seen.insert(p.clone()) {
            continue;
        }
        let Some(page) = by.get(p.as_str()) else {
            continue;
        };
        if page.status != "retracted" && page.status != st {
            set_status(root, &p, &st, &why)?;
            changes.push(Change {
                path: p.clone(),
                from: page.status.clone(),
                to: st.clone(),
                reason: why.clone(),
            });
        }
        for down in pages
            .iter()
            .filter(|x| x.derived_from.iter().any(|d| d == &p))
        {
            queue.push((
                down.path.clone(),
                "disputed".into(),
                format!("依據的 {p} 被標為 {st}"),
            ));
        }
    }
    Ok(changes)
}

/// Info: (20261219 - Luphia) 頁面裡的「名稱＋數值」：數字前面最多 6 個中文字或一個英文詞當名稱，數字後面接單位（%、元、天…）。
pub fn facts(body: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let cs: Vec<char> = body.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        if !cs[i].is_ascii_digit() || (i > 0 && (cs[i - 1].is_ascii_digit() || cs[i - 1] == '.')) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.') {
            j += 1;
        }
        let num: String = cs[i..j].iter().collect();
        let unit: String = cs[j..]
            .iter()
            .skip_while(|c| **c == ' ')
            .take_while(|c| **c == '%' || "元天日年月歲次小時分鐘秒公斤公里".contains(**c))
            .take(2)
            .collect();
        // Info: (20261219 - Luphia) 名稱：跳過空白與「是、為、：」
        let mut k = i;
        while k > 0 && (cs[k - 1].is_whitespace() || "是為：:=約".contains(cs[k - 1])) {
            k -= 1;
        }
        let end = k;
        while k > 0 && ('\u{3400}'..='\u{9fff}').contains(&cs[k - 1]) && end - k < 6 {
            k -= 1;
        }
        let name: String = cs[k..end].iter().collect();
        if name.chars().count() >= 2 && !unit.is_empty() {
            out.entry(format!("{name}|{unit}")).or_insert(num);
        }
        i = j;
    }
    out
}

/// Info: (20261219 - Luphia) 矛盾偵測：彼此檢索得到（同一件事）的兩頁，同一個名稱與單位寫了不同的數值，兩頁都標為 `disputed`。
pub fn contradictions(ix: &Index, root: &Path) -> Result<Vec<Change>, String> {
    let pages: Vec<Page> = knowledge_pages(root)
        .into_iter()
        .filter(|p| p.status != "retracted")
        .collect();
    let mut changes = Vec::new();
    let mut flagged: BTreeSet<String> = BTreeSet::new();
    for a in &pages {
        let fa = facts(&a.body);
        if fa.is_empty() {
            continue;
        }
        for h in ix.search(&a.title, 5)? {
            if h.path <= a.path || !h.path.starts_with("knowledge/") {
                continue;
            }
            let Some(b) = pages.iter().find(|p| p.path == h.path) else {
                continue;
            };
            let fb = facts(&b.body);
            let diff: Vec<String> = fa
                .iter()
                .filter_map(|(k, v)| {
                    let w = fb.get(k)?;
                    (w != v).then(|| {
                        let (name, unit) = k.split_once('|').unwrap_or((k, ""));
                        format!("{name}：{v}{unit} 與 {w}{unit}")
                    })
                })
                .collect();
            if diff.is_empty() {
                continue;
            }
            for (x, y) in [(a, b), (b, a)] {
                if flagged.insert(x.path.clone()) {
                    let reason = format!("與 {} 矛盾（{}）", y.path, diff.join("；"));
                    changes.extend(mark(root, &x.path, "disputed", &reason)?);
                }
            }
        }
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("truth-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("knowledge/tw")).unwrap();
        p
    }

    #[test]
    fn dates_are_parsed() {
        assert_eq!(parse_time("1970-01-02"), Some(86_400));
        assert_eq!(parse_time("2026-11-14"), Some(1_794_614_400));
        assert_eq!(parse_time("x"), None);
    }

    #[test]
    fn expired_pages_go_stale_and_errors_propagate_downstream() {
        let r = root("prop");
        let w = |p: &str, t: &str| std::fs::write(r.join(p), t).unwrap();
        w(
            "knowledge/tw/vat.md",
            "---\ntitle: 營業稅\nstatus: verified\nreverify_after: 1970-01-03\n---\n稅率 5%\n",
        );
        w(
            "knowledge/tw/invoice.md",
            "---\ntitle: 發票\nderived_from: knowledge/tw/vat.md\n---\n依營業稅計算\n",
        );
        w(
            "knowledge/tw/report.md",
            "---\ntitle: 報表\nderived_from: knowledge/tw/invoice.md\n---\n依發票\n",
        );
        w("knowledge/tw/other.md", "---\ntitle: 其他\n---\n無關\n");
        assert!(expire(&r, 86_400).unwrap().is_empty());
        let c = expire(&r, 3 * 86_400).unwrap();
        assert_eq!(c.len(), 1);
        let vat = std::fs::read_to_string(r.join("knowledge/tw/vat.md")).unwrap();
        assert!(
            vat.contains("status: stale") && vat.contains("title: 營業稅"),
            "{vat}"
        );
        let c = mark(&r, "knowledge/tw/vat.md", "retracted", "稅率寫錯").unwrap();
        let paths: Vec<&str> = c.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(
            paths,
            vec![
                "knowledge/tw/vat.md",
                "knowledge/tw/invoice.md",
                "knowledge/tw/report.md"
            ]
        );
        assert_eq!(c[2].to, "disputed");
        let other = std::fs::read_to_string(r.join("knowledge/tw/other.md")).unwrap();
        assert!(!other.contains("status"));
    }

    #[test]
    fn contradicting_pages_are_both_disputed() {
        let r = root("contra");
        std::fs::write(
            r.join("knowledge/tw/a.md"),
            "---\ntitle: 營業稅率\n---\n營業稅率是 5%，申報期 2 個月\n",
        )
        .unwrap();
        std::fs::write(
            r.join("knowledge/tw/b.md"),
            "---\ntitle: 營業稅率說明\n---\n營業稅率 6%，申報期 2 個月\n",
        )
        .unwrap();
        std::fs::write(
            r.join("knowledge/tw/c.md"),
            "---\ntitle: 勞保\n---\n費率 12%\n",
        )
        .unwrap();
        let mut ix = Index::in_memory(&r).unwrap();
        ix.sync().unwrap();
        let c = contradictions(&ix, &r).unwrap();
        let paths: BTreeSet<&str> = c.iter().map(|x| x.path.as_str()).collect();
        assert_eq!(
            paths,
            BTreeSet::from(["knowledge/tw/a.md", "knowledge/tw/b.md"])
        );
        assert!(
            c[0].reason.contains("5%") && c[0].reason.contains("6%"),
            "{c:?}"
        );
        // Info: (20261219 - Luphia) 有爭議的頁在檢索時排到後面並註明
        ix.sync().unwrap();
        let hits = ix.search_hybrid("營業稅率", 5).unwrap();
        assert!(
            hits.iter().all(|h| h.snippet.starts_with("（有爭議")),
            "{hits:?}"
        );
    }

    #[test]
    fn facts_pair_names_with_numbers() {
        let f = facts("營業稅率是 5%，保存 10 年。版本 3");
        assert_eq!(f.get("營業稅率|%").map(String::as_str), Some("5"));
        assert_eq!(f.get("保存|年").map(String::as_str), Some("10"));
        assert_eq!(f.len(), 2);
    }
}

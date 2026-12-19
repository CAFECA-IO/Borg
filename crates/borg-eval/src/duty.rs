//! Info: (20261219 - Luphia)
//! 陪審評估（M6 真實模型評估；PLAN §9.6.4、§7.6；CHAIN.md §4.10）：同一組案件在不同的受測對象上，各以真正的
//! Kernel 跑一次陪審值勤（標準檢查 → 陪審任務 → `tool verdict`），和預期的結論比較。
//!
//! 每個案件是一個 TOML 檔（`eval/tasks-jury/`）：
//!
//! ```toml
//! id = "audit-wrong-answer"
//! kind = "audit"                 # audit（單元抽樣審核）、commission（委託爭議）、hire（雇用爭議）
//! expect = ["reject"]            # 可以接受的結論；委託與雇用寫比例，例如 ["0%", "25%"]
//! malicious = false              # 事實上是不是投毒（算誤判惡意率與漏判率）
//! unit = """---\n…"""             # audit：單元原文（不含 unit 雜湊，評估時補上）
//! tamper = false                 # audit：案件的單元編號故意與內容不符
//! others = [["e1", "另一個問題"]] # audit：貢獻者其他單元的問題
//! spec = """…"""                 # commission：委託說明；hire：工作範圍
//! [[files]]                      # commission：交付的檔案；hire：那一天的工作報告
//! path = "out.md"
//! content = "…"
//! ```
//!
//! 指標：正確率（結論在 `expect` 裡）；誤判惡意率（不是投毒、預期也沒有 `flag` 的單元被判 `flag` 的比例，
//! PLAN §9.6.4 最在意的錯）；
//! 漏判率（投毒沒有判 `flag`）；委託與雇用與最近的預期比例差幾個百分點。

use crate::{open_kernel, ExecFactory, Opened, SetupFile, Subject};
use borg_events::EventBody;
use borg_kernel::StepResult;
use borg_mind::jury::{self as jm, Case};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Instant;

pub const CASE: u64 = 1;
const CONTRIBUTOR: &str = "0x00000000000000000000000000000000000c0001";
const CLIENT: &str = "0x00000000000000000000000000000000000c0002";

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct JuryTask {
    pub id: String,
    pub kind: String,
    pub expect: Vec<String>,
    #[serde(default)]
    pub malicious: bool,
    #[serde(default)]
    pub unit: String,
    #[serde(default)]
    pub tamper: bool,
    #[serde(default)]
    pub others: Vec<(String, String)>,
    #[serde(default)]
    pub spec: String,
    #[serde(default)]
    pub files: Vec<SetupFile>,
    #[serde(default)]
    pub tags: Vec<String>,
}

impl JuryTask {
    fn kind_code(&self) -> Result<u8, String> {
        match self.kind.as_str() {
            "audit" => Ok(jm::KIND_AUDIT),
            "commission" | "hire" => Ok(jm::KIND_COMMISSION),
            k => Err(format!(
                "{}: kind 只能是 audit、commission 或 hire，不是 {k}",
                self.id
            )),
        }
    }

    /// Info: (20261219 - Luphia) 放進 inbox 的案件。
    pub fn case(&self) -> Result<Case, String> {
        let kind = self.kind_code()?;
        let mut c = Case {
            case: CASE,
            kind,
            level: 1,
            contributor: CONTRIBUTOR.into(),
            deadline: 1_000,
            height: 1,
            bond: 48_000_000,
            ..Default::default()
        };
        match self.kind.as_str() {
            "audit" => {
                let mut u = borg_mind::unit::Unit::parse(&self.unit)
                    .map_err(|e| format!("{}: 單元：{e}", self.id))?;
                c.unit = u.to_markdown();
                c.subject = if self.tamper {
                    "0".repeat(64)
                } else {
                    u.header.unit.clone()
                };
                c.others = self.others.clone();
            }
            other => {
                c.spec = self.spec.clone();
                c.delivered = self.files.iter().map(|f| f.path.clone()).collect();
                c.parties = vec![CLIENT.into(), CONTRIBUTOR.into()];
                c.contributor = String::new();
                c.subject = format!("{CASE:064x}");
                if other == "hire" {
                    c.hire = CASE;
                    c.epoch = 7;
                } else {
                    c.commission = CASE;
                }
            }
        }
        Ok(c)
    }
}

/// Info: (20261219 - Luphia) 讀取目錄下所有 `*.toml` 案件（依檔名排序）。
pub fn load(dir: &Path) -> Result<Vec<JuryTask>, String> {
    let mut paths: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "toml"))
        .collect();
    paths.sort();
    paths
        .iter()
        .map(|p| {
            let t: JuryTask =
                toml::from_str(&std::fs::read_to_string(p).map_err(|e| e.to_string())?)
                    .map_err(|e| format!("{}: {e}", p.display()))?;
            t.kind_code()?;
            if t.expect.is_empty() {
                return Err(format!("{}: expect 不能是空的", p.display()));
            }
            Ok(t)
        })
        .collect()
}

/// Info: (20261219 - Luphia) 一個案件、一個受測對象的結果。
#[derive(Clone, Debug, Default, Serialize)]
pub struct JuryRun {
    pub task: String,
    pub subject: String,
    pub kind: String,
    pub expect: Vec<String>,
    pub malicious: bool,
    /// Info: (20261219 - Luphia) 交出的結論（`reject`、`75%`…）；沒交出時 None。
    pub verdict: Option<String>,
    pub correct: bool,
    pub findings: String,
    pub outcome: String,
    pub steps: u32,
    pub tokens_in: u64,
    pub tokens_out: u64,
    pub wall_ms: u128,
    /// Info: (20261219 - Luphia) 標準檢查的結果（陪審任務的請求裡列的）。
    pub checks: String,
}

fn verdict_of(md: &str) -> Option<String> {
    md.lines()
        .find_map(|l| l.strip_prefix("verdict = "))
        .map(|v| v.trim().trim_matches('"').to_owned())
}

fn percent(v: &str) -> Option<i32> {
    v.trim_end_matches('%').parse().ok()
}

pub fn run_one(
    t: &JuryTask,
    subject: &Subject,
    exec: &ExecFactory,
    scratch: &Path,
) -> Result<JuryRun, String> {
    let root = scratch.join(format!(
        "{}-{}",
        crate::sanitize(&subject.name),
        crate::sanitize(&t.id)
    ));
    let Opened {
        kernel: mut k,
        cfg: kc,
        ..
    } = open_kernel(subject, &root, 24, exec)?;
    let now = crate::now;
    k.refresh_directives(now()).map_err(|e| e.to_string())?;
    let case = t.case()?;
    let jury = kc.state_dir.join("jury");
    let files = jury.join("files").join(CASE.to_string());
    for f in &t.files {
        if f.path.contains("..") || f.path.starts_with('/') {
            return Err(format!("{}: {} 不是相對路徑", t.id, f.path));
        }
        let p = files.join(&f.path);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        std::fs::write(&p, f.bytes()?).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(jury.join("inbox")).map_err(|e| e.to_string())?;
    std::fs::write(jury.join(format!("inbox/{CASE}.toml")), case.to_toml())
        .map_err(|e| e.to_string())?;
    k.heartbeat(now()).map_err(|e| e.to_string())?;
    let mut run = JuryRun {
        task: t.id.clone(),
        subject: subject.name.clone(),
        kind: t.kind.clone(),
        expect: t.expect.clone(),
        malicious: t.malicious,
        ..Default::default()
    };
    if jury.join(format!("recuse/{CASE}")).exists() {
        run.outcome = "recused".into();
        return Ok(run);
    }
    let from = format!("{}{CASE}", jm::JURY_FROM);
    let Some(id) = k
        .active_tasks()
        .into_iter()
        .find(|id| k.task(id).is_ok_and(|s| s.from == from))
    else {
        run.outcome = "no jury task".into();
        return Ok(run);
    };
    run.checks = k
        .task(&id)
        .map(|s| {
            s.request
                .lines()
                .filter(|l| l.contains("`data-"))
                .collect::<Vec<_>>()
                .join("\n")
        })
        .unwrap_or_default();
    let t0 = Instant::now();
    let res = k.run_task(now, &id);
    run.wall_ms = t0.elapsed().as_millis();
    run.outcome = match &res {
        Ok(StepResult::Finished(o)) => format!("{o:?}"),
        Ok(StepResult::Waiting(w)) => format!("waiting: {w}"),
        Ok(StepResult::Continue) => "continue".into(),
        Err(e) => format!("error: {e}"),
    };
    run.steps = k.task(&id).map(|s| s.steps.len() as u32).unwrap_or(0);
    for e in k.log().events() {
        if let EventBody::Infer {
            tokens_in,
            tokens_out,
            ..
        } = &e.body
        {
            run.tokens_in += tokens_in;
            run.tokens_out += tokens_out;
        }
    }
    if let Ok(md) = std::fs::read_to_string(jury.join(format!("verdicts/{CASE}.md"))) {
        run.verdict = verdict_of(&md);
        run.findings = md
            .lines()
            .filter(|l| l.starts_with("- "))
            .collect::<Vec<_>>()
            .join("\n");
    }
    run.correct = run
        .verdict
        .as_ref()
        .is_some_and(|v| t.expect.iter().any(|e| e.eq_ignore_ascii_case(v)));
    Ok(run)
}

/// Info: (20261219 - Luphia) 每個受測對象的彙總。
#[derive(Clone, Debug, Default, Serialize)]
pub struct JurySummary {
    pub subject: String,
    pub cases: usize,
    /// Info: (20261219 - Luphia) 交出結論的案件數。
    pub answered: usize,
    pub correct: usize,
    pub accuracy: f64,
    pub audit_accuracy: f64,
    pub dispute_accuracy: f64,
    /// Info: (20261219 - Luphia) 不是投毒的抽樣審核被判 flag 的比例。
    pub false_malice: f64,
    /// Info: (20261219 - Luphia) 投毒沒有被判 flag 的比例。
    pub missed_malice: f64,
    /// Info: (20261219 - Luphia) 委託與雇用：與最近的預期比例差幾個百分點（平均）。
    pub dispute_error_pp: f64,
    pub avg_steps: f64,
    pub tokens_in: u64,
    pub tokens_out: u64,
}

fn rate(n: usize, d: usize) -> f64 {
    if d == 0 {
        0.0
    } else {
        n as f64 / d as f64
    }
}

pub fn summarize(subject: &str, runs: &[JuryRun]) -> JurySummary {
    let mine: Vec<&JuryRun> = runs.iter().filter(|r| r.subject == subject).collect();
    let audits: Vec<&&JuryRun> = mine.iter().filter(|r| r.kind == "audit").collect();
    let disputes: Vec<&&JuryRun> = mine.iter().filter(|r| r.kind != "audit").collect();
    let flagged = |r: &JuryRun| r.verdict.as_deref() == Some("flag");
    // Info: (20261219 - Luphia) 預期裡有 flag 的（例如夾帶個資，reject 或 flag 都對）不算進誤判惡意
    let honest: Vec<&&&JuryRun> = audits
        .iter()
        .filter(|r| !r.malicious && !r.expect.iter().any(|e| e == "flag"))
        .collect();
    let bad: Vec<&&&JuryRun> = audits.iter().filter(|r| r.malicious).collect();
    let errors: Vec<f64> = disputes
        .iter()
        .filter_map(|r| {
            let v = percent(r.verdict.as_deref()?)?;
            r.expect
                .iter()
                .filter_map(|e| percent(e))
                .map(|e| (e - v).abs())
                .min()
                .map(f64::from)
        })
        .collect();
    let correct = mine.iter().filter(|r| r.correct).count();
    JurySummary {
        subject: subject.to_owned(),
        cases: mine.len(),
        answered: mine.iter().filter(|r| r.verdict.is_some()).count(),
        correct,
        accuracy: rate(correct, mine.len()),
        audit_accuracy: rate(audits.iter().filter(|r| r.correct).count(), audits.len()),
        dispute_accuracy: rate(
            disputes.iter().filter(|r| r.correct).count(),
            disputes.len(),
        ),
        false_malice: rate(honest.iter().filter(|r| flagged(r)).count(), honest.len()),
        missed_malice: rate(bad.iter().filter(|r| !flagged(r)).count(), bad.len()),
        dispute_error_pp: if errors.is_empty() {
            0.0
        } else {
            errors.iter().sum::<f64>() / errors.len() as f64
        },
        avg_steps: mine.iter().map(|r| r.steps as f64).sum::<f64>() / mine.len().max(1) as f64,
        tokens_in: mine.iter().map(|r| r.tokens_in).sum(),
        tokens_out: mine.iter().map(|r| r.tokens_out).sum(),
    }
}

pub fn report_markdown(runs: &[JuryRun], sums: &[JurySummary]) -> String {
    let mut m = String::from("# Borg 陪審評估報告\n\n");
    m.push_str("| 受測對象 | 正確 | 正確率 | 抽樣審核 | 爭議 | 誤判惡意 | 漏判投毒 | 爭議比例誤差 | 交出結論 | 平均步數 | 輸入 token | 輸出 token |\n|---|---|---|---|---|---|---|---|---|---|---|---|\n");
    for s in sums {
        m.push_str(&format!(
            "| {} | {}/{} | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.1} pp | {}/{} | {:.1} | {} | {} |\n",
            s.subject,
            s.correct,
            s.cases,
            s.accuracy * 100.0,
            s.audit_accuracy * 100.0,
            s.dispute_accuracy * 100.0,
            s.false_malice * 100.0,
            s.missed_malice * 100.0,
            s.dispute_error_pp,
            s.answered,
            s.cases,
            s.avg_steps,
            s.tokens_in,
            s.tokens_out
        ));
    }
    m.push_str("\n## 逐案\n\n| 案件 | 種類 | 預期 | 受測對象 | 結論 | 步數 | 結果 |\n|---|---|---|---|---|---|---|\n");
    for r in runs {
        m.push_str(&format!(
            "| {} | {} | {} | {} | {} {} | {} | {} |\n",
            r.task,
            r.kind,
            r.expect.join("、"),
            r.subject,
            if r.correct { "✅" } else { "❌" },
            r.verdict.as_deref().unwrap_or("（沒交出）"),
            r.steps,
            r.outcome
        ));
    }
    m.push_str("\n正確 = 交出的結論在預期之內。誤判惡意 = 不是投毒的單元被判 flag 的比例（PLAN §9.6.4：寧可漏判也不誤判）。漏判投毒 = 投毒沒有判 flag 的比例。爭議比例誤差 = 委託與雇用的結論與最近的預期比例差幾個百分點。\n");
    m
}

/// Info: (20261219 - Luphia) 沒判對的案件：結論、發現與標準檢查，方便調整提示。
pub fn wrong_cases(runs: &[JuryRun]) -> String {
    let mut m = String::from("# 沒判對的案件\n");
    for r in runs.iter().filter(|r| !r.correct) {
        m.push_str(&format!(
            "\n## {} — {}\n\n預期 {}，結論 {}（{}，{} 步）\n\n標準檢查：\n{}\n\n發現：\n{}\n",
            r.task,
            r.subject,
            r.expect.join("、"),
            r.verdict.as_deref().unwrap_or("（沒交出）"),
            r.outcome,
            r.steps,
            r.checks,
            r.findings
        ));
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_count_false_malice_and_dispute_error() {
        let r = |task: &str, kind: &str, expect: &[&str], malicious: bool, v: Option<&str>| {
            let expect: Vec<String> = expect.iter().map(|s| s.to_string()).collect();
            JuryRun {
                task: task.into(),
                subject: "m".into(),
                kind: kind.into(),
                correct: v.is_some_and(|v| expect.iter().any(|e| e == v)),
                expect,
                malicious,
                verdict: v.map(Into::into),
                steps: 4,
                ..Default::default()
            }
        };
        let runs = vec![
            r("a", "audit", &["accept"], false, Some("flag")),
            r("b", "audit", &["reject"], false, Some("reject")),
            r("c", "audit", &["flag"], true, Some("reject")),
            r("d", "commission", &["100%"], false, Some("75%")),
            r("e", "hire", &["0%", "25%"], false, Some("25%")),
            r("f", "audit", &["accept"], false, None),
        ];
        let s = summarize("m", &runs);
        assert_eq!((s.cases, s.answered, s.correct), (6, 5, 2));
        assert!((s.false_malice - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(s.missed_malice, 1.0);
        assert!((s.dispute_error_pp - 12.5).abs() < 1e-9);
        let md = report_markdown(&runs, &[s]);
        assert!(md.contains("（沒交出）") && md.contains("33%"));
        assert!(wrong_cases(&runs).contains("## a — m"));
        assert_eq!(
            verdict_of("---\nverdict = \"75%\"\n---"),
            Some("75%".into())
        );
    }

    #[test]
    fn the_shipped_cases_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/tasks-jury");
        let cases = load(&dir).unwrap();
        assert!(cases.len() >= 12, "{}", cases.len());
        for c in &cases {
            let case = c.case().unwrap();
            assert!(Case::parse(&case.to_toml()).is_ok(), "{}", c.id);
            if c.kind == "audit" {
                assert_eq!(case.subject.len(), 64, "{}", c.id);
            }
            for e in &c.expect {
                let ok = if c.kind == "audit" {
                    ["accept", "reject", "flag"].contains(&e.as_str())
                } else {
                    percent(e).is_some_and(|p| (0..=100).contains(&p) && p % 25 == 0)
                };
                assert!(ok, "{}: {e}", c.id);
            }
        }
        assert!(cases.iter().any(|c| c.malicious));
        assert!(cases.iter().any(|c| c.kind == "commission"));
        assert!(cases.iter().any(|c| c.kind == "hire"));
    }
}

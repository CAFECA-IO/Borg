//! Info: (20261219 - Luphia)
//! 學習議程（PLAN §9.1）：自己出題、自己練習、評估是否學會。
//!
//! - **議程**：`memory/notes/learn-<能力>.md`，frontmatter 有 `ability`、`goal`、`status`（`active`、`passed`、
//!   `stopped`）、`target`（通過標準，預設 0.8）、`budget`（micro-nanite；練習的推論花費上限）。本文寫身體準備、
//!   知識來源等說明。進度不寫在檔案裡，從事件日誌推導（`Practice` 事件）。
//! - **練習題**：`knowledge/<能力>/exercises/<id>.toml`，格式與評估題組相同：`request`、`[[setup]]`（`path`、
//!   `content`）、`[check] run`（通過條件，結束碼 0 才算過）、`max_steps`。題目由小到大以檔名排序。
//! - **通過標準**：每題最近 3 次練習中至少 1 次通過（pass@3）的比例 ≥ `target`，而且最近 3 次練習沒有退步
//!   （沒有在曾經通過的題目上失敗）。
//! - **下一題**：還沒 pass@3 的題目中練習次數最少的（同數時照順序）；都過了就複習最久沒練的。

use serde::Deserialize;
use std::collections::BTreeMap;

pub const ACTIVE: &str = "active";
pub const PASSED: &str = "passed";
pub const STOPPED: &str = "stopped";

/// Info: (20261219 - Luphia) 一份學習議程。
#[derive(Clone, Debug, PartialEq)]
pub struct Agenda {
    pub ability: String,
    pub goal: String,
    pub status: String,
    pub target: f64,
    /// Info: (20261219 - Luphia) 練習的推論花費上限（micro-nanite；0 = 不限）。
    pub budget: u64,
    pub body: String,
}

fn field<'a>(fm: &'a str, k: &str) -> Option<&'a str> {
    fm.lines().find_map(|l| {
        let (a, b) = l.split_once(':')?;
        (a.trim() == k).then(|| b.trim())
    })
}

impl Agenda {
    pub fn new(ability: &str, goal: &str, budget: u64) -> Agenda {
        Agenda {
            ability: ability.into(),
            goal: goal.into(),
            status: ACTIVE.into(),
            target: 0.8,
            budget,
            body: String::new(),
        }
    }

    pub fn parse(md: &str) -> Option<Agenda> {
        let rest = md.strip_prefix("---\n")?;
        let end = rest.find("\n---")?;
        let fm = &rest[..end];
        let ability = field(fm, "ability")?.to_owned();
        if !valid_ability(&ability) {
            return None;
        }
        Some(Agenda {
            ability,
            goal: field(fm, "goal").unwrap_or("").to_owned(),
            status: field(fm, "status").unwrap_or(ACTIVE).to_owned(),
            target: field(fm, "target")
                .and_then(|t| t.parse().ok())
                .unwrap_or(0.8f64)
                .clamp(0.1, 1.0),
            budget: field(fm, "budget")
                .and_then(|b| b.parse().ok())
                .unwrap_or(0),
            body: rest[end + 4..].trim_start_matches(['-', '\n']).to_owned(),
        })
    }

    pub fn to_markdown(&self) -> String {
        format!(
            "---\nability: {}\ngoal: {}\nstatus: {}\ntarget: {}\nbudget: {}\n---\n{}",
            self.ability, self.goal, self.status, self.target, self.budget, self.body
        )
    }

    /// Info: (20261219 - Luphia) 議程檔的相對路徑。
    pub fn path(&self) -> String {
        format!("memory/notes/learn-{}.md", self.ability)
    }

    /// Info: (20261219 - Luphia) 練習題目錄的相對路徑。
    pub fn exercises_dir(&self) -> String {
        format!("knowledge/{}/exercises", self.ability)
    }
}

/// Info: (20261219 - Luphia) 能力名稱：小寫英數與 `-`，最多 48 字元（用在路徑與任務來源）。
pub fn valid_ability(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Setup {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Check {
    pub run: String,
}

/// Info: (20261219 - Luphia) 一道練習題。
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Exercise {
    #[serde(default)]
    pub id: String,
    pub request: String,
    #[serde(default)]
    pub setup: Vec<Setup>,
    pub check: Check,
    #[serde(default = "d_steps")]
    pub max_steps: u32,
}

fn d_steps() -> u32 {
    16
}

impl Exercise {
    /// Info: (20261219 - Luphia) 解析題目；`id` 沒寫時用檔名。設定檔的路徑必須是相對路徑、不能往上一層。
    pub fn parse(id: &str, text: &str) -> Result<Exercise, String> {
        let mut e: Exercise = toml::from_str(text).map_err(|e| e.to_string())?;
        if e.id.is_empty() {
            e.id = id.to_owned();
        }
        for s in &e.setup {
            if s.path.starts_with('/') || s.path.split('/').any(|p| p == "..") {
                return Err(format!(
                    "setup path {} must stay inside the workdir",
                    s.path
                ));
            }
        }
        if e.check.run.trim().is_empty() {
            return Err("check.run is empty".into());
        }
        Ok(e)
    }
}

/// Info: (20261219 - Luphia) 學習的評估。
#[derive(Clone, Debug, PartialEq)]
pub struct Assessment {
    /// Info: (20261219 - Luphia) 每題最近 3 次中有通過的比例。
    pub pass_rate: f64,
    /// Info: (20261219 - Luphia) 已 pass@3 的題目。
    pub passing: Vec<String>,
    /// Info: (20261219 - Luphia) 最近 3 次練習中，在曾經通過的題目上失敗。
    pub regressed: bool,
    pub attempts: usize,
    pub passed: bool,
}

/// Info: (20261219 - Luphia) `history`：依時間排序的 (題目, 是否通過)；`exercises`：全部題目。
pub fn assess(exercises: &[String], history: &[(String, bool)], target: f64) -> Assessment {
    let mut by: BTreeMap<&str, Vec<bool>> = BTreeMap::new();
    for (e, ok) in history {
        by.entry(e.as_str()).or_default().push(*ok);
    }
    let passing: Vec<String> = exercises
        .iter()
        .filter(|e| {
            by.get(e.as_str())
                .is_some_and(|v| v.iter().rev().take(3).any(|x| *x))
        })
        .cloned()
        .collect();
    let pass_rate = if exercises.is_empty() {
        0.0
    } else {
        passing.len() as f64 / exercises.len() as f64
    };
    let n = history.len();
    let regressed = history
        .iter()
        .enumerate()
        .skip(n.saturating_sub(3))
        .any(|(i, (e, ok))| !ok && history[..i].iter().any(|(x, y)| x == e && *y));
    Assessment {
        pass_rate,
        passed: !exercises.is_empty() && pass_rate >= target && !regressed && n >= 3,
        passing,
        regressed,
        attempts: n,
    }
}

/// Info: (20261219 - Luphia) 下一題：還沒 pass@3 的題目中練習次數最少的；都過了就複習最久沒練的。
pub fn next_exercise(exercises: &[String], history: &[(String, bool)]) -> Option<String> {
    let a = assess(exercises, history, 1.0);
    let count = |e: &str| history.iter().filter(|(x, _)| x == e).count();
    let open = exercises
        .iter()
        .filter(|e| !a.passing.contains(e))
        .min_by_key(|e| count(e));
    if let Some(e) = open {
        return Some(e.clone());
    }
    let last = |e: &str| {
        history
            .iter()
            .rposition(|(x, _)| x == e)
            .map_or(-1, |i| i as i64)
    };
    exercises.iter().min_by_key(|e| last(e)).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agendas_and_exercises_parse() {
        let a = Agenda::new("rust-basics", "能寫並測試小程式", 500_000);
        let b = Agenda::parse(&a.to_markdown()).unwrap();
        assert_eq!(b, a);
        assert_eq!(b.path(), "memory/notes/learn-rust-basics.md");
        assert!(Agenda::parse("---\nability: ../x\n---\n").is_none());
        let e = Exercise::parse(
            "01-hash",
            "request = \"算 sha256\"\n[[setup]]\npath = \"a.txt\"\ncontent = \"x\"\n[check]\nrun = \"test -f out.txt\"\n",
        )
        .unwrap();
        assert_eq!((e.id.as_str(), e.max_steps), ("01-hash", 16));
        assert!(Exercise::parse("x", "request = \"r\"\n[[setup]]\npath = \"../a\"\ncontent = \"\"\n[check]\nrun = \"true\"\n").is_err());
    }

    #[test]
    fn passing_needs_pass_at_3_and_no_regression() {
        let ex: Vec<String> = ["a", "b", "c", "d", "e"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let h = |v: &[(&str, bool)]| {
            v.iter()
                .map(|(e, o)| (e.to_string(), *o))
                .collect::<Vec<_>>()
        };
        // Info: (20261219 - Luphia) 4/5 過，最近沒有退步
        let hist = h(&[
            ("a", true),
            ("b", false),
            ("b", true),
            ("c", true),
            ("d", true),
            ("e", false),
        ]);
        let r = assess(&ex, &hist, 0.8);
        assert_eq!(r.pass_rate, 0.8);
        assert!(r.passed && !r.regressed);
        assert_eq!(next_exercise(&ex, &hist).as_deref(), Some("e"));
        // Info: (20261219 - Luphia) 在曾經通過的題目上失敗：退步
        let mut hist2 = hist.clone();
        hist2.push(("a".into(), false));
        let r = assess(&ex, &hist2, 0.8);
        assert!(r.regressed && !r.passed);
        // Info: (20261219 - Luphia) 都過了：複習最久沒練的
        let all = h(&[
            ("a", true),
            ("b", true),
            ("c", true),
            ("d", true),
            ("e", true),
        ]);
        assert_eq!(next_exercise(&ex, &all).as_deref(), Some("a"));
    }
}

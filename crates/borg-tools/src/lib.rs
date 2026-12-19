//! Info: (20261219 - Luphia)
//! 工具（PLAN §4.1，M3）：`tool/<名稱>/` 裡的 `TOOL.md`（frontmatter ＋ 說明）、`run`（進入點）、
//! `tests/`（自我測試）、`deps.sh`（選用）。
//!
//! - **格式**：frontmatter 的 `name`、`purpose`（一句用途，最多 200 字元，常駐在上下文）、`version`、`author`、
//!   `params`、`network`（需要的網域，以 `,` 分隔；預設不連網）、`trigger`（`model`，或 `drive_or_owner`：
//!   只能由驅力或主人觸發，不列在模型的工具清單裡）。
//! - **建立**：`tool new <名稱>` 產生骨架；`tool save <目錄>` 檢查格式、執行自我測試，通過才存入 `tool/`。
//!   已有同名工具時，舊版移到 `tool/.versions/<名稱>/<版本>/`，可以 `tool rollback <名稱>`。
//! - **使用**：`tool list`、`tool help <名稱>`、`tool <名稱> <參數…>`。
//!
//! 執行時的沙箱與 `network` 的實際放行由 droned 的執行世界負責（§10.6）；這裡只負責格式與流程。

pub mod migrate;
pub mod shot;

/// Info: (20261219 - Luphia) 自我測試暫存目錄的序號（同一個程序裡可能同時有好幾個測試）。
static SCRATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

use std::path::{Path, PathBuf};
use std::process::Command;

/// Info: (20261219 - Luphia) 一句用途的上限（字元）。
pub const PURPOSE_MAX: usize = 200;

/// Info: (20261219 - Luphia) `TOOL.md` 的內容。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToolMeta {
    pub name: String,
    pub purpose: String,
    pub version: String,
    pub author: String,
    pub params: String,
    pub network: Vec<String>,
    pub trigger: String,
    pub body: String,
}

/// Info: (20261219 - Luphia) 解析並檢查 `TOOL.md`。
pub fn parse(text: &str) -> Result<ToolMeta, String> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or("TOOL.md starts with frontmatter (---)")?;
    let end = rest
        .find("\n---")
        .ok_or("frontmatter is not closed (---)")?;
    let mut m = ToolMeta {
        trigger: "model".into(),
        ..ToolMeta::default()
    };
    for line in rest[..end].lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().trim_matches('"').to_owned();
        match k.trim() {
            "name" => m.name = v,
            "purpose" => m.purpose = v,
            "version" => m.version = v,
            "author" => m.author = v,
            "params" => m.params = v,
            "network" => {
                m.network = v
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|s| s.trim().trim_matches('"').to_owned())
                    .filter(|s| !s.is_empty())
                    .collect()
            }
            "trigger" => m.trigger = v,
            _ => {}
        }
    }
    m.body = rest[end + 4..].trim_start_matches(['-', '\n']).to_owned();
    validate(&m)?;
    Ok(m)
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 48
        && n.bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
        && !n.starts_with('-')
}

fn validate(m: &ToolMeta) -> Result<(), String> {
    if !valid_name(&m.name) {
        return Err("name: lowercase letters, digits and -, at most 48".into());
    }
    if m.purpose.is_empty() || m.purpose.chars().count() > PURPOSE_MAX {
        return Err(format!("purpose: one sentence, 1–{PURPOSE_MAX} characters"));
    }
    if m.version.is_empty() || !m.version.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return Err("version: numbers and dots, e.g. 1.0.0".into());
    }
    for d in &m.network {
        if d.contains('/') || d.contains(' ') || d == "*" {
            return Err(format!("network: domain names only, not {d}"));
        }
    }
    if m.trigger != "model" && m.trigger != "drive_or_owner" {
        return Err("trigger: model or drive_or_owner".into());
    }
    Ok(())
}

/// Info: (20261219 - Luphia) `tool` 指令所在的目錄：與目前執行檔同一個目錄（`cargo build` 與安裝包都把它們放在一起）。
pub fn bin_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dirs = vec![exe.parent()?.to_path_buf()];
    // Info: (20261219 - Luphia) 測試執行檔在 target/<profile>/deps/
    if let Some(p) = exe.parent()?.parent() {
        dirs.push(p.to_path_buf());
    }
    dirs.into_iter().find(|d| d.join("tool").is_file())
}

/// Info: (20261219 - Luphia) 基因組的工具目錄。
pub struct Tools {
    pub dir: PathBuf,
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let t = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else {
            std::fs::copy(e.path(), &t)?;
        }
    }
    Ok(())
}

/// Info: (20261219 - Luphia) 自我測試的結果。
#[derive(Debug, Clone, PartialEq)]
pub struct TestReport {
    pub passed: usize,
    pub failed: Vec<String>,
}

impl Tools {
    /// Info: (20261219 - Luphia) `genome` 是基因組根目錄（含 `tool/`）。
    pub fn new(genome: &Path) -> Tools {
        Tools {
            dir: genome.join("tool"),
        }
    }

    /// Info: (20261219 - Luphia) 已安裝的工具（依名稱排序；`.versions` 除外；TOOL.md 壞掉的略過）。
    pub fn list(&self) -> Vec<ToolMeta> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() && !e.file_name().to_string_lossy().starts_with('.') {
                    if let Some(m) = std::fs::read_to_string(p.join("TOOL.md"))
                        .ok()
                        .and_then(|t| parse(&t).ok())
                    {
                        out.push(m);
                    }
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Info: (20261219 - Luphia)
    /// 給模型的工具清單：每個工具一行用途（`drive_or_owner` 的不列；用途最多 `purpose_chars` 字元）。
    /// 超過 `max` 個時不列全表，改請模型以 `tool find <關鍵字>` 搜尋（PLAN §6.1「上下文預算」）。
    pub fn context_list(&self, max: usize, purpose_chars: usize) -> Option<String> {
        let tools: Vec<ToolMeta> = self
            .list()
            .into_iter()
            .filter(|t| t.trigger == "model")
            .collect();
        if tools.is_empty() {
            return None;
        }
        if tools.len() > max {
            return Some(format!(
                "已安裝 {} 個工具（以 run 執行 `tool <名稱> <參數>`）：以 `tool find <關鍵字>` 搜尋，`tool help <名稱>` 看說明；\
重複出現的工作可以 `tool new` 建立新工具。",
                tools.len()
            ));
        }
        let clip = |s: &str| {
            let first = s.lines().next().unwrap_or("");
            if first.chars().count() <= purpose_chars {
                first.to_owned()
            } else {
                format!("{}…", first.chars().take(purpose_chars).collect::<String>())
            }
        };
        let lines: Vec<String> = tools
            .iter()
            .map(|t| format!("- {}：{}", t.name, clip(&t.purpose)))
            .collect();
        Some(format!(
            "可用的工具（以 run 執行 `tool <名稱> <參數>`；`tool help <名稱>` 看說明；重複出現的工作可以 `tool new` 建立新工具）：\n{}",
            lines.join("\n")
        ))
    }

    /// Info: (20261219 - Luphia) 以關鍵字搜尋工具（名稱與用途，不分大小寫；全部關鍵字都要出現）。
    pub fn find(&self, words: &[String]) -> Vec<ToolMeta> {
        let words: Vec<String> = words.iter().map(|w| w.to_lowercase()).collect();
        self.list()
            .into_iter()
            .filter(|t| t.trigger == "model")
            .filter(|t| {
                let hay = format!("{} {}", t.name, t.purpose).to_lowercase();
                words.iter().all(|w| hay.contains(w.as_str()))
            })
            .collect()
    }

    pub fn meta(&self, name: &str) -> Result<ToolMeta, String> {
        let t = std::fs::read_to_string(self.dir.join(name).join("TOOL.md"))
            .map_err(|_| format!("no tool {name}"))?;
        parse(&t)
    }

    /// Info: (20261219 - Luphia) 在 `dir` 產生工具骨架。
    pub fn scaffold(dir: &Path, name: &str) -> Result<(), String> {
        if !valid_name(name) {
            return Err("name: lowercase letters, digits and -, at most 48".into());
        }
        let e = |x: std::io::Error| x.to_string();
        std::fs::create_dir_all(dir.join("tests")).map_err(e)?;
        std::fs::write(
            dir.join("TOOL.md"),
            format!("---\nname: {name}\npurpose: （一句話說明這個工具做什麼）\nversion: 1.0.0\nauthor:\nparams: <輸入檔>\nnetwork:\n---\n# {name}\n\n用法：`tool {name} <輸入檔>`\n"),
        )
        .map_err(e)?;
        std::fs::write(
            dir.join("run"),
            "#!/bin/sh\n# 進入點：參數照傳；在呼叫者的工作目錄執行。\nset -eu\necho \"TODO: $*\"\n",
        )
        .map_err(e)?;
        std::fs::write(dir.join("tests/basic.sh"), "#!/bin/sh\n# 自我測試：在暫存目錄執行，失敗時以非 0 結束。\nset -eu\nout=$(\"$TOOL_DIR/run\" x)\n[ -n \"$out\" ]\n").map_err(e)?;
        make_exec(&dir.join("run"))?;
        make_exec(&dir.join("tests/basic.sh"))?;
        Ok(())
    }

    /// Info: (20261219 - Luphia)
    /// 執行 `dir` 的自我測試：`tests/*.sh` 逐一在暫存目錄執行（`TOOL_DIR` 指向工具目錄）。至少要有一個測試。
    /// 失敗的測試附上輸出的最後幾行。
    pub fn self_test(dir: &Path) -> Result<TestReport, String> {
        // Info: (20261219 - Luphia) 測試在另一個目錄執行：路徑一律用絕對路徑
        let abs = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut tests: Vec<PathBuf> = std::fs::read_dir(abs.join("tests"))
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "sh"))
                    .collect()
            })
            .unwrap_or_default();
        tests.sort();
        if tests.is_empty() {
            return Err("a tool needs at least one test in tests/*.sh".into());
        }
        // Info: (20261219 - Luphia) 以 write 寫出的 run 沒有執行權限
        make_exec(&abs.join("run"))?;
        let mut r = TestReport {
            passed: 0,
            failed: Vec::new(),
        };
        for t in tests {
            let scratch = std::env::temp_dir().join(format!(
                "borg-tooltest-{}-{}",
                std::process::id(),
                SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&scratch);
            std::fs::create_dir_all(&scratch).map_err(|e| e.to_string())?;
            let out = Command::new("sh")
                .arg(&t)
                .current_dir(&scratch)
                .env("TOOL_DIR", &abs)
                .output();
            let _ = std::fs::remove_dir_all(&scratch);
            let name = t
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match out {
                Ok(o) if o.status.success() => r.passed += 1,
                Ok(o) => {
                    let text = format!(
                        "{}{}",
                        String::from_utf8_lossy(&o.stdout),
                        String::from_utf8_lossy(&o.stderr)
                    );
                    let tail: Vec<&str> = text.lines().rev().take(8).collect();
                    let tail: Vec<&str> = tail.into_iter().rev().collect();
                    r.failed
                        .push(format!("{name}（{}）\n{}", o.status, tail.join("\n")));
                }
                Err(e) => r.failed.push(format!("{name}：{e}")),
            }
        }
        Ok(r)
    }

    /// Info: (20261219 - Luphia) 檢查一個工具目錄的格式：TOOL.md 正確、有 `run`。
    pub fn check(src: &Path) -> Result<ToolMeta, String> {
        let m = parse(
            &std::fs::read_to_string(src.join("TOOL.md")).map_err(|_| "TOOL.md is missing")?,
        )?;
        if !src.join("run").is_file() {
            return Err("run is missing".into());
        }
        Ok(m)
    }

    /// Info: (20261219 - Luphia) 存入 `tool/`：格式正確、自我測試全部通過才存；已有的版本移到 `.versions/`。版本號必須不同。
    pub fn save(&self, src: &Path) -> Result<ToolMeta, String> {
        Self::check(src)?;
        let r = Self::self_test(src)?;
        if !r.failed.is_empty() {
            return Err(format!("self-test failed: {}", r.failed.join(", ")));
        }
        self.install(src)
    }

    /// Info: (20261219 - Luphia) 存入 `tool/`，不再執行自我測試（呼叫者已在沙箱內測過，例如 Kernel）。
    pub fn install(&self, src: &Path) -> Result<ToolMeta, String> {
        let m = Self::check(src)?;
        let dst = self.dir.join(&m.name);
        if let Ok(old) = self.meta(&m.name) {
            if old.version == m.version {
                return Err(format!(
                    "{} {} is already installed; raise the version",
                    m.name, m.version
                ));
            }
            let keep = self.dir.join(".versions").join(&m.name).join(&old.version);
            let _ = std::fs::remove_dir_all(&keep);
            std::fs::create_dir_all(keep.parent().expect("has parent"))
                .map_err(|e| e.to_string())?;
            std::fs::rename(&dst, &keep).map_err(|e| e.to_string())?;
        }
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        copy_dir(src, &dst).map_err(|e| e.to_string())?;
        make_exec(&dst.join("run"))?;
        Ok(m)
    }

    /// Info: (20261219 - Luphia) 回到上一個版本（目前的版本移到 `.versions/`）。
    pub fn rollback(&self, name: &str) -> Result<String, String> {
        let vers = self.dir.join(".versions").join(name);
        let cur = self.meta(name)?;
        let mut olds: Vec<String> = std::fs::read_dir(&vers)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        olds.retain(|v| *v != cur.version);
        olds.sort_by_key(|v| {
            v.split('.')
                .map(|x| x.parse::<u64>().unwrap_or(0))
                .collect::<Vec<_>>()
        });
        let prev = olds
            .pop()
            .ok_or_else(|| format!("{name} has no earlier version"))?;
        let dst = self.dir.join(name);
        std::fs::rename(&dst, vers.join(&cur.version)).map_err(|e| e.to_string())?;
        std::fs::rename(vers.join(&prev), &dst).map_err(|e| e.to_string())?;
        Ok(prev)
    }

    /// Info: (20261219 - Luphia) 執行工具：`tool/<名稱>/run <參數>`，在目前的目錄。回傳結束碼。
    pub fn run(&self, name: &str, args: &[String]) -> Result<i32, String> {
        let m = self.meta(name)?;
        let dir = self.dir.join(&m.name);
        let st = Command::new(dir.join("run"))
            .args(args)
            .env("TOOL_DIR", &dir)
            .status()
            .map_err(|e| format!("{name}: {e}"))?;
        Ok(st.code().unwrap_or(1))
    }
}

pub(crate) fn make_exec(p: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perm = std::fs::metadata(p)
            .map_err(|e| e.to_string())?
            .permissions();
        perm.set_mode(perm.mode() | 0o755);
        std::fs::set_permissions(p, perm).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("borg-tools-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_tool(dir: &Path, version: &str, ok: bool) {
        Tools::scaffold(dir, "csv-sum").unwrap();
        std::fs::write(
            dir.join("TOOL.md"),
            format!("---\nname: csv-sum\npurpose: 加總 CSV 的某一欄\nversion: {version}\nparams: <檔案> <欄位>\nnetwork:\n---\n# csv-sum\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("run"),
            "#!/bin/sh\nawk -F, -v c=\"$2\" 'NR>1{s+=$c} END{print s}' \"$1\"\n",
        )
        .unwrap();
        let expect = if ok { "6" } else { "7" };
        std::fs::write(
            dir.join("tests/basic.sh"),
            format!("#!/bin/sh\nset -eu\nprintf 'a,b\\n1,2\\n3,4\\n' > t.csv\n[ \"$(\"$TOOL_DIR/run\" t.csv 2)\" = {expect} ]\n"),
        )
        .unwrap();
    }

    #[test]
    fn format_is_checked() {
        assert!(parse("---\nname: Bad Name\npurpose: x\nversion: 1\n---\n").is_err());
        assert!(parse(&format!(
            "---\nname: a\npurpose: {}\nversion: 1\n---\n",
            "長".repeat(201)
        ))
        .is_err());
        assert!(parse("---\nname: a\npurpose: x\nversion: 1\nnetwork: *\n---\n").is_err());
        let m = parse("---\nname: fetch-rate\npurpose: 抓匯率\nversion: 1.2\nnetwork: api.example.com, rate.bot.com.tw\ntrigger: drive_or_owner\n---\nbody").unwrap();
        assert_eq!(m.network, vec!["api.example.com", "rate.bot.com.tw"]);
        assert_eq!(m.trigger, "drive_or_owner");
    }

    #[test]
    fn a_tool_is_saved_only_when_its_tests_pass_and_old_versions_are_kept() {
        let g = tmp("save");
        let tools = Tools::new(&g);
        let src = g.join("work/csv-sum");
        write_tool(&src, "1.0.0", false);
        assert!(tools.save(&src).unwrap_err().contains("self-test failed"));
        write_tool(&src, "1.0.0", true);
        assert_eq!(tools.save(&src).unwrap().version, "1.0.0");
        assert!(tools.save(&src).unwrap_err().contains("raise the version"));
        write_tool(&src, "1.1.0", true);
        tools.save(&src).unwrap();
        assert_eq!(tools.meta("csv-sum").unwrap().version, "1.1.0");
        assert!(g.join("tool/.versions/csv-sum/1.0.0/TOOL.md").exists());
        assert_eq!(tools.rollback("csv-sum").unwrap(), "1.0.0");
        assert_eq!(tools.meta("csv-sum").unwrap().version, "1.0.0");
        assert!(tools
            .context_list(30, 200)
            .unwrap()
            .contains("csv-sum：加總 CSV 的某一欄"));
        // Info: (20261219 - Luphia) 超過上限時不列全表，改用 tool find
        let l = tools.context_list(0, 200).unwrap();
        assert!(l.contains("tool find") && !l.contains("csv-sum"));
        assert_eq!(tools.find(&["CSV".into()]).len(), 1);
        assert!(tools.find(&["csv".into(), "pdf".into()]).is_empty());
    }

    #[test]
    fn tools_triggered_only_by_drives_or_owners_stay_out_of_the_model_list() {
        let g = tmp("trigger");
        std::fs::create_dir_all(g.join("tool/deploy")).unwrap();
        std::fs::write(
            g.join("tool/deploy/TOOL.md"),
            "---\nname: deploy\npurpose: 部署\nversion: 1\ntrigger: drive_or_owner\n---\n",
        )
        .unwrap();
        let t = Tools::new(&g);
        assert_eq!(t.list().len(), 1);
        assert!(t.context_list(30, 200).is_none());
        assert!(t.find(&[]).is_empty());
    }
}

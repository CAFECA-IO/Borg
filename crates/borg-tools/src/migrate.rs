//! Info: (20261219 - Luphia)
//! Python 版（SinoBee）技能轉成工具（PLAN §13 M3「Python 版技能 ≥ 90% 轉換後可直接執行」）。
//!
//! 每個技能變成一個工具，整個技能目錄照搬（`__pycache__` 除外），加上：
//! - `TOOL.md`：名稱、用途（描述的第一句，最多 200 字）、版本（取開頭的數字）、原本的說明。
//! - `run`：有 `sinobee-entry` 時把參數交給它；第一個參數是技能裡的腳本（`scripts/x.py`）時執行那個腳本；
//!   沒有參數也沒有入口時印出說明與腳本清單（這種技能是做法，不是程式）。
//! - `tests/`：腳本語法檢查（`py_compile`、`node --check`、`bash -n`）、宣告的 Python 套件匯入得到、
//!   入口以 `--help` 執行不會崩潰。這些通過就算「可直接執行」。

use crate::{parse, ToolMeta, PURPOSE_MAX};
use std::path::Path;

/// Info: (20261219 - Luphia) SinoBee 技能的 frontmatter 中用得到的欄位。
#[derive(Debug, Default)]
struct Skill {
    name: String,
    description: String,
    version: String,
    entry: String,
    requires_python: Vec<String>,
    body: String,
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    let v = v
        .strip_prefix('"')
        .and_then(|x| x.strip_suffix('"'))
        .or_else(|| v.strip_prefix('\'').and_then(|x| x.strip_suffix('\'')))
        .unwrap_or(v);
    v.to_owned()
}

fn read_skill(text: &str) -> Result<Skill, String> {
    let rest = text
        .strip_prefix("---\n")
        .ok_or("SKILL.md starts with frontmatter (---)")?;
    let end = rest
        .find("\n---")
        .ok_or("frontmatter is not closed (---)")?;
    let mut s = Skill {
        body: rest[end + 4..].trim_start_matches(['-', '\n']).to_owned(),
        ..Skill::default()
    };
    for line in rest[..end].lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = unquote(v);
        match k.trim_end() {
            "name" => s.name = v,
            "description" => s.description = v,
            "  version" => s.version = v,
            "  sinobee-entry" => s.entry = v,
            "  sinobee-requires-python" => {
                s.requires_python = v
                    .split(',')
                    .map(|m| m.split('=').next().unwrap_or("").trim().to_owned())
                    .filter(|m| !m.is_empty())
                    .collect()
            }
            _ => {}
        }
    }
    if s.name.is_empty() {
        return Err("SKILL.md has no name".into());
    }
    Ok(s)
}

/// Info: (20261219 - Luphia) 描述的第一句，最多 [`PURPOSE_MAX`] 字。
fn purpose_of(desc: &str) -> String {
    let d = desc.trim();
    let cut = d
        .find(". ")
        .map(|i| i + 1)
        .or_else(|| d.find('。').map(|i| i + '。'.len_utf8()))
        .unwrap_or(d.len());
    let first = d[..cut].trim();
    if first.chars().count() <= PURPOSE_MAX {
        first.to_owned()
    } else {
        let mut s: String = first.chars().take(PURPOSE_MAX - 1).collect();
        s.push('…');
        s
    }
}

/// Info: (20261219 - Luphia) `1.1.1-main.e948829` → `1.1.1`。
fn version_of(v: &str) -> String {
    let n: String = v
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let n = n.trim_end_matches('.');
    if n.is_empty() {
        "1.0.0".into()
    } else {
        n.to_owned()
    }
}

const RUN: &str = r#"#!/bin/sh
# 由 SinoBee 技能轉換（tool import-skill）。
# 用法：tool NAME [參數…]          有入口腳本時交給它
#       tool NAME scripts/x.py …  執行技能裡的某個腳本
#       tool NAME --guide         印出說明
D=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ENTRY='__ENTRY__'
start() {
  case "$1" in
    *.py) exec python3 "$@" ;;
    *.sh) exec bash "$@" ;;
    *.js|*.mjs|*.cjs) exec node "$@" ;;
    *) exec "$@" ;;
  esac
}
guide() {
  awk 'n>=2{print} /^---$/{n++}' "$D/TOOL.md"
  echo
  echo "檔案（在 $D）："
  (cd "$D" && find scripts references -type f 2>/dev/null | grep -v __pycache__ | sort | head -60)
}
if [ "${1:-}" = --guide ]; then guide; exit 0; fi
if [ -n "${1:-}" ] && [ -f "$D/$1" ] && case "$1" in scripts/*) true ;; *) false ;; esac; then
  f=$1; shift; start "$D/$f" "$@"
fi
if [ -n "$ENTRY" ]; then start "$D/$ENTRY" "$@"; fi
guide
"#;

/// Info: (20261219 - Luphia) 語法檢查：每個腳本以對應的檢查器檢查（沒有 node 時略過 JavaScript）。
const SYNTAX_TEST: &str = r#"#!/bin/sh
# 技能裡的腳本都能被解析。
set -u
cd "$TOOL_DIR" || exit 1
bad=0
for f in $(find . -type f \( -name '*.py' -o -name '*.sh' -o -name '*.js' -o -name '*.mjs' -o -name '*.cjs' \) | grep -v -e __pycache__ -e node_modules -e '^./tests/' -e '^./run$'); do
  case "$f" in
    *.py) python3 -c 'import ast, sys; ast.parse(open(sys.argv[1], "rb").read(), sys.argv[1])' "$f" || { echo "syntax: $f"; bad=1; } ;;
    *.sh) bash -n "$f" || { echo "syntax: $f"; bad=1; } ;;
    *) if command -v node >/dev/null; then node --check "$f" >/dev/null || { echo "syntax: $f"; bad=1; }; fi ;;
  esac
done
exit $bad
"#;

/// Info: (20261219 - Luphia) 把 `src` 的 SinoBee 技能轉成 `dst` 的工具目錄（之後以 `tool test`、`tool save` 存入）。
pub fn import_skill(src: &Path, dst: &Path) -> Result<ToolMeta, String> {
    let text = std::fs::read_to_string(src.join("SKILL.md")).map_err(|_| "SKILL.md is missing")?;
    let s = read_skill(&text)?;
    if !s.entry.is_empty() && !src.join(&s.entry).is_file() {
        return Err(format!("entry {} is missing", s.entry));
    }
    if dst.exists() {
        return Err(format!("{} already exists", dst.display()));
    }
    copy_skill(src, dst).map_err(|e| e.to_string())?;
    // Info: (20261219 - Luphia) 技能自己的 tests/ 不是工具的自我測試格式，改名保留
    if dst.join("tests").exists() {
        std::fs::rename(dst.join("tests"), dst.join("skill-tests")).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(dst.join("SKILL.md"));
    let note = "> 由 SinoBee 技能轉換。說明中的 `skill_run(<名稱>, \"<參數>\")` 在這裡寫成 `tool <名稱> <參數>`；\
`skill_run(<名稱>, script=\"scripts/x.py\", args=…)` 寫成 `tool <名稱> scripts/x.py …`；`skill_view` 改用 `tool help <名稱>`；\
`read_file`／`write_file`／`shell` 改用 read、write、run 動作。參考檔在 `tool <名稱> --guide` 列出的目錄。\n\n";
    let tool_md = format!(
        "---\nname: {}\npurpose: {}\nversion: {}\nauthor: sinobee\nparams: {}\nnetwork:\n---\n{note}{}",
        s.name,
        purpose_of(&s.description).replace('\n', " "),
        version_of(&s.version),
        if s.entry.is_empty() {
            "[scripts/<腳本> <參數>]".to_owned()
        } else {
            "<參數>（見說明）".to_owned()
        },
        s.body
    );
    let m = parse(&tool_md)?;
    std::fs::write(dst.join("TOOL.md"), tool_md).map_err(|e| e.to_string())?;
    std::fs::write(dst.join("run"), RUN.replace("__ENTRY__", &s.entry))
        .map_err(|e| e.to_string())?;
    crate::make_exec(&dst.join("run"))?;
    let tests = dst.join("tests");
    std::fs::create_dir_all(&tests).map_err(|e| e.to_string())?;
    std::fs::write(tests.join("syntax.sh"), SYNTAX_TEST).map_err(|e| e.to_string())?;
    std::fs::write(
        tests.join("guide.sh"),
        "#!/bin/sh\n# 說明印得出來。\n\"$TOOL_DIR/run\" --guide | grep -q .\n",
    )
    .map_err(|e| e.to_string())?;
    if !s.requires_python.is_empty() {
        let imports = s.requires_python.join(", ");
        std::fs::write(
            tests.join("deps.sh"),
            format!("#!/bin/sh\n# 宣告的 Python 套件裝好了。\npython3 -c 'import {imports}'\n"),
        )
        .map_err(|e| e.to_string())?;
    }
    // Info: (20261219 - Luphia) 技能自己的 Python 單元測試（`test_*.py` 所在的目錄）
    for (i, d) in python_test_dirs(dst).iter().enumerate() {
        let rel = d.strip_prefix(dst).unwrap_or(d);
        let parent = rel
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        let name = rel
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        std::fs::write(
            tests.join(format!("unit-{}.sh", i + 1)),
            format!(
                "#!/bin/sh\n# 技能原本的單元測試（{}）。\ncd \"$TOOL_DIR/{parent}\" && python3 -m unittest discover -s {name} -q\n",
                rel.display()
            ),
        )
        .map_err(|e| e.to_string())?;
    }
    if s.entry.ends_with(".py") {
        // Info: (20261219 - Luphia) 入口能啟動：`--help` 不能有 Python 的例外（argparse 的 0、用法錯誤的 2 都算能啟動）
        std::fs::write(
            tests.join("entry.sh"),
            "#!/bin/sh\n# 入口腳本能啟動。\nout=$(\"$TOOL_DIR/run\" --help 2>&1)\nc=$?\necho \"$out\" | tail -5\n\
             if echo \"$out\" | grep -q 'Traceback (most recent call last)'; then exit 1; fi\n[ $c -le 2 ]\n",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(m)
}

/// Info: (20261219 - Luphia) 含有 `test_*.py` 的目錄（略過 `skill-tests/`：那是技能的開發用測試，不一定能在這裡跑）。
fn python_test_dirs(root: &Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut has = false;
        for e in rd.flatten() {
            let p = e.path();
            let n = e.file_name().to_string_lossy().into_owned();
            // Info: (20261219 - Luphia) 根目錄的 tests/ 是工具的自我測試，skill-tests/ 是技能原本的開發測試
            let skip = d == root && (n == "tests" || n == "skill-tests");
            if p.is_dir() && !skip {
                stack.push(p);
            } else if n.starts_with("test_") && n.ends_with(".py") {
                has = true;
            }
        }
        if has && d != root {
            out.push(d);
        }
    }
    out.sort();
    out
}

fn copy_skill(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)? {
        let e = e?;
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n == "__pycache__" || n == "node_modules" || n == ".DS_Store" {
            continue;
        }
        let ty = e.file_type()?;
        if ty.is_dir() {
            copy_skill(&e.path(), &dst.join(&name))?;
        } else if ty.is_file() {
            std::fs::copy(e.path(), dst.join(&name))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_becomes_a_tool_that_passes_its_self_test() {
        let root = std::env::temp_dir().join(format!("borg-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let src = root.join("csv-tools");
        std::fs::create_dir_all(src.join("scripts")).unwrap();
        std::fs::write(
            src.join("SKILL.md"),
            "---\nname: csv-tools\ndescription: \"Sums columns of CSV files. Use when asked.\"\nlicense: MIT\nmetadata:\n  version: \"1.2.0-main.abc\"\n  sinobee-entry: scripts/run.py\n  sinobee-requires-python: csv, json\n---\n# How\nRun `skill_run(csv-tools, \"sum a.csv\")`.\n",
        )
        .unwrap();
        std::fs::write(
            src.join("scripts/run.py"),
            "import sys\nif '--help' in sys.argv: print('usage: run.py sum FILE'); sys.exit(0)\nprint(sum(int(l.split(',')[1]) for l in open(sys.argv[2])))\n",
        )
        .unwrap();
        std::fs::create_dir_all(src.join("scripts/__pycache__")).unwrap();
        std::fs::create_dir_all(src.join("scripts/tests")).unwrap();
        std::fs::write(
            src.join("scripts/tests/test_sum.py"),
            "import unittest\nclass T(unittest.TestCase):\n    def test_ok(self):\n        self.assertEqual(1 + 1, 2)\n",
        )
        .unwrap();
        let dst = root.join("out");
        let m = import_skill(&src, &dst).unwrap();
        assert_eq!(
            (m.name.as_str(), m.version.as_str()),
            ("csv-tools", "1.2.0")
        );
        assert_eq!(m.purpose, "Sums columns of CSV files.");
        assert!(m.body.contains("tool <名稱> <參數>"));
        assert!(!dst.join("scripts/__pycache__").exists());
        let r = crate::Tools::self_test(&dst).unwrap();
        assert!(r.failed.is_empty(), "{:?}", r.failed);
        assert_eq!(r.passed, 5);
        assert!(dst.join("tests/unit-1.sh").is_file());
        // Info: (20261219 - Luphia) 入口照常可用
        std::fs::write(root.join("a.csv"), "x,2\ny,3\n").unwrap();
        let out = std::process::Command::new(dst.join("run"))
            .args(["sum", root.join("a.csv").to_str().unwrap()])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "5");
        // Info: (20261219 - Luphia) 語法錯誤的腳本讓自我測試失敗
        std::fs::write(dst.join("scripts/broken.py"), "def (:\n").unwrap();
        let r = crate::Tools::self_test(&dst).unwrap();
        assert!(
            r.failed.iter().any(|f| f.starts_with("syntax.sh")),
            "{:?}",
            r.failed
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}

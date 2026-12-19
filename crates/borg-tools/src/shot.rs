//! Info: (20261219 - Luphia)
//! `tool shot`：在沙箱裡以 headless Chromium 截圖（PLAN §6.1「驗收檢查」，v0.59；主人決定 2026-11-23）。
//!
//! ```text
//! tool shot <頁面.html | http://127.0.0.1:埠/路徑> <截圖.png> [寬x高] [等待毫秒]
//! ```
//!
//! - 只開工作目錄內的檔案或本機（`127.0.0.1`、`localhost`）的網址；截圖寫在工作目錄內。
//! - 頁面的主控台錯誤寫到 `<截圖.png>.console.txt`（沒有錯誤時是空檔），檢查指令可以 `test ! -s` 它。
//! - 找不到瀏覽器時以 3 結束：驗收清單的 `look` 項目由 Kernel 降級為 `review`。

use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// Info: (20261219 - Luphia) 找不到瀏覽器時的結束碼。
pub const NO_BROWSER: i32 = 3;

const NAMES: [&str; 6] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "chrome-headless-shell",
    "headless_shell",
];

const MAC: [&str; 2] = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
];

/// Info: (20261219 - Luphia) 可用的瀏覽器：`BORG_BROWSER`，或 PATH 上的 Chromium／Chrome（macOS 另找 /Applications）。
pub fn browser() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("BORG_BROWSER").map(PathBuf::from) {
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path) {
        for n in NAMES {
            let p = dir.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    MAC.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn inside(rel: &str) -> bool {
    let p = Path::new(rel);
    !rel.is_empty()
        && p.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// Info: (20261219 - Luphia) 要開的網址：工作目錄內的檔案（`file://`）或本機網址。
pub fn target_url(target: &str, cwd: &Path) -> Result<String, String> {
    if let Some(rest) = target
        .strip_prefix("http://")
        .or_else(|| target.strip_prefix("https://"))
    {
        let host = rest.split(['/', ':']).next().unwrap_or("");
        return if matches!(host, "127.0.0.1" | "localhost") {
            Ok(target.to_owned())
        } else {
            Err(format!(
                "只能開本機的網址（127.0.0.1、localhost）：{target}"
            ))
        };
    }
    if !inside(target) {
        return Err(format!("頁面要在工作目錄內：{target}"));
    }
    let p = cwd.join(target);
    if !p.is_file() {
        return Err(format!("找不到頁面：{target}"));
    }
    Ok(format!("file://{}", p.display()))
}

/// Info: (20261219 - Luphia) Chromium 記錄的主控台錯誤（`--enable-logging=stderr` 的 `CONSOLE` 行）。
pub fn console_errors(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .filter(|l| l.contains("CONSOLE"))
        .filter(|l| {
            let x = l.to_lowercase();
            l.contains(":ERROR:") || x.contains("uncaught") || x.contains("error")
        })
        .map(|l| match l.find("] ") {
            Some(i) => l[i + 2..].to_owned(),
            None => l.to_owned(),
        })
        .collect()
}

fn size(s: Option<&String>) -> Result<(u32, u32), String> {
    let Some(s) = s else { return Ok((1280, 800)) };
    let (w, h) = s
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("尺寸寫成 寬x高，例如 1280x800：{s}"))?;
    let n = |v: &str| {
        v.trim()
            .parse::<u32>()
            .ok()
            .filter(|v| (100..=4000).contains(v))
    };
    match (n(w), n(h)) {
        (Some(w), Some(h)) => Ok((w, h)),
        _ => Err(format!("尺寸要在 100–4000 之間：{s}")),
    }
}

/// Info: (20261219 - Luphia) `tool shot` 的進入點（參數不含 `shot`），在目前目錄執行。回傳結束碼。
pub fn run(args: &[String]) -> Result<i32, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    run_in(args, &cwd)
}

/// Info: (20261219 - Luphia) 在 `cwd` 執行 `tool shot`。
pub fn run_in(args: &[String], cwd: &Path) -> Result<i32, String> {
    let (Some(target), Some(out)) = (args.first(), args.get(1)) else {
        return Err(
            "tool shot <頁面.html | http://127.0.0.1:埠/> <截圖.png> [寬x高] [等待毫秒]".into(),
        );
    };
    if !inside(out) || !out.to_lowercase().ends_with(".png") {
        return Err(format!("截圖要是工作目錄內的 .png：{out}"));
    }
    let (w, h) = size(args.get(2))?;
    let wait: u32 = args
        .get(3)
        .map(|s| s.parse().map_err(|_| format!("等待毫秒要是數字：{s}")))
        .transpose()?
        .unwrap_or(1500)
        .min(20_000);
    let url = target_url(target, cwd)?;
    let Some(b) = browser() else {
        eprintln!("tool shot: 沒有可用的瀏覽器（Chromium 或 Chrome）；畫面無法截圖");
        return Ok(NO_BROWSER);
    };
    let png = cwd.join(out);
    if let Some(d) = png.parent() {
        std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(&png);
    let profile = cwd.join(".shot-profile");
    let o = Command::new(&b)
        .args([
            "--headless=new",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            "--no-first-run",
            "--disable-extensions",
            "--enable-logging=stderr",
            "--v=0",
            &format!("--user-data-dir={}", profile.display()),
            &format!("--window-size={w},{h}"),
            &format!("--virtual-time-budget={wait}"),
            &format!("--screenshot={}", png.display()),
            &url,
        ])
        .output()
        .map_err(|e| format!("{}: {e}", b.display()))?;
    let _ = std::fs::remove_dir_all(&profile);
    let stderr = String::from_utf8_lossy(&o.stderr);
    let errors = console_errors(&stderr);
    let log = PathBuf::from(format!("{}.console.txt", png.display()));
    let mut text = errors.join("\n");
    if !text.is_empty() {
        text.push('\n');
    }
    std::fs::write(&log, text).map_err(|e| e.to_string())?;
    if !png.is_file() {
        return Err(format!(
            "截圖失敗（{}）：{}",
            o.status,
            stderr.lines().rev().take(5).collect::<Vec<_>>().join(" / ")
        ));
    }
    println!(
        "截圖：{out}（{w}x{h}）；主控台錯誤 {} 則，寫在 {out}.console.txt",
        errors.len()
    );
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_stay_local() {
        let d = std::env::temp_dir().join(format!("borg-shot-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("index.html"), "<p>hi</p>").unwrap();
        assert!(target_url("index.html", &d).unwrap().starts_with("file://"));
        assert!(target_url("http://127.0.0.1:8000/", &d).is_ok());
        assert!(target_url("http://localhost/a", &d).is_ok());
        assert!(target_url("https://example.com/", &d).is_err());
        assert!(target_url("http://127.0.0.1.evil.com/", &d).is_err());
        assert!(target_url("../x.html", &d).is_err());
        assert!(target_url("/etc/passwd", &d).is_err());
        assert!(target_url("missing.html", &d).is_err());
        assert!(run(&["index.html".into(), "../out.png".into()]).is_err());
        assert_eq!(size(Some(&"390x844".into())).unwrap(), (390, 844));
        assert!(size(Some(&"10x10".into())).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn console_errors_are_picked_from_chromium_logs() {
        let log = "[1123/101010.1:INFO:CONSOLE(3)] \"hello\", source: file:///x/index.html (3)\n\
[1123/101010.2:INFO:CONSOLE(7)] \"Uncaught ReferenceError: bird is not defined\", source: file:///x/game.js (7)\n\
[1123/101010.3:WARNING:other.cc(1)] something";
        let e = console_errors(log);
        assert_eq!(e.len(), 1);
        assert!(e[0].starts_with("\"Uncaught ReferenceError"));
    }

    /// Info: (20261219 - Luphia) 有瀏覽器時實際截一張圖（CI 沒有瀏覽器時略過）。
    #[test]
    fn a_page_is_captured_when_a_browser_exists() {
        if browser().is_none() {
            return;
        }
        let d = std::env::temp_dir().join(format!("borg-shot-run-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("index.html"),
            "<canvas id=c width=200 height=100></canvas><script>c.getContext('2d').fillRect(0,0,50,50);nope();</script>",
        )
        .unwrap();
        let prev = std::env::current_dir().unwrap();
        std::env::set_current_dir(&d).unwrap();
        let r = run(&[
            "index.html".into(),
            "shots/a.png".into(),
            "400x300".into(),
            "500".into(),
        ]);
        std::env::set_current_dir(prev).unwrap();
        assert_eq!(r, Ok(0));
        assert!(d.join("shots/a.png").metadata().unwrap().len() > 100);
        let c = std::fs::read_to_string(d.join("shots/a.png.console.txt")).unwrap();
        assert!(c.contains("nope"), "{c}");
        let _ = std::fs::remove_dir_all(&d);
    }
}

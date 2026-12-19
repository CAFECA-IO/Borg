//! Info: (20261219 - Luphia) `borg` 命令列的整合測試；同時確保 docs/spec/examples 的範例與實作一致。

use borg_events::{EventBody, EventLog};
use borg_types::sha256;
use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn borg(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_borg"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("run borg");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

fn check(action: &str) -> String {
    let (ok, out) = borg(&[
        "directive",
        "check",
        "docs/spec/examples/platform.toml",
        "--owner",
        "docs/spec/examples/owner.toml",
        &format!("docs/spec/examples/{action}"),
    ]);
    assert!(ok, "{out}");
    out
}

#[test]
fn directive_examples() {
    assert!(check("action-state.json").starts_with("forbid (Platform rule P-7)"));
    assert!(check("action-app.json").starts_with("allow (Owner rule O-2)"));
    let net = check("action-net.json");
    assert!(net.starts_with("judge (high_risk=true"), "{net}");
    assert!(net.contains("P-1"));
}

#[test]
fn log_verify_detects_tampering() {
    let dir = std::env::temp_dir().join(format!("borg-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("events.jsonl");
    let _ = std::fs::remove_file(&path);
    {
        let mut log = EventLog::open(&path).unwrap();
        log.append(
            1,
            Some("t1"),
            EventBody::TaskStart {
                request_hash: sha256(b"hi"),
                max_steps: 10,
                budget: 0,
                from: "owner".into(),
                priority: Default::default(),
            },
        )
        .unwrap();
        log.append(2, Some("t1"), EventBody::Step { n: 1 }).unwrap();
    }
    let p = path.to_str().unwrap();
    let (ok, out) = borg(&["log", "verify", p]);
    assert!(ok, "{out}");
    assert!(out.starts_with("ok: 2 events, 1 tasks"), "{out}");

    let text = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"n\":1", "\"n\":2");
    std::fs::write(&path, text).unwrap();
    let (ok, out) = borg(&["log", "verify", p]);
    assert!(!ok);
    assert!(out.contains("hash chain broken"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn usage_on_bad_args() {
    let (ok, out) = borg(&["nope"]);
    assert!(!ok);
    assert!(out.contains("usage:"));
}

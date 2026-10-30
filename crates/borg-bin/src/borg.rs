//! borg：命令列工具。M1 先提供不需要常駐程式的子命令。

use borg_directive::{Context, Directive, Engine, Verdict};
use borg_events::EventLog;
use borg_types::Action;
use std::process::ExitCode;

const USAGE: &str = "\
usage:
  borg --version
  borg log verify <events.jsonl>
  borg directive check <platform.toml> [--owner <owner.toml>] [--untrusted] <action.json>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let r = match refs.as_slice() {
        ["--version"] | ["-V"] => {
            println!("borg {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["log", "verify", path] => log_verify(path),
        ["directive", "check", rest @ ..] => directive_check(rest),
        _ => Err(USAGE.to_owned()),
    };
    match r {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

fn log_verify(path: &str) -> Result<(), String> {
    if !std::path::Path::new(path).exists() {
        return Err(format!("{path}: no such file"));
    }
    let log = EventLog::open(path).map_err(|e| format!("{path}: {e}"))?;
    let tasks = log.count_by_task();
    println!(
        "ok: {} events, {} tasks, pending intents {}, head {}",
        log.len(),
        tasks.len(),
        log.pending_intents().len(),
        log.head()
    );
    Ok(())
}

fn read(path: &str) -> Result<String, String> {
    std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
}

fn directive_check(args: &[&str]) -> Result<(), String> {
    let mut platform = None;
    let mut owner = None;
    let mut untrusted = false;
    let mut action = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match *a {
            "--owner" => owner = Some(*it.next().ok_or(USAGE)?),
            "--untrusted" => untrusted = true,
            p if platform.is_none() => platform = Some(p),
            p if action.is_none() => action = Some(p),
            _ => return Err(USAGE.to_owned()),
        }
    }
    let (Some(platform), Some(action)) = (platform, action) else {
        return Err(USAGE.to_owned());
    };
    let p = Directive::from_toml(&read(platform)?).map_err(|e| format!("{platform}: {e}"))?;
    let o = match owner {
        Some(path) => Some(Directive::from_toml(&read(path)?).map_err(|e| format!("{path}: {e}"))?),
        None => None,
    };
    let engine = Engine::new(p, o).map_err(|e| e.to_string())?;
    let a: Action = serde_json::from_str(&read(action)?).map_err(|e| format!("{action}: {e}"))?;
    let v = engine.evaluate(&a, Context { untrusted });
    match &v {
        Verdict::Forbid { issuer, rule } => println!("forbid ({issuer:?} rule {rule})"),
        Verdict::Judge { reasons, high_risk } => {
            println!(
                "judge (high_risk={high_risk}, confidence_min={})",
                engine.confidence_min()
            );
            for r in reasons {
                println!("  - {r:?}");
            }
        }
        Verdict::Allow {
            rule: Some((issuer, id)),
        } => println!("allow ({issuer:?} rule {id})"),
        Verdict::Allow { rule: None } => println!("allow (class default)"),
    }
    Ok(())
}

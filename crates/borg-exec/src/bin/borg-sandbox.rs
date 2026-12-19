//! Info: (20261219 - Luphia)
//! borg-sandbox：在命名空間與 Landlock 規則集內執行一個指令（見 `borg_exec::sandbox`）。
//!
//! ```text
//! borg-sandbox run '<config json>' -- <argv...>
//! borg-sandbox probe <tcp|unix|read|write|proxy> <target>
//! ```

use borg_exec::sandbox::{probe, run_shim, SandboxConfig, EXIT_UNAVAILABLE, UNAVAILABLE_MARKER};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("run") => {
            let Some(cfg) = args.get(1) else {
                eprintln!("{UNAVAILABLE_MARKER} missing config");
                std::process::exit(EXIT_UNAVAILABLE);
            };
            let cfg: SandboxConfig = match serde_json::from_str(cfg) {
                Ok(c) => c,
                Err(e) => {
                    eprintln!("{UNAVAILABLE_MARKER} bad config: {e}");
                    std::process::exit(EXIT_UNAVAILABLE);
                }
            };
            let rest = match args.get(2).map(String::as_str) {
                Some("--") => &args[3..],
                _ => &args[2..],
            };
            run_shim(&cfg, rest)
        }
        Some("probe") if args.len() == 3 => probe(&args[1], &args[2]),
        _ => {
            eprintln!(
                "usage: borg-sandbox run '<config json>' -- <argv...> | probe <kind> <target>"
            );
            2
        }
    };
    std::process::exit(code);
}

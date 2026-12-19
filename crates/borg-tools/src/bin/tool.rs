//! Info: (20261219 - Luphia)
//! `tool`：drone 的工具指令（PLAN §4.1）。基因組位置來自 `BORG_GENOME`（droned 與 Kernel 會設定）。
//!
//! ```text
//! tool list | tool help <名稱> | tool <名稱> <參數…>
//! tool new <名稱> [目錄]   產生骨架（預設 ./<名稱>）
//! tool test <目錄>        執行自我測試
//! tool save <目錄>        檢查格式、通過自我測試後存入基因組（舊版保留）
//! tool rollback <名稱>    回到上一個版本
//! tool import-skill <技能目錄> <新目錄>   把 SinoBee 技能轉成工具
//! tool verdict|contribute|commission …   由 Kernel 處理（單獨一個 run 指令）；串在其他指令裡時說明正確的用法
//! tool shot <頁面> <截圖.png> [寬x高] [等待毫秒]   以 headless Chromium 截圖（驗收檢查）
//! ```

use borg_tools::Tools;
use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let genome = std::env::var("BORG_GENOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("."));
    let t = Tools::new(&genome);
    // Info: (20261219 - Luphia) 在 Kernel 底下，基因組的 tool/ 由 Kernel 代為寫入：save／rollback 必須是單獨的一個指令，Kernel 才認得出來。
    // Info: (20261219 - Luphia) contribute、verdict、commission 只由 Kernel 處理（沒有獨立的實作）：跑到這裡就是被串在其他指令裡了
    // Info: (20261219 - Luphia) （2026-12-07 .147 陪審評估：模型以 `… && tool verdict v.md` 送出，收到「no tool verdict」後以為沒有這個指令而放棄）
    let kernel_only = matches!(
        args.first().map(String::as_str),
        Some("contribute" | "verdict" | "commission")
    );
    if kernel_only
        || (std::env::var_os("BORG_TOOL_KERNEL").is_some()
            && matches!(args.first().map(String::as_str), Some("save" | "rollback")))
    {
        eprintln!(
            "tool: `tool {} <…>` 由 Kernel 處理，必須單獨當作一個 run 指令執行（例如 {{\"action\":\"run\",\"argv\":[\"tool\",\"{}\",\"<檔案>\"]}}；\
不要和其他指令以 &&、||、; 或管線串接，也不要加轉向）。這個指令存在，請照這個方式再執行一次。",
            args[0], args[0]
        );
        return ExitCode::from(2);
    }
    let r: Result<i32, String> = match args.first().map(String::as_str) {
        None | Some("list") => {
            for m in t.list() {
                println!("{}\t{}\t{}", m.name, m.version, m.purpose);
            }
            Ok(0)
        }
        Some("find") => {
            for m in t.find(&args[1..]) {
                println!("{}\t{}\t{}", m.name, m.version, m.purpose);
            }
            Ok(0)
        }
        Some("help") => args.get(1).ok_or("tool help <name>".into()).and_then(|n| t.meta(n)).map(|m| {
            println!("{} {}\n{}\n參數：{}\n網路：{}\n\n{}", m.name, m.version, m.purpose, m.params, if m.network.is_empty() { "不連網".into() } else { m.network.join(", ") }, m.body);
            0
        }),
        Some("new") => args.get(1).ok_or("tool new <name> [dir]".into()).and_then(|n| {
            let dir = args.get(2).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(n));
            Tools::scaffold(&dir, n).map(|_| {
                println!("created {}: edit TOOL.md, run and tests/, then `tool test {0}` and `tool save {0}`", dir.display());
                0
            })
        }),
        Some("test") => args.get(1).ok_or("tool test <dir>".into()).and_then(|d| Tools::self_test(&PathBuf::from(d))).map(|r| {
            println!("passed {}, failed {}", r.passed, r.failed.len());
            for f in &r.failed {
                println!("FAILED {f}");
            }
            i32::from(!r.failed.is_empty())
        }),
        Some("save") => args.get(1).ok_or("tool save <dir>".into()).and_then(|d| t.save(&PathBuf::from(d))).map(|m| {
            println!("saved {} {}", m.name, m.version);
            0
        }),
        Some("rollback") => args.get(1).ok_or("tool rollback <name>".into()).and_then(|n| t.rollback(n)).map(|v| {
            println!("now at {v}");
            0
        }),
        Some("import-skill") => match (args.get(1), args.get(2)) {
            (Some(src), Some(dst)) => borg_tools::migrate::import_skill(&PathBuf::from(src), &PathBuf::from(dst)).map(|m| {
                println!("converted {} {} -> {dst}", m.name, m.version);
                0
            }),
            _ => Err("tool import-skill <SinoBee skill dir> <new tool dir>".into()),
        },
        Some("shot") => borg_tools::shot::run(&args[1..]),
        Some(name) => t.run(name, &args[1..]),
    };
    match r {
        Ok(c) => ExitCode::from(c.clamp(0, 255) as u8),
        Err(e) => {
            eprintln!("tool: {e}");
            ExitCode::FAILURE
        }
    }
}

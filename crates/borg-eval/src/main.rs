//! Info: (20261219 - Luphia)
//! `borg-eval`：在多個 Locutus 端點或 GGUF 模型上跑同一組任務並比較。
//!
//! ```text
//! borg-eval --tasks eval/tasks \
//!   --locutus qwen7b=http://127.0.0.1:11434/v1#qwen2.5:7b \
//!   --locutus api=https://api.example.com/v1#model@API_KEY_ENV \
//!   --gguf llama1b=/models/Llama-3.2-1B-Instruct-Q4_K_M.gguf   # 需 --features offline-llama
//!   [--repeat 3] [--only hello-file,csv-sum] [--out eval-out]
//! ```

use borg_eval::{load_tasks, local_exec, report_markdown, run_suite, Subject};
use borg_llm::http::HttpLocutus;
use borg_llm::Route;
use std::path::PathBuf;
use std::process::ExitCode;

fn usage() -> &'static str {
    "usage: borg-eval gen --out DIR [--seed N] [--count N]\n       borg-eval jury [--tasks eval/tasks-jury] SUBJECTS… [--repeat N] [--only ID,ID] [--out DIR]\n       borg-eval feasibility --tasks DIR --outcomes runs.json SUBJECTS… [--repeat N] [--out DIR]\n       borg-eval --tasks DIR [--feasibility] (--locutus NAME=URL#MODEL[@KEY_ENV] | --p2p NAME=MULTIADDR@OPERATOR#MODEL | --gguf NAME=PATH)... [--judge NAME=URL#MODEL] [--vision NAME=URL#MODEL | --vision NAME=MULTIADDR@OPERATOR#MODEL]... [--reasoning NAME=EFFORT] [--repeat N] [--only ID,ID] [--no-checklist] [--no-acceptance-checks] [--no-seed] [--timeout SECS] [--export-traces FILE.jsonl] [--out DIR]"
}

/// Info: (20261219 - Luphia) `--reasoning NAME=EFFORT`：只對這個受測對象送 `reasoning_effort`（例如 Gemma 4 用 `none` 關閉思考）。
fn reasoning_effort(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .filter(|w| w[0] == "--reasoning")
        .find_map(|w| {
            w[1].split_once('=')
                .filter(|(n, _)| *n == name)
                .map(|(_, e)| e.to_owned())
        })
}

/// Info: (20261219 - Luphia) `NAME=URL#MODEL[@KEY_ENV]` → OpenAI 相容端點的受測對象。
fn http_subject(
    v: &str,
    args: &[String],
    timeout: Option<std::time::Duration>,
) -> Result<Subject, String> {
    let (name, rest) = v.split_once('=').ok_or(usage())?;
    let (url, model) = rest.split_once('#').ok_or(usage())?;
    let (model, key_env) = match model.split_once('@') {
        Some((m, k)) => (m.to_owned(), Some(k.to_owned())),
        None => (model.to_owned(), None),
    };
    let (name, url) = (name.to_owned(), url.to_owned());
    let key = match &key_env {
        Some(k) => Some(std::env::var(k).map_err(|_| format!("{k} is not set"))?),
        None => None,
    };
    let effort = reasoning_effort(args, &name);
    let n2 = name.clone();
    Ok(Subject {
        name,
        make: Box::new(move || {
            let mut h = HttpLocutus::new(n2.clone(), Route::Public, url.clone(), model.clone());
            if let Some(k) = &key {
                h = h.with_api_key(k.clone());
            }
            if let Some(e) = &effort {
                h = h.with_reasoning_effort(e.clone());
            }
            Ok(Box::new(h))
        }),
        // Info: (20261219 - Luphia) 第一次請求可能要等端點載入模型（Ollama 冷啟動 7B 超過 10 秒）
        timeout: timeout.or(Some(std::time::Duration::from_secs(120))),
        judge: None,
        vision: vec![],
    })
}

/// Info: (20261219 - Luphia) `NAME=MULTIADDR@OPERATOR#MODEL`：經 `/borg/locutus/1` 使用 Locutus 節點（L1），回覆必須由 OPERATOR 簽署。
fn p2p_subject(v: &str, timeout: Option<std::time::Duration>) -> Result<Subject, String> {
    let (name, rest) = v.split_once('=').ok_or(usage())?;
    let (rest, model) = rest.split_once('#').ok_or(usage())?;
    let (addr, operator) = rest.rsplit_once('@').ok_or(usage())?;
    let addr: libp2p::Multiaddr = addr.parse().map_err(|e| format!("{addr}: {e}"))?;
    // Info: (20261219 - Luphia) 評估用的 drone 金鑰，每次重複一把（節點的冪等重送以送出者區分，同一把金鑰的重複不獨立）：
    // Info: (20261219 - Luphia) `BORG_EVAL_KEY` 可列多把十六進位私鑰（逗號或空白分隔；節點有白名單時用），第 i 次重複用第 i 把；
    // Info: (20261219 - Luphia) 沒有設定就每次重複產生一把新的。
    let given: Vec<borg_rpc::auth::Key> = match std::env::var("BORG_EVAL_KEY") {
        Ok(h) => h
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|k| !k.is_empty())
            .map(|k| borg_rpc::auth::Key::from_hex(k).map_err(|e| format!("BORG_EVAL_KEY: {e}")))
            .collect::<Result<_, _>>()?,
        Err(_) => vec![],
    };
    let generated = std::cell::RefCell::new(std::collections::HashMap::new());
    let copy = |k: &borg_rpc::auth::Key| {
        borg_rpc::auth::Key::from_bytes(&k.secret_bytes()).map_err(|e| e.to_string())
    };
    let key_for = move |rep: u32| -> Result<borg_rpc::auth::Key, String> {
        if !given.is_empty() {
            return copy(&given[rep as usize % given.len()]);
        }
        let mut g = generated.borrow_mut();
        if let Some(k) = g.get(&rep) {
            return copy(k);
        }
        let k = borg_rpc::auth::Key::generate().map_err(|e| e.to_string())?;
        let out = copy(&k);
        g.insert(rep, k);
        out
    };
    let (n2, op, model) = (name.to_owned(), operator.to_owned(), model.to_owned());
    Ok(Subject {
        name: name.to_owned(),
        make: Box::new(move || {
            let free = borg_llm::Price {
                input_per_mtok: 0,
                cached_per_mtok: 0,
                output_per_mtok: 0,
                cache_ttl_s: 300,
            };
            Ok(Box::new(
                borg_locutus::P2pLocutus::new(
                    n2.clone(),
                    Route::Public,
                    addr.clone(),
                    op.clone(),
                    &key_for(borg_eval::current_repeat())?,
                    free,
                )?
                .with_model(model.clone()),
            ))
        }),
        timeout: timeout.or(Some(std::time::Duration::from_secs(300))),
        judge: None,
        vision: vec![],
    })
}

/// Info: (20261219 - Luphia) 把任何 Locutus 標為支援視覺（`--vision` 指定的端點）。
struct Vision(Box<dyn borg_llm::pool::Locutus>);

impl borg_llm::pool::Locutus for Vision {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn kind(&self) -> Route {
        self.0.kind()
    }
    fn price(&self) -> borg_llm::Price {
        self.0.price()
    }
    fn vision(&self) -> bool {
        true
    }
    fn complete(
        &mut self,
        r: &borg_llm::pool::LlmRequest,
        t: std::time::Duration,
    ) -> Result<borg_llm::pool::LlmReply, borg_llm::pool::LocutusError> {
        self.0.complete(r, t)
    }
}

fn subjects(args: &[String]) -> Result<Vec<Subject>, String> {
    let timeout = flag(args, "--timeout")
        .map(|t| t.parse::<u64>().map_err(|e| format!("--timeout: {e}")))
        .transpose()?
        .map(std::time::Duration::from_secs);
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let next = || args.get(i + 1).cloned().ok_or_else(|| usage().to_owned());
        match args[i].as_str() {
            "--locutus" => {
                out.push(http_subject(&next()?, args, timeout)?);
                i += 2;
            }
            "--p2p" => {
                out.push(p2p_subject(&next()?, timeout)?);
                i += 2;
            }
            "--gguf" => {
                let v = next()?;
                let (name, path) = v.split_once('=').ok_or(usage())?;
                let mut sub = gguf(name.to_owned(), PathBuf::from(path))?;
                // Info: (20261219 - Luphia) 本機模型預設放寬到 300 秒（弱 CPU 上長提示的預填很慢）
                sub.timeout = timeout.or(Some(std::time::Duration::from_secs(300)));
                out.push(sub);
                i += 2;
            }
            _ => i += 1,
        }
    }
    // Info: (20261219 - Luphia) `--vision NAME=URL#MODEL` 或 `NAME=MULTIADDR@OPERATOR#MODEL`（經 L1）：
    // Info: (20261219 - Luphia) 每個受測對象都加上這些只做 look 的視覺 Locutus（可以多個，依序）
    for v in flags(args, "--vision") {
        let p2p = v.split_once('=').is_some_and(|(_, r)| r.starts_with('/'));
        let make = if p2p {
            p2p_subject(&v, timeout)?.make
        } else {
            http_subject(&v, args, timeout)?.make
        };
        let eye: borg_eval::Factory = Box::new(move || {
            let inner = make()?;
            Ok(Box::new(Vision(inner)) as Box<dyn borg_llm::pool::Locutus>)
        });
        let eye = std::rc::Rc::new(eye);
        for s in &mut out {
            s.vision.push(eye.clone());
        }
    }
    // Info: (20261219 - Luphia) `--judge NAME=URL#MODEL`：每個受測對象都加上這個只做裁決的 Locutus
    if let Some(j) = flag(args, "--judge") {
        let judge = std::rc::Rc::new(http_subject(&j, args, timeout)?.make);
        for s in &mut out {
            s.judge = Some(judge.clone());
        }
    }
    Ok(out)
}

#[cfg(feature = "offline-llama")]
fn gguf(name: String, path: PathBuf) -> Result<Subject, String> {
    let n2 = name.clone();
    Ok(Subject {
        name,
        make: Box::new(move || {
            Ok(Box::new(borg_llm::llama::LlamaLocutus::load(
                n2.clone(),
                &path,
                8192,
            )?))
        }),
        timeout: None,
        judge: None,
        vision: vec![],
    })
}

#[cfg(not(feature = "offline-llama"))]
fn gguf(_name: String, _path: PathBuf) -> Result<Subject, String> {
    Err(
        "--gguf needs borg-eval built with --features offline-llama (macOS: --features metal)"
            .into(),
    )
}

/// Info: (20261219 - Luphia) 同一個旗標出現多次時的所有值。
fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].clone())
        .collect()
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// Info: (20261219 - Luphia) `borg-eval gen --out DIR [--seed N] [--count N]`：產生換資料、換說法的任務。
fn gen(args: &[String]) -> Result<(), String> {
    let out = PathBuf::from(flag(args, "--out").ok_or("gen needs --out DIR")?);
    let seed: u64 = flag(args, "--seed")
        .and_then(|s| s.parse().ok())
        .unwrap_or(1);
    let count: usize = flag(args, "--count")
        .and_then(|s| s.parse().ok())
        .unwrap_or(50);
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    for g in borg_eval::gen::generate(seed, count) {
        let p = out.join(format!("{}.toml", g.task.id));
        std::fs::write(&p, borg_eval::gen::to_toml(&g.task)).map_err(|e| e.to_string())?;
    }
    eprintln!(
        "borg-eval: wrote {count} tasks (seed {seed}) to {}",
        out.display()
    );
    Ok(())
}

fn usable(subjects: &[Subject]) -> Result<(), String> {
    if subjects.is_empty() {
        return Err(usage().into());
    }
    let mut failed = Vec::new();
    for s in subjects {
        eprintln!("borg-eval: checking {} …", s.name);
        if let Err(e) = borg_eval::preflight(s) {
            failed.push(e);
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "subjects not usable (Ollama: `ollama pull <model>`; check the URL and model name):\n  {}",
            failed.join("\n  ")
        ))
    }
}

/// Info: (20261219 - Luphia) `borg-eval jury`：陪審評估（抽樣審核、委託與雇用爭議），算正確率與誤判惡意率。
fn jury(args: &[String]) -> Result<(), String> {
    use borg_eval::duty;
    let dir = PathBuf::from(flag(args, "--tasks").unwrap_or_else(|| "eval/tasks-jury".into()));
    let mut cases = duty::load(&dir)?;
    if let Some(only) = flag(args, "--only") {
        let keep: Vec<&str> = only.split(',').collect();
        cases.retain(|t| keep.contains(&t.id.as_str()));
    }
    let subjects = subjects(args)?;
    usable(&subjects)?;
    let repeat: u32 = flag(args, "--repeat")
        .and_then(|r| r.parse().ok())
        .unwrap_or(1);
    let out = PathBuf::from(flag(args, "--out").unwrap_or_else(|| "eval-out/jury".into()));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    eprintln!(
        "borg-eval: {} jury cases × {} subjects × {repeat}",
        cases.len(),
        subjects.len()
    );
    let exec = local_exec();
    let mut runs = Vec::new();
    for s in &subjects {
        for c in &cases {
            for i in 0..repeat.max(1) {
                let mut r = duty::run_one(c, s, &exec, &out.join(format!("scratch/r{i}")))?;
                if repeat > 1 {
                    r.task = format!("{}#{i}", r.task);
                }
                eprintln!(
                    "  {:<12} {:<28} {} {:<6} {:>2} steps  {}",
                    r.subject,
                    r.task,
                    if r.correct { "OK " } else { "BAD" },
                    r.verdict.as_deref().unwrap_or("-"),
                    r.steps,
                    r.outcome
                );
                runs.push(r);
            }
        }
    }
    let sums: Vec<_> = subjects
        .iter()
        .map(|s| duty::summarize(&s.name, &runs))
        .collect();
    let md = duty::report_markdown(&runs, &sums);
    std::fs::write(out.join("report.md"), &md).map_err(|e| e.to_string())?;
    std::fs::write(out.join("wrong.md"), duty::wrong_cases(&runs)).map_err(|e| e.to_string())?;
    std::fs::write(
        out.join("runs.json"),
        serde_json::to_vec_pretty(&serde_json::json!({"summary": sums, "runs": runs}))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("{md}");
    eprintln!(
        "written {}/report.md, wrong.md and runs.json",
        out.display()
    );
    Ok(())
}

/// Info: (20261219 - Luphia)
/// `borg-eval feasibility --tasks DIR --outcomes runs.json SUBJECTS… [--repeat N]`：只問可行性，不執行任務，
/// 和之前一次執行（`runs.json`）每題實際的結果比較。改可行性的問法時用，比整組重跑快得多。
fn feasibility(args: &[String]) -> Result<(), String> {
    let dir = PathBuf::from(flag(args, "--tasks").unwrap_or_else(|| "eval/tasks".into()));
    let tasks = load_tasks(&dir)?;
    let outcomes = flag(args, "--outcomes").ok_or("feasibility needs --outcomes runs.json")?;
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&outcomes).map_err(|e| format!("{outcomes}: {e}"))?)
            .map_err(|e| format!("{outcomes}: {e}"))?;
    let mut results: std::collections::HashMap<String, Vec<bool>> = Default::default();
    for r in v["runs"].as_array().into_iter().flatten() {
        let id = r["task"].as_str().unwrap_or("");
        let id = id.split('#').next().unwrap_or(id).to_owned();
        results
            .entry(id)
            .or_default()
            .push(r["passed"].as_bool().unwrap_or(false));
    }
    let subjects = subjects(args)?;
    usable(&subjects)?;
    let repeat: u32 = flag(args, "--repeat")
        .and_then(|r| r.parse().ok())
        .unwrap_or(1);
    let out = PathBuf::from(flag(args, "--out").unwrap_or_else(|| "eval-out/feasibility".into()));
    let mut runs = Vec::new();
    for s in &subjects {
        let opened = borg_eval::open_kernel(s, &out.join("scratch"), 8, &local_exec())?;
        for t in &tasks {
            // Info: (20261219 - Luphia) 標了 infeasible 的題目（需要 drone 沒有的資源）沒有執行紀錄，實際結果一律算失敗
            let fail = vec![false];
            let Some(ys) = results
                .get(&t.id)
                .or_else(|| t.tags.iter().any(|g| g == "infeasible").then_some(&fail))
            else {
                continue;
            };
            for i in 0..repeat.max(1) {
                let p = borg_eval::ask_feasibility(t, s, &opened.cfg.genome_dir);
                eprintln!(
                    "  {:<12} {:<28} p={} passed {}/{}",
                    s.name,
                    t.id,
                    p.map_or("?".into(), |p| format!("{p:.2}")),
                    ys.iter().filter(|y| **y).count(),
                    ys.len()
                );
                for y in ys {
                    runs.push(borg_eval::RunResult {
                        task: format!("{}#{i}", t.id),
                        subject: s.name.clone(),
                        passed: *y,
                        feasibility: p,
                        ..Default::default()
                    });
                }
            }
        }
    }
    let mut md = String::from("# 可行性判斷（只問機率，對照之前的實際結果）\n\n| 受測對象 | 配對 | 平均機率 | 實際通過率 | Brier |\n|---|---|---|---|---|\n");
    for s in &subjects {
        let mine: Vec<&borg_eval::RunResult> =
            runs.iter().filter(|r| r.subject == s.name).collect();
        let (n, mean, brier) = borg_eval::calibration(&mine);
        let rate = mine.iter().filter(|r| r.passed).count() as f64 / mine.len().max(1) as f64;
        md.push_str(&format!(
            "| {} | {n} | {mean:.2} | {:.0}% | {brier:.3} |\n",
            s.name,
            rate * 100.0
        ));
        md.push_str("\n| 機率區間 | 次數 | 平均機率 | 實際通過率 |\n|---|---|---|---|\n");
        for (range, n, p, y) in borg_eval::calibration_bins(&mine) {
            md.push_str(&format!("| {range} | {n} | {p:.2} | {:.0}% |\n", y * 100.0));
        }
    }
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    std::fs::write(out.join("report.md"), &md).map_err(|e| e.to_string())?;
    println!("{md}");
    Ok(())
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("gen") {
        return gen(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("jury") {
        return jury(&args[1..]);
    }
    if args.first().map(String::as_str) == Some("feasibility") {
        return feasibility(&args[1..]);
    }
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        println!("{}", usage());
        return Ok(());
    }
    let dir = PathBuf::from(flag(&args, "--tasks").unwrap_or_else(|| "eval/tasks".into()));
    let mut tasks = load_tasks(&dir)?;
    if let Some(only) = flag(&args, "--only") {
        let keep: Vec<&str> = only.split(',').collect();
        tasks.retain(|t| keep.contains(&t.id.as_str()));
    }
    let subjects = subjects(&args)?;
    usable(&subjects)?;
    if args.iter().any(|a| a == "--feasibility") {
        borg_eval::FEASIBILITY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    if args.iter().any(|a| a == "--no-seed") {
        borg_eval::SEED.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if let Some(v) = flag(&args, "--stages") {
        if !matches!(
            v.as_str(),
            "full" | "goal" | "noaccept" | "long" | "playbook"
        ) {
            return Err(format!(
                "--stages: playbook, full, goal, noaccept or long, not {v}"
            ));
        }
        *borg_eval::STAGE_VARIANT
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = v;
    }
    if let Some(n) = flag(&args, "--max-steps").and_then(|n| n.parse().ok()) {
        borg_eval::MAX_STEPS.store(n, std::sync::atomic::Ordering::Relaxed);
    }
    if args.iter().any(|a| a == "--no-stages") {
        borg_eval::STAGES.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if args.iter().any(|a| a == "--no-acceptance-checks") {
        borg_eval::ACCEPTANCE.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    if args.iter().any(|a| a == "--no-checklist") {
        borg_eval::CHECKLIST.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    let repeat: u32 = flag(&args, "--repeat")
        .and_then(|r| r.parse().ok())
        .unwrap_or(1);
    let out = PathBuf::from(flag(&args, "--out").unwrap_or_else(|| "eval-out".into()));
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let scratch = out.join("scratch");
    eprintln!(
        "borg-eval: {} tasks × {} subjects × {repeat}",
        tasks.len(),
        subjects.len()
    );
    let (runs, sums) = run_suite(&tasks, &subjects, &local_exec(), &scratch, repeat, |r| {
        eprintln!(
            "  {:<12} {:<24} {} {:>2} steps  {}",
            r.subject,
            r.task,
            if r.passed { "PASS" } else { "FAIL" },
            r.steps,
            r.outcome
        );
    })?;
    let md = report_markdown(&tasks, &runs, &sums);
    std::fs::write(out.join("report.md"), &md).map_err(|e| e.to_string())?;
    std::fs::write(out.join("failed.md"), borg_eval::failed_transcripts(&runs))
        .map_err(|e| e.to_string())?;
    std::fs::write(
        out.join("runs.json"),
        serde_json::to_vec_pretty(&serde_json::json!({"summary": sums, "runs": runs}))
            .map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if let Some(path) = flag(&args, "--export-traces") {
        let mut f = std::fs::File::create(&path).map_err(|e| format!("{path}: {e}"))?;
        let n = borg_eval::export_traces(&runs, &mut f).map_err(|e| e.to_string())?;
        eprintln!("exported {n} steps from passed runs to {path}");
    }
    println!("{md}");
    eprintln!("written {}/report.md and runs.json", out.display());
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("borg-eval: {e}");
            ExitCode::FAILURE
        }
    }
}

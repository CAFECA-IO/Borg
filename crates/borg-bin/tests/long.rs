//! Info: (20261219 - Luphia)
//! M6 的長時間驗收（PLAN §13 M6；`docs/decisions/2026-11-20-m6-scope.md`：長時間的驗收以開發鏈加速）。
//!
//! - `ten_drones_commission_each_other`：10 隻 drone 連續 7 期環狀互相委託（報酬交替 5 與 60，60 的要押 20% 保證金）；
//!   第 10 隻在其中 2 期斷網（不同步、不心跳）。結束時：沒有 drone 死亡；鏈上每隻的工作紀錄（完成件數、銷毀的
//!   手續費）與它自己事件日誌記下的完成件數、收到的報酬一致；每件完成的委託委託方記成功、承接方記收款。
//!
//! - `a_reference_drone_breaks_even`：預設的再生費（48）與思考津貼（0.25）、成熟期 14 期，跑 21 期：每期交一個單元
//!   （門檻加速為 1 分、暫留 1 期）、每期的基本推論 0.2 nanite 以付款通道簽憑證、由 Locutus 兌付。成熟期後每期領到
//!   48.25、付 48，餘額每期 +0.25，足以付 0.2 的基本推論：打平；21 期內沒有負債。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test long`
//! （約 4 分鐘）。

use borg_bin::{bootstrap_devnet, channels, commission, units};
use borg_chain::rpc::{key_from_hex, ModelEntry, DEV_PLATFORM_KEY, PROTOCOL, WEI_PER_MICRO};
use borg_chain::{eth, RpcChain};
use borg_events::blob::BlobStore;
use borg_events::{EventBody, EventLog};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
use borg_mind::unit::Unit;
use borg_organs::LocalExecutor;
use borg_types::{sha256, Hash32, NANITE};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

const EPOCH_SLOTS: u64 = 16;

/// Info: (20261219 - Luphia) 依提示內容回覆的假模型：主人交辦「請 Borg 0x… 寫問候（報酬 N）」就外包給那一隻；可行性判斷做得到；委託工作寫檔。
struct Fake;

fn spec() -> String {
    "---\ntitle = \"寫一則問候\"\ndeliver = [\"hello.txt\"]\nchecks = [\"grep -q 你好 hello.txt\"]\n---\n\n寫一個 hello.txt，內容要有「你好」。\n".into()
}

impl Locutus for Fake {
    fn id(&self) -> &str {
        "fake-lm"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 0,
            cached_per_mtok: 0,
            output_per_mtok: 0,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, req: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        let all: String = req
            .prompt
            .prefix()
            .iter()
            .chain(req.prompt.rest())
            // Info: (20261219 - Luphia) 經驗與知識會把前一件的內容帶進來：只看任務與過程
            .filter(|s| s.name != "experience" && s.name != "knowledge")
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let j = |v: serde_json::Value| v.to_string();
        let text = if all.contains("有一件公開的委託") {
            r#"{"p":0.9,"steps":3}"#.to_owned()
        } else if all.contains("委託 #") {
            if !all.contains("你好，這是成果") {
                j(
                    serde_json::json!({"action": "write", "path": "hello.txt", "content": "你好，這是成果"}),
                )
            } else if !all.contains("\"cat\"") {
                r#"{"action":"run","argv":["cat","hello.txt"]}"#.to_owned()
            } else {
                r#"{"action":"done","summary":"寫好了"}"#.to_owned()
            }
        } else if let Some(i) = all.find("請 Borg 0x") {
            let who = &all[i + "請 Borg ".len()..i + "請 Borg ".len() + 42];
            // Info: (20261219 - Luphia) 這一件的期與報酬（請求那一行；經驗會把前一件的內容帶進上下文，所以檔名每期不同）
            let line = all[i..].lines().next().unwrap_or("");
            let reward = if line.contains("報酬 60") {
                "60"
            } else {
                "5"
            };
            let e = all[..i]
                .rsplit("第 ")
                .next()
                .and_then(|x| x.split(' ').next())
                .unwrap_or("0")
                .to_owned();
            let file = format!("job-{e}.md");
            if !all.contains(&format!("\"path\":\"{file}\"")) {
                j(serde_json::json!({"action": "write", "path": file, "content": spec()}))
            } else if !all.contains(&format!("\"post\",\"{file}\"")) {
                j(
                    serde_json::json!({"action": "run", "argv": ["tool", "commission", "post", file, reward, "2", who]}),
                )
            } else {
                r#"{"action":"done","summary":"已外包"}"#.to_owned()
            }
        } else {
            r#"{"action":"done","summary":"沒事"}"#.to_owned()
        };
        Ok(LlmReply {
            reasoning: String::new(),
            text,
            reported: Usage::default(),
        })
    }
}

fn connect(url: &str, key_hex: &str) -> RpcChain {
    RpcChain::connect(url, key_from_hex(key_hex).unwrap()).unwrap()
}

fn fund(url: &str, platform: &RpcChain, to: &str, amount: u64, tag: &str) {
    let mut p = connect(url, DEV_PLATFORM_KEY);
    let r = borg_chain::Chain::submit(
        &mut p,
        borg_chain::Tx {
            from: platform.address_hex(),
            idem_key: sha256(tag.as_bytes()),
            kind: borg_chain::TxKind::Transfer {
                to: to.into(),
                amount,
            },
        },
        0,
    )
    .unwrap();
    assert!(r.ok, "{}", r.detail);
}

fn submit_unit(root: &Path, url: &str, key: &str, question: &str) {
    let mut u = Unit::parse(&format!(
        "---\ntype = \"shell\"\nlang = \"zh-TW\"\ndomain = \"labor\"\nkind = \"starter\"\nlicense = \"CC0-1.0\"\n[verification]\njudge = \"test\"\nresult = \"ok\"\n---\n\n## 問題\n\n{question}\n\n## 答案\n\ntrue\n\n## 檢查\n\n```sh\ntrue\n```\n"
    ))
    .unwrap();
    let md = u.to_markdown();
    let outbox = root.join("state/outbox");
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::write(outbox.join(format!("{}.md", u.header.unit)), md).unwrap();
    let out = units::submit(root, url, key).unwrap();
    assert!(
        matches!(out.as_slice(), [units::Outcome::Sent { .. }]),
        "{out:?}"
    );
}

struct Drone {
    key: String,
    root: PathBuf,
    chain: RpcChain,
    kernel: Kernel,
}

impl Drone {
    fn round(&mut self, url: &str, now: u64) {
        let _ = commission::sync(&self.root, url, &self.key);
        self.kernel.heartbeat(now).unwrap();
        for t in self.kernel.active_tasks() {
            let _ = self.kernel.run_task(|| now, &t);
        }
        self.kernel.heartbeat(now).unwrap();
        let _ = commission::sync(&self.root, url, &self.key);
    }

    fn commission_events(&self) -> Vec<(u64, String, String)> {
        self.kernel
            .log()
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::Commission { id, action, detail } => {
                    Some((*id, action.clone(), detail.clone()))
                }
                _ => None,
            })
            .collect()
    }
}

#[test]
fn ten_drones_commission_each_other() {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return;
    };
    let bin = {
        let p = PathBuf::from(&bin);
        if p.is_absolute() {
            p
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(p)
        }
    };
    assert!(
        bin.is_file(),
        "BORG_CHAIN_BIN={} does not exist",
        bin.display()
    );
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("long-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let genesis = dir.join("genesis.json");
    let wei = |n: u64| (n as u128 * WEI_PER_MICRO).to_string();
    let ok = Command::new(&bin)
        .args([
            "genesis",
            "--epoch-slots",
            &EPOCH_SLOTS.to_string(),
            "--slot-seconds",
            "1",
        ])
        .args(["--param", "regen.maturation=1"])
        .args(["--param", &format!("regen.fee={}", wei(NANITE))])
        .args(["--param", "reward.min_score=0"])
        .args(["--param", "jury.deadline=30"])
        .args(["--param", &format!("jury.bond={}", wei(NANITE))])
        .args(["--param", "commission.review=20"])
        .args(["--param", "account.floor_decay=1"])
        .arg("--out")
        .arg(&genesis)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let _node = Kill(
        Command::new(&bin)
            .args(["devnet", "--no-p2p", "--block-time", "1", "--rpc"])
            .arg(format!("127.0.0.1:{port}"))
            .arg("--genesis")
            .arg(&genesis)
            .arg("--datadir")
            .arg(dir.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let t0 = Instant::now();
    let platform = loop {
        match RpcChain::connect(&url, key_from_hex(DEV_PLATFORM_KEY).unwrap()) {
            Ok(c) => break c,
            Err(_) if t0.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Err(e) => panic!("devnet did not start: {e}"),
        }
    };

    let n = 10;
    let mut drones: Vec<Drone> = (0..n)
        .map(|i| {
            let key = format!("{:02x}", 0x31 + i).repeat(32);
            bootstrap_devnet(&url, &key, &format!("0x{:040x}", 0xd00d + i)).unwrap();
            let chain = connect(&url, &key);
            fund(
                &url,
                &platform,
                &chain.address_hex(),
                400 * NANITE,
                &format!("fund-{i}"),
            );
            let root = dir.join(format!("d{i}"));
            let mut cfg = KernelConfig::new(chain.address_hex(), &root);
            cfg.agenda = false;
            cfg.sleep_at = None;
            cfg.stages = false;
            cfg.acceptance_checks = false;
            cfg.checklist_before_done = false;
            cfg.assess_progress = false;
            let mut pool = Pool::new(Box::new(ApproxTokenizer));
            pool.add(Box::new(Fake), None);
            let mut kernel = Kernel::with_parts(
                cfg,
                EventLog::in_memory(),
                BlobStore::in_memory(),
                Box::new(connect(&url, &key)),
                pool,
                Box::new(LocalExecutor),
            );
            kernel.refresh_directives(1).unwrap();
            Drone {
                key,
                root,
                chain,
                kernel,
            }
        })
        .collect();
    let addrs: Vec<String> = drones
        .iter()
        .map(|d| d.chain.address_hex().to_lowercase())
        .collect();
    let epoch = || platform.life_of(&platform.address()).unwrap().epoch;
    // Info: (20261219 - Luphia) 轉出下限在成熟期後一期歸 0
    let t0 = Instant::now();
    while epoch() < 3 {
        assert!(t0.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(500));
    }
    // Info: (20261219 - Luphia) 7 批（每批跨一期以上）：每隻發一件給下一隻；第 10 隻在第 3、4 批斷網
    let first = epoch();
    let batches = 7u64;
    let offline = |b: u64| (2..=3).contains(&b);
    let mut now = 1_000;
    let t0 = Instant::now();
    let unclosed = |drones: &[Drone]| -> usize {
        drones
            .iter()
            .map(|d| {
                let ev = d.commission_events();
                ev.iter()
                    .filter(|x| x.1 == "posted")
                    .filter(|x| !ev.iter().any(|y| y.0 == x.0 && y.1 == "closed"))
                    .count()
            })
            .sum()
    };
    for b in 0..batches {
        while epoch() < first + b {
            std::thread::sleep(Duration::from_millis(500));
        }
        let reward = if b % 2 == 0 { 5 } else { 60 };
        for (i, d) in drones.iter_mut().enumerate() {
            if i == n - 1 && offline(b) {
                continue;
            }
            d.kernel
                .create_task(
                    now,
                    &format!(
                        "第 {b} 批：請 Borg {} 寫一則問候（報酬 {reward}）",
                        addrs[(i + 1) % n]
                    ),
                    "owner",
                    None,
                    Some(100 * NANITE),
                )
                .unwrap();
        }
        // Info: (20261219 - Luphia) 這一批（除了發給斷網那隻的）都結案才下一批
        let waiting_for_offline = |b: u64| if offline(b) { 1 } else { 0 };
        loop {
            now += 10;
            for (i, d) in drones.iter_mut().enumerate() {
                if i == n - 1 && offline(b) {
                    continue; // Info: (20261219 - Luphia) 斷網：不同步、不心跳
                }
                d.round(&url, now);
            }
            let posted: usize = drones
                .iter()
                .map(|d| {
                    d.commission_events()
                        .iter()
                        .filter(|x| x.1 == "posted")
                        .count()
                })
                .sum();
            let expected = (0..=b)
                .map(|x| n - if offline(x) { 1 } else { 0 } as usize)
                .sum::<usize>();
            if posted >= expected
                && unclosed(&drones) <= waiting_for_offline(b) + if b == 3 { 1 } else { 0 }
            {
                break;
            }
            if t0.elapsed() > Duration::from_secs(500) {
                for (i, d) in drones.iter().enumerate() {
                    eprintln!(
                        "d{i}: {:?}",
                        d.commission_events()
                            .iter()
                            .rev()
                            .take(6)
                            .collect::<Vec<_>>()
                    );
                }
                panic!("batch {b} did not settle (posted {posted} of {expected})");
            }
        }
    }
    // Info: (20261219 - Luphia) 斷網的那隻回來後，發給它的也都結案
    while unclosed(&drones) > 0 {
        now += 10;
        for d in drones.iter_mut() {
            d.round(&url, now);
        }
        assert!(
            t0.elapsed() < Duration::from_secs(540),
            "{} commissions still open",
            unclosed(&drones)
        );
    }
    assert!(epoch() >= first + batches - 1, "spans at least 7 epochs");

    // Info: (20261219 - Luphia) 沒有 drone 死亡
    for d in &drones {
        assert_eq!(
            d.chain.life_of(&d.chain.address()).unwrap().status,
            2,
            "{}",
            d.chain.address_hex()
        );
    }
    // Info: (20261219 - Luphia) 鏈上的工作紀錄與各自的事件日誌一致
    let mut total = 0;
    for (i, d) in drones.iter().enumerate() {
        let (done, burnt) = platform.work_record(&d.chain.address()).unwrap();
        let ev = d.commission_events();
        let completed: Vec<u64> = ev
            .iter()
            .filter(|x| x.1 == "closed" && x.2.starts_with("completed（provider）"))
            .map(|x| x.0)
            .collect();
        assert_eq!(done as usize, completed.len(), "drone {i}: {ev:?}");
        let mut fees = 0u128;
        let mut paid = 0u64;
        for id in &completed {
            let c = platform.commission_of(*id).unwrap().unwrap();
            assert_eq!(c.status, 4);
            let r = (c.reward_wei / WEI_PER_MICRO) as u64;
            fees += borg_mind::commission::fee(r) as u128 * WEI_PER_MICRO;
            paid += r;
        }
        assert_eq!(burnt, fees, "drone {i}: burnt fees");
        let received: u64 = d
            .kernel
            .log()
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::Interaction { outcome, paid, .. }
                    if outcome == "success" && *paid > 0 =>
                {
                    Some(*paid)
                }
                _ => None,
            })
            .sum();
        assert_eq!(received, paid, "drone {i}: rewards in the event log");
        total += completed.len();
    }
    // Info: (20261219 - Luphia) 7 批 × 10 隻，扣掉斷網那隻沒發布的 2 件
    assert_eq!(total, 7 * n - 2, "completed commissions");
    eprintln!("completed {total} commissions; ran {:?}", t0.elapsed());
}

fn genesis(bin: &Path, dir: &Path, params: &[&str]) -> PathBuf {
    let g = dir.join("genesis.json");
    let mut c = Command::new(bin);
    c.args(["genesis", "--epoch-slots", "10", "--slot-seconds", "1"]);
    for p in params {
        c.args(["--param", p]);
    }
    assert!(c.arg("--out").arg(&g).status().unwrap().success());
    g
}

#[test]
fn a_reference_drone_breaks_even() {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return;
    };
    let bin = {
        let p = PathBuf::from(&bin);
        if p.is_absolute() {
            p
        } else {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(p)
        }
    };
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("even-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Info: (20261219 - Luphia) 預設的再生費、思考津貼與成熟期；加速的是門檻、暫留、結算延遲與轉出下限遞減
    let g = genesis(
        &bin,
        &dir,
        &[
            "reward.min_score=1",
            "reward.hold_days=1",
            "settle.delay=2",
            "account.floor_decay=1",
            "locutus.free=0",
        ],
    );
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let _node = Kill(
        Command::new(&bin)
            .args(["devnet", "--no-p2p", "--block-time", "1", "--rpc"])
            .arg(format!("127.0.0.1:{port}"))
            .arg("--genesis")
            .arg(&g)
            .arg("--datadir")
            .arg(dir.join("data"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let t0 = Instant::now();
    let platform = loop {
        match RpcChain::connect(&url, key_from_hex(DEV_PLATFORM_KEY).unwrap()) {
            Ok(c) => break c,
            Err(_) if t0.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Err(e) => panic!("devnet did not start: {e}"),
        }
    };
    // Info: (20261219 - Luphia) 引導 Locutus（付費）
    let op_key = "07".repeat(32);
    let op = connect(&url, &op_key);
    fund(&url, &platform, &op.address_hex(), 10 * NANITE, "fund-op");
    op.register_locutus(
        "/ip4/127.0.0.1/tcp/1/p2p/16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw",
        false,
        false,
        &ModelEntry {
            model: "drone-lm".into(),
            input_price: NANITE as u128,
            cached_price: NANITE as u128 / 2,
            output_price: 2 * NANITE as u128,
            cache_ttl: 300,
        },
    )
    .unwrap();
    let r = platform
        .send(
            PROTOCOL,
            0,
            eth::call(
                "setBootstrapLocutus(address,bool)",
                &[eth::Abi::addr(&op.address()), eth::Abi::uint(1)],
            ),
            sha256(b"bootstrap-op"),
            false,
        )
        .unwrap();
    assert!(r.ok, "{}", r.detail);

    // Info: (20261219 - Luphia) 參考設備上的 drone：主人只在一開始撥 100（bootstrap），之後不撥款
    let key = "e1".repeat(32);
    bootstrap_devnet(&url, &key, "0x00000000000000000000000000000000000e7e11").unwrap();
    let d = connect(&url, &key);
    let root = dir.join("drone");
    let ledger_path = channels::ledger_path(&root);
    let opened = channels::ensure(
        &d,
        &op.address(),
        5 * NANITE,
        &channels::load_ledger(&ledger_path),
    )
    .unwrap();
    let mut ch = channels::channel(
        &opened,
        &channels::load_ledger(&ledger_path),
        channels::signer(
            key_from_hex(&key).unwrap(),
            d.chain_id(),
            ledger_path.clone(),
        ),
    );
    let start = d.life_of(&d.address()).unwrap();
    let mut seen = start.epoch;
    let mut by_epoch: Vec<(u64, i128)> = Vec::new();
    let mut redeemed = 0u64;
    let t0 = Instant::now();
    while seen < start.epoch + 21 {
        let l = d.life_of(&d.address()).unwrap();
        if l.epoch == seen {
            std::thread::sleep(Duration::from_millis(300));
            assert!(
                t0.elapsed() < Duration::from_secs(400),
                "stuck at epoch {seen}"
            );
            continue;
        }
        seen = l.epoch;
        assert_eq!(l.status, 2, "alive at epoch {seen}: {l:?}");
        assert_eq!(l.debt, 0, "no debt at epoch {seen}: {l:?}");
        by_epoch.push((seen, l.balance as i128));
        // Info: (20261219 - Luphia) 這一期的貢獻與基本推論
        submit_unit(&root, &url, &key, &format!("第 {seen} 期的練習"));
        let v = ch
            .charge(
                Hash32(sha256(format!("think-{seen}").as_bytes()).0),
                200_000,
                false,
            )
            .unwrap();
        let sig = hex::decode(v.sig.trim_start_matches("0x")).unwrap();
        if op
            .redeem(opened.id, v.cumulative as u128 * WEI_PER_MICRO, 0, &sig)
            .is_ok()
        {
            redeemed = v.cumulative;
        }
    }
    // Info: (20261219 - Luphia) 成熟期（14 期）與暫留（1 期）之後：每期 +0.25（領 48.25、付 48）
    let m = start.epoch + 14 + 2;
    let deltas: Vec<i128> = by_epoch
        .windows(2)
        .filter(|w| w[0].0 >= m)
        .map(|w| w[1].1 - w[0].1)
        .collect();
    eprintln!(
        "balance by epoch: {by_epoch:?}\ndeltas after maturation: {deltas:?}; redeemed {redeemed}"
    );
    assert!(!deltas.is_empty());
    for x in &deltas {
        assert_eq!(*x, 250_000, "settlement after maturation: {by_epoch:?}");
    }
    // Info: (20261219 - Luphia) 基本推論 0.2 < 0.25：打平；Locutus 也真的兌付到了
    assert!(redeemed >= 200_000 * 5, "redeemed {redeemed}");
}

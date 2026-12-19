//! Info: (20261219 - Luphia)
//! M6 第 4 段「雇用」的驗收（PLAN §7.6「指定與雇用」、§13 M6；`docs/decisions/2026-12-06-hire.md`）：加速的開發鏈，
//! 一期 8 秒、成熟期 1 期、再生費 1 nanite、陪審期限 60 塊。
//!
//! - 無主、good standing 的 drone 收到雇用邀約（20 天、日薪 5、推論預算 2）；Kernel 依日薪與機會成本接受，
//!   droned 上鏈接受，以推論預算開雇用通道。
//! - 雇主交辦的任務推論費從雇用通道付（drone 自己的通道不動）。
//! - 每一期結束後，drone 把雇主任務的工作報告加密給雇主、公開在 `hires` 倉庫。
//! - 雇主對某一天提出爭議：drone 把那一天報告的金鑰封給 3 位陪審；陪審解密報告，判 100%。
//! - 雇主結束雇用：通知期後結束，雇用通道關閉，Kernel 清掉雇用狀態。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test hire`。

use borg_bin::{bootstrap_devnet, hire, jury, units};
use borg_chain::rpc::{key_from_hex, ModelEntry, DEV_PLATFORM_KEY, PROTOCOL, WEI_PER_MICRO};
use borg_chain::{eth, RpcChain};
use borg_events::blob::BlobStore;
use borg_events::{EventBody, EventLog};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{
    ApproxTokenizer, HireChannels, LlmReply, LlmRequest, Locutus, LocutusError, Pool,
};
use borg_llm::{Channel, Price, Route, Usage};
use borg_mind::unit::Unit;
use borg_organs::LocalExecutor;
use borg_types::{sha256, NANITE};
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

const EPOCH_SLOTS: u64 = 8;

/// Info: (20261219 - Luphia) 依提示內容回覆的假模型；營運者是登記的付費 Locutus，價格每百萬 token 1 nanite。
struct Fake(String);

impl Locutus for Fake {
    fn id(&self) -> &str {
        "fake-lm"
    }
    fn kind(&self) -> Route {
        Route::Public
    }
    fn operator(&self) -> &str {
        &self.0
    }
    fn price(&self) -> Price {
        Price {
            input_per_mtok: 1_000_000,
            cached_per_mtok: 500_000,
            output_per_mtok: 2_000_000,
            cache_ttl_s: 300,
        }
    }
    fn complete(&mut self, req: &LlmRequest, _t: Duration) -> Result<LlmReply, LocutusError> {
        let all: String = req
            .prompt
            .prefix()
            .iter()
            .chain(req.prompt.rest())
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let j = |v: serde_json::Value| v.to_string();
        let text = if all.contains("陪審：雇用爭議") {
            if all.contains("已收下案件") {
                r#"{"action":"done","summary":"交出結論"}"#.to_owned()
            } else if all.contains("v.md") {
                r#"{"action":"run","argv":["tool","verdict","v.md"]}"#.to_owned()
            } else {
                j(serde_json::json!({"action": "write", "path": "v.md",
                    "content": "結論：100%\n- 報告列出雇主交辦的任務都完成"}))
            }
        } else if all.contains("幫雇主") {
            if !all.contains("\"echo\"") {
                r#"{"action":"run","argv":["echo","整理好了"]}"#.to_owned()
            } else {
                r#"{"action":"done","summary":"整理好了"}"#.to_owned()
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

fn protocol(c: &RpcChain, sig: &str, args: &[eth::Abi], key: &str) {
    let r = c
        .send(
            PROTOCOL,
            0,
            eth::call(sig, args),
            sha256(key.as_bytes()),
            false,
        )
        .unwrap();
    assert!(r.ok, "{sig}: {}", r.detail);
}

fn view_bool(c: &RpcChain, sig: &str, a: &[u8; 20]) -> bool {
    let out = c.view(eth::call(sig, &[eth::Abi::addr(a)])).unwrap();
    out.get(31) == Some(&1)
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
    name: &'static str,
    key: String,
    root: PathBuf,
    chain: RpcChain,
    kernel: Kernel,
    hire: HireChannels,
}

impl Drone {
    /// Info: (20261219 - Luphia) 一輪：雇用與陪審同步、心跳、跑完所有任務。
    fn round(&mut self, url: &str, ops: &[(String, [u8; 20])], now: u64) {
        for _ in 0..2 {
            for l in hire::sync(&self.root, url, &self.key, ops, &self.hire)
                .unwrap()
                .log
            {
                eprintln!("{} hire: {l}", self.name);
            }
            for l in jury::sync(&self.root, url, &self.key).unwrap() {
                eprintln!("{} jury: {l}", self.name);
            }
            self.kernel.heartbeat(now).unwrap();
            for t in self.kernel.active_tasks() {
                let _ = self.kernel.run_task(|| now, &t);
            }
            self.kernel.heartbeat(now).unwrap();
        }
    }

    fn events(&self) -> Vec<String> {
        self.kernel
            .log()
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::Hire { id, action, detail } => {
                    Some(format!("hire {id} {action} {detail}"))
                }
                EventBody::Jury {
                    case,
                    action,
                    detail,
                    ..
                } => Some(format!("jury {case} {action} {detail}")),
                _ => None,
            })
            .collect()
    }
}

#[test]
fn hiring_on_an_accelerated_devnet() {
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
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("hire-{}", std::process::id()));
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
        .args(["--param", "jury.deadline=60"])
        .args(["--param", &format!("jury.bond={}", wei(NANITE))])
        .args(["--param", "commission.review=20"])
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
    let chain_id = platform.chain_id();
    let deal: serde_json::Value = serde_json::from_slice(
        &Command::new(&bin)
            .args([
                "beacon-deal",
                "--seed",
                "cm",
                "--members",
                "1",
                "--threshold",
                "1",
            ])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap();
    let hexb =
        |v: &serde_json::Value| hex::decode(v.as_str().unwrap().trim_start_matches("0x")).unwrap();
    protocol(
        &platform,
        "setBeaconCommittee(bytes,bytes,uint8)",
        &[
            eth::Abi::Bytes(hexb(&deal["groupKey"])),
            eth::Abi::Bytes(hexb(&deal["shareKeys"])),
            eth::Abi::uint(1),
        ],
        "committee",
    );
    let share = deal["shares"][0].as_str().unwrap().to_owned();
    let beacon = |e: u64| {
        let out = Command::new(&bin)
            .args(["beacon-sign", "--share", &share, "--epoch", &e.to_string()])
            .args(["--chain-id", &chain_id.to_string()])
            .output()
            .unwrap();
        let sig = String::from_utf8(out.stdout).unwrap();
        let _ = platform.send(
            PROTOCOL,
            0,
            eth::call(
                "beaconShare(uint64,uint8,bytes)",
                &[
                    eth::Abi::uint(e as u128),
                    eth::Abi::uint(1),
                    eth::Abi::Bytes(hex::decode(sig.trim().trim_start_matches("0x")).unwrap()),
                ],
            ),
            sha256(format!("beacon-{e}").as_bytes()),
            false,
        );
    };

    // Info: (20261219 - Luphia) 付費的 Locutus（雇用通道開給它）
    let op_key = "07".repeat(32);
    let op = connect(&url, &op_key);
    {
        let mut p = connect(&url, DEV_PLATFORM_KEY);
        let r = borg_chain::Chain::submit(
            &mut p,
            borg_chain::Tx {
                from: platform.address_hex(),
                idem_key: sha256(b"fund-op"),
                kind: borg_chain::TxKind::Transfer {
                    to: op.address_hex(),
                    amount: 10 * NANITE,
                },
            },
            0,
        )
        .unwrap();
        assert!(r.ok, "{}", r.detail);
    }
    op.register_locutus(
        "/ip4/127.0.0.1/tcp/1/p2p/16Uiu2HAm5enG1FEDqujPcVqG26YYwBAc3PjDndVNja5had1DTsJw",
        false,
        false,
        &ModelEntry {
            model: "fake-lm".into(),
            input_price: NANITE as u128,
            cached_price: NANITE as u128 / 2,
            output_price: 2 * NANITE as u128,
            cache_ttl: 300,
        },
    )
    .unwrap();
    protocol(
        &platform,
        "setBootstrapLocutus(address,bool)",
        &[eth::Abi::addr(&op.address()), eth::Abi::uint(1)],
        "bootstrap-op",
    );
    let op_hex = op.address_hex();
    let ops = vec![("fake-lm".to_owned(), op.address())];

    // Info: (20261219 - Luphia) 受雇的 drone（無主）、雇主、三位陪審候選
    let names = ["worker", "boss", "juror-1", "juror-2", "juror-3"];
    let mut drones: Vec<Drone> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let key = format!("{:02x}", 0xd1 + i).repeat(32);
            let owner = if i == 0 {
                String::new()
            } else {
                format!("0x{:040x}", 0xc0c0 + i)
            };
            bootstrap_devnet(&url, &key, &owner).unwrap();
            let chain = connect(&url, &key);
            let root = dir.join(name);
            let mut cfg = KernelConfig::new(chain.address_hex(), &root);
            cfg.agenda = false;
            cfg.sleep_at = None;
            cfg.stages = false;
            cfg.acceptance_checks = false;
            cfg.checklist_before_done = false;
            cfg.assess_progress = false;
            let mut pool = Pool::new(Box::new(ApproxTokenizer));
            // Info: (20261219 - Luphia) 自己的通道（本機記帳；只看它沒有被雇主的任務動到）
            pool.add(
                Box::new(Fake(op_hex.clone())),
                Some(Channel::open("own", 1_000 * NANITE)),
            );
            let hire = pool.hire.clone();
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
                name,
                key,
                root,
                chain,
                kernel,
                hire,
            }
        })
        .collect();
    assert_eq!(
        drones[0]
            .chain
            .protocol_account(&drones[0].chain.address())
            .unwrap()
            .owner_id,
        0
    );

    // Info: (20261219 - Luphia) 付滿 6 期再生費成為 good standing
    let t0 = Instant::now();
    let mut contributed = 0;
    loop {
        let e = platform.life_of(&platform.address()).unwrap().epoch;
        beacon(e);
        if e > contributed {
            contributed = e;
            std::thread::scope(|s| {
                for (i, d) in drones.iter().enumerate() {
                    let (root, key, url) = (&d.root, &d.key, &url);
                    s.spawn(move || submit_unit(root, url, key, &format!("第 {e} 期練習 {i}")));
                }
            });
        }
        if e >= 3
            && drones
                .iter()
                .all(|d| view_bool(&platform, "goodStanding(address)", &d.chain.address()))
        {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(150),
            "no good standing by epoch {e}"
        );
        std::thread::sleep(Duration::from_secs(2));
    }

    // Info: (20261219 - Luphia) ── 1. 邀約與接受 ──────────────────────────────────────────
    {
        let mut p = connect(&url, DEV_PLATFORM_KEY);
        let r = borg_chain::Chain::submit(
            &mut p,
            borg_chain::Tx {
                from: platform.address_hex(),
                idem_key: sha256(b"fund-boss"),
                kind: borg_chain::TxKind::Transfer {
                    to: drones[1].chain.address_hex(),
                    amount: 200 * NANITE,
                },
            },
            0,
        )
        .unwrap();
        assert!(r.ok, "{}", r.detail);
    }
    let boss = connect(&url, &drones[1].key);
    let boss = &boss;
    let vin = borg_vinculum::chain::Vinculum::new(connect(&url, &drones[1].key));
    let scope = vin
        .put(&["整理雇主給的資料，每天回報".as_bytes().to_vec()])
        .unwrap()[0];
    let wei = |n: u64| n as u128 * WEI_PER_MICRO;
    protocol(
        boss,
        "offerHire(address,uint64,uint256,bytes32,uint256)",
        &[
            eth::Abi::addr(&drones[0].chain.address()),
            eth::Abi::uint(20),
            eth::Abi::uint(wei(5 * NANITE)),
            eth::Abi::Word(scope),
            eth::Abi::uint(wei(2 * NANITE)),
        ],
        "offer",
    );
    let boss_hex = drones[1].chain.address_hex().to_lowercase();
    let mut now = 100;
    let t0 = Instant::now();
    loop {
        now += 10;
        drones[0].round(&url, &ops, now);
        if drones[0].kernel.active_hire().is_some() && !drones[0].hire.lock().unwrap().is_empty() {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "{:?}",
            drones[0].events()
        );
        std::thread::sleep(Duration::from_secs(1));
    }
    let h = platform.hire_of(1).unwrap().unwrap();
    assert_eq!(h.status, 2, "active");
    let ch = platform
        .hire_channel_id(&drones[0].chain.address(), &op.address())
        .unwrap();
    assert!(ch != 0);

    // Info: (20261219 - Luphia) ── 2. 雇主交辦：推論費從雇用通道付 ────────────────────────────
    let before = drones[0].hire.lock().unwrap()["fake-lm"].remaining();
    let task = drones[0]
        .kernel
        .create_task(
            now,
            "幫雇主整理資料",
            &format!("employer:{boss_hex}"),
            None,
            None,
        )
        .unwrap();
    let _ = drones[0].kernel.run_task(|| now, &task);
    assert_eq!(
        drones[0].kernel.task(&task).unwrap().outcome,
        Some(borg_events::TaskOutcome::Success)
    );
    let after = drones[0].hire.lock().unwrap()["fake-lm"].remaining();
    assert!(
        after < before,
        "the employer's budget paid: {before} → {after}"
    );
    let e_task = platform.life_of(&platform.address()).unwrap().epoch;

    // Info: (20261219 - Luphia) ── 3. 每日工作報告、爭議與陪審 ────────────────────────────────
    protocol(
        boss,
        "disputeHireDay(uint64)",
        &[eth::Abi::uint(1)],
        "dispute",
    );
    let t0 = Instant::now();
    let case = loop {
        now += 10;
        for d in drones.iter_mut() {
            d.round(&url, &ops, now);
        }
        let mut id = 1;
        let mut found = None;
        while let Some(c) = platform.case_of(id).unwrap() {
            if c.kind == 2 && hire::hire_subject(&c.subject) == Some((1, e_task)) {
                found = Some(c);
            }
            id += 1;
        }
        if let Some(c) = found {
            if c.status >= 2 {
                break c;
            }
        }
        assert!(
            t0.elapsed() < Duration::from_secs(150),
            "worker {:?}\njurors {:?}",
            drones[0].events(),
            drones
                .iter()
                .skip(2)
                .map(|d| d.events())
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_secs(1));
    };
    assert_eq!(
        case.outcome, 5,
        "the jury gave the worker 100% of the day: {case:?}"
    );
    assert!(
        drones[0].events().iter().any(|e| e.contains("report")),
        "{:?}",
        drones[0].events()
    );
    let voted = drones
        .iter()
        .skip(2)
        .filter(|d| d.events().iter().any(|e| e.contains("verdict 100%")))
        .count();
    assert_eq!(voted, 3);
    // Info: (20261219 - Luphia) 陪審解密了那一天的工作報告
    for d in drones
        .iter()
        .skip(2)
        .filter(|d| case.seat(&d.chain.address()).is_some())
    {
        let r = std::fs::read_to_string(
            d.root
                .join(format!("state/jury/files/{}/report.md", case.id)),
        )
        .unwrap();
        assert!(r.contains("幫雇主整理資料") && r.contains("success"), "{r}");
    }

    // Info: (20261219 - Luphia) ── 4. 雇主結束雇用 ────────────────────────────────────────
    protocol(boss, "endHire(uint64)", &[eth::Abi::uint(1)], "end");
    let t0 = Instant::now();
    loop {
        now += 10;
        drones[0].round(&url, &ops, now);
        if drones[0].kernel.active_hire().is_none() {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(60),
            "{:?}",
            drones[0].events()
        );
        std::thread::sleep(Duration::from_secs(1));
    }
    assert_eq!(platform.hire_of(1).unwrap().unwrap().status, 3);
    assert!(drones[0].hire.lock().unwrap().is_empty());
    assert_eq!(
        platform.channel_of(ch).unwrap().status,
        2,
        "closing; the rest goes back to the employer"
    );
}

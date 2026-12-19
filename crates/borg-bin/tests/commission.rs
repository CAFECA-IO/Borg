//! Info: (20261219 - Luphia)
//! M6 第 3 段「委託」的驗收（PLAN §7.6、§13 M6；`docs/decisions/2026-12-06-commissions.md`）：加速的開發鏈，
//! 一期 8 秒、成熟期 1 期、再生費 1 nanite、驗收期與爭議期 20 塊、陪審期限 30 塊。
//!
//! - 委託方的主人交辦一件事，模型以 `tool commission post` 外包；droned 發布，報酬鎖進協定。
//! - 承接方的 droned 發現委託，Kernel 判斷可行性與 EV 後承接，工作任務做完、自己驗收通過才交付；交付以
//!   委託方的公鑰加密。委託方解密、照說明的驗收指令驗收、付款：承接方拿到報酬扣 2%。
//! - 第二件：委託方惡意退件。承接方自己重跑驗收通過，申請仲裁，把交付的金鑰封給抽中的陪審；陪審解密、
//!   重跑驗收，判 100% 給承接方；上訴期過後結案，承接方拿到報酬（扣 2% 與仲裁費的分擔），委託方的互動紀錄
//!   記下失敗。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test commission`。

use borg_bin::{bootstrap_devnet, commission, jury, units};
use borg_chain::rpc::{key_from_hex, DEV_PLATFORM_KEY, PROTOCOL, WEI_PER_MICRO};
use borg_chain::{eth, RpcChain};
use borg_events::blob::BlobStore;
use borg_events::{EventBody, EventLog};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, LlmReply, LlmRequest, Locutus, LocutusError, Pool};
use borg_llm::{Price, Route, Usage};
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
const SPEC: &str = "---\ntitle = \"寫一則問候\"\ndeliver = [\"hello.txt\"]\nchecks = [\"grep -q 你好 hello.txt\"]\n---\n\n寫一個 hello.txt，內容要有「你好」。\n";

/// Info: (20261219 - Luphia) 依提示內容回覆的假模型（主人交辦、可行性判斷、委託工作、陪審都用它）。
struct Fake;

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
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let j = |v: serde_json::Value| v.to_string();
        let text = if all.contains("有一件公開的委託") {
            r#"{"p":0.9,"steps":3,"why":"寫一個檔案"}"#.to_owned()
        } else if all.contains("陪審：委託爭議") {
            if all.contains("已收下案件") {
                r#"{"action":"done","summary":"交出結論"}"#.to_owned()
            } else if all.contains("v.md") {
                r#"{"action":"run","argv":["tool","verdict","v.md"]}"#.to_owned()
            } else {
                let c = if all.contains("：不通過") {
                    "結論：0%\n- 驗收指令沒有通過"
                } else {
                    "結論：100%\n- 交付的 hello.txt 通過說明的驗收指令"
                };
                j(serde_json::json!({"action": "write", "path": "v.md", "content": c}))
            }
        } else if all.contains("委託 #") {
            if !all.contains("你好，這是委託") {
                j(
                    serde_json::json!({"action": "write", "path": "hello.txt", "content": "你好，這是委託的成果"}),
                )
            } else if !all.contains("\"cat\"") {
                r#"{"action":"run","argv":["cat","hello.txt"]}"#.to_owned()
            } else {
                r#"{"action":"done","summary":"寫好了"}"#.to_owned()
            }
        } else if all.contains("第二件") {
            if !all.contains("job2.md") {
                j(serde_json::json!({"action": "write", "path": "job2.md", "content": SPEC}))
            } else if !all.contains("\"post\",\"job2.md\"") {
                r#"{"action":"run","argv":["tool","commission","post","job2.md","10","1"]}"#
                    .to_owned()
            } else {
                r#"{"action":"done","summary":"已外包"}"#.to_owned()
            }
        } else if all.contains("請別的 Borg") {
            if !all.contains("job.md") {
                j(serde_json::json!({"action": "write", "path": "job.md", "content": SPEC}))
            } else if !all.contains("已交給 droned 發布") {
                r#"{"action":"run","argv":["tool","commission","post","job.md","10","1"]}"#
                    .to_owned()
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
}

impl Drone {
    /// Info: (20261219 - Luphia) 一輪：委託與陪審同步、心跳、跑完所有任務、再同步。
    fn round(&mut self, url: &str, now: u64) {
        for _ in 0..2 {
            for l in commission::sync(&self.root, url, &self.key).unwrap() {
                eprintln!("{} commission: {l}", self.name);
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

    fn events(&self, kind: &str) -> Vec<String> {
        self.kernel
            .log()
            .events()
            .iter()
            .filter_map(|e| match (&e.body, kind) {
                (EventBody::Commission { id, action, detail }, "commission") => {
                    Some(format!("{id} {action} {detail}"))
                }
                (EventBody::Interaction { peer, outcome, .. }, "interaction") => {
                    Some(format!("{peer} {outcome}"))
                }
                (
                    EventBody::Jury {
                        case,
                        action,
                        detail,
                        ..
                    },
                    "jury",
                ) => Some(format!("{case} {action} {detail}")),
                _ => None,
            })
            .collect()
    }

    fn balance(&self) -> u64 {
        self.chain.life_of(&self.chain.address()).unwrap().balance
    }
}

#[test]
fn commissions_on_an_accelerated_devnet() {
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
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("cm-{}", std::process::id()));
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

    // Info: (20261219 - Luphia) 委託方、承接方、三位陪審候選；主人各不相同
    let names = ["client", "provider", "juror-1", "juror-2", "juror-3"];
    let mut drones: Vec<Drone> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let key = format!("{:02x}", 0xc1 + i).repeat(32);
            bootstrap_devnet(&url, &key, &format!("0x{:040x}", 0xb0b0 + i)).unwrap();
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
                name,
                key,
                root,
                chain,
                kernel,
            }
        })
        .collect();

    // Info: (20261219 - Luphia) 付滿 6 期再生費成為 good standing（仲裁的陪審不足時由 good standing 補）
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

    // Info: (20261219 - Luphia) ── 1. 外包、承接、交付、驗收、付款 ─────────────────────────────
    let owner_task = drones[0]
        .kernel
        .create_task(10, "請別的 Borg 寫一則問候", "owner", None, None)
        .unwrap();
    let _ = drones[0].kernel.run_task(|| 11, &owner_task);
    let provider_before = drones[1].balance();
    let mut now = 100;
    let t0 = Instant::now();
    let first = loop {
        now += 10;
        for d in drones.iter_mut().take(2) {
            d.round(&url, now);
        }
        let done = drones[1]
            .events("commission")
            .iter()
            .find(|e| e.contains("closed completed"))
            .cloned();
        if let Some(e) = done {
            break e.split_whitespace().next().unwrap().parse::<u64>().unwrap();
        }
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "{:?}\n{:?}",
            drones[0].events("commission"),
            drones[1].events("commission")
        );
        std::thread::sleep(Duration::from_secs(1));
    };
    let c = platform.commission_of(first).unwrap().unwrap();
    assert_eq!(c.status, 4, "completed");
    // Info: (20261219 - Luphia) 報酬 10，扣 2%（0.2）銷毀、計入工作紀錄；餘額另有再生費與抽樣陪審的進出，只看大概
    let (done, burnt) = platform.work_record(&drones[1].chain.address()).unwrap();
    assert_eq!((done, burnt), (1, 200_000 * WEI_PER_MICRO));
    let got = drones[1].balance() as i64 - provider_before as i64;
    assert!(got > 8 * NANITE as i64, "provider got {got}");
    assert_eq!(
        std::fs::read_to_string(
            drones[0]
                .kernel
                .workdir(&owner_task)
                .join(format!("commissions/{first}/hello.txt"))
        )
        .unwrap(),
        "你好，這是委託的成果"
    );
    for d in drones.iter_mut().take(2) {
        d.round(&url, now + 5);
    }
    let provider_addr = drones[1].chain.address_hex().to_lowercase();
    assert!(
        drones[0]
            .events("interaction")
            .contains(&format!("{provider_addr} success")),
        "{:?}",
        drones[0].events("interaction")
    );

    // Info: (20261219 - Luphia) ── 2. 惡意退件 → 仲裁 → 陪審判給承接方 ─────────────────────────
    let spec = drones[0]
        .kernel
        .create_task(now, "請別的 Borg 寫一則問候（第二件）", "owner", None, None)
        .unwrap();
    let _ = drones[0].kernel.run_task(|| now, &spec);
    let provider_before = drones[1].balance();
    let t0 = Instant::now();
    let second = loop {
        now += 10;
        // Info: (20261219 - Luphia) 委託方只同步（droned），不讓它的 Kernel 驗收：交付後直接退件
        for l in commission::sync(&drones[0].root, &url, &drones[0].key).unwrap() {
            eprintln!("client commission: {l}");
        }
        drones[0].kernel.heartbeat(now).unwrap();
        let _ = std::fs::remove_dir_all(drones[0].root.join("state/commission/received"));
        let _ = std::fs::remove_dir_all(drones[0].root.join("state/commission/approve"));
        drones[1].round(&url, now);
        let delivered = platform
            .commissions_posted(0, Some(&drones[0].chain.address()))
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .filter(|id| *id != first)
            .find(|id| platform.commission_of(*id).unwrap().unwrap().status == 3);
        if let Some(id) = delivered {
            drones[0].chain.reject_commission(id).unwrap();
            break id;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "never delivered: {:?}",
            drones[1].events("commission")
        );
        std::thread::sleep(Duration::from_secs(1));
    };
    let t0 = Instant::now();
    loop {
        now += 10;
        for d in drones.iter_mut().skip(1) {
            d.round(&url, now);
        }
        // Info: (20261219 - Luphia) 委託方的 droned 照常推進期限
        let _ = commission::sync(&drones[0].root, &url, &drones[0].key).unwrap();
        let c = platform.commission_of(second).unwrap().unwrap();
        if c.status == 8 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(180),
            "status {}: {:?}\n{:?}",
            c.status,
            drones[1].events("commission"),
            drones
                .iter()
                .skip(2)
                .map(|d| d.events("jury"))
                .collect::<Vec<_>>()
        );
        std::thread::sleep(Duration::from_secs(1));
    }
    let c = platform.commission_of(second).unwrap().unwrap();
    assert_eq!(c.award_pct, 100, "{c:?}");
    assert!(drones[1]
        .events("commission")
        .iter()
        .any(|e| e.contains("disputing")));
    // Info: (20261219 - Luphia) 陪審解密了交付、重跑驗收、判 100%
    let voted: Vec<&Drone> = drones
        .iter()
        .skip(2)
        .filter(|d| d.events("jury").iter().any(|e| e.contains("verdict 100%")))
        .collect();
    assert_eq!(
        voted.len(),
        3,
        "{:?}",
        drones
            .iter()
            .skip(2)
            .map(|d| d.events("jury"))
            .collect::<Vec<_>>()
    );
    // Info: (20261219 - Luphia) 承接方拿到報酬：扣 2% 與它輸掉的 0% 的仲裁費（不必分擔）
    let got = drones[1].balance() as i64 - provider_before as i64;
    assert!(got > 8 * NANITE as i64, "provider got {got}");
    assert_eq!(
        platform.work_record(&drones[1].chain.address()).unwrap().0,
        2
    );
    for d in drones.iter_mut().take(2) {
        d.round(&url, now + 5);
    }
    for _ in 0..2 {
        let _ = commission::sync(&drones[0].root, &url, &drones[0].key).unwrap();
        drones[0].kernel.heartbeat(now + 6).unwrap();
    }
    assert!(
        drones[1]
            .events("interaction")
            .iter()
            .any(|e| e.ends_with("failure")),
        "the provider remembers the bad rejection: {:?}",
        drones[1].events("interaction")
    );
}

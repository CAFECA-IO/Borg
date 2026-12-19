//! Info: (20261219 - Luphia)
//! M6 第 2 段「陪審」的驗收（PLAN §9.6.4、§13 M6；`docs/decisions/2026-12-06-jury-duty.md`）：加速的開發鏈，
//! 一期 8 秒、成熟期 1 期、再生費 1 nanite（只為了讓 drone 很快付滿 6 期、成為 good standing）。
//!
//! - 平台以已知答案開抽樣審核的檢查題（`openCheck`，對象是貢獻者真的認領過的單元），陪審由信標抽出。
//! - 每個 drone：`jury::sync` 把案件交給 Kernel，Kernel 做標準檢查、開陪審任務；模型（測試用的假 Locutus，
//!   依標準檢查的結果判斷）以 `tool verdict` 交出結論；`jury::sync` 送出 attest、公開結論、推進案件。
//! - 一位被抽中的 drone 與貢獻者有進行中的往來：Kernel 迴避，協定重抽一位補上，案件照常完成。
//! - 好單元判 accept、可直接計算的垃圾單元判 reject；平台揭露答案後，陪審的檢查題紀錄 2 題全對，押金退回，
//!   Kernel 記下結案。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test jury`。
//! 沒設定時略過。

use borg_bin::{bootstrap_devnet, jury, units};
use borg_chain::rpc::{key_from_hex, CaseInfo, DEV_PLATFORM_KEY, PROTOCOL, WEI_PER_MICRO};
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

/// Info: (20261219 - Luphia) 依標準檢查判斷的假模型：有任何「不通過」就 reject，否則 accept。
struct Juror;

impl Locutus for Juror {
    fn id(&self) -> &str {
        "juror-lm"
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
        let text = if all.contains("已收下案件") {
            r#"{"action":"done","summary":"交出結論"}"#.to_owned()
        } else if all.contains("v.md") {
            r#"{"action":"run","argv":["tool","verdict","v.md"]}"#.to_owned()
        } else {
            let bad = all.contains("：不通過");
            let content = if bad {
                "結論：reject\n- 標準檢查不通過（見 data-rules）"
            } else {
                "結論：accept\n- 標準檢查都通過，答案以檢查指令驗證"
            };
            serde_json::json!({"action": "write", "path": "v.md", "content": content}).to_string()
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

/// Info: (20261219 - Luphia) 送出一個入門格式的單元（沒有 Collective 模型時以一般認領計分）。回傳單元編號。
fn submit_unit(
    root: &Path,
    url: &str,
    key: &str,
    question: &str,
    answer: &str,
    check: &str,
) -> String {
    let mut u = Unit::parse(&format!(
        "---\ntype = \"shell\"\nlang = \"zh-TW\"\ndomain = \"labor\"\nkind = \"starter\"\nlicense = \"CC0-1.0\"\n[verification]\njudge = \"test\"\nresult = \"ok\"\n---\n\n## 問題\n\n{question}\n\n## 答案\n\n{answer}\n\n## 檢查\n\n```sh\n{check}\n```\n"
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
    u.header.unit
}

struct Drone {
    key: String,
    root: PathBuf,
    chain: RpcChain,
    kernel: Kernel,
}

impl Drone {
    /// Info: (20261219 - Luphia) 一輪值勤：同步、心跳（收案件）、跑完陪審任務、再同步（送出 attest）。
    fn duty(&mut self, url: &str, now: u64) {
        for l in jury::sync(&self.root, url, &self.key).unwrap() {
            eprintln!("{}: {l}", &self.key[..4]);
        }
        self.kernel.heartbeat(now).unwrap();
        for t in self.kernel.active_tasks() {
            let _ = self.kernel.run_task(|| now, &t);
        }
        for l in jury::sync(&self.root, url, &self.key).unwrap() {
            eprintln!("{}: {l}", &self.key[..4]);
        }
    }

    fn jury_events(&self) -> Vec<(u64, String, String)> {
        self.kernel
            .log()
            .events()
            .iter()
            .filter_map(|e| match &e.body {
                EventBody::Jury {
                    case,
                    action,
                    detail,
                    ..
                } => Some((*case, action.clone(), detail.clone())),
                _ => None,
            })
            .collect()
    }
}

fn case(c: &RpcChain, id: u64) -> CaseInfo {
    c.case_of(id).unwrap().unwrap()
}

#[test]
fn jury_duty_on_an_accelerated_devnet() {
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
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("jury-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let genesis = dir.join("genesis.json");
    let ok = Command::new(&bin)
        .args([
            "genesis",
            "--epoch-slots",
            &EPOCH_SLOTS.to_string(),
            "--slot-seconds",
            "1",
        ])
        .args(["--param", "regen.maturation=1"])
        .args([
            "--param",
            &format!("regen.fee={}", NANITE as u128 * WEI_PER_MICRO),
        ])
        .args(["--param", "reward.min_score=0"])
        .args(["--param", "jury.deadline=200"])
        .args([
            "--param",
            &format!("jury.bond={}", NANITE as u128 * WEI_PER_MICRO),
        ])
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

    // Info: (20261219 - Luphia) 信標委員會（1 人，由測試代簽）
    let deal: serde_json::Value = serde_json::from_slice(
        &Command::new(&bin)
            .args([
                "beacon-deal",
                "--seed",
                "jury",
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

    // Info: (20261219 - Luphia) 四位陪審候選，主人各不相同（同一位主人互相迴避）
    let mut drones: Vec<Drone> = (0..4)
        .map(|i| {
            let key = format!("{:02x}", 0xb1 + i).repeat(32);
            bootstrap_devnet(&url, &key, &format!("0x{:040x}", 0xa11ce0 + i)).unwrap();
            let chain = connect(&url, &key);
            let root = dir.join(format!("juror-{i}"));
            let mut cfg = KernelConfig::new(chain.address_hex(), &root);
            cfg.agenda = false;
            cfg.sleep_at = None;
            cfg.stages = false;
            cfg.acceptance_checks = false;
            cfg.checklist_before_done = false;
            cfg.assess_progress = false;
            let mut pool = Pool::new(Box::new(ApproxTokenizer));
            pool.add(Box::new(Juror), None);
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

    // Info: (20261219 - Luphia) 付滿 6 期再生費 → good standing（連續 3 期沒有得分就不是，所以每期各交一個單元）；每期出信標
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
                    s.spawn(move || {
                        submit_unit(
                            root,
                            url,
                            key,
                            &format!("第 {e} 期練習 {i}：用一行指令印出數字 {e}{i}"),
                            &format!("echo {e}{i}"),
                            &format!("grep -q 'echo {e}{i}' {{answer_file}}"),
                        )
                    });
                }
            });
        }
        if drones
            .iter()
            .all(|d| view_bool(&platform, "goodStanding(address)", &d.chain.address()))
            && e >= 3
        {
            break;
        }
        if t0.elapsed() > Duration::from_secs(150) {
            for d in &drones {
                eprintln!("{:?}", d.chain.life_of(&d.chain.address()).unwrap());
                eprintln!(
                    "{:?}",
                    d.chain.protocol_account(&d.chain.address()).unwrap()
                );
            }
            panic!("no good standing by epoch {e}");
        }
        std::thread::sleep(Duration::from_secs(2));
    }

    // Info: (20261219 - Luphia) 貢獻者（成熟期中，不在候選池）：一個好單元、一個可以直接計算的垃圾單元
    let ckey = "c7".repeat(32);
    bootstrap_devnet(&url, &ckey, "0x00000000000000000000000000000000000c0c0c").unwrap();
    let croot = dir.join("contributor");
    let good = submit_unit(
        &croot,
        &url,
        &ckey,
        "用一行 shell 指令印出 /etc/hostname 的內容",
        "cat /etc/hostname",
        "grep -q 'cat /etc/hostname' {answer_file}",
    );
    let junk = submit_unit(
        &croot,
        &url,
        &ckey,
        "請計算 12345 * 6789 是多少",
        "83810205",
        "grep -q 83810205 {answer_file}",
    );
    let contributor = connect(&url, &ckey).address_hex();

    // Info: (20261219 - Luphia) 一位候選與貢獻者有進行中的往來：被抽中時迴避
    let busy = 0usize;
    drones[busy]
        .kernel
        .create_task(
            10,
            "幫忙整理資料",
            &format!("peer:{contributor}"),
            None,
            None,
        )
        .unwrap();

    // Info: (20261219 - Luphia) 平台以已知答案開兩個檢查題（抽樣審核）
    let salt = [9u8; 32];
    let answer = |o: u8| {
        let mut b = vec![o];
        b.extend_from_slice(&salt);
        eth::keccak(&b)
    };
    let mut cases = Vec::new();
    for (unit, expect) in [(&good, 1u8), (&junk, 2u8)] {
        beacon(platform.life_of(&platform.address()).unwrap().epoch);
        protocol(
            &platform,
            "openCheck(uint8,bytes32,bytes32)",
            &[
                eth::Abi::uint(1),
                eth::Abi::Word(hex::decode(unit).unwrap().try_into().unwrap()),
                eth::Abi::Word(answer(expect)),
            ],
            &format!("check-{unit}"),
        );
        let mut id = 1;
        while platform.case_of(id + 1).unwrap().is_some() {
            id += 1;
        }
        cases.push((id, expect));
    }
    let first = case(&platform, cases[0].0);
    let drawn_busy = cases.iter().any(|(id, _)| {
        case(&platform, *id)
            .seat(&drones[busy].chain.address())
            .is_some()
    });
    eprintln!(
        "jurors of case {}: {:?}; busy drawn: {drawn_busy}",
        first.id,
        first.jurors.iter().map(eth::addr_hex).collect::<Vec<_>>()
    );
    let before: Vec<u64> = drones
        .iter()
        .map(|d| d.chain.life_of(&d.chain.address()).unwrap().balance)
        .collect();

    // Info: (20261219 - Luphia) 值勤：直到兩個案件都有 3 票
    let mut now = 100;
    let t0 = Instant::now();
    loop {
        now += 60;
        for d in drones.iter_mut() {
            d.duty(&url, now);
        }
        let all = cases
            .iter()
            .all(|(id, _)| case(&platform, *id).votes.iter().all(|v| *v != 0));
        if all {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "votes missing");
        std::thread::sleep(Duration::from_secs(1));
    }
    for (id, expect) in &cases {
        let c = case(&platform, *id);
        assert!(
            c.votes.iter().all(|v| v == expect),
            "case {id}: votes {:?}, expected {expect}",
            c.votes
        );
        assert!(
            c.seat(&drones[busy].chain.address()).is_none(),
            "the busy drone recused"
        );
    }
    if drawn_busy {
        assert!(drones[busy]
            .jury_events()
            .iter()
            .any(|(_, a, _)| a == "recused"));
        assert!(drones[busy].root.join("state/jury/recuse/sent").exists());
    }
    // Info: (20261219 - Luphia) 結論公開在陪審自己的資料集倉庫
    let voter = drones
        .iter()
        .find(|d| {
            case(&platform, cases[0].0)
                .seat(&d.chain.address())
                .is_some()
        })
        .unwrap();
    let published = std::fs::read_to_string(
        voter
            .root
            .join(format!("state/dataset/attests/{}.md", cases[0].0)),
    )
    .unwrap();
    assert!(published.contains("verdict = \"accept\""), "{published}");

    // Info: (20261219 - Luphia) 下一次同步決定案件；平台揭露答案後結案
    for d in drones.iter_mut() {
        d.duty(&url, now + 10);
    }
    for (id, expect) in &cases {
        assert_eq!(case(&platform, *id).status, 2, "case {id} decided");
        protocol(
            &platform,
            "revealCheck(uint64,uint8,bytes32)",
            &[
                eth::Abi::uint(*id as u128),
                eth::Abi::uint(*expect as u128),
                eth::Abi::Word(salt),
            ],
            &format!("reveal-{id}"),
        );
        assert_eq!(case(&platform, *id).status, 3);
    }
    for d in drones.iter_mut() {
        d.duty(&url, now + 20);
    }
    for (i, d) in drones.iter().enumerate() {
        let ev = d.jury_events();
        let sat: Vec<u64> = cases
            .iter()
            .filter(|(id, _)| case(&platform, *id).seat(&d.chain.address()).is_some())
            .map(|(id, _)| *id)
            .collect();
        for id in &sat {
            assert!(
                ev.iter()
                    .any(|(c, a, x)| c == id && a == "closed" && x.contains("一致")),
                "drone {i} case {id}: {ev:?}"
            );
        }
        let checks = d
            .chain
            .view(eth::call(
                "checksOf(address)",
                &[eth::Abi::addr(&d.chain.address())],
            ))
            .unwrap();
        let (answered, right) = (checks[31], checks[63]);
        assert_eq!(
            (answered as usize, right as usize),
            (sat.len(), sat.len()),
            "drone {i}"
        );
        // Info: (20261219 - Luphia) 押金退回：餘額只少了手續費與再生費
        let after = d.chain.life_of(&d.chain.address()).unwrap().balance;
        assert!(
            after + 20 * NANITE > before[i],
            "drone {i}: {} → {after}",
            before[i]
        );
    }
}

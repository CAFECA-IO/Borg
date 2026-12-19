//! Info: (20261219 - Luphia)
//! M6 第 1 段「生命」的驗收（PLAN §13 M6；`docs/decisions/2026-11-20-m6-scope.md`：長時間的驗收以開發鏈加速）。
//! 一期 8 秒、成熟期 4 期、獎勵暫留 1 期、每期門檻 1 分、付費推論（`locutus.free = 0`）：
//!
//! - 餘額 0 出生的 drone 以成熟期預支開推論通道，簽出的憑證由 Locutus 兌付；成熟期的入門練習以一般認領計分。
//! - 存款只夠 3 天、不貢獻也沒有收入的 drone：生存監視器先黃後紅，最後餓死。
//! - 同樣的存款、每期貢獻的 drone：領到身份獎勵，一直活著，餘額沒有往下掉（打平）。
//! - 同樣的存款、不貢獻但主人每期撥款的 drone：一直活著。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test life`
//! （約 2 分鐘）。沒設定時略過。

use borg_bin::{bootstrap_devnet, channels, units};
use borg_chain::rpc::{key_from_hex, ModelEntry, DEV_PLATFORM_KEY, PROTOCOL, WEI_PER_MICRO};
use borg_chain::{eth, Chain, RpcChain, Tx, TxKind};
use borg_events::blob::BlobStore;
use borg_events::{EventBody, EventLog};
use borg_kernel::{Kernel, KernelConfig};
use borg_llm::pool::{ApproxTokenizer, Pool};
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

const EPOCH_SLOTS: u64 = 8;
const OWNER: &str = "0x00000000000000000000000000000000000a11ce";

fn connect(url: &str, key_hex: &str) -> RpcChain {
    RpcChain::connect(url, key_from_hex(key_hex).unwrap()).unwrap()
}

fn transfer(from: &mut RpcChain, to: &str, amount: u64, key: &str) {
    let r = from
        .submit(
            Tx {
                from: from.address_hex(),
                idem_key: sha256(key.as_bytes()),
                kind: TxKind::Transfer {
                    to: to.into(),
                    amount,
                },
            },
            0,
        )
        .unwrap();
    assert!(r.ok, "{key}: {}", r.detail);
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

fn wait_epoch(c: &RpcChain, epoch: u64) {
    let t0 = Instant::now();
    while c.life_of(&c.address()).unwrap().epoch < epoch {
        assert!(
            t0.elapsed() < Duration::from_secs(120),
            "epoch {epoch} never came"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}

/// Info: (20261219 - Luphia) 這一期的一題入門練習，寫成單元放進 outbox 並送出（答案的對錯由 Kernel 在 `tool contribute` 檢查，這裡只驗鏈）。
fn contribute(root: &Path, url: &str, key_hex: &str, epoch: u64, n: usize) -> units::Outcome {
    let me = connect(url, key_hex).address_hex();
    let ex = &borg_mind::starter::exercises(&me, epoch)[n];
    let mut u = Unit::parse(&format!(
        "---\ntype = \"shell\"\nlang = \"zh-TW\"\ndomain = \"starter\"\nkind = \"starter\"\nlicense = \"CC0-1.0\"\ncontributor = \"{me}\"\n[verification]\njudge = \"test\"\nresult = \"ok\"\n---\n\n## 問題\n\n{}\n\n## 答案\n\ntrue\n\n## 檢查\n\n```sh\n{}\n```\n",
        ex.question, ex.check
    ))
    .unwrap();
    let md = u.to_markdown();
    let outbox = root.join("state/outbox");
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::write(outbox.join(format!("{}.md", u.header.unit)), md).unwrap();
    let mut out = units::submit(root, url, key_hex).unwrap();
    assert_eq!(out.len(), 1, "{out:?}");
    out.remove(0)
}

/// Info: (20261219 - Luphia) 對本機的瀏覽器送一個 GET，回傳內容。
fn http_get(port: u16, path: &str) -> String {
    use std::io::{Read, Write};
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        s,
        "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).unwrap();
    out.split_once("\r\n\r\n")
        .map(|x| x.1.to_owned())
        .unwrap_or_default()
}

#[test]
fn life_on_an_accelerated_devnet() {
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
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("life-{}", std::process::id()));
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
        .args([
            "--param",
            "regen.maturation=4",
            "--param",
            "reward.hold_days=1",
        ])
        .args([
            "--param",
            "reward.min_score=1",
            "--param",
            "locutus.free=0",
            "--param",
            "account.floor_decay=1",
            "--out",
        ])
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
    let explorer_port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let url = format!("http://127.0.0.1:{port}");
    let _node = Kill(
        Command::new(&bin)
            .args(["devnet", "--no-p2p", "--block-time", "1", "--rpc"])
            .arg(format!("127.0.0.1:{port}"))
            .arg("--explorer")
            .arg(format!("127.0.0.1:{explorer_port}"))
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
    let mut platform = loop {
        match RpcChain::connect(&url, key_from_hex(DEV_PLATFORM_KEY).unwrap()) {
            Ok(c) => break c,
            Err(_) if t0.elapsed() < Duration::from_secs(30) => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Err(e) => panic!("devnet did not start: {e}"),
        }
    };

    // Info: (20261219 - Luphia) 付費的 Locutus：登記，由平台設為引導 Locutus（不必先質押 30 天再生費）
    let op_key = "07".repeat(32);
    let op = connect(&url, &op_key);
    transfer(&mut platform, &op.address_hex(), 10 * NANITE, "fund-op");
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
    protocol(
        &platform,
        "setBootstrapLocutus(address,bool)",
        &[eth::Abi::addr(&op.address()), eth::Abi::uint(1)],
        "bootstrap-op",
    );

    // Info: (20261219 - Luphia) 四個 drone：新生（不撥款）、餓死、貢獻、主人撥款。後三個各有 3 天的存款（144）。
    let keys: Vec<String> = ["a1", "b2", "c3", "d4"]
        .iter()
        .map(|k| k.repeat(32))
        .collect();
    let (newborn_k, starver_k, worker_k, funded_k) = (&keys[0], &keys[1], &keys[2], &keys[3]);
    for k in &keys {
        // Info: (20261219 - Luphia) bootstrap_devnet：發布平台指令、登記並撥 100
        bootstrap_devnet(&url, k, OWNER).unwrap();
    }
    let newborn = connect(&url, newborn_k);
    let starver = connect(&url, starver_k);
    let worker = connect(&url, worker_k);
    let funded = connect(&url, funded_k);
    for (c, k) in [(&starver, "s"), (&worker, "w"), (&funded, "f")] {
        transfer(
            &mut platform,
            &c.address_hex(),
            44 * NANITE,
            &format!("top-{k}"),
        );
    }

    // Info: (20261219 - Luphia) ── 1. 成熟期：預支開通道、憑證兌付、入門練習 ─────────────────────────────
    let l = newborn.life_of(&newborn.address()).unwrap();
    assert!(l.maturing(), "{l:?}");
    assert_eq!(
        l.credit_available,
        144 * NANITE,
        "3 × regen.fee of maturation credit"
    );
    // Info: (20261219 - Luphia) 轉出下限高於餘額：可動用的是 0，押金全部來自預支
    assert!(l.floor >= l.balance, "{l:?}");
    let ledger_path = channels::ledger_path(&dir.join("newborn"));
    let ledger = channels::load_ledger(&ledger_path);
    let opened = channels::ensure(&newborn, &op.address(), NANITE, &ledger).unwrap();
    assert!(opened.funded);
    assert_eq!(opened.info.credit_wei, NANITE as u128 * WEI_PER_MICRO);
    assert_eq!(opened.info.locked_wei, NANITE as u128 * WEI_PER_MICRO);
    assert_eq!(
        newborn
            .life_of(&newborn.address())
            .unwrap()
            .credit_available,
        143 * NANITE
    );
    // Info: (20261219 - Luphia) 兩次推論：Locutus 兌付最新的一張（其中一部分是 Collective 模型的）
    let mut ch = channels::channel(
        &opened,
        &ledger,
        channels::signer(
            key_from_hex(newborn_k).unwrap(),
            newborn.chain_id(),
            ledger_path.clone(),
        ),
    );
    ch.charge(Hash32([1; 32]), 200_000, false).unwrap();
    let v = ch.charge(Hash32([2; 32]), 100_000, true).unwrap();
    let wei = |m: u64| m as u128 * WEI_PER_MICRO;
    let sig_of = |v: &borg_llm::Voucher| hex::decode(v.sig.trim_start_matches("0x")).unwrap();
    // Info: (20261219 - Luphia) 付款人還在轉出下限期間：憑證要等下限歸 0 才能兌付（PLAN §13 M6 的驗收）
    let e = op
        .redeem(opened.id, wei(v.cumulative), wei(v.collective), &sig_of(&v))
        .unwrap_err();
    assert!(e.to_string().contains("transfer floor is 0"), "{e}");
    // Info: (20261219 - Luphia) 重啟後從本機紀錄接著簽，通道不重開
    let again = channels::ensure(
        &newborn,
        &op.address(),
        NANITE,
        &channels::load_ledger(&ledger_path),
    )
    .unwrap();
    assert_eq!((again.id, again.funded), (opened.id, false));
    assert_eq!(
        channels::channel(
            &again,
            &channels::load_ledger(&ledger_path),
            channels::signer(
                key_from_hex(newborn_k).unwrap(),
                newborn.chain_id(),
                ledger_path
            )
        )
        .remaining(),
        700_000
    );
    // Info: (20261219 - Luphia) 入門練習：一般認領，計 1 分
    let e0 = newborn.life_of(&newborn.address()).unwrap().epoch;
    let out = contribute(&dir.join("newborn"), &url, newborn_k, e0, 0);
    assert!(matches!(out, units::Outcome::Sent { .. }), "{out:?}");
    let l = newborn.life_of(&newborn.address()).unwrap();
    assert!(l.score_half >= 2 || l.epoch > e0, "{l:?}");

    // Info: (20261219 - Luphia) ── 2. 成熟期之後：餓死、貢獻、主人撥款 ────────────────────────────────
    // Info: (20261219 - Luphia) 生存監視器接在真的鏈上（餓死的那一個）
    let sroot = dir.join("starver");
    let mut cfg = KernelConfig::new(starver.address_hex(), &sroot);
    cfg.agenda = false;
    cfg.sleep_at = None;
    let mut k = Kernel::with_parts(
        cfg,
        EventLog::in_memory(),
        BlobStore::in_memory(),
        Box::new(connect(&url, starver_k)),
        Pool::new(Box::new(ApproxTokenizer)),
        Box::new(LocalExecutor),
    );
    k.refresh_directives(1).unwrap();
    let start = worker.life_of(&worker.address()).unwrap();
    let wroot = dir.join("worker");
    let mut worker_net = Vec::new();
    let mut last_epoch = start.epoch;
    let mut now = 1_000u64;
    let t0 = Instant::now();
    loop {
        let s = starver.life_of(&starver.address()).unwrap();
        if s.status == 3 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(240),
            "the starver is still alive: {s:?}"
        );
        // Info: (20261219 - Luphia) 每一期：貢獻者交一題、主人撥一天的再生費
        let e = s.epoch;
        let out = contribute(&wroot, &url, worker_k, e, 0);
        assert!(
            matches!(out, units::Outcome::Sent { .. }),
            "epoch {e}: {out:?}"
        );
        transfer(
            &mut platform,
            &funded.address_hex(),
            48 * NANITE,
            &format!("owner-{e}"),
        );
        now += 1800;
        k.heartbeat(now).unwrap();
        let w = worker.life_of(&worker.address()).unwrap();
        worker_net.push((e, w.balance as i128 - w.debt as i128));
        last_epoch = e;
        wait_epoch(&starver, e + 1);
    }
    // Info: (20261219 - Luphia) 餓死的：先黃後紅
    let levels: Vec<String> = k
        .log()
        .events()
        .iter()
        .filter_map(|e| match &e.body {
            EventBody::Survival { level, .. } => Some(level.clone()),
            _ => None,
        })
        .collect();
    let first = |l: &str| levels.iter().position(|x| x == l);
    assert!(
        first("yellow").is_some() && first("red").is_some() && first("yellow") < first("red"),
        "{levels:?}"
    );
    eprintln!("survival levels: {levels:?}\ncontributor net by epoch: {worker_net:?}");
    // Info: (20261219 - Luphia) 鏈停止服務死掉的 drone
    let dead = starver.life_of(&starver.address()).unwrap();
    assert_eq!(dead.status, 3);
    assert!(dead.debt > 144 * NANITE, "{dead:?}");
    // Info: (20261219 - Luphia) 貢獻的：活著、沒有負債，而且成熟期過後餘額沒有往下掉
    let w = worker.life_of(&worker.address()).unwrap();
    assert_eq!((w.status, w.debt), (2, 0), "{w:?}");
    assert!(
        last_epoch >= start.epoch + 6,
        "ran {} epochs",
        last_epoch - start.epoch
    );
    let settled: Vec<i128> = worker_net.iter().skip(4).map(|x| x.1).collect();
    assert!(
        settled.last().unwrap() >= settled.first().unwrap(),
        "the contributor breaks even: {worker_net:?}"
    );
    // Info: (20261219 - Luphia) 轉出下限歸 0 之後：從餘額開通道，Locutus 兌付憑證（Collective 部分的 10% 進訓練基金）
    assert_eq!(w.floor, 0, "{w:?}");
    let wl = channels::ledger_path(&wroot);
    let o = channels::ensure(&worker, &op.address(), NANITE, &channels::load_ledger(&wl)).unwrap();
    assert_eq!((o.info.credit_wei, o.info.locked_wei), (0, wei(NANITE)));
    let mut ch = channels::channel(
        &o,
        &channels::load_ledger(&wl),
        channels::signer(key_from_hex(worker_k).unwrap(), worker.chain_id(), wl),
    );
    ch.charge(Hash32([3; 32]), 200_000, false).unwrap();
    let v = ch.charge(Hash32([4; 32]), 100_000, true).unwrap();
    let before = op.account(&op.address_hex()).unwrap().balance;
    op.redeem(o.id, wei(v.cumulative), wei(v.collective), &sig_of(&v))
        .unwrap();
    assert_eq!(op.channel_of(o.id).unwrap().redeemed_wei, wei(300_000));
    let got = op.account(&op.address_hex()).unwrap().balance as i128 - before as i128;
    assert!(
        got > 200_000 && got <= 290_000,
        "the operator received {got}"
    );
    // Info: (20261219 - Luphia) 主人撥款的：活著；鏈把撥款與 drone 自己賺的分開記（`fundingOf`）
    let f = funded.life_of(&funded.address()).unwrap();
    assert!(
        f.funded >= (144 + 48 * 6) * NANITE && f.withdrawn == 0,
        "{f:?}"
    );
    // Info: (20261219 - Luphia) 內建瀏覽器的 drone 頁（CHAIN.md §3A.1）讀到同樣的數字
    let page = http_get(
        explorer_port,
        &format!("/api/borg/drone/{}", funded.address_hex()),
    );
    let v: serde_json::Value = serde_json::from_str(&page).unwrap();
    assert_eq!(v["status"], 2, "{page}");
    assert_eq!(
        v["funded"].as_str().unwrap().parse::<u128>().unwrap(),
        f.funded as u128 * WEI_PER_MICRO,
        "{page}"
    );
    // Info: (20261219 - Luphia) 2026-12-08 起 /borg 是統一的瀏覽器頁面（explorer phase 2）
    assert!(http_get(explorer_port, "/borg").contains("BorgChain Explorer"));
    // Info: (20261219 - Luphia) 貢獻者只有一開始平台撥的 144，之後的收入都是自己的
    assert_eq!(w.funded, 144 * NANITE, "{w:?}");
    assert_eq!((f.status, f.debt), (2, 0), "{f:?}");
    assert!(f.balance >= 144 * NANITE, "{f:?}");
}

//! Info: (20261219 - Luphia)
//! 工具的發布、安裝與勘誤（M3，PLAN §4.1、§9.7.6）：drone A 把工具發布到 Vinculum 的公開套件倉庫，drone B
//! 安裝（先自我測試）；A 撤回那個版本之後，B 的每日檢查把它停用，之後也不能再安裝那個版本。
//!
//! 需要 `borg-chain` 執行檔：`BORG_CHAIN_BIN=chain/target/debug/borg-chain cargo test -p borg-bin --test toolpkg`。

use borg_bin::{init, toolpkg, DevnetInit, InitOptions};
use borg_chain::rpc::key_from_hex;
use borg_chain::RpcChain;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Kill(Child);
impl Drop for Kill {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[test]
fn a_tool_is_published_installed_and_withdrawn() {
    let Ok(bin) = std::env::var("BORG_CHAIN_BIN") else {
        eprintln!("BORG_CHAIN_BIN not set; skipping");
        return;
    };
    // Info: (20261219 - Luphia) 測試的工作目錄是 crates/borg-bin；相對路徑以倉庫根目錄為準。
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
        "BORG_CHAIN_BIN={} does not exist (build it: cd chain && cargo build -p borg-node)",
        bin.display()
    );
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("toolpkg-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let genesis = dir.join("genesis.json");
    let ok = Command::new(&bin)
        .args([
            "genesis",
            "--epoch-slots",
            "4",
            "--slot-seconds",
            "1",
            "--out",
        ])
        .arg(&genesis)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let port = free_port();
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
    while RpcChain::connect(
        &url,
        key_from_hex(borg_chain::rpc::DEV_PLATFORM_KEY).unwrap(),
    )
    .is_err()
    {
        assert!(t0.elapsed() < Duration::from_secs(30));
        std::thread::sleep(Duration::from_millis(200));
    }
    let drone = |name: &str| {
        let root = dir.join(name);
        let key = hex::encode(borg_types::sha256(name.as_bytes()).0);
        init(&InitOptions {
            root: root.clone(),
            drone_id: "ignored".into(),
            owner: borg_rpc::auth::Key::generate().unwrap().address(),
            locutus: None,
            devnet: Some(DevnetInit {
                url: url.clone(),
                drone_key_hex: key.clone(),
                credential: None,
            }),
        })
        .unwrap();
        (root, key)
    };
    let (root_a, key_a) = drone("publisher");
    let (root_b, key_b) = drone("installer");
    let addr_a = RpcChain::connect(&url, key_from_hex(&key_a).unwrap())
        .unwrap()
        .address_hex();

    // Info: (20261219 - Luphia) A writes a tool into its genome and publishes it.
    let t = root_a.join("drone/tool/vat");
    std::fs::create_dir_all(t.join("tests")).unwrap();
    std::fs::write(
        t.join("TOOL.md"),
        "---\nname: vat\npurpose: 計算含稅金額（營業稅 5%）\nversion: 1.0.0\nparams: <未稅金額>\n---\n用法：`tool vat 1000`\n",
    )
    .unwrap();
    std::fs::write(t.join("run"), "#!/bin/sh\necho $(( $1 * 105 / 100 ))\n").unwrap();
    std::fs::write(
        t.join("tests/basic.sh"),
        "test \"$($TOOL_DIR/run 1000)\" = 1050\n",
    )
    .unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(t.join("run"), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    // Info: (20261219 - Luphia) The Taiwan-usage check stops a publish with mainland terms unless forced.
    std::fs::write(t.join("NOTES.md"), "這個軟件會讀取視頻的信息。\n").unwrap();
    let e = toolpkg::publish(&root_a, &url, &key_a, "vat", false).unwrap_err();
    assert!(e.contains("Taiwan-usage"), "{e}");
    std::fs::remove_file(t.join("NOTES.md")).unwrap();
    let (commit, warnings) = toolpkg::publish(&root_a, &url, &key_a, "vat", false).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(commit.len(), 64, "a SHA-256 commit id");

    // Info: (20261219 - Luphia) B installs it: the self-test runs first, the origin is recorded.
    let tested = std::cell::Cell::new(false);
    let (m, o) = toolpkg::install(&root_b, &url, &key_b, &addr_a, "vat", |d| {
        tested.set(true);
        let r = borg_tools::Tools::self_test(d)?;
        if r.failed.is_empty() {
            Ok(())
        } else {
            Err(r.failed.join(", "))
        }
    })
    .unwrap();
    assert!(tested.get());
    assert_eq!((m.name.as_str(), m.version.as_str()), ("vat", "1.0.0"));
    assert_eq!(o.commit, commit);
    let installed = root_b.join("drone/tool/vat");
    assert!(installed.join("run").is_file() && installed.join(".origin").is_file());
    // Info: (20261219 - Luphia) A failing self-test installs nothing.
    let e = toolpkg::install(&root_b, &url, &key_b, &addr_a, "vat", |_| {
        Err("broken".into())
    })
    .unwrap_err();
    assert!(e.contains("broken"));
    // Info: (20261219 - Luphia) Nothing withdrawn yet.
    assert!(toolpkg::check_errata(&root_b, &url, &key_b)
        .unwrap()
        .is_empty());

    // Info: (20261219 - Luphia) Only the publisher can withdraw; then B's daily check disables the tool.
    assert!(toolpkg::retract(&url, &key_b, "vat", &commit, "x").is_err());
    toolpkg::retract(
        &url,
        &key_a,
        "vat",
        &commit,
        "5% applied twice on discounts",
    )
    .unwrap();
    let off = toolpkg::check_errata(&root_b, &url, &key_b).unwrap();
    assert_eq!(
        off,
        vec![("vat".to_owned(), "5% applied twice on discounts".to_owned())]
    );
    assert!(!installed.exists());
    assert!(borg_tools::Tools::new(&root_b.join("drone"))
        .list()
        .is_empty());
    let disabled = std::fs::read_dir(root_b.join("drone/tool/.disabled"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    assert!(std::fs::read_to_string(disabled.join("DISABLED.md"))
        .unwrap()
        .contains("applied twice"));
    // Info: (20261219 - Luphia) The withdrawn version cannot be installed again.
    let e = toolpkg::install(&root_b, &url, &key_b, &addr_a, "vat", |_| Ok(())).unwrap_err();
    assert!(e.contains("withdrawn"), "{e}");
}

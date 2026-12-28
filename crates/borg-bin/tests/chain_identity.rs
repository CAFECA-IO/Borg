//! Info: (20261228 - Luphia) Unapproved networks must fail before local key creation or on-chain registration.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

fn chain_id_only(id: u128) -> String {
    chain_response(format!("{id:#x}"))
}

fn chain_response(result: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        drop(listener);
        conn.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut reader = BufReader::new(&conn);
        let mut size = None;
        for line in reader.by_ref().lines() {
            let line = line.unwrap().to_ascii_lowercase();
            if line.is_empty() {
                break;
            }
            if let Some(n) = line.strip_prefix("content-length:") {
                size = Some(n.trim().parse::<usize>().unwrap());
            }
        }
        let mut body = vec![0; size.unwrap()];
        reader.read_exact(&mut body).unwrap();
        let call: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(call["method"], "eth_chainId");
        let body = serde_json::json!({"jsonrpc":"2.0","id":1,"result":result}).to_string();
        write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });
    url
}

#[test]
fn unapproved_networks_cannot_initialize_or_pair_a_drone() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("unapproved-{}", std::process::id()));
    for (cmd, id, reason) in [
        ("init", 99_432_001, "no approved platform root"),
        ("pair", 99_432_002, "no approved platform root"),
        ("init", 28_222, "issuer credential is required"),
        ("init", (1_u128 << 64) + 28_221, "chain id exceeds u64"),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_droned"));
        command.arg(cmd).arg("--root").arg(&root);
        if cmd == "init" {
            command.args(["--chain", "devnet"]);
        }
        let out = command
            .args(["--chain-url", &chain_id_only(id)])
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && err.contains(reason), "{err}");
        assert!(!root.exists());
    }
}

#[test]
fn development_bootstrap_rejects_testnet_before_submitting_a_transaction() {
    let err = borg_bin::bootstrap_devnet(
        &chain_id_only(28_222),
        borg_chain::rpc::DEV_PLATFORM_KEY,
        "unused",
    )
    .unwrap_err();
    assert!(err.contains("development keys are disabled"), "{err}");
}

#[test]
fn an_unknown_chain_is_rejected_before_loading_the_directive_or_key() {
    let out = Command::new(env!("CARGO_BIN_EXE_borg"))
        .args([
            "directive",
            "sign",
            "absent.toml",
            "--version",
            "1",
            "--chain-id",
            "99432001",
            "--key",
            "absent.json",
        ])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no approved platform root"));
}

#[test]
fn malformed_rpc_quantities_never_select_a_known_chain() {
    for raw in ["6e3d", "0x0x6e3d", "0x+6e3d", "0x06e3d", "0x"] {
        let err = borg_chain::RpcChain::probe_chain_id(&chain_response(raw.into())).unwrap_err();
        assert!(
            err.to_string().contains("invalid chain id quantity"),
            "{err}"
        );
    }
}

#[test]
fn drone_reconnect_checks_the_actual_endpoint() {
    let connect = |id| {
        let key = borg_chain::rpc::key_from_hex(borg_chain::rpc::DEV_PLATFORM_KEY).unwrap();
        borg_bin::connect_drone(&chain_id_only(id), key)
    };
    for id in [28_221, 28_222] {
        assert_eq!(connect(id).unwrap().chain_id(), id as u64);
    }
    let err = connect(99_432_001)
        .err()
        .expect("no role on the rehearsal chain");
    assert!(err.to_string().contains("no approved platform root"));
}

#[test]
fn the_development_platform_key_cannot_sign_a_testnet_directive() {
    let dir =
        PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("key-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("directive.toml");
    let key = dir.join("dev.hex");
    std::fs::write(&input, "[meta]\nversion = 1\n").unwrap();
    std::fs::write(&key, borg_chain::rpc::DEV_PLATFORM_KEY).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_borg"))
        .args(["directive", "sign"])
        .arg(&input)
        .args(["--version", "1", "--chain-id", "28222", "--key"])
        .arg(&key)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && err.contains("not the platform root"),
        "{err}"
    );
    assert!(out.stdout.is_empty());
    std::fs::remove_file(input).unwrap();
    std::fs::remove_file(key).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

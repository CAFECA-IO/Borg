//! Info: (20261219 - Luphia)
//! Key storage (PLAN §11.5) through the `borg-chain` binary. Needs a TPM:
//! `BORG_TPM=unix:<swtpm socket>` (`swtpm socket --tpm2 --server type=unixio,path=S
//! --flags not-need-init,startup-clear`), otherwise skipped.

use std::process::{Command, Output};

fn run(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_borg-chain"))
        .current_dir(dir)
        .env("RUST_BACKTRACE", "0")
        .args(args)
        .output()
        .unwrap()
}

fn text(o: &Output) -> String {
    format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))
}

#[test]
fn keys_are_sealed_keystores_and_plaintext_is_refused_off_dev_chains() {
    if std::env::var("BORG_TPM").is_err() {
        eprintln!("skipped: set BORG_TPM to a TPM (or swtpm socket)");
        return;
    }
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    assert!(run(p, &["seal-password", "--out", "pw.seal"]).status.success());

    // Info: (20261219 - Luphia) A new account key is a keystore that opens with the sealed password.
    let o = run(p, &["--seal", "pw.seal", "account-new", "--out", "acct.json"]);
    assert!(o.status.success(), "{}", text(&o));
    let addr = text(&o).lines().next().unwrap().split_whitespace().nth(1).unwrap().to_owned();
    let o = run(p, &["--seal", "pw.seal", "address", "acct.json"]);
    assert_eq!(text(&o).trim(), addr);

    // Info: (20261219 - Luphia) The beacon share: no secret in the keystore file.
    let share = format!("2:0x{}", "ab".repeat(32));
    std::fs::write(p.join("share.txt"), &share).unwrap();
    let o = run(
        p,
        &[
            "--seal",
            "pw.seal",
            "encrypt-key",
            "--in",
            "share.txt",
            "--out",
            "share.json",
            "--beacon",
        ],
    );
    assert!(o.status.success(), "{}", text(&o));
    let ks = std::fs::read_to_string(p.join("share.json")).unwrap();
    assert!(!ks.contains(&"ab".repeat(32)) && ks.contains("\"beaconIndex\": 2"));

    // Info: (20261219 - Luphia) A production chain id: plaintext BLS keys and keys on the command line are refused.
    assert!(
        run(p, &["genesis", "--chain-id", "99", "--validators", "1", "--out", "g.json"])
            .status
            .success()
    );
    assert!(run(p, &["keys", "dev", "--index", "0", "--out", "bls.json"]).status.success());
    let o = run(
        p,
        &[
            "validator",
            "--genesis",
            "g.json",
            "--datadir",
            "d",
            "--key",
            "bls.json",
            "--account-key",
            "acct.json",
        ],
    );
    assert!(text(&o).contains("accepts keystores only"), "{}", text(&o));
    let o = run(
        p,
        &["--seal", "pw.seal", "keys", "encrypt", "--key", "bls.json", "--out", "bls.ks.json"],
    );
    assert!(o.status.success(), "{}", text(&o));
    let o = run(
        p,
        &[
            "--seal",
            "pw.seal",
            "validator",
            "--genesis",
            "g.json",
            "--datadir",
            "d",
            "--key",
            "bls.ks.json",
            "--account-key",
            "acct.json",
            "--beacon-share",
            &share,
        ],
    );
    assert!(text(&o).contains("use --beacon-share-file"), "{}", text(&o));
    let o = run(p, &["--seal", "pw.seal", "address", &format!("0x{}", "11".repeat(32))]);
    assert!(o.status.success(), "address is a local tool: {}", text(&o));
}

//! Info: (20261228 - Luphia) CM-05. Disposable probe without a validator or a signing key.
use borg_keystore::SealedPassword;
use std::path::Path;
fn main() -> Result<(), String> {
    borg_keystore::harden_process();
    std::env::set_var("BORG_CALOUD_SEAL", "1");
    let path = Path::new("/data/probe.seal");
    match std::env::args().nth(1).as_deref() {
        Some("create") => SealedPassword::create(path)?,
        Some("open") => (),
        _ => return Err("expected create or open".into()),
    }
    if SealedPassword::open(path)?.len() != 64 {
        return Err("unexpected secret length".into());
    }
    println!("Caloud seal OK");
    Ok(())
}

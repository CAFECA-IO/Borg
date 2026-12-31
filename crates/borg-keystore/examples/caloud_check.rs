//! Info: (20261228 - Luphia) CM-05. Disposable probe without a validator or a signing key.
use borg_keystore::SealedPassword;
use std::path::Path;
fn main() -> Result<(), String> {
    borg_keystore::harden_process();
    std::env::set_var("BORG_CALOUD_SEAL", "1");
    let path = Path::new("/data/probe.seal");
    let mode = std::env::args().nth(1);
    match mode.as_deref() {
        Some("create") => SealedPassword::create(path)?,
        Some("open" | "hold") => (),
        _ => return Err("expected create, open or hold".into()),
    }
    if SealedPassword::open(path)?.len() != 64 {
        return Err("unexpected secret length".into());
    }
    println!("Caloud seal OK");
    // Info: (20261231 - Luphia) CM-07 Keep this sandbox alive during the second unseal attempt.
    if mode.as_deref() == Some("hold") {
        std::thread::sleep(std::time::Duration::from_secs(45));
    }
    Ok(())
}

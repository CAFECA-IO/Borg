//! Info: (20261219 - Luphia) `git-remote-borg <remote> <url>`: git runs this for `borg://` URLs.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (name, url) = match &args[..] {
        [_, name, url] => (name.clone(), url.clone()),
        [_, url] => (url.clone(), url.clone()),
        _ => {
            eprintln!("usage: git-remote-borg <remote> <borg://owner/name> (git runs this)");
            std::process::exit(2);
        }
    };
    if let Err(e) = borg_vinculum::helper::run(&name, &url) {
        eprintln!("git-remote-borg: {e}");
        std::process::exit(1);
    }
}

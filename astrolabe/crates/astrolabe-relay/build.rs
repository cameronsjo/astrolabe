//! Records the source commit for `astrolabe-relay --version` (cameronsjo/herdr-app#463).
//! Outside a git checkout, or without git, the version says `unknown`.

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn main() {
    let rev = git(&["rev-parse", "HEAD"])
        .filter(|r| r.len() >= 12 && r.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(|r| r[..12].to_string())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=ASTROLABE_RELAY_REV={rev}");
    println!("cargo:rerun-if-changed=build.rs");
    // Rebuild when the checkout moves to another commit.
    if let Some(dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        let head = Path::new(&dir).join("HEAD");
        println!("cargo:rerun-if-changed={}", head.display());
        if let Some(name) = git(&["symbolic-ref", "-q", "HEAD"]) {
            let reference = Path::new(&dir).join(name);
            if reference.exists() {
                println!("cargo:rerun-if-changed={}", reference.display());
            }
        }
    }
}

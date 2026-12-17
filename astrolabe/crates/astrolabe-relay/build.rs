//! Stamps the git revision into `ASTROLABE_BUILD_REV`, and HEAD's commit time (Unix seconds)
//! into `ASTROLABE_BUILD_TIME`, for `astrolabe-relay --version`. `unknown` and `0` when git or
//! the checkout is absent (a source tarball, a sandboxed build). The installer orders relays by
//! (version, build time), so a build with time `0` is never installed over another relay.
//! A shallow checkout (`fetch-depth: 1`) still has HEAD's commit, so its time is read there too.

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
    // `--git-path` resolves HEAD for a linked worktree, where `.git` is a file.
    if let Some(head) = git(&["rev-parse", "--git-path", "HEAD"]) {
        println!("cargo:rerun-if-changed={head}");
    }
    // HEAD names a branch, so a commit changes the branch's ref file (or packed-refs), not HEAD.
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        for path in [branch.as_str(), "packed-refs"] {
            if let Some(p) = git(&["rev-parse", "--git-path", path]) {
                println!("cargo:rerun-if-changed={p}");
            }
        }
    }
    let rev = git(&["rev-parse", "--short=12", "HEAD"]).unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=ASTROLABE_BUILD_REV={rev}");
    let time = git(&["show", "-s", "--format=%ct", "HEAD"])
        .filter(|t| t.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|t| t.parse::<u64>().ok())
        .unwrap_or(0);
    println!("cargo:rustc-env=ASTROLABE_BUILD_TIME={time}");
}

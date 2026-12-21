//! Records the source commit for `astrolabe-relay --version` (cameronsjo/herdr-app#463).
//! Outside a git checkout, or without git, the version says `unknown`.

use std::path::PathBuf;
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
    // Rebuild when the checkout moves to another commit. `--git-path` resolves the common dir
    // in a linked worktree; a branch ref may be a loose file under refs/heads (watched as a
    // directory, since a commit renames a new file into it), a line in packed-refs, or, in a
    // repository on the reftable backend (git 2.45+), a table under reftable/.
    //
    // Watching refs/heads accepts a cost: a commit on any branch, in any worktree of this
    // repository, reruns this script and relinks the relay, even when HEAD did not move.
    // Watching only the current branch's ref would miss a checkout of another branch.
    for path in ["HEAD", "packed-refs", "refs/heads", "reftable"] {
        if let Some(found) = git_path(path) {
            println!("cargo:rerun-if-changed={}", found.display());
        }
    }
}

/// The absolute path of `path` in the git dir, if it exists. `--path-format=absolute` needs
/// git 2.31+; an older git echoes the unknown flag or fails, so the plain form (relative to
/// this script's working directory, the package root) is tried next.
fn git_path(path: &str) -> Option<PathBuf> {
    let absolute =
        git(&["rev-parse", "--path-format=absolute", "--git-path", path]).map(PathBuf::from);
    if let Some(found) = absolute.filter(|p| p.is_absolute() && p.exists()) {
        return Some(found);
    }
    let found = PathBuf::from(git(&["rev-parse", "--git-path", path])?);
    let found = if found.is_absolute() {
        found
    } else {
        std::env::current_dir().ok()?.join(found)
    };
    found.exists().then_some(found)
}

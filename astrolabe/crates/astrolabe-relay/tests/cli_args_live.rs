//! A command-line argument never starts a relay (cameronsjo/herdr-app#463). An agent once ran
//! `astrolabe-relay --help` as a probe and got a live relay on the real state folder. Each
//! case here runs the built binary against an empty state folder and checks that it exits at
//! once and leaves no socket, lock, or file behind.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn run(name: &str, args: &[&str]) -> (Output, PathBuf) {
    // A short name: macOS caps a socket path at 104 bytes.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_astrolabe-relay"))
        .args(args)
        .env("ASTROLABE_STATE_DIR", &dir)
        .env("HOME", &dir)
        .env("ASTROLABE_PORT", "0")
        .env_remove("ASTROLABE_HOOK_SOCK")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // A relay that started anyway would run until killed: fail on a deadline instead of hanging.
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("astrolabe-relay {args:?} was still running after 10 s: it started a relay");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    (child.wait_with_output().unwrap(), dir)
}

fn assert_state_dir_untouched(dir: &PathBuf, args: &[&str]) {
    let left: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert!(
        left.is_empty(),
        "astrolabe-relay {args:?} wrote to the state folder: {left:?}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn help_prints_usage_to_stdout_and_starts_nothing() {
    for (name, flag) in [("help", "--help"), ("h", "-h")] {
        let (out, dir) = run(name, &[flag]);
        assert_eq!(out.status.code(), Some(2), "{flag}");
        assert!(
            String::from_utf8_lossy(&out.stdout).starts_with("Usage: astrolabe-relay"),
            "{flag}"
        );
        assert!(out.stderr.is_empty(), "{flag}");
        assert_state_dir_untouched(&dir, &[flag]);
    }
}

#[test]
fn version_prints_the_version_commit_and_commit_time_and_starts_nothing() {
    let (out, dir) = run("version", &["--version"]);
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8(out.stdout).unwrap();
    let want = format!("astrolabe-relay {} (", env!("CARGO_PKG_VERSION"));
    assert!(text.starts_with(&want) && text.ends_with(")\n"), "{text:?}");
    // `astrolabe-relay <version> (<rev12|unknown>, <unix commit time>)`, as astrolabe-ctl's
    // installer parses it.
    let (rev, time) = text[want.len()..text.len() - 2]
        .split_once(", ")
        .unwrap_or_else(|| panic!("no build time: {text:?}"));
    assert!(
        rev == "unknown" || (rev.len() == 12 && rev.bytes().all(|b| b.is_ascii_hexdigit())),
        "{rev:?}"
    );
    assert!(
        !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit()),
        "time: {time:?}"
    );
    // This test builds from a git checkout, so the time is HEAD's commit time, not 0.
    if rev != "unknown" {
        assert_ne!(time, "0", "a git build must carry its commit time");
    }
    assert_state_dir_untouched(&dir, &["--version"]);
}

#[test]
fn any_other_argument_prints_usage_to_stderr_and_starts_nothing() {
    for (name, args) in [
        ("bad", &["help"][..]),
        ("two", &["--help", "--version"]),
        ("v", &["-v"]),
    ] {
        let (out, dir) = run(name, args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&out.stderr).starts_with("Usage: astrolabe-relay"),
            "{args:?}"
        );
        assert_state_dir_untouched(&dir, args);
    }
}

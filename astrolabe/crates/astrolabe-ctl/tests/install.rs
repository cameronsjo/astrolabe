//! `astrolabe-ctl stack …` is dispatched before anything touches `operator.sock`, so no stack
//! verb can start a relay. These run the built binary with a scratch state dir and a stand-in
//! relay that leaves a marker when started; only argument errors are exercised, so nothing
//! reads or writes this account's real `~/.local`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(tag: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("astrolabe-ctl-stack-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A stand-in relay that records it was started, and the env that points the ctl at it.
fn ctl(dir: &Path, args: &[&str]) -> (Option<i32>, bool) {
    let marker = dir.join("started");
    let relay = dir.join("stand-in-relay");
    fs::write(&relay, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    fs::set_permissions(&relay, fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_astrolabe-ctl"))
        .args(args)
        .env("ASTROLABE_STATE_DIR", dir)
        .env("ASTROLABE_RELAY_BIN", &relay)
        .env("HOME", dir)
        .output()
        .unwrap();
    // The stand-in runs detached; give it a moment to leave its marker.
    std::thread::sleep(std::time::Duration::from_millis(200));
    (
        out.status.code(),
        marker.exists() || dir.join("operator.sock").exists(),
    )
}

#[test]
fn the_stand_in_is_started_by_a_normal_verb() {
    // Positive control: with this env, a verb that autostarts does reach the stand-in.
    let dir = scratch("control");
    let (code, started) = ctl(&dir, &["ps"]);
    assert_eq!(code, Some(1), "ps with no relay answering fails");
    assert!(
        started,
        "the stand-in relay was not started, so the stack tests below prove nothing"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn stack_verbs_with_bad_arguments_exit_2_and_never_start_a_relay() {
    for args in [
        &["stack"][..],
        &["stack", "bogus"],
        &["stack", "status-of-everything"],
        &["stack", "install-relay", "--bogus"],
        &["stack", "install-relay", "--actor"],
        &["stack", "install-relay", "--actor", "root"],
        &["stack", "rollback", "now"],
        &["stack", "release-hold", "--force"],
        &["stack", "status", "--bogus"],
        &["stack", "status", "--json", "--json"],
        &["stack", "status", "--dry-run"],
        &["stack", "upgrade", "--json"],
        &["stack", "upgrade", "now"],
    ] {
        let dir = scratch("bad");
        let (code, started) = ctl(&dir, args);
        assert_eq!(code, Some(2), "{args:?}");
        assert!(!started, "{args:?} started a relay");
        assert!(!dir.join("operator.sock").exists(), "{args:?}");
        fs::remove_dir_all(dir).unwrap();
    }
}

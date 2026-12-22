//! SIGHUP, SIGTERM and SIGINT each run the relay's clean shutdown and exit 0. Before, a
//! hangup took the default action and killed the relay with no `relay::shutdown`, so pending
//! approvals got no `approval.resolved` record (old cameronsjo/astrolabe#9).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn stops_cleanly_on(name: &str, sig: libc::c_int, label: &str) {
    // A short name: macOS caps a socket path at 104 bytes.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sig-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_astrolabe-relay"))
        .env("ASTROLABE_STATE_DIR", &dir)
        .env("HOME", &dir)
        .env("ASTROLABE_PORT", "0")
        .env("ASTROLABE_IDLE_EXIT_SECS", "0")
        .env_remove("ASTROLABE_HOOK_SOCK")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let op_sock = dir.join("operator.sock");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !op_sock.exists() {
        if Instant::now() > deadline || child.try_wait().unwrap().is_some() {
            let _ = child.kill();
            let out = child.wait_with_output().unwrap();
            panic!(
                "relay never listened: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    // SAFETY: kill(2) on our own child's pid has no memory-safety preconditions.
    assert_eq!(unsafe { libc::kill(child.id() as libc::pid_t, sig) }, 0);

    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("relay still running 10 s after {label}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{label}: {:?}\n{stderr}", out.status);
    assert!(
        stderr.contains(&format!("shutting down ({label})")),
        "{label}: {stderr}"
    );
    assert!(
        !op_sock.exists(),
        "{label}: a clean shutdown removes operator.sock"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sighup_shuts_down_cleanly() {
    stops_cleanly_on("hup", libc::SIGHUP, "SIGHUP");
}

#[test]
fn sigterm_shuts_down_cleanly() {
    stops_cleanly_on("term", libc::SIGTERM, "SIGTERM");
}

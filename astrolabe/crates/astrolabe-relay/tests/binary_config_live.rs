//! The relay binary builds its config with `relay::binary_config` (CAM-2561). That function's
//! own unit test checks what it reads; this one runs the built binary, so dropping the call
//! from `main.rs` (and with it the operator's `allowed-roots.json`) turns it red.

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[test]
fn the_relay_binary_reads_its_state_dir_files_through_binary_config() {
    // A short name: the relay binds sockets inside it, and macOS caps a socket path at 104 bytes.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("bc-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    // A root that exists nowhere else: it can reach the log only from this file.
    let marker = format!("/astrolabe-binary-config-marker-{}", std::process::id());
    let roots = dir.join("allowed-roots.json");
    fs::write(&roots, serde_json::to_string(&[&marker]).unwrap()).unwrap();
    fs::set_permissions(&roots, fs::Permissions::from_mode(0o600)).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_astrolabe-relay"))
        .env("ASTROLABE_STATE_DIR", &dir)
        .env("HOME", &dir)
        .env("ASTROLABE_PORT", "0")
        .env_remove("ASTROLABE_HOOK_SOCK")
        .env_remove("ASTROLABE_APPROVAL_TTL_MS")
        .env_remove("ASTROLABE_IDLE_EXIT_SECS")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    // Read stderr on a thread, so a relay that never prints the line fails on the timeout
    // instead of hanging the test.
    let stderr = child.stderr.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    let mut seen = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    let found = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(line) => {
                let hit = line.contains("session_new allowed roots:") && line.contains(&marker);
                seen.push(line);
                if hit {
                    break true;
                }
            }
            Err(_) => break false,
        }
    };
    let _ = child.kill();
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        found,
        "the relay binary never logged the allowed root from allowed-roots.json; stderr:\n{}",
        seen.join("\n")
    );
}

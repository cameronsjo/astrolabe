//! `astrolabe-relay` argv handling. Every case runs the built binary against a throwaway
//! state dir and a bounded wait: a regression that starts a relay is killed, not left running.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    timed_out: bool,
}

fn run(state: &Path, args: &[&str]) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_astrolabe-relay"))
        .args(args)
        .env("ASTROLABE_STATE_DIR", state)
        // A relay started by mistake must not bind the real port, and must give up quickly.
        .env("ASTROLABE_PORT", "0")
        .env("ASTROLABE_IDLE_EXIT_SECS", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn astrolabe-relay");
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut timed_out = false;
    while child.try_wait().expect("try_wait").is_none() {
        if Instant::now() >= deadline {
            timed_out = true;
            let _ = child.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().expect("wait_with_output");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        timed_out,
    }
}

fn assert_no_listener(state: &Path) {
    assert!(
        !state.join("operator.sock").exists(),
        "operator.sock exists in {}",
        state.display()
    );
}

fn fresh_state() -> tempdir::Dir {
    tempdir::Dir::new()
}

/// Minimal temp dir, removed on drop, so the test adds no dependency.
mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    static N: AtomicU32 = AtomicU32::new(0);

    pub struct Dir(PathBuf);

    impl Dir {
        pub fn new() -> Self {
            let n = N.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("astrolabe-argv-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            Dir(path)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn version_prints_name_version_rev_and_build_time_then_exits_zero() {
    let dir = fresh_state();
    let r = run(dir.path(), &["--version"]);
    assert!(!r.timed_out, "--version did not exit");
    assert_eq!(r.code, Some(0));
    // `astrolabe-relay <version> (<rev12|unknown>, <unix commit time>)`, as astrolabe-ctl's
    // installer parses it.
    let want = format!("astrolabe-relay {} (", env!("CARGO_PKG_VERSION"));
    let inner = r
        .stdout
        .strip_suffix('\n')
        .and_then(|l| l.strip_prefix(&want))
        .and_then(|l| l.strip_suffix(')'))
        .unwrap_or_else(|| panic!("stdout: {:?}", r.stdout));
    let (rev, time) = inner
        .split_once(", ")
        .unwrap_or_else(|| panic!("no build time: {:?}", r.stdout));
    assert!(
        rev == "unknown" || (rev.len() == 12 && rev.bytes().all(|b| b.is_ascii_hexdigit())),
        "rev: {rev:?}"
    );
    assert!(
        !time.is_empty() && time.bytes().all(|b| b.is_ascii_digit()),
        "time: {time:?}"
    );
    // This test builds from a git checkout, so the time is HEAD's commit time, not 0.
    if rev != "unknown" {
        assert_ne!(time, "0", "a git build must carry its commit time");
    }
    assert_no_listener(dir.path());
}

#[test]
fn help_flags_print_usage_on_stdout_and_exit_two() {
    for flag in ["--help", "-h"] {
        let dir = fresh_state();
        let r = run(dir.path(), &[flag]);
        assert!(!r.timed_out, "{flag} did not exit");
        assert_eq!(r.code, Some(2), "{flag}");
        assert!(
            r.stdout.starts_with("usage: astrolabe-relay"),
            "{flag}: {:?}",
            r.stdout
        );
        assert_no_listener(dir.path());
    }
}

#[test]
fn unknown_arguments_print_usage_on_stderr_and_exit_two() {
    for args in [
        &["bogus"][..],
        &["--version", "extra"][..],
        &["--versions"][..],
    ] {
        let dir = fresh_state();
        let r = run(dir.path(), args);
        assert!(!r.timed_out, "{args:?} did not exit");
        assert_eq!(r.code, Some(2), "{args:?}");
        assert!(
            r.stderr.starts_with("usage: astrolabe-relay"),
            "{args:?}: {:?}",
            r.stderr
        );
        assert!(r.stdout.is_empty(), "{args:?}: {:?}", r.stdout);
        assert_no_listener(dir.path());
    }
}

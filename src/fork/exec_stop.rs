//! FORK(exec-stop): `execStoppable`, a mod's `exec` that can be ended early.
//!
//! Its promise has `cancel()`. The shell drops a cancelled call's future, and
//! drops a pane's futures when the pane goes, so the future holds a guard whose
//! drop asks the command to end. `run_with_stdin` (`src/mods.rs`) checks that on
//! the turns where it checks the time limit, and ends the whole process group
//! the same way. Upstream's `exec` keeps its promise that a command already
//! started outlives its pane; only this call ties the two together.
//!
//! Local only: ending `hc exec --on` here is not known to end the program there.

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use herdr_shell::{HostError, HostObject, HostValue};

thread_local! {
    /// The flag of the stoppable command this thread is running, if any.
    static STOP: RefCell<Option<Arc<AtomicBool>>> = const { RefCell::new(None) };
}

/// Whether the command this thread runs was asked to end.
pub(crate) fn asked() -> bool {
    STOP.with_borrow(|s| s.as_ref().is_some_and(|s| s.load(Ordering::Relaxed)))
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Starts `run` (a blocking `run_with_stdin`) on its own thread now; dropping the future ends it.
pub(crate) fn future(
    run: impl FnOnce() -> Result<(i32, String, String), String> + Send + 'static,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    let stop = Arc::new(AtomicBool::new(false));
    let guard = StopOnDrop(stop.clone());
    let (tx, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        STOP.set(Some(stop));
        let _ = tx.send_blocking(run());
    });
    async move {
        let _guard = guard;
        let (code, stdout, stderr) = rx.recv().await.map_err(|_| HostError::new("the command was lost"))?.map_err(HostError::new)?;
        Ok(HostObject::new().field("code", code as f64).field("stdout", stdout).field("stderr", stderr).into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    #[test]
    fn dropping_the_future_ends_the_command_and_what_it_started() {
        let file = std::env::temp_dir().join(format!("herdr-exec-stop-{}", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let args = ["-c".to_owned(), format!("sleep 30 & echo $! > '{}'; wait", file.display())];
        let work = future(move || crate::mods::run_blocking("sh", &args, None, Duration::from_secs(20)));
        let until = Instant::now() + Duration::from_secs(10);
        let pid: i32 = loop {
            if let Some(pid) = std::fs::read_to_string(&file).ok().and_then(|s| s.trim().parse().ok()) {
                break pid;
            }
            assert!(Instant::now() < until, "the command never started");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(alive(pid));
        drop(work);
        while alive(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        let left = alive(pid);
        if left {
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        let _ = std::fs::remove_file(&file);
        assert!(!left, "the grandchild {pid} outlived the stop");
    }

    #[test]
    fn a_command_nobody_stops_gives_its_output() {
        let work = future(|| crate::mods::run_blocking("sh", &["-c".into(), "printf out; exit 7".into()], None, Duration::from_secs(20)));
        let got = crate::fork::mod_threads::block_on(work).unwrap();
        assert!(matches!(got.get("code"), Some(HostValue::Number(7.0))));
        assert!(matches!(got.get("stdout"), Some(HostValue::Str(s)) if s == "out"));
    }
}

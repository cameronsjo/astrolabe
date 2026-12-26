//! FORK(test-threads): a mod's off-thread host work, done where a GPUI test can see it.
//!
//! Upstream's `readTextFile` (`mod_files::read_with`), `writeTextFile`
//! (`mod_files::write_text`) and `knownAgents` each run on a thread of their own
//! and send the result back over a channel. In a GPUI test that send wakes the
//! mod's task from a thread the test scheduler doesn't know, and the scheduler
//! fails the test at its end ("Detected activity on thread None ... Your test is
//! not deterministic") whenever the thread wins the race against the test's last
//! step: a shipped mod or frame that reads a file as it starts, such as the
//! settings frame's `store.js` or a background mod (cameronsjo/herdr-app#438,
//! #441), or one that writes a file or checks agents. Tests do the work in place
//! instead, the way upstream's `exec_future` runs commands: the result is ready
//! before the mod's task first polls, so nothing wakes it. The app still does
//! the work off the UI thread, through upstream's own functions.

use herdr_shell::{HostError, HostValue};

type ReadResult = Result<Option<String>, String>;

/// `mod_files::read_with`, or in tests the same read done now on this thread.
pub(crate) fn read_with(
    on: Option<String>,
    path: String,
    read: impl FnOnce(Option<&str>, &str) -> ReadResult + Send + 'static,
) -> async_channel::Receiver<ReadResult> {
    #[cfg(not(test))]
    return crate::mod_files::read_with(on, path, read);
    #[cfg(test)]
    {
        let (tx, rx) = async_channel::bounded(1);
        let _ = tx.try_send(read(on.as_deref(), &path));
        rx
    }
}

/// `mod_files::write_text`, or in tests that write waited for on this thread.
///
/// Upstream's write (and its WSL guest routing) is private to `mod_files`, so a
/// test still lets it run on its thread but waits here with a waker of its own:
/// the thread wakes only that waker, never the mod's task, and the mod gets an
/// already finished future.
pub(crate) fn write_text(
    path: String,
    text: String,
    expected: Option<String>,
) -> impl std::future::Future<Output = Result<HostValue, HostError>> + Send {
    #[cfg(not(test))]
    return crate::mod_files::write_text(path, text, expected);
    #[cfg(test)]
    {
        std::future::ready(block_on(crate::mod_files::write_text(path, text, expected)))
    }
}

/// `std::thread::spawn(work)`, or in tests `work()` now on this thread
/// (`knownAgents`' agent check).
pub(crate) fn spawn(work: impl FnOnce() + Send + 'static) {
    #[cfg(not(test))]
    std::thread::spawn(work);
    #[cfg(test)]
    work();
}

/// Polls `future` to its end on this thread, parking between polls.
#[cfg(test)]
pub(crate) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake};
    struct Unpark(std::thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Arc::new(Unpark(std::thread::current())).into();
    let mut cx = Context::from_waker(&waker);
    let mut future = std::pin::pin!(future);
    loop {
        if let Poll::Ready(out) = future.as_mut().poll(&mut cx) {
            return out;
        }
        std::thread::park();
    }
}

#[cfg(test)]
mod tests {
    use super::{read_with, spawn, write_text};
    use std::future::Future;
    use std::task::{Context, Poll, Waker};

    /// A mod's read in a test is done before `read_with` returns, on the calling
    /// thread, so no other thread ever wakes the mod's task.
    #[test]
    fn a_test_read_is_done_in_place_before_it_returns() {
        let caller = std::thread::current().id();
        let rx = read_with(Some("m".into()), "a/b.txt".into(), move |on, path| {
            assert_eq!(std::thread::current().id(), caller, "the read ran on another thread");
            Ok(Some(format!("{on:?} {path}")))
        });
        assert_eq!(rx.try_recv(), Ok(Ok(Some("Some(\"m\") a/b.txt".into()))));
    }

    /// A mod's write in a test has landed before `write_text` returns, and its
    /// future is ready on its first poll, so nothing is left to wake the mod's task.
    #[test]
    fn a_test_write_is_done_before_it_returns() {
        let root = crate::test_tmp().join(format!("herdr-app-test-threads-{}", std::process::id()));
        let path = root.join("note.txt");
        let write = write_text(path.to_string_lossy().into_owned(), "hello".into(), None);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "hello", "the write had not landed");
        let mut write = std::pin::pin!(write);
        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(write.as_mut().poll(&mut cx), Poll::Ready(Ok(_))), "the write was not finished");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The agent check in a test runs on the calling thread before `spawn` returns.
    #[test]
    fn test_work_runs_in_place_before_spawn_returns() {
        let caller = std::thread::current().id();
        let (tx, rx) = async_channel::bounded(1);
        spawn(move || {
            let _ = tx.try_send(std::thread::current().id());
        });
        assert_eq!(rx.try_recv(), Ok(caller));
    }
}

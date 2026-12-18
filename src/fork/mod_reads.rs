//! FORK(test-reads): `readTextFile`'s read, done where a GPUI test can see it.
//!
//! Upstream's `mod_files::read_with` reads on a thread of its own and sends the
//! result back over a channel. In a GPUI test that send wakes the mod's task from
//! a thread the test scheduler doesn't know, and the scheduler fails the test at
//! its end ("Detected activity on thread None ... Your test is not
//! deterministic") whenever the read thread wins the race against the test's
//! last step: a shipped mod or frame that reads a file as it starts, such as the
//! settings frame's `store.js` or a background mod (cameronsjo/herdr-app#438,
//! #441). Tests read in place instead, the way upstream's `exec_future` runs
//! commands: the result is queued before the mod's task first polls the
//! receiver, so nothing wakes it. The app still reads off the UI thread.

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

#[cfg(test)]
mod tests {
    use super::read_with;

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
}

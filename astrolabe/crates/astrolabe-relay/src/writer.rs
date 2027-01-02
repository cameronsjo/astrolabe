//! Writes one state file (`state.json` or `sessions.json`) on its own thread, so no fsync
//! runs while the relay's state lock is held (Linear CAM-2820). A caller builds the bytes
//! under the lock and [`FileWriter::post`]s them; the thread writes the latest bytes
//! posted and skips any it never got to (latest wins). A failed write is tried again every
//! [`RETRY`] until it works or newer bytes replace it.

use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How often a failed write is tried again.
pub const RETRY: Duration = Duration::from_secs(1);

/// How long a write posted with [`FileWriter::post_parts_held`] waits for newer bytes. A
/// prompt that respawns a session posts `starting`, then `working` a few milliseconds later
/// once the child is spawned; holding the first lets one write carry both.
pub const STARTING_HOLD: Duration = Duration::from_millis(40);

/// One piece of a file's bytes. A file goes to the writer as pieces written one after
/// another, so pieces kept between writes (a registry row, a `state.json` entry) are shared
/// with the writer thread rather than copied into one buffer under the state lock.
#[derive(Debug, Clone)]
pub enum Part {
    Static(&'static [u8]),
    Shared(Arc<[u8]>),
    Owned(Vec<u8>),
}

impl AsRef<[u8]> for Part {
    fn as_ref(&self) -> &[u8] {
        match self {
            Part::Static(b) => b,
            Part::Shared(b) => b,
            Part::Owned(b) => b,
        }
    }
}

/// The bytes `parts` add up to.
pub fn concat(parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.as_ref().len()).sum());
    for p in parts {
        out.extend_from_slice(p.as_ref());
    }
    out
}

/// A handle to one file's writer thread. Clones share the thread. The thread stops once
/// every handle is gone and the last bytes posted are written (or fail once more).
#[derive(Clone)]
pub struct FileWriter {
    shared: Arc<Shared>,
    _stop: Arc<StopOnDrop>,
}

struct Shared {
    path: PathBuf,
    slot: Mutex<Slot>,
    changed: Condvar,
}

#[derive(Default)]
struct Slot {
    /// Bytes waiting to be written, with the number `post` gave them.
    next: Option<(u64, Vec<Part>)>,
    /// Not before this: the waiting bytes were held ([`FileWriter::post_parts_held`]).
    hold_until: Option<Instant>,
    /// The number of the last bytes posted.
    posted: u64,
    /// The number of the last bytes on disk.
    written: u64,
    /// The last write failed and nothing has been written since.
    failing: bool,
    stop: bool,
    /// The thread has returned: nothing more reaches disk.
    exited: bool,
}

/// Tells the thread to stop when the last handle drops.
struct StopOnDrop(Arc<Shared>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.lock().stop = true;
        self.0.changed.notify_all();
    }
}

struct ExitedOnDrop<'a>(&'a Shared);

impl Drop for ExitedOnDrop<'_> {
    fn drop(&mut self) {
        self.0.lock().exited = true;
        self.0.changed.notify_all();
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl std::fmt::Debug for FileWriter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileWriter")
            .field("path", &self.shared.path)
            .finish_non_exhaustive()
    }
}

impl FileWriter {
    /// Starts the writer thread for `path`. `what` names the file in log lines.
    pub fn start(path: PathBuf, what: &'static str) -> Self {
        let shared = Arc::new(Shared {
            path,
            slot: Mutex::new(Slot::default()),
            changed: Condvar::new(),
        });
        let thread_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name(format!("astrolabe-write-{what}"))
            .spawn(move || {
                // Marks the thread returned even if `run` panics, so `close` never waits on it.
                let _exited = ExitedOnDrop(&thread_shared);
                run(&thread_shared, what);
            })
            .expect("spawn state file writer thread");
        Self {
            _stop: Arc::new(StopOnDrop(Arc::clone(&shared))),
            shared,
        }
    }

    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    /// Queues `bytes` to be written, replacing any bytes still waiting. Never blocks on disk.
    pub fn post(&self, bytes: Vec<u8>) {
        self.post_parts(vec![Part::Owned(bytes)]);
    }

    /// Queues the file `parts` add up to, as [`Self::post`] does.
    pub fn post_parts(&self, parts: Vec<Part>) {
        let mut slot = self.shared.lock();
        slot.posted += 1;
        slot.next = Some((slot.posted, parts));
        slot.hold_until = None;
        drop(slot);
        self.shared.changed.notify_all();
    }

    /// Queues `parts` like [`Self::post_parts`], but written only after `hold` unless newer
    /// bytes replace them first (then those are written at once, as usual). Bytes already
    /// waiting to go at once still go at once, and a hold already running is not extended,
    /// so held posts in a row wait at most `hold`. [`Self::flush`] and shutdown end a hold.
    pub fn post_parts_held(&self, parts: Vec<Part>, hold: Duration) {
        let mut slot = self.shared.lock();
        let waiting = slot.next.is_some();
        slot.posted += 1;
        slot.next = Some((slot.posted, parts));
        if !waiting {
            slot.hold_until = Some(Instant::now() + hold);
        }
        drop(slot);
        self.shared.changed.notify_all();
    }

    /// True while the file is behind the last bytes posted (waiting, being written, or
    /// failing).
    pub fn is_behind(&self) -> bool {
        let slot = self.shared.lock();
        slot.written < slot.posted
    }

    /// Waits up to `timeout` for the last bytes posted to reach disk. True once they have.
    pub fn flush(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut slot = self.shared.lock();
        if slot.hold_until.take().is_some() {
            self.shared.changed.notify_all();
        }
        while slot.written < slot.posted {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            slot = self
                .shared
                .changed
                .wait_timeout(slot, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }
}

impl FileWriter {
    /// Stops the thread and waits up to `timeout` for it to return. Bytes already posted are
    /// written first (a failing write gets one more try). True once the thread has returned:
    /// from then on nothing reaches disk, and later posts are dropped. The relay calls this
    /// before letting go of `relay.lock`, so no write from it lands over a new relay's files.
    pub fn close(&self, timeout: Duration) -> bool {
        close_all(std::slice::from_ref(self), timeout)
    }

    fn stop(&self) {
        self.shared.lock().stop = true;
        self.shared.changed.notify_all();
    }

    fn wait_exited(&self, deadline: Instant) -> bool {
        let mut slot = self.shared.lock();
        while !slot.exited {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            slot = self
                .shared
                .changed
                .wait_timeout(slot, left)
                .unwrap_or_else(|p| p.into_inner())
                .0;
        }
        true
    }
}

/// Stops every writer in `writers` at once, then waits until `timeout` for all of them to
/// return ([`FileWriter::close`]). True once all have.
pub fn close_all(writers: &[FileWriter], timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    for w in writers {
        w.stop();
    }
    writers.iter().all(|w| w.wait_exited(deadline))
}

fn run(shared: &Shared, what: &str) {
    let mut slot = shared.lock();
    loop {
        if let Some(until) = slot.hold_until
            && !slot.stop
        {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                slot = shared
                    .changed
                    .wait_timeout(slot, left)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
                continue;
            }
        }
        slot.hold_until = None;
        let Some((num, bytes)) = slot.next.take() else {
            if slot.stop {
                return;
            }
            slot = shared.changed.wait(slot).unwrap_or_else(|p| p.into_inner());
            continue;
        };
        drop(slot);
        let result = write_atomic_parts(&shared.path, &bytes);
        slot = shared.lock();
        match result {
            Ok(()) => {
                slot.written = num;
                if std::mem::take(&mut slot.failing) {
                    crate::relay_log!(
                        "[astrolabe-relay] {what} written after an earlier failure. Path: {}",
                        shared.path.display()
                    );
                }
                shared.changed.notify_all();
            }
            Err(e) => {
                if !std::mem::replace(&mut slot.failing, true) {
                    crate::relay_log!(
                        "[astrolabe-relay] {what} write failed; retrying every second. Path: {}, Error: {e}",
                        shared.path.display()
                    );
                }
                shared.changed.notify_all();
                if slot.next.is_some() {
                    // Newer bytes arrived meanwhile: write those now instead.
                    continue;
                }
                if slot.stop {
                    return;
                }
                slot.next = Some((num, bytes));
                slot = shared
                    .changed
                    .wait_timeout(slot, RETRY)
                    .unwrap_or_else(|p| p.into_inner())
                    .0;
            }
        }
    }
}

/// Writes `bytes` to `path` with mode `0600`: a temp file beside it, fsync, rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_slices(path, [bytes])
}

/// [`write_atomic`] for the file `parts` add up to.
pub fn write_atomic_parts(path: &Path, parts: &[Part]) -> std::io::Result<()> {
    write_atomic_slices(path, parts.iter().map(AsRef::as_ref))
}

fn write_atomic_slices<'a>(
    path: &Path,
    slices: impl IntoIterator<Item = &'a [u8]>,
) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("json.tmp.{}", std::process::id()));
    let open_tmp = || {
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
    };
    let mut f = match open_tmp() {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            open_tmp()?
        }
        Err(e) => return Err(e),
    };
    let written = (|| {
        let mut w = BufWriter::with_capacity(256 * 1024, &mut f);
        for b in slices {
            w.write_all(b)?;
        }
        w.flush()
    })()
    .and_then(|()| f.sync_all())
    .and_then(|()| fs::rename(&tmp, path));
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("astrolabe-writer-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_latest_bytes_posted_win() {
        let dir = temp_dir("latest");
        let path = dir.join("state.json");
        let w = FileWriter::start(path.clone(), "test file");
        for n in 0..50 {
            w.post(format!("{n}").into_bytes());
        }
        assert!(w.flush(Duration::from_secs(5)));
        assert!(!w.is_behind());
        assert_eq!(fs::read_to_string(&path).unwrap(), "49");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_held_write_waits_for_newer_bytes_and_flush_ends_the_hold() {
        let dir = temp_dir("held");
        let path = dir.join("state.json");
        let w = FileWriter::start(path.clone(), "test file");
        let hold = Duration::from_millis(300);
        // Newer bytes within the hold replace the held ones, and go at once.
        w.post_parts_held(vec![Part::Static(b"starting")], hold);
        std::thread::sleep(Duration::from_millis(50));
        assert!(!path.exists(), "held bytes waited");
        let t = Instant::now();
        w.post_parts(vec![Part::Static(b"work"), Part::Owned(b"ing".to_vec())]);
        while !path.exists() {
            assert!(t.elapsed() < hold, "the newer bytes waited out the hold");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(w.flush(Duration::from_secs(5)));
        assert_eq!(fs::read_to_string(&path).unwrap(), "working");
        // Alone, held bytes land once the hold is over.
        let t = Instant::now();
        w.post_parts_held(vec![Part::Static(b"idle")], hold);
        while fs::read_to_string(&path).unwrap() != "idle" {
            assert!(t.elapsed() < Duration::from_secs(5), "held bytes never landed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(t.elapsed() >= hold, "landed before the hold was over");
        // Held posts in a row wait out the first hold only: one lands while they keep coming.
        let t = Instant::now();
        let mut posts = 0;
        while fs::read_to_string(&path).unwrap() == "idle" {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "the first hold was extended"
            );
            w.post_parts_held(
                vec![Part::Owned(format!("held {posts}").into_bytes())],
                hold,
            );
            posts += 1;
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(t.elapsed() >= hold, "landed before the hold was over");
        assert!(w.flush(Duration::from_secs(5)));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("held {}", posts - 1)
        );
        // A flush ends a hold.
        let t = Instant::now();
        w.post_parts_held(vec![Part::Static(b"exited")], Duration::from_secs(30));
        assert!(w.flush(Duration::from_secs(5)));
        assert!(t.elapsed() < Duration::from_secs(5));
        assert_eq!(fs::read_to_string(&path).unwrap(), "exited");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_is_retried_until_it_works() {
        let dir = temp_dir("retry");
        // A file where the folder should be: writes fail until it is gone.
        let blocker = dir.join("blocked");
        fs::write(&blocker, b"").unwrap();
        let path = blocker.join("state.json");
        let w = FileWriter::start(path.clone(), "test file");
        w.post(b"one".to_vec());
        assert!(
            !w.flush(Duration::from_millis(200)),
            "the write cannot land yet"
        );
        assert!(w.is_behind());
        // Newer bytes replace the failing ones.
        w.post(b"two".to_vec());
        fs::remove_file(&blocker).unwrap();
        assert!(
            w.flush(RETRY * 3),
            "a retry lands once the folder can exist"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_writes_what_was_posted_then_drops_later_posts() {
        let dir = temp_dir("close");
        let path = dir.join("state.json");
        let w = FileWriter::start(path.clone(), "test file");
        w.post(b"before".to_vec());
        assert!(w.close(Duration::from_secs(5)), "the thread returns");
        assert_eq!(fs::read_to_string(&path).unwrap(), "before");
        w.post(b"after".to_vec());
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "before",
            "nothing lands after close"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn close_gives_up_a_failing_write() {
        let dir = temp_dir("close-failing");
        let blocker = dir.join("blocked");
        fs::write(&blocker, b"").unwrap();
        let w = FileWriter::start(blocker.join("state.json"), "test file");
        w.post(b"one".to_vec());
        assert!(
            w.close(Duration::from_secs(5)),
            "a failing write does not hold the thread"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_last_bytes_land_after_every_handle_is_gone() {
        let dir = temp_dir("drop");
        let path = dir.join("state.json");
        let w = FileWriter::start(path.clone(), "test file");
        let watcher = Arc::clone(&w.shared);
        w.post(b"last".to_vec());
        drop(w);
        let deadline = Instant::now() + Duration::from_secs(5);
        while watcher.lock().written < 1 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), "last");
        let _ = fs::remove_dir_all(&dir);
    }
}

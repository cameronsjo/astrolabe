//! FORK(panel-bench): what `scripts/fork/panel-bench` needs beyond upstream's per-second
//! totals (`src/bench.rs`): each frame's own time, for percentiles, each mod's script renders
//! (`herdr_shell::fork_bench`), and how often a mod's `watchFolder` woke. Off unless
//! `HERDR_APP_BENCH=<file>` is set; then one JSON line per quarter second goes to `<file>.panels`:
//!
//! ```text
//! {"t":<ms since the epoch>,
//!  "frames":[[<end, µs since the epoch>, <render to end of paint, µs>, <script renders since the last frame, µs>], …],
//!  "mods":{"<mod>":[<script renders>, <total µs>, <longest µs>], …},
//!  "folder_batches":n,"folder_paths":n}
//! ```

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static ON: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Vec<[u64; 3]>> = Mutex::new(Vec::new());
/// Script time already given to an earlier frame.
static SCRIPT_SEEN: AtomicU64 = AtomicU64::new(0);
static FOLDER_BATCHES: AtomicU64 = AtomicU64::new(0);
static FOLDER_PATHS: AtomicU64 = AtomicU64::new(0);

/// How often the lines are written.
const EVERY: Duration = Duration::from_millis(250);

/// The window's paint ended now; its render began at `started`.
pub fn frame(started: Instant) {
    if !ON.load(Relaxed) {
        return;
    }
    let took = started.elapsed().as_micros() as u64;
    let scripts = herdr_shell::fork_bench::total_us();
    let scripts = scripts.saturating_sub(SCRIPT_SEEN.swap(scripts, Relaxed));
    FRAMES.lock().unwrap_or_else(|e| e.into_inner()).push([now().as_micros() as u64, took, scripts]);
}

fn now() -> Duration {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default()
}

/// A mod's `watchFolder` got a batch of `paths` changes.
pub fn folder_batch(paths: usize) {
    if ON.load(Relaxed) {
        FOLDER_BATCHES.fetch_add(1, Relaxed);
        FOLDER_PATHS.fetch_add(paths as u64, Relaxed);
    }
}

/// Starts writing beside `bench` (the `HERDR_APP_BENCH` file).
pub fn start(bench: &OsStr) {
    let mut path = bench.to_owned();
    path.push(".panels");
    let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) else { return };
    ON.store(true, Relaxed);
    herdr_shell::fork_bench::start();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let frames = std::mem::take(&mut *FRAMES.lock().unwrap_or_else(|e| e.into_inner()));
            let mods = herdr_shell::fork_bench::take().into_iter().map(|(name, r)| (name, [r.count, r.total_us, r.max_us])).collect();
            let _ = writeln!(file, "{}", line(&frames, &mods, FOLDER_BATCHES.swap(0, Relaxed), FOLDER_PATHS.swap(0, Relaxed)));
        }
    });
}

fn line(frames: &[[u64; 3]], mods: &BTreeMap<String, [u64; 3]>, batches: u64, paths: u64) -> serde_json::Value {
    serde_json::json!({ "t": now().as_millis() as u64, "frames": frames, "mods": mods, "folder_batches": batches, "folder_paths": paths })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_holds_the_frames_and_the_mods() {
        let mut v = line(&[[10, 2, 0], [20, 3, 1]], &BTreeMap::from([("astrolabe-doc".to_owned(), [1, 5, 5])]), 1, 4);
        assert!(v.as_object_mut().unwrap().remove("t").is_some_and(|t| t.is_u64()));
        assert_eq!(v, serde_json::json!({ "frames": [[10, 2, 0], [20, 3, 1]], "mods": { "astrolabe-doc": [1, 5, 5] }, "folder_batches": 1, "folder_paths": 4 }));
    }

    #[test]
    fn nothing_is_kept_when_off() {
        frame(Instant::now());
        folder_batch(3);
        assert!(FRAMES.lock().unwrap().is_empty());
        assert_eq!(FOLDER_BATCHES.load(Relaxed), 0);
    }
}

//! FORK(panel-bench): what `scripts/fork/panel-bench` needs beyond upstream's per-second
//! totals (`src/bench.rs`): each frame's own time, for percentiles, and how often a mod's
//! `watchFolder` woke. Off unless `HERDR_APP_BENCH=<file>` is set; then one JSON line per
//! quarter second goes to `<file>.panels`:
//!
//! `{"frames":[[<end, µs since the epoch>, <render to end of paint, µs>], …],"folder_batches":n,"folder_paths":n}`

use std::ffi::OsStr;
use std::io::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static ON: AtomicBool = AtomicBool::new(false);
static FRAMES: Mutex<Vec<(u64, u64)>> = Mutex::new(Vec::new());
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
    let end = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_micros() as u64);
    FRAMES.lock().unwrap_or_else(|e| e.into_inner()).push((end, took));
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
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(EVERY);
            let frames = std::mem::take(&mut *FRAMES.lock().unwrap_or_else(|e| e.into_inner()));
            let _ = writeln!(file, "{}", line(&frames, FOLDER_BATCHES.swap(0, Relaxed), FOLDER_PATHS.swap(0, Relaxed)));
        }
    });
}

fn line(frames: &[(u64, u64)], batches: u64, paths: u64) -> String {
    let frames: Vec<String> = frames.iter().map(|(end, took)| format!("[{end},{took}]")).collect();
    format!(r#"{{"frames":[{}],"folder_batches":{batches},"folder_paths":{paths}}}"#, frames.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_json() {
        let v: serde_json::Value = serde_json::from_str(&line(&[(10, 2), (20, 3)], 1, 4)).unwrap();
        assert_eq!(v, serde_json::json!({ "frames": [[10, 2], [20, 3]], "folder_batches": 1, "folder_paths": 4 }));
        let v: serde_json::Value = serde_json::from_str(&line(&[], 0, 0)).unwrap();
        assert_eq!(v["frames"], serde_json::json!([]));
    }

    #[test]
    fn nothing_is_kept_when_off() {
        frame(Instant::now());
        folder_batch(3);
        assert!(FRAMES.lock().unwrap().is_empty());
        assert_eq!(FOLDER_BATCHES.load(Relaxed), 0);
    }
}

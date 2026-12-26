//! FORK(crash-log): every panic is written to `<app home>/crash.log` with its
//! message, place, thread and backtrace, then the default hook runs as before.
//!
//! A panic on the app's main thread aborts the app: it can't unwind through the
//! macOS window callbacks. An `.app` throws its stderr away, so without this file a
//! crash leaves nothing to read. The log also catches panics that are caught
//! later (`catch_unwind` around mod calls, Mermaid), which crash nothing; their
//! entries say a caught panic does not stop the app.
//!
//! The hook never panics itself: every write is best effort.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// The log is moved to `crash.log.1` once it grows past this, so it never holds
/// more than about twice this much.
const MAX_BYTES: u64 = 512 * 1024;

/// The same place panicking again this soon is not written again: a panic caught
/// on every frame would otherwise fill the log.
const QUIET: Duration = Duration::from_secs(10);

/// A message longer than this is cut, with a note of how much was left out.
const MAX_MESSAGE: usize = 4096;

/// The most places `RECENT` remembers for `QUIET`.
const RECENT_PLACES: usize = 8;

/// Recently written thread and place pairs with their times, for `QUIET`. Its
/// lock is also held while writing, so two panicking threads can't race the
/// rotation.
static RECENT: Mutex<Vec<(String, SystemTime)>> = Mutex::new(Vec::new());

/// The crash log's path in `home`.
pub fn path_in(home: &Path) -> PathBuf {
    home.join("crash.log")
}

/// Installs the hook. The app home is resolved now, not in the hook, so a panic
/// while resolving it can't recurse.
pub fn install() {
    let log = path_in(&crate::mods::app_dir());
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown place".to_owned());
        let message = payload_text(info.payload());
        let thread = std::thread::current();
        let thread = thread.name().unwrap_or("unnamed").to_owned();
        // The default hook below prints the same panic to stderr, so nothing goes to tracing.
        record(&log, SystemTime::now(), &thread, &message, &place, || std::backtrace::Backtrace::force_capture().to_string());
        previous(info);
    }));
}

/// The panic's message: its `&str` or `String` payload, else a placeholder.
fn payload_text(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "(no message)".to_owned())
}

/// Appends one entry to `log` unless the same thread panicked at the same place
/// within `QUIET`. Returns whether it wrote. `backtrace` runs only when the entry
/// is written.
fn record(log: &Path, now: SystemTime, thread: &str, message: &str, place: &str, backtrace: impl FnOnce() -> String) -> bool {
    let mut recent = RECENT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let key = format!("{thread}@{place}");
    recent.retain(|(_, at)| now.duration_since(*at).is_ok_and(|d| d < QUIET));
    if recent.iter().any(|(k, _)| *k == key) {
        return false;
    }
    if recent.len() >= RECENT_PLACES {
        recent.remove(0);
    }
    recent.push((key, now));
    if fs::metadata(log).is_ok_and(|m| m.len() > MAX_BYTES) {
        let old = log.with_extension("log.1");
        // Windows refuses to rename over an existing file.
        let _ = fs::remove_file(&old);
        let _ = fs::rename(log, &old);
    }
    let text = entry(now, &escaped(thread).replace('\n', "\\n"), &escaped(&cut(message)), &escaped(place).replace('\n', "\\n"), &backtrace());
    // A panic before the app home exists (first start) still gets its entry.
    if let Some(home) = log.parent()
        && !home.exists()
    {
        let mut dir = fs::DirBuilder::new();
        dir.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut dir, 0o700);
        let _ = dir.create(home);
    }
    let mut open = OpenOptions::new();
    open.create(true).append(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    open.open(log).and_then(|mut f| f.write_all(text.as_bytes())).is_ok()
}

/// `message`, cut to `MAX_MESSAGE` bytes at a character boundary.
fn cut(message: &str) -> String {
    if message.len() <= MAX_MESSAGE {
        return message.to_owned();
    }
    let end = (0..=MAX_MESSAGE).rev().find(|&i| message.is_char_boundary(i)).unwrap_or(0);
    format!("{} ({} more bytes)", &message[..end], message.len() - end)
}

/// `text` with control characters (but newline and tab) and hidden or
/// direction-changing characters written as `\u{..}`, so reading the log in a
/// terminal shows the text as it was. Nothing is cut. The hidden set is the
/// browser's (`browser::hidden`), so both logs escape the same characters.
fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| if (c.is_control() && c != '\n' && c != '\t') || crate::browser::hidden(c) { format!("\\u{{{:x}}}", c as u32) } else { c.to_string() })
        .collect()
}

/// One entry: a header line, the message indented, then the backtrace.
fn entry(now: SystemTime, thread: &str, message: &str, place: &str, backtrace: &str) -> String {
    format!(
        "=== panic {} (herdr-app {}) on thread {thread} at {place}\n\
         If this thread is \"main\" and the panic was not caught, the app stopped here.\n\
         \x20 {message}\n\
         {}\n\n",
        utc(now),
        env!("CARGO_PKG_VERSION"),
        backtrace.trim_end(),
        // Message lines are indented, so no line of one can pass for a header.
        message = message.replace('\n', "\n  "),
    )
}

/// `now` as `YYYY-MM-DD HH:MM:SS UTC`.
fn utc(now: SystemTime) -> String {
    let secs = now.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rest) = (secs / 86_400, secs % 86_400);
    // Days since 1970-01-01 to a civil date (Howard Hinnant's `civil_from_days`).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} UTC", rest / 3_600, rest % 3_600 / 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("herdr-crash-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        path_in(&dir)
    }

    #[test]
    fn utc_formats_known_instants() {
        assert_eq!(utc(UNIX_EPOCH), "1970-01-01 00:00:00 UTC");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(951_782_400)), "2000-02-29 00:00:00 UTC");
        assert_eq!(utc(UNIX_EPOCH + Duration::from_secs(1_796_929_199)), "2026-12-10 18:59:59 UTC");
    }

    #[test]
    fn an_entry_names_the_place_thread_message_and_backtrace() {
        let text = entry(UNIX_EPOCH, "main", "boom", "src/x.rs:1:2", "  0: frame\n");
        assert!(text.starts_with("=== panic 1970-01-01 00:00:00 UTC (herdr-app "), "{text}");
        assert!(text.contains("on thread main at src/x.rs:1:2\n"), "{text}");
        assert!(text.contains("\n  boom\n  0: frame\n\n"), "{text}");
        let forged = entry(UNIX_EPOCH, "main", "x\n=== panic fake", "p", "");
        assert_eq!(forged.lines().filter(|l| l.starts_with("===")).count(), 1, "{forged}");
    }

    // One test owns `RECENT`, so parallel tests can't race on it.
    #[test]
    fn record_appends_skips_a_repeat_and_rotates() {
        let log = temp("record");
        let t0 = UNIX_EPOCH + Duration::from_secs(1_000_000);
        assert!(record(&log, t0, "main", "first", "a.rs:1:1", || "bt".to_owned()));
        // The same place inside QUIET is skipped, and its backtrace never taken.
        assert!(!record(&log, t0 + Duration::from_secs(1), "main", "again", "a.rs:1:1", || panic!("captured a skipped backtrace")));
        // Another thread at that place, another place, or the same place after QUIET, is written.
        assert!(record(&log, t0 + Duration::from_secs(1), "worker", "other thread", "a.rs:1:1", String::new));
        assert!(record(&log, t0 + Duration::from_secs(2), "worker", "second", "b.rs:2:2", String::new));
        assert!(record(&log, t0 + Duration::from_secs(30), "worker", "third", "b.rs:2:2", String::new));
        let text = fs::read_to_string(&log).unwrap();
        assert!(text.contains("other thread") && text.contains("first") && text.contains("second") && text.contains("third") && !text.contains("again"), "{text}");
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&log).unwrap().permissions()) & 0o777, 0o600);

        // Past MAX_BYTES the log moves to crash.log.1 and starts again.
        fs::write(&log, vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        assert!(record(&log, t0 + Duration::from_secs(60), "main", "fresh", "c.rs:3:3", String::new));
        assert!(fs::read_to_string(&log).unwrap().starts_with("=== panic"));
        assert_eq!(fs::metadata(log.with_extension("log.1")).unwrap().len(), MAX_BYTES + 1);

        // A missing app home is made, so a first-start panic is kept.
        let fresh = log.parent().unwrap().join("not-yet").join("crash.log");
        assert!(record(&fresh, t0 + Duration::from_secs(90), "main", "early", "d.rs:4:4", String::new));
        assert!(fs::read_to_string(&fresh).unwrap().contains("early"));
    }

    #[test]
    fn cut_keeps_short_messages_and_cuts_long_ones_on_a_char_boundary() {
        assert_eq!(cut("short"), "short");
        let long = "é".repeat(MAX_MESSAGE);
        let got = cut(&long);
        assert!(got.ends_with(&format!(" ({} more bytes)", long.len() - MAX_MESSAGE)), "{}", &got[got.len() - 30..]);
    }

    #[test]
    fn escaped_shows_control_and_hidden_characters() {
        assert_eq!(escaped("a\x1b]0;x\x07b\u{202e}c\nd\te"), "a\\u{1b}]0;x\\u{7}b\\u{202e}c\nd\te");
        assert_eq!(escaped("plain é"), "plain é");
    }

    #[test]
    fn escaped_shows_the_browsers_hidden_characters() {
        // Hangul fillers, the deprecated format controls and the musical
        // symbol format controls draw nothing either.
        assert_eq!(escaped("a\u{3164}b\u{115f}c\u{206a}d\u{1d173}e"), "a\\u{3164}b\\u{115f}c\\u{206a}d\\u{1d173}e");
    }

    #[test]
    fn payload_text_reads_str_and_string() {
        assert_eq!(payload_text(&"lit"), "lit");
        assert_eq!(payload_text(&String::from("owned")), "owned");
        assert_eq!(payload_text(&7_u8), "(no message)");
    }
}

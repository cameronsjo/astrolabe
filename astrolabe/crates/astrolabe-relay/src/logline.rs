//! A UTC time on every relay stderr line, so `relay.stderr.log` read after the fact can say
//! which run a line belongs to and when it was written (old cameronsjo/astrolabe#32).

use std::time::{SystemTime, UNIX_EPOCH};

/// Writes one stderr line prefixed with the current UTC time:
/// `2026-12-08T15:42:47.123Z [astrolabe-relay] …`.
#[macro_export]
macro_rules! relay_log {
    ($($arg:tt)*) => {
        $crate::logline::emit(format_args!($($arg)*))
    };
}

/// Writes one [`relay_log!`] line to stderr. Under the test seam the line is also kept for a
/// test that called [`capture::start`] on this thread.
pub fn emit(args: std::fmt::Arguments<'_>) {
    let line = format!("{} {args}", log_time());
    #[cfg(any(test, feature = "test-seams"))]
    capture::push(&line);
    eprintln!("{line}");
}

/// Test seam: keeps the lines [`relay_log!`] writes on the current thread, so a test can read
/// what a real call site logged. Per thread, so tests running in parallel see only their own
/// lines; a `#[tokio::test]` runs its tasks on the test thread. Compiled only with
/// `cfg(test)` or the `test-seams` feature, never in release.
#[cfg(any(test, feature = "test-seams"))]
pub mod capture {
    use std::cell::RefCell;

    thread_local! {
        static LINES: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    /// Starts keeping this thread's log lines, dropping any kept before.
    pub fn start() {
        LINES.with(|l| *l.borrow_mut() = Some(Vec::new()));
    }

    /// Stops keeping and returns the lines kept since [`start`].
    pub fn take() -> Vec<String> {
        LINES.with(|l| l.borrow_mut().take()).unwrap_or_default()
    }

    pub(super) fn push(line: &str) {
        LINES.with(|l| {
            if let Some(lines) = l.borrow_mut().as_mut() {
                lines.push(line.to_string());
            }
        });
    }
}

/// The current time as RFC 3339 UTC with milliseconds.
pub fn log_time() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    rfc3339_utc_ms(ms)
}

/// Formats milliseconds since the Unix epoch as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn rfc3339_utc_ms(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let milli = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{milli:03}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day). Howard Hinnant's
/// `civil_from_days`.
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_instants() {
        assert_eq!(rfc3339_utc_ms(0), "1970-01-01T00:00:00.000Z");
        // 2000-02-29 (a leap day in a century leap year) 12:34:56.789
        assert_eq!(rfc3339_utc_ms(951_827_696_789), "2000-02-29T12:34:56.789Z");
        // 2026-12-08T15:42:47Z
        assert_eq!(
            rfc3339_utc_ms(1_796_744_567_005),
            "2026-12-08T15:42:47.005Z"
        );
        assert_eq!(rfc3339_utc_ms(-1), "1969-12-31T23:59:59.999Z");
    }

    #[test]
    fn log_time_is_rfc3339_utc() {
        let t = log_time();
        assert_eq!(t.len(), 24, "{t}");
        assert!(t.ends_with('Z') && &t[10..11] == "T", "{t}");
    }
}

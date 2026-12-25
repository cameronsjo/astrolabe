//! FORK(session-cookies): sign-ins survive an app restart on `browser-webkit`.
//!
//! WebKit writes a cookie to disk only when the site gave it an expiry date. A
//! cookie without one (a "session cookie", which many sign-ins use) lives in
//! memory and is gone when the app quits, and every app update restarts the
//! app. Other browsers bring these back together with the open tabs. This does
//! the same: it saves each persistent data store's session cookies and puts
//! them back before the store's first page loads.
//!
//! One file per store, next to WebKit's own data for the bundle, so
//! `browser-daily uninstall --data` deletes it too:
//! `~/Library/WebKit/<bundle id>/AstrolabeSessionCookies/<store>.json`, mode
//! 0600. That is the protection WebKit's own cookie file has. `<store>` is
//! `default` or the store's identifier; an in-memory store saves nothing.
//! `browser.keep_sign_ins: false` in `settings.json` turns this off and deletes
//! each store's file when the store is next used.
//!
//! This half is plain Rust, tested on every platform; `webkit_cookies.rs` talks
//! to WebKit.

#![cfg_attr(not(all(target_os = "macos", feature = "browser-webkit")), allow(dead_code))]

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How long a saved cookie is brought back, counted from when its value was
/// first seen. 400 days is the longest life browsers give any cookie.
pub const KEEP_SECS: u64 = 400 * 24 * 60 * 60;

/// The most cookies saved per store. Past it, the longest-held are kept, so a
/// page that sets many new ones can't push out a sign-in.
pub const MAX_COOKIES: usize = 3000;

/// One session cookie. No `Debug`: its value must never reach a log.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedCookie {
    pub name: String,
    pub value: String,
    /// As WebKit gives it: a leading dot means subdomains get the cookie too.
    pub domain: String,
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub http_only: bool,
    /// WebKit's own `SameSite` text, when the site set one.
    #[serde(default)]
    pub same_site: Option<String>,
    /// When this value was first seen, in seconds since the UNIX epoch.
    #[serde(default)]
    pub seen: u64,
}

impl SavedCookie {
    /// What makes two cookies the same one: a new value replaces the old.
    pub fn slot(&self) -> (&str, &str, &str) {
        (&self.domain, &self.path, &self.name)
    }
}

/// One store's saved session cookies.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub cookies: Vec<SavedCookie>,
}

impl Record {
    /// The record for the store's session cookies as they are `now`. A cookie
    /// whose value did not change keeps the time it was first seen.
    pub fn next(&self, live: Vec<SavedCookie>, now: u64) -> Record {
        let before: HashMap<_, _> = self.cookies.iter().map(|c| (c.slot(), c)).collect();
        let mut cookies: Vec<SavedCookie> = live
            .into_iter()
            .map(|mut c| {
                c.seen = before.get(&c.slot()).filter(|old| old.value == c.value).map_or(now, |old| old.seen);
                c
            })
            .collect();
        cookies.retain(|c| fresh(c, now));
        // A fixed order, so an unchanged store gives an equal record.
        cookies.sort_by(|a, b| (a.seen, a.slot()).cmp(&(b.seen, b.slot())));
        cookies.truncate(MAX_COOKIES);
        Record { cookies }
    }

    /// The cookies to put back: not too old, and not in a slot the store
    /// already filled from its own disk copy.
    pub fn to_restore(&self, now: u64, filled: &[SavedCookie]) -> Vec<SavedCookie> {
        let filled: std::collections::HashSet<_> = filled.iter().map(SavedCookie::slot).collect();
        self.cookies.iter().filter(|c| fresh(c, now) && !filled.contains(&c.slot())).cloned().collect()
    }
}

/// A time ahead of the clock (it was set back) counts as just seen.
fn fresh(c: &SavedCookie, now: u64) -> bool {
    now.saturating_sub(c.seen) < KEEP_SECS
}

/// The saved file of the store called `store` (`default` or its identifier).
pub fn file(home: &Path, bundle_id: &str, store: &str) -> PathBuf {
    home.join("Library/WebKit").join(bundle_id).join("AstrolabeSessionCookies").join(format!("{store}.json"))
}

/// Reads a saved record. A missing file is an empty one.
pub fn load(path: &Path) -> io::Result<Record> {
    match std::fs::read(path) {
        // The parse error is dropped: its text can quote a cookie's value.
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a saved cookie file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(e),
    }
}

/// Deletes a saved record; a missing file is fine.
pub fn forget(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookie(name: &str, value: &str) -> SavedCookie {
        SavedCookie {
            name: name.to_owned(),
            value: value.to_owned(),
            domain: "example.com".to_owned(),
            path: "/".to_owned(),
            secure: true,
            http_only: true,
            same_site: Some("lax".to_owned()),
            seen: 0,
        }
    }

    #[test]
    fn an_unchanged_cookie_keeps_its_first_seen_time_and_a_new_value_restarts_it() {
        let first = Record::default().next(vec![cookie("a", "1"), cookie("b", "1")], 100);
        let second = first.next(vec![cookie("b", "2"), cookie("a", "1")], 200);
        let seen: Vec<_> = second.cookies.iter().map(|c| (c.name.as_str(), c.seen)).collect();
        assert_eq!(seen, [("a", 100), ("b", 200)]);
        // The same cookies in another order are the same record: nothing to write.
        assert!(second.next(vec![cookie("a", "1"), cookie("b", "2")], 300) == second);
    }

    #[test]
    fn a_cookie_the_site_removed_is_not_kept() {
        let record = Record::default().next(vec![cookie("sid", "1")], 100);
        assert!(record.next(Vec::new(), 200).cookies.is_empty());
    }

    #[test]
    fn an_old_cookie_is_neither_kept_nor_restored() {
        let record = Record::default().next(vec![cookie("sid", "1")], 100);
        assert_eq!(record.to_restore(100 + KEEP_SECS - 1, &[]).len(), 1);
        assert!(record.to_restore(100 + KEEP_SECS, &[]).is_empty());
        assert!(record.next(vec![cookie("sid", "1")], 100 + KEEP_SECS).cookies.is_empty());
        // A clock set back does not throw sign-ins away.
        assert_eq!(record.to_restore(1, &[]).len(), 1);
    }

    #[test]
    fn a_cookie_the_store_already_has_is_left_alone() {
        let record = Record::default().next(vec![cookie("a", "old"), cookie("b", "1")], 100);
        let back = record.to_restore(200, &[cookie("a", "new")]);
        assert_eq!(back.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b"]);
        // Another path is another cookie.
        let elsewhere = SavedCookie { path: "/app".to_owned(), ..cookie("a", "new") };
        assert_eq!(record.to_restore(200, &[elsewhere]).len(), 2);
    }

    #[test]
    fn a_flood_of_new_cookies_keeps_the_longest_held() {
        let record = Record::default().next(vec![cookie("sid", "1")], 100);
        let mut live: Vec<_> = (0..MAX_COOKIES + 10).map(|i| cookie(&format!("n{i}"), "x")).collect();
        live.push(cookie("sid", "1"));
        let next = record.next(live, 200);
        assert_eq!(next.cookies.len(), MAX_COOKIES);
        assert_eq!(next.cookies[0].name, "sid");
    }

    #[test]
    fn a_record_round_trips_through_its_private_file() {
        let home = std::env::temp_dir().join(format!("astrolabe-cookies-{}", std::process::id()));
        let path = file(&home, "com.example.app", "default");
        assert!(path.ends_with("Library/WebKit/com.example.app/AstrolabeSessionCookies/default.json"));
        assert!(load(&path).unwrap().cookies.is_empty());

        let record = Record::default().next(vec![cookie("sid", "s3cret-value")], 100);
        crate::browser::persist::write_private_json(&path, &record).unwrap();
        assert!(load(&path).unwrap() == record);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // A damaged file is an error that quotes nothing from it.
        std::fs::write(&path, br#"{"cookies":["s3cret-value"]}"#).unwrap();
        let error = load(&path).err().unwrap().to_string();
        assert!(!error.contains("s3cret"), "{error}");

        forget(&path).unwrap();
        forget(&path).unwrap();
        assert!(!path.exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}

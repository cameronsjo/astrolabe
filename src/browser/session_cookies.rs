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
//! every store's file the next time a page opens or a cookie changes.
//!
//! This half is plain Rust, tested on every platform; `webkit_cookies.rs` talks
//! to WebKit.

#![cfg_attr(not(all(target_os = "macos", feature = "browser-webkit")), allow(dead_code))]

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How long a saved cookie is brought back, counted from when it was first
/// seen. A new value does not restart the count. 400 days is the longest life browsers give any cookie.
pub const KEEP_SECS: u64 = 400 * 24 * 60 * 60;

/// The most cookies saved per store. Past it, the sites with the most cookies
/// lose their newest, so one site can't push out another's sign-in.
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
    /// When this cookie, with any value, was first seen, in seconds since the UNIX epoch.
    #[serde(default)]
    pub seen: u64,
}

impl SavedCookie {
    /// What makes two cookies the same one: a new value replaces the old.
    pub fn slot(&self) -> (&str, &str, &str) {
        (&self.domain, &self.path, &self.name)
    }

    /// Roughly the site the domain belongs to, so its subdomains share one count:
    /// the last two labels, or three under a suffix like `co.uk`. Sites under
    /// others (`github.io`) share a count, which matters only past `MAX_COOKIES`.
    fn site(&self) -> &str {
        let mut from_end = self.domain.rsplit('.');
        let (last, second) = (from_end.next().unwrap_or(""), from_end.next().unwrap_or(""));
        let dots = if last.len() == 2 && second.len() <= 3 { 2 } else { 1 };
        self.domain.rmatch_indices('.').nth(dots).map_or(self.domain.trim_start_matches('.'), |(dot, _)| &self.domain[dot + 1..])
    }
}

/// One store's saved session cookies.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub cookies: Vec<SavedCookie>,
}

impl Record {
    /// The record for the store's session cookies as they are `now`. `held` are
    /// saved cookies WebKit did not take back at launch: they stay saved until
    /// the site sets them again.
    ///
    /// Two cookies in one slot can only be one site's cookie kept apart per
    /// embedding site, on a WebKit that hides which is whose. Neither is saved:
    /// brought back, one would reach pages its site kept it from.
    pub fn next(&self, live: Vec<SavedCookie>, held: &[SavedCookie], now: u64) -> Record {
        let before: HashMap<_, _> = self.cookies.iter().map(|c| (c.slot(), c.seen)).collect();
        let mut in_slot: HashMap<_, usize> = HashMap::new();
        for c in &live {
            *in_slot.entry(c.slot()).or_default() += 1;
        }
        let mut cookies: Vec<SavedCookie> = live
            .iter()
            .filter(|c| in_slot[&c.slot()] == 1)
            .chain(held.iter().filter(|c| !in_slot.contains_key(&c.slot())))
            .map(|c| SavedCookie { seen: before.get(&c.slot()).copied().unwrap_or(now), ..c.clone() })
            .collect();
        // A fixed order, so an unchanged store gives an equal record.
        cookies.sort_by(|a, b| (a.seen, a.slot()).cmp(&(b.seen, b.slot())));
        if cookies.len() > MAX_COOKIES {
            let mut per_site: HashMap<String, usize> = HashMap::new();
            for c in &cookies {
                *per_site.entry(c.site().to_owned()).or_default() += 1;
            }
            // The most each site may keep for all of them to fit.
            let fits = |most: &usize| per_site.values().map(|n| n.min(most)).sum::<usize>() <= MAX_COOKIES;
            let most = (1..=MAX_COOKIES).rev().find(fits).unwrap_or(1);
            let mut kept: HashMap<String, usize> = HashMap::new();
            cookies.retain(|c| {
                let n = kept.entry(c.site().to_owned()).or_default();
                *n += 1;
                *n <= most
            });
            cookies.truncate(MAX_COOKIES);
        }
        Record { cookies }
    }

    /// The cookies to put back: not too old, and not in a slot the store
    /// already filled from its own disk copy.
    pub fn to_restore(&self, now: u64, filled: &[SavedCookie]) -> Vec<SavedCookie> {
        let filled: std::collections::HashSet<_> = filled.iter().map(SavedCookie::slot).collect();
        self.cookies.iter().filter(|c| fresh(c, now) && !filled.contains(&c.slot())).cloned().collect()
    }
}

/// Drops the held cookies whose slot a site has filled since, for good: after a
/// sign-out the old one must not come back. `live` is every cookie of the store.
pub fn drop_replaced(held: &mut Vec<SavedCookie>, live: &[SavedCookie]) {
    held.retain(|h| !live.iter().any(|c| c.slot() == h.slot()));
}

/// A time ahead of the clock (it was set back) counts as just seen.
fn fresh(c: &SavedCookie, now: u64) -> bool {
    now.saturating_sub(c.seen) < KEEP_SECS
}

/// The folder that holds every store's saved file, and nothing else.
pub fn folder(home: &Path, bundle_id: &str) -> PathBuf {
    home.join("Library/WebKit").join(bundle_id).join("AstrolabeSessionCookies")
}

/// The saved file of the store called `store` (`default` or its identifier).
pub fn file(folder: &Path, store: &str) -> PathBuf {
    folder.join(format!("{store}.json"))
}

/// Reads a saved record. A missing file is an empty one; a damaged one is an
/// `InvalidData` error.
pub fn load(path: &Path) -> io::Result<Record> {
    match std::fs::read(path) {
        // The parse error is dropped: its text can quote a cookie's value.
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "not a saved cookie file")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Record::default()),
        Err(e) => Err(e),
    }
}

/// Deletes every store's saved file; a missing folder is fine.
pub fn forget_all(folder: &Path) -> io::Result<()> {
    match std::fs::remove_dir_all(folder) {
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
    fn a_cookie_keeps_its_first_seen_time_and_its_newest_value() {
        let first = Record::default().next(vec![cookie("a", "1"), cookie("b", "1")], &[], 100);
        let second = first.next(vec![cookie("c", "1"), cookie("b", "2"), cookie("a", "1")], &[], 200);
        let seen: Vec<_> = second.cookies.iter().map(|c| (c.name.as_str(), c.value.as_str(), c.seen)).collect();
        assert_eq!(seen, [("a", "1", 100), ("b", "2", 100), ("c", "1", 200)]);
        // The same cookies in another order are the same record: nothing to write.
        assert!(second.next(vec![cookie("a", "1"), cookie("c", "1"), cookie("b", "2")], &[], 300) == second);
    }

    #[test]
    fn a_cookie_the_site_removed_is_not_kept() {
        let record = Record::default().next(vec![cookie("sid", "1")], &[], 100);
        assert!(record.next(Vec::new(), &[], 200).cookies.is_empty());
    }

    #[test]
    fn a_cookie_webkit_did_not_take_back_stays_saved_until_the_site_sets_it() {
        let record = Record::default().next(vec![cookie("a", "1"), cookie("b", "1")], &[], 100);
        let mut held = vec![cookie("a", "1")];
        let mut save = |record: &Record, live: Vec<SavedCookie>| {
            drop_replaced(&mut held, &live);
            record.next(live, &held, 200)
        };
        let next = save(&record, vec![cookie("b", "1")]);
        assert!(next == record);
        let next = save(&next, vec![cookie("a", "2")]);
        assert_eq!(next.cookies.iter().map(|c| c.value.as_str()).collect::<Vec<_>>(), ["2"]);
        // Signed out: the held one does not come back.
        assert!(save(&next, Vec::new()).cookies.is_empty());
    }

    #[test]
    fn two_cookies_in_one_slot_are_not_saved() {
        let live = vec![cookie("sid", "in-a"), cookie("sid", "in-b"), cookie("other", "1")];
        let record = Record::default().next(live, &[cookie("sid", "old")], 100);
        assert_eq!(record.cookies.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["other"]);
    }

    #[test]
    fn an_old_cookie_is_not_restored_even_with_a_new_value() {
        let record = Record::default().next(vec![cookie("sid", "1")], &[], 100);
        assert_eq!(record.to_restore(100 + KEEP_SECS - 1, &[]).len(), 1);
        assert!(record.to_restore(100 + KEEP_SECS, &[]).is_empty());
        // An app that runs past the limit does not start the count again.
        let later = record.next(vec![cookie("sid", "2")], &[], 100 + KEEP_SECS).next(vec![cookie("sid", "2")], &[], 101 + KEEP_SECS);
        assert!(later.to_restore(102 + KEEP_SECS, &[]).is_empty());
        // A clock set back does not throw sign-ins away.
        assert_eq!(record.to_restore(1, &[]).len(), 1);
    }

    #[test]
    fn a_cookie_the_store_already_has_is_left_alone() {
        let record = Record::default().next(vec![cookie("a", "old"), cookie("b", "1")], &[], 100);
        let back = record.to_restore(200, &[cookie("a", "new")]);
        assert_eq!(back.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["b"]);
        // Another path is another cookie.
        let elsewhere = SavedCookie { path: "/app".to_owned(), ..cookie("a", "new") };
        assert_eq!(record.to_restore(200, &[elsewhere]).len(), 2);
    }

    #[test]
    fn a_flood_of_cookies_pushes_out_no_other_site() {
        let record = Record::default().next(vec![cookie("sid", "1")], &[], 100);
        // Many sites. The sign-in's value changes too, as some sites do on every visit.
        let mut live: Vec<_> = (0..MAX_COOKIES + 10).map(|i| SavedCookie { domain: format!("n{i}.test"), ..cookie("n", "x") }).collect();
        live.push(cookie("sid", "2"));
        let next = record.next(live, &[], 200);
        assert_eq!(next.cookies.len(), MAX_COOKIES);
        assert_eq!((next.cookies[0].name.as_str(), next.cookies[0].value.as_str()), ("sid", "2"));
        // One site under many subdomains, before the sign-in happens.
        let mut live: Vec<_> = (0..MAX_COOKIES + 10).map(|i| SavedCookie { domain: format!("n{i}.flood.test"), ..cookie("n", "x") }).collect();
        let full = Record::default().next(live.clone(), &[], 100);
        assert_eq!(full.cookies.len(), MAX_COOKIES);
        live.push(cookie("sid", "1"));
        let next = full.next(live, &[], 200);
        assert_eq!(next.cookies.len(), MAX_COOKIES);
        assert!(next.cookies.iter().any(|c| c.name == "sid"));
        let site = |domain: &str| SavedCookie { domain: domain.into(), ..cookie("n", "x") }.site().to_owned();
        assert_eq!([".a.test", "b.a.test", "a.test"].map(site), ["a.test"; 3]);
        assert_eq!([".www.bank.co.uk", "bank.co.uk", ".bank.co.uk"].map(site), ["bank.co.uk"; 3]);
        assert_eq!(site("localhost"), "localhost");
    }

    #[test]
    fn a_record_round_trips_through_its_private_file() {
        let home = std::env::temp_dir().join(format!("astrolabe-cookies-{}", std::process::id()));
        let folder = folder(&home, "com.example.app");
        let path = file(&folder, "default");
        assert!(path.ends_with("Library/WebKit/com.example.app/AstrolabeSessionCookies/default.json"));
        assert!(load(&path).unwrap().cookies.is_empty());

        let record = Record::default().next(vec![cookie("sid", "s3cret-value")], &[], 100);
        crate::browser::persist::write_private_json(&path, &record).unwrap();
        assert!(load(&path).unwrap() == record);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }

        // A damaged file is an error that quotes nothing from it.
        std::fs::write(&path, br#"{"cookies":["s3cret-value"]}"#).unwrap();
        let error = load(&path).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        let error = error.to_string();
        assert!(!error.contains("s3cret"), "{error}");

        forget_all(&folder).unwrap();
        forget_all(&folder).unwrap();
        assert!(!folder.exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}

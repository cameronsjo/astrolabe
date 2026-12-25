//! FORK(session-cookies): the WebKit half of `session_cookies.rs` (what is
//! saved, where, and for how long). Each persistent `WKWebsiteDataStore` goes
//! through the same steps:
//!
//! 1. `when_ready` puts the store's saved cookies back, then runs the first
//!    page's load. A page waits at most `RESTORE_LIMIT`.
//! 2. An observer on the store's cookies then asks for a save. Saves are at
//!    most one per `SAVE_EVERY`, and a thread writes the file.
//!
//! Nothing is saved before the restore is over. After a restore that is too
//! late nothing is saved in this run, and while a file can't be read nothing is
//! saved to it: the file stays as it was.
//!
//! Everything but the writer runs on the main thread. WebKit can call back from
//! inside a call into it, so no `COOKIES` borrow is held across one.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSHTTPCookie, NSHTTPCookieDiscard, NSHTTPCookieDomain, NSHTTPCookieName, NSHTTPCookiePath,
    NSHTTPCookieSameSitePolicy, NSHTTPCookieSecure, NSHTTPCookieValue, NSString,
};
use objc2_web_kit::{WKHTTPCookieStore, WKHTTPCookieStoreObserver, WKWebsiteDataStore};

use super::session_cookies::{self, Record, SavedCookie};
use crate::fork::guard;

/// The longest a page waits for its store's cookies.
const RESTORE_LIMIT: Duration = Duration::from_secs(2);
/// The least time between two saves of one store.
const SAVE_EVERY: Duration = Duration::from_secs(1);
/// The longest quitting waits for the last save to reach the disk.
const QUIT_LIMIT: Duration = Duration::from_secs(1);

type Load = Box<dyn FnOnce()>;

struct Store {
    path: PathBuf,
    cookies: Retained<WKHTTPCookieStore>,
    /// Page loads waiting for the restore. None: they no longer wait.
    waiting: Option<Vec<Load>>,
    /// WebKit does not retain its observers. Set once the restore is over.
    observer: Option<Retained<CookieObserver>>,
    record: Record,
    /// Saved cookies WebKit did not take back.
    held: Vec<SavedCookie>,
    save_asked: bool,
    /// A save failed: the next one is written even if nothing changed.
    failed: Arc<AtomicBool>,
}

#[derive(Default)]
struct Cookies {
    /// By store: `default` or the store's identifier.
    stores: HashMap<String, Store>,
    writer: Option<Writer>,
    down: bool,
}

struct Writer {
    tx: mpsc::Sender<Job>,
    done: mpsc::Receiver<()>,
}

enum Job {
    /// The flag is set when it fails.
    Save(PathBuf, Record, Arc<AtomicBool>),
    /// Delete this folder (`browser.keep_sign_ins` is off).
    Forget(PathBuf),
    /// FORK(browser-profiles): delete one store's file.
    ForgetOne(PathBuf),
}

thread_local! {
    static COOKIES: RefCell<Cookies> = RefCell::new(Cookies::default());
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Runs `load`, the first load of a page in `store`, once the store has its
/// saved session cookies back: at once when it has them already, when it is in
/// memory only, or when `browser.keep_sign_ins` is off.
pub fn when_ready(mtm: MainThreadMarker, store: &WKWebsiteDataStore, load: impl FnOnce() + 'static) {
    let Some(folder) = folder() else { return load() };
    if !super::prefs::get().keep_sign_ins {
        // Every store's file, also one whose store is not used any more.
        forget_all(folder);
        return load();
    }
    let Some(key) = store_key(store) else { return load() };
    let load: Load = Box::new(load);
    // The store is known: wait with the others, or go on.
    let load = COOKIES.with_borrow_mut(|c| match c.stores.get_mut(&key) {
        Some(Store { waiting: Some(waiting), .. }) => {
            waiting.push(load);
            None
        }
        Some(_) => Some((load, true)),
        None => Some((load, c.down)),
    });
    let Some((load, known)) = load else { return };
    if known {
        return load();
    }
    let path = session_cookies::file(&folder, &key);
    let record = match session_cookies::load(&path) {
        Ok(record) => record,
        // Damaged: there is nothing in it to keep.
        Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
            tracing::warn!("browser: the saved sign-ins of store {key} are damaged, starting without them");
            Record::default()
        }
        // The next page tries again.
        Err(e) => {
            tracing::warn!("browser: could not read the saved sign-ins of store {key}: {e}");
            return load();
        }
    };
    // SAFETY: a main-thread read of a live store.
    let cookies = unsafe { store.httpCookieStore() };
    COOKIES.with_borrow_mut(|c| {
        c.stores.insert(
            key.clone(),
            Store { path, cookies: cookies.clone(), waiting: Some(vec![load]), observer: None, record: record.clone(), held: Vec::new(), save_asked: false, failed: Arc::default() },
        )
    });
    let late = key.clone();
    super::webkit::after(RESTORE_LIMIT, move || {
        if let Some(loads) = release(&late) {
            tracing::warn!("browser: the saved sign-ins of store {late} took over {RESTORE_LIMIT:?}; its pages load without waiting");
            loads.into_iter().for_each(|load| load());
        }
    });
    if record.cookies.is_empty() {
        return restored(mtm, &key);
    }
    // What WebKit read from its own disk copy wins over a saved cookie.
    let to = cookies.clone();
    let done = RcBlock::new(move |live: NonNull<NSArray<NSHTTPCookie>>| {
        guard::quiet("cookies read before the restore", || {
            // Pages went on without waiting: a saved cookie could now replace a newer one.
            if !waiting(&key) {
                return;
            }
            // SAFETY: WebKit hands a valid array for the length of this call.
            let filled: Vec<SavedCookie> = unsafe { live.as_ref() }.iter().map(|c| read(&c)).collect();
            restore(mtm, &key, &to, record.to_restore(now(), &filled));
        });
    });
    // SAFETY: a main-thread call on a live store; WebKit copies the block.
    unsafe { cookies.getAllCookies(&done) };
}

/// Where saved files go. None: the app has no bundle id (a bare binary), so
/// there is no folder of its own.
fn folder() -> Option<PathBuf> {
    let bundle_id = NSBundle::mainBundle().bundleIdentifier()?.to_string();
    Some(session_cookies::folder(&crate::fork::astrolabe::account_home().ok()?, &bundle_id))
}

/// The store's key. None: it is in memory only.
fn store_key(store: &WKWebsiteDataStore) -> Option<String> {
    // SAFETY: main-thread reads of a live store. An identifier exists only on a
    // store made with one, which needs the macOS 14 that has the getter.
    let (persistent, key) = unsafe {
        let named: bool = msg_send![store, respondsToSelector: objc2::sel!(identifier)];
        (store.isPersistent(), named.then(|| store.identifier()).flatten())
    };
    persistent.then(|| key.map_or_else(|| "default".to_owned(), |id| id.UUIDString().to_string().to_lowercase()))
}

/// Sets each cookie, then checks what the store has when WebKit is done with the
/// last one: `setCookie` does not say when it refuses a cookie.
fn restore(mtm: MainThreadMarker, key: &str, to: &WKHTTPCookieStore, saved: Vec<SavedCookie>) {
    let cookies: Vec<_> = saved.iter().filter_map(build).collect();
    if cookies.is_empty() {
        hold(key, saved);
        return restored(mtm, key);
    }
    let left = Rc::new(Cell::new(cookies.len()));
    let saved = Rc::new(saved);
    for cookie in cookies {
        let (key, left, saved, store) = (key.to_owned(), left.clone(), saved.clone(), to.retain());
        let done = RcBlock::new(move || {
            guard::quiet("cookie restored", || {
                left.set(left.get() - 1);
                if left.get() == 0 {
                    check(mtm, &key, &store, saved.clone());
                }
            });
        });
        // SAFETY: a main-thread call on a live store; WebKit copies the block.
        unsafe { to.setCookie_completionHandler(&cookie, Some(&done)) };
    }
}

/// Holds on to the saved cookies the store does not have, then ends the restore.
fn check(mtm: MainThreadMarker, key: &str, store: &WKHTTPCookieStore, saved: Rc<Vec<SavedCookie>>) {
    let key = key.to_owned();
    let done = RcBlock::new(move |live: NonNull<NSArray<NSHTTPCookie>>| {
        guard::quiet("cookies read after the restore", || {
            // SAFETY: WebKit hands a valid array for the length of this call.
            let live: Vec<SavedCookie> = unsafe { live.as_ref() }.iter().map(|c| read(&c)).collect();
            let missing: Vec<SavedCookie> = saved.iter().filter(|s| !live.iter().any(|c| c.slot() == s.slot())).cloned().collect();
            tracing::info!("browser: put {} of {} session cookie(s) back in store {key}", saved.len() - missing.len(), saved.len());
            // Once pages stopped waiting, a site may have removed one itself.
            if waiting(&key) {
                hold(&key, missing);
            }
            restored(mtm, &key);
        });
    });
    // SAFETY: a main-thread call on a live store; WebKit copies the block.
    unsafe { store.getAllCookies(&done) };
}

fn hold(key: &str, cookies: Vec<SavedCookie>) {
    COOKIES.with_borrow_mut(|c| {
        if let Some(s) = c.stores.get_mut(key) {
            s.held = cookies;
        }
    });
}

/// Whether page loads still wait on `key`'s restore.
fn waiting(key: &str) -> bool {
    COOKIES.with_borrow(|c| c.stores.get(key).is_some_and(|s| s.waiting.is_some()))
}

/// The restore is over: pages load, and changes are saved from here on.
fn restored(mtm: MainThreadMarker, key: &str) {
    let cookies = COOKIES.with_borrow(|c| c.stores.get(key).filter(|s| s.observer.is_none()).map(|s| s.cookies.clone()));
    // None: the app is quitting.
    let Some(cookies) = cookies else { return };
    let observer = CookieObserver::new(mtm, key);
    // SAFETY: a main-thread call; `shutdown` removes the observer before it is released.
    unsafe { cookies.addObserver(ProtocolObject::from_ref(&*observer)) };
    COOKIES.with_borrow_mut(|c| {
        if let Some(s) = c.stores.get_mut(key) {
            s.observer = Some(observer);
        }
    });
    release(key).into_iter().flatten().for_each(|load| load());
    // A page that stopped waiting may have set cookies already.
    ask_save(key);
}

/// The page loads waiting on `key`; later ones no longer wait.
fn release(key: &str) -> Option<Vec<Load>> {
    COOKIES.with_borrow_mut(|c| c.stores.get_mut(key).and_then(|s| s.waiting.take()))
}

/// Saves the store's session cookies soon; more asks until then join this one.
fn ask_save(key: &str) {
    let first = COOKIES.with_borrow_mut(|c| c.stores.get_mut(key).is_some_and(|s| !std::mem::replace(&mut s.save_asked, true)));
    if !first {
        return;
    }
    let key = key.to_owned();
    super::webkit::after(SAVE_EVERY, move || {
        let cookies = COOKIES.with_borrow_mut(|c| {
            c.stores.get_mut(&key).map(|s| {
                s.save_asked = false;
                s.cookies.clone()
            })
        });
        let Some(cookies) = cookies else { return };
        let done = RcBlock::new(move |live: NonNull<NSArray<NSHTTPCookie>>| {
            guard::quiet("cookies read for saving", || {
                // SAFETY: WebKit hands a valid array for the length of this call.
                let live = unsafe { live.as_ref() };
                let all: Vec<SavedCookie> = live.iter().map(|c| read(&c)).collect();
                let session = live.iter().filter(|c| c.isSessionOnly() && !partitioned(c)).map(|c| read(&c)).collect();
                save(&key, &all, session);
            });
        });
        // SAFETY: a main-thread call on a live store; WebKit copies the block.
        unsafe { cookies.getAllCookies(&done) };
    });
}

/// Hands the store's new record to the writer when it changed. `all` is every
/// cookie of the store, `session` the ones to save.
fn save(key: &str, all: &[SavedCookie], session: Vec<SavedCookie>) {
    // Turned off while the app runs.
    if !super::prefs::get().keep_sign_ins {
        return folder().into_iter().for_each(forget_all);
    }
    COOKIES.with_borrow_mut(|c| {
        if c.down {
            return;
        }
        let Some(s) = c.stores.get_mut(key) else { return };
        session_cookies::drop_replaced(&mut s.held, all);
        let next = s.record.next(session, &s.held, now());
        if next == s.record && !s.failed.swap(false, Ordering::Relaxed) {
            return;
        }
        s.record = next.clone();
        let writer = c.writer.get_or_insert_with(Writer::start);
        let _ = writer.tx.send(Job::Save(s.path.clone(), next, s.failed.clone()));
    });
}

/// Deletes every saved file, after any save already on its way. Turned on again,
/// each store is saved anew.
fn forget_all(folder: PathBuf) {
    COOKIES.with_borrow_mut(|c| {
        for s in c.stores.values_mut() {
            s.held.clear();
            s.record = Record::default();
        }
        if !c.down && folder.exists() {
            let _ = c.writer.get_or_insert_with(Writer::start).tx.send(Job::Forget(folder));
        }
    });
}

/// FORK(browser-profiles): deletes `store`'s saved file, after any save already on
/// its way. Cookies its pages set from here on are saved as before, but after a
/// restore this cut short (it could put back what is being removed) not until
/// the next run.
pub fn forget(store: &WKWebsiteDataStore) {
    let Some((folder, key)) = folder().zip(store_key(store)) else { return };
    release(&key).into_iter().flatten().for_each(|load| load());
    let path = session_cookies::file(&folder, &key);
    // Gone now, so no page's first load reads it back while the writer is busy;
    // the writer deletes it again after a save that was on its way, and says if it can't.
    let _ = std::fs::remove_file(&path);
    COOKIES.with_borrow_mut(|c| {
        if let Some(s) = c.stores.get_mut(&key) {
            s.held.clear();
            s.record = Record::default();
        }
        if !c.down {
            let _ = c.writer.get_or_insert_with(Writer::start).tx.send(Job::ForgetOne(path));
        }
    });
}

/// FORK(browser-profiles): stops watching a deleted profile's store.
pub fn unwatch(store: &WKWebsiteDataStore) {
    let Some(key) = store_key(store) else { return };
    let gone = COOKIES.with_borrow_mut(|c| c.stores.remove(&key));
    if let Some(Store { cookies, observer: Some(observer), .. }) = gone {
        // SAFETY: a main-thread call that undoes `restored`'s addObserver.
        unsafe { cookies.removeObserver(ProtocolObject::from_ref(&*observer)) };
    }
}

impl Writer {
    /// One thread, so saves reach the disk in order. It ends with its sender.
    fn start() -> Self {
        let (tx, rx) = mpsc::channel::<Job>();
        let (ended, done) = mpsc::channel();
        std::thread::spawn(move || {
            for job in rx {
                match job {
                    Job::Save(path, record, failed) => {
                        if let Err(e) = super::persist::write_private_json(&path, &record) {
                            failed.store(true, Ordering::Relaxed);
                            tracing::warn!("browser: could not save sign-ins: {e}");
                        }
                    }
                    Job::ForgetOne(file) => match std::fs::remove_file(&file) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => tracing::warn!("browser: could not delete saved sign-ins: {e}"),
                        _ => {}
                    },
                    Job::Forget(folder) => {
                        if let Err(e) = session_cookies::forget_all(&folder) {
                            tracing::warn!("browser: could not delete saved sign-ins: {e}");
                        }
                    }
                }
            }
            let _ = ended.send(());
        });
        Writer { tx, done }
    }
}

/// Quit: stops watching, and waits for a save already on its way to the disk.
pub fn shutdown() {
    let (stores, writer) = COOKIES.with_borrow_mut(|c| {
        c.down = true;
        (std::mem::take(&mut c.stores), c.writer.take())
    });
    for s in stores.values() {
        if let Some(observer) = &s.observer {
            // SAFETY: a main-thread call that undoes `restored`'s addObserver.
            unsafe { s.cookies.removeObserver(ProtocolObject::from_ref(&**observer)) };
        }
    }
    if let Some(Writer { tx, done }) = writer {
        drop(tx);
        if done.recv_timeout(QUIT_LIMIT).is_err() {
            tracing::warn!("browser: quitting before the last sign-in save finished");
        }
    }
}

/// Foundation has no constant for this property; WebKit reads and writes it
/// under this name.
const HTTP_ONLY: &str = "HttpOnly";

fn read(c: &NSHTTPCookie) -> SavedCookie {
    SavedCookie {
        name: c.name().to_string(),
        value: c.value().to_string(),
        domain: c.domain().to_string(),
        path: c.path().to_string(),
        secure: c.isSecure(),
        http_only: c.isHTTPOnly(),
        same_site: c.sameSitePolicy().map(|p| p.to_string()),
        seen: 0,
    }
}

/// Whether the cookie belongs to one embedding site only (`Partitioned`).
/// Foundation can't set that back, and without it the cookie would reach more
/// pages than its site allowed, so it is not saved. Some WebKit releases hide
/// the property on macOS (the 7623 and 7624 branches do); there only
/// `Record::next`'s check for two cookies in one slot is left.
fn partitioned(c: &NSHTTPCookie) -> bool {
    c.properties().is_some_and(|p| p.objectForKey(&NSString::from_str("StoragePartition")).is_some())
}

/// The cookie again, still without an expiry date. None: Foundation refused it.
fn build(c: &SavedCookie) -> Option<Retained<NSHTTPCookie>> {
    let text = NSString::from_str;
    // SAFETY: Foundation's own constant keys.
    let mut fields: Vec<(Retained<NSString>, Retained<NSString>)> = unsafe {
        vec![
            (NSHTTPCookieName.into(), text(&c.name)),
            (NSHTTPCookieValue.into(), text(&c.value)),
            (NSHTTPCookieDomain.into(), text(&c.domain)),
            (NSHTTPCookiePath.into(), text(&c.path)),
            (NSHTTPCookieDiscard.into(), text("TRUE")),
        ]
    };
    if c.secure {
        // SAFETY: as above.
        fields.push((unsafe { NSHTTPCookieSecure }.into(), text("TRUE")));
    }
    if c.http_only {
        fields.push((text(HTTP_ONLY), text("TRUE")));
    }
    if let Some(policy) = &c.same_site {
        // SAFETY: as above.
        fields.push((unsafe { NSHTTPCookieSameSitePolicy }.into(), text(policy)));
    }
    let keys: Vec<&NSString> = fields.iter().map(|(k, _)| &**k).collect();
    let values: Vec<&AnyObject> = fields.iter().map(|(_, v)| -> &AnyObject { v.as_ref() }).collect();
    let properties = NSDictionary::from_slices(&keys, &values);
    // SAFETY: every value is a string, which each of these keys takes.
    unsafe { NSHTTPCookie::cookieWithProperties(&properties) }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; CookieObserver has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AstrolabeCookieObserver"]
    #[ivars = String]
    struct CookieObserver;

    unsafe impl NSObjectProtocol for CookieObserver {}

    unsafe impl WKHTTPCookieStoreObserver for CookieObserver {
        #[unsafe(method(cookiesDidChangeInCookieStore:))]
        fn cookies_did_change(&self, _store: &WKHTTPCookieStore) {
            guard::quiet("cookies_did_change", || ask_save(self.ivars()));
        }
    }
);

impl CookieObserver {
    fn new(mtm: MainThreadMarker, key: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(key.to_owned());
        // SAFETY: NSObject designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Foundation gives back every field, and the cookie still has no expiry.
    #[test]
    fn a_saved_cookie_comes_back_the_same() {
        let full = SavedCookie {
            name: "__Host-sid".to_owned(),
            value: "a=b%20c".to_owned(),
            domain: "example.com".to_owned(),
            path: "/".to_owned(),
            secure: true,
            http_only: true,
            same_site: Some("lax".to_owned()),
            seen: 0,
        };
        let plain = SavedCookie {
            name: "sid".to_owned(),
            domain: ".example.com".to_owned(),
            path: "/app".to_owned(),
            secure: false,
            http_only: false,
            same_site: None,
            ..full.clone()
        };
        for saved in [full, plain] {
            let cookie = build(&saved).unwrap();
            assert!(cookie.isSessionOnly());
            assert!(!partitioned(&cookie));
            let back = read(&cookie);
            assert_eq!(
                (&back.name, &back.value, &back.domain, &back.path, back.secure, back.http_only),
                (&saved.name, &saved.value, &saved.domain, &saved.path, saved.secure, saved.http_only)
            );
            assert_eq!(back.same_site.map(|s| s.to_lowercase()), saved.same_site);
        }
    }
}

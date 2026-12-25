//! FORK(browser-profiles): what Settings does to a profile's data: count its
//! sites, sign out of them all, and delete the store.
//!
//! Main thread only, as webkit.rs. WebKit answers each step later, so what is
//! known goes out as the shared value `browser.profile_data`
//! (`{ "<id or person>": { sites, busy } }`).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{AnyThread as _, MainThreadMarker, msg_send, sel};
use objc2_foundation::{NSArray, NSDate, NSError, NSSet, NSString, NSUUID};
use objc2_web_kit::{WKWebsiteDataRecord, WKWebsiteDataStore};
use serde_json::{Value, json};

use super::{webkit, webkit_cookies};
use crate::fork::guard;

/// A sign-out that takes longer than this is written to the log.
const SLOW: Duration = Duration::from_secs(30);
/// WebKit refuses to remove a store while a page that used it is going away.
const REMOVE_TRIES: u32 = 5;
const REMOVE_FIRST: Duration = Duration::from_millis(200);
const REMOVE_EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Data {
    sites: Option<usize>,
    busy: bool,
}

thread_local! {
    static DATA: RefCell<BTreeMap<String, Data>> = const { RefCell::new(BTreeMap::new()) };
}

fn update(profile: Option<&str>, change: impl FnOnce(&mut Data)) {
    let all: serde_json::Map<String, Value> = DATA.with_borrow_mut(|d| {
        change(d.entry(profile.unwrap_or("person").to_owned()).or_default());
        d.iter().map(|(id, d)| (id.clone(), json!({ "sites": d.sites, "busy": d.busy }))).collect()
    });
    crate::mods::set_shared(super::profiles::DATA_KEY.to_owned(), Value::Object(all));
}

/// Has WebKit list the data of every origin. On its own it leaves out hosts
/// with no public suffix, such as `http://nas` or `http://[::1]`. False when
/// this WebKit doesn't know the call (macOS 10.13.4 added it).
fn list_every_origin() -> bool {
    let store = objc2::class!(WKWebsiteDataStore);
    // SAFETY: a class-level selector check, then that method: no arguments, no result.
    unsafe {
        let can: bool = msg_send![store, respondsToSelector: sel!(_allowWebsiteDataRecordsForAllOrigins)];
        if can {
            let _: () = msg_send![store, _allowWebsiteDataRecordsForAllOrigins];
        }
        can
    }
}

/// The records that aren't an extension's: WebKit names those "webkit-extension <host>".
/// The space matters: `webkit-extension.com` is a website.
fn websites(records: &NSArray<WKWebsiteDataRecord>) -> Vec<Retained<WKWebsiteDataRecord>> {
    // SAFETY: a plain getter on a live record.
    records.iter().filter(|r| !unsafe { r.displayName() }.to_string().starts_with("webkit-extension ")).collect()
}

/// Counts the sites with data in `profile` (None: Personal).
pub fn count(profile: Option<String>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    list_every_origin();
    let store = webkit::person_store(profile.as_deref(), mtm);
    let done = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        guard::quiet("website data counted", || {
            // SAFETY: WebKit hands a valid array for the length of this call.
            let sites = websites(unsafe { records.as_ref() }).len();
            let gone = profile.as_ref().is_some_and(|id| !super::prefs::get().profiles.iter().any(|p| p.id == *id));
            if !gone {
                update(profile.as_deref(), |d| d.sites = Some(sites));
            }
        });
    });
    // SAFETY: main-thread calls on a live store; WebKit copies the block.
    unsafe { store.fetchDataRecordsOfTypes_completionHandler(&WKWebsiteDataStore::allWebsiteDataTypes(mtm), &done) };
}

/// Every kind of data a store keeps. `allWebsiteDataTypes` leaves out the names
/// and passwords typed into the browser's own sign-in prompt, which WebKit
/// keeps until the app quits. This is its name for them; one that doesn't know
/// the name ignores it.
fn everything(mtm: MainThreadMarker) -> Retained<NSSet<NSString>> {
    // SAFETY: a main-thread WebKit constant.
    let all = unsafe { WKWebsiteDataStore::allWebsiteDataTypes(mtm) };
    all.setByAddingObject(&NSString::from_str("_WKWebsiteDataTypeCredentials"))
}

/// Signs `profile` out of every site. Its open pages go blank first, so none
/// can sign itself back in; the data goes twice, since an answer already on
/// its way can bring a cookie; then the pages load again, signed out. Until
/// WebKit says the data is gone they stay blank: loaded sooner, they would be
/// signed in still.
pub fn sign_out(profile: Option<String>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    if signing_out(profile.as_deref()) {
        return;
    }
    tracing::info!("browser: signing profile {} out of every site", profile.as_deref().unwrap_or("person"));
    update(profile.as_deref(), |d| d.busy = true);
    webkit::empty_pages(&webkit::person_store(profile.as_deref(), mtm));
    let late = profile.clone();
    webkit::after(SLOW, move || {
        if signing_out(late.as_deref()) {
            tracing::warn!("browser: signing profile {} out has taken over {SLOW:?}", late.as_deref().unwrap_or("person"));
        }
    });
    clear(profile.clone(), mtm, move || {
        clear(profile.clone(), mtm, move || signed_out(profile, mtm));
    });
}

/// Whether `profile` is signing out now.
pub(super) fn signing_out(profile: Option<&str>) -> bool {
    DATA.with_borrow(|d| d.get(profile.unwrap_or("person")).is_some_and(|d| d.busy))
}

fn signed_out(profile: Option<String>, mtm: MainThreadMarker) {
    // Deleted meanwhile: its pages are gone.
    if !signing_out(profile.as_deref()) {
        return;
    }
    tracing::info!("browser: signed profile {} out of every site", profile.as_deref().unwrap_or("person"));
    update(profile.as_deref(), |d| d.busy = false);
    webkit::refill_pages(&webkit::person_store(profile.as_deref(), mtm));
    count(profile);
}

/// What a site stores for itself. In Personal's store an extension's pages keep
/// theirs here too (`webkit-extension://`), such as what 1Password knows.
const SITE_STORAGE: [&str; 7] = [
    "WKWebsiteDataTypeLocalStorage",
    "WKWebsiteDataTypeSessionStorage",
    "WKWebsiteDataTypeIndexedDBDatabases",
    "WKWebsiteDataTypeWebSQLDatabases",
    "WKWebsiteDataTypeServiceWorkerRegistrations",
    "WKWebsiteDataTypeFetchCache",
    "WKWebsiteDataTypeFileSystem",
];

/// Removes everything `profile`'s store holds, its saved session cookies too.
/// Personal keeps what extensions stored.
fn clear(profile: Option<String>, mtm: MainThreadMarker, then: impl FnOnce() + 'static) {
    let store = webkit::person_store(profile.as_deref(), mtm);
    webkit_cookies::forget(&store);
    let kept = store.clone();
    let finish = move || {
        // A page may have had one saved while WebKit was at it.
        webkit_cookies::forget(&kept);
        then();
    };
    if profile.is_some() || !list_every_origin() {
        return remove_all(&store, &everything(mtm), finish);
    }
    let (sites, rest): (Vec<_>, Vec<_>) = everything(mtm).iter().partition(|t| SITE_STORAGE.contains(&t.to_string().as_str()));
    let (sites, rest) = (NSSet::from_retained_slice(&sites), NSSet::from_retained_slice(&rest));
    let from = store.clone();
    remove_all(&store, &rest, move || remove_sites(from, sites, finish));
}

/// WebKit's "it is removed" answer, as a block that runs `then` once.
fn removed(then: impl FnOnce() + 'static) -> RcBlock<dyn Fn()> {
    let then = Cell::new(Some(then));
    RcBlock::new(move || {
        if let Some(then) = then.take() {
            guard::quiet("website data removed", then);
        }
    })
}

/// Removes `types` for every origin, extensions' included.
fn remove_all(store: &WKWebsiteDataStore, types: &NSSet<NSString>, then: impl FnOnce() + 'static) {
    // SAFETY: main-thread calls on a live store; WebKit copies the block.
    unsafe { store.removeDataOfTypes_modifiedSince_completionHandler(types, &NSDate::distantPast(), &removed(then)) };
}

/// Removes `types` for every origin that isn't an extension's.
fn remove_sites(store: Retained<WKWebsiteDataStore>, types: Retained<NSSet<NSString>>, then: impl FnOnce() + 'static) {
    let (from, which, then) = (store.clone(), types.clone(), Cell::new(Some(then)));
    let found = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        guard::quiet("website data listed", || {
            let Some(then) = then.take() else { return };
            // SAFETY: WebKit hands a valid array for the length of this call; a main-thread
            // call on a live store; WebKit copies the block.
            unsafe {
                let sites = NSArray::from_retained_slice(&websites(records.as_ref()));
                from.removeDataOfTypes_forDataRecords_completionHandler(&which, &sites, &removed(then));
            }
        });
    });
    // SAFETY: as in `count`.
    unsafe { store.fetchDataRecordsOfTypes_completionHandler(&types, &found) };
}

/// Deletes the named profile `id`'s store. Its pages close in this same turn
/// of the main thread, so the data is removed once now and once when they are
/// gone: whatever happens to the store after that, nothing is left in it.
pub fn delete(id: String) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    tracing::info!("browser: deleting profile {id} and its data");
    clear(Some(id.clone()), mtm, move || {
        let again = id.clone();
        clear(Some(again), mtm, move || {
            webkit_cookies::unwatch(&webkit::person_store(Some(&id), mtm));
            webkit::drop_named_store(&id);
            DATA.with_borrow_mut(|d| d.remove(&id));
            // This block still holds the store: let it go first.
            webkit::after(REMOVE_FIRST, move || remove(id, REMOVE_TRIES));
        });
    });
}

fn remove(id: String, tries: u32) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: a class-level selector check.
    let can: bool = unsafe { msg_send![objc2::class!(WKWebsiteDataStore), respondsToSelector: sel!(removeDataStoreForIdentifier:completionHandler:)] };
    let uuid: Option<Retained<NSUUID>> = NSUUID::initWithUUIDString(NSUUID::alloc(), &NSString::from_str(&id));
    let Some(uuid) = uuid.filter(|_| can) else { return };
    let done = RcBlock::new(move |error: *mut NSError| {
        guard::quiet("profile store removed", || {
            // SAFETY: null, or a valid error for the length of this call.
            let Some(error) = (unsafe { error.as_ref() }) else {
                return tracing::info!("browser: removed the store of deleted profile {id}");
            };
            if tries > 1 {
                let id = id.clone();
                return webkit::after(REMOVE_EVERY, move || remove(id, tries - 1));
            }
            tracing::warn!("browser: the emptied store of deleted profile {id} is still on disk: {}", error.localizedDescription());
        });
    });
    // SAFETY: a main-thread class call with a valid identifier; WebKit copies the block.
    unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&uuid, &done, mtm) };
}

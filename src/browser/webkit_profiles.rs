//! FORK(browser-profiles): what Settings does to a profile's data: count its
//! sites, sign out of them all, and delete the store.
//!
//! Main thread only, as webkit.rs. WebKit answers each step later, so what is
//! known goes out as the shared value `browser.profile_data`
//! (`{ "<id or person>": { sites, busy } }`).

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr::NonNull;
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::{AnyThread as _, MainThreadMarker, msg_send, sel};
use objc2_foundation::{NSArray, NSDate, NSError, NSString, NSUUID};
use objc2_web_kit::{WKWebsiteDataRecord, WKWebsiteDataStore};
use serde_json::{Value, json};

use super::{webkit, webkit_cookies};
use crate::fork::guard;

/// After this a sign-out that WebKit never finished no longer shows as busy.
const BUSY_LIMIT: Duration = Duration::from_secs(30);
/// WebKit refuses to remove a store while a page that used it is going away.
const REMOVE_TRIES: u32 = 5;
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

/// Counts the sites with data in `profile` (None: Personal).
pub fn count(profile: Option<String>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let store = webkit::person_store(profile.as_deref(), mtm);
    let done = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        guard::quiet("website data counted", || {
            // SAFETY: WebKit hands a valid array for the length of this call.
            let sites = unsafe { records.as_ref() }.len();
            update(profile.as_deref(), |d| d.sites = Some(sites));
        });
    });
    // SAFETY: main-thread calls on a live store; WebKit copies the block.
    unsafe { store.fetchDataRecordsOfTypes_completionHandler(&WKWebsiteDataStore::allWebsiteDataTypes(mtm), &done) };
}

/// Signs `profile` out of every site: removes all its website data, then loads
/// its open pages again, signed out.
pub fn sign_out(profile: Option<String>) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    update(profile.as_deref(), |d| d.busy = true);
    let late = profile.clone();
    webkit::after(BUSY_LIMIT, move || update(late.as_deref(), |d| d.busy = false));
    clear(profile.clone(), mtm, move || {
        webkit::load_again(&webkit::person_store(profile.as_deref(), mtm));
        update(profile.as_deref(), |d| d.busy = false);
        count(profile);
    });
}

/// Removes everything `profile`'s store holds, its saved session cookies too.
fn clear(profile: Option<String>, mtm: MainThreadMarker, then: impl FnOnce() + 'static) {
    let store = webkit::person_store(profile.as_deref(), mtm);
    webkit_cookies::forget(&store);
    let then = std::cell::Cell::new(Some(then));
    let kept = store.clone();
    let done = RcBlock::new(move || {
        guard::quiet("website data removed", || {
            // A page may have had one saved while WebKit was at it.
            webkit_cookies::forget(&kept);
            if let Some(then) = then.take() {
                then();
            }
        });
    });
    // SAFETY: main-thread calls on a live store; WebKit copies the block.
    unsafe {
        let all = WKWebsiteDataStore::allWebsiteDataTypes(mtm);
        store.removeDataOfTypes_modifiedSince_completionHandler(&all, &NSDate::distantPast(), &done);
    }
}

/// Deletes the named profile `id`'s store. Its pages close in this same turn
/// of the main thread, so the data is removed once now and once when they are
/// gone: whatever happens to the store after that, nothing is left in it.
pub fn delete(id: String) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    clear(Some(id.clone()), mtm, move || {
        let again = id.clone();
        clear(Some(again), mtm, move || {
            webkit_cookies::unwatch(&webkit::person_store(Some(&id), mtm));
            webkit::drop_named_store(&id);
            DATA.with_borrow_mut(|d| d.remove(&id));
            remove(id, REMOVE_TRIES);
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
                return tracing::info!("browser: removed a deleted profile's store");
            };
            if tries > 1 {
                let id = id.clone();
                return webkit::after(REMOVE_EVERY, move || remove(id, tries - 1));
            }
            tracing::warn!("browser: a deleted profile's empty store is still on disk: {}", error.localizedDescription());
        });
    });
    // SAFETY: a main-thread class call with a valid identifier; WebKit copies the block.
    unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&uuid, &done, mtm) };
}

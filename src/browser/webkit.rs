//! The WKWebView engine (`browser-webkit`): the system's web view as each
//! browser block's page. Nothing is shipped: WebKit is part of macOS, and
//! Apple patches it with the OS.
//!
//! Same contract as runtime.rs (CEF), in the same native-view block: each
//! page is a `WKWebView` in its block's container view (view.rs). No message
//! pump and no app-class hook: WebKit runs on the app's own run loop.
//!
//! Agents: proxy.rs keeps the token, consent, allowlist and revocation, and
//! hands each allowed CDP message to `send_devtools`. translate.rs says what
//! the message does here; this file does it: script in an isolated content
//! world (webkit.js) for the DOM and the accessibility tree, page-world
//! script for `Runtime.evaluate` by value (as CDP's default context),
//! `NSEvent`s sent to the view for trusted input, `takeSnapshot` for
//! screenshots. Answers and page events go back through `proxy::from_page`.
//! Nothing outside translate.rs's table exists for an agent. No inspector
//! port is ever opened (WebKit has one only behind env vars Herdr never sets).
//!
//! Profiles: the person's pages use WebKit's default data store; agent
//! pages share one non-persistent store, gone when the app quits.
//!
//! Everything here runs on the main thread: WebKit's callbacks come there,
//! and `wake` hops proxy work there through GPUI's foreground executor.
//! WebKit can call back (KVO) from inside a call into it, so no `STATE`
//! borrow is held across one.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSAlertStyle, NSBackingStoreType, NSBitmapImageFileType, NSBitmapImageRep,
    NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSEventType, NSImage, NSModalResponse, NSModalResponseOK, NSOpenPanel, NSPrintInfo,
    NSSecureTextField, NSTextField, NSView, NSWindow, NSWindowDelegate, NSWindowStyleMask, NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSData, NSDataBase64EncodingOptions, NSDictionary, NSError, NSHTTPURLResponse, NSJSONSerialization, NSJSONWritingOptions,
    NSKeyValueObservingOptions, NSNotification, NSObjectNSKeyValueObserverRegistration as _, NSPoint, NSProcessInfo, NSRect, NSSize, NSString,
    NSURL, NSURLAuthenticationChallenge, NSURLAuthenticationMethodDefault, NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest,
    NSURLAuthenticationMethodServerTrust, NSURLCredential, NSURLCredentialPersistence, NSURLProtectionSpace, NSURLRequest, NSURLResponse,
    NSURLSessionAuthChallengeDisposition, NSUUID,
};
use objc2_web_kit::{
    WKBackForwardListItem, WKContentRuleList, WKContentRuleListStore, WKContentWorld, WKDownload, WKDownloadDelegate, WKDownloadRedirectPolicy, WKFindConfiguration,
    WKFindResult, WKFrameInfo, WKMediaCaptureType, WKNavigation, WKNavigationAction, WKNavigationActionPolicy, WKNavigationDelegate,
    WKNavigationResponse, WKNavigationResponsePolicy, WKNavigationType, WKOpenPanelParameters, WKPermissionDecision, WKScriptMessage,
    WKScriptMessageHandler, WKSecurityOrigin, WKSnapshotConfiguration, WKUIDelegate, WKUserContentController, WKUserScript,
    WKUserScriptInjectionTime, WKWebExtensionTabChangedProperties, WKWebView, WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
};
use serde_json::{Value, json};

use super::agent;
use super::reply; // FORK(callback-guard)
use crate::fork::guard;
use super::emulate::Viewport;
use super::native::Event;
use super::proxy;
use super::registry::{BLANK, Page};
use super::translate::{self, Button, Key, Mods, Mouse, MouseKind, Shot, Step};
use super::webkit_helpers::{self, MediaCaptureKind};
use super::webkit_ext_helpers;

/// The isolated world's CDP helper.
const RUNTIME: &str = include_str!("webkit.js");
/// The isolated world's name: page script can't see it or reach into it.
const WORLD: &str = "herdr-cdp";
/// Where `browser.markdown`'s main scope runs Defuddle (`markdown_world`).
pub(crate) const MARKDOWN_WORLD: &str = "herdr-markdown";
/// Agent pages only: console calls and uncaught errors, relayed for
/// `Runtime.consoleAPICalled` and `exceptionThrown`. It runs in the page's
/// own world, so a page can see it and post its own messages (translate.rs
/// `console` drops anything that isn't a relay message).
const CONSOLE_RELAY: &str = r#"(() => {
  const h = window.webkit && window.webkit.messageHandlers && window.webkit.messageHandlers.herdrConsole;
  if (!h) return;
  const post = (m) => { try { h.postMessage(JSON.stringify(m)); } catch (_) {} };
  const str = (x) => { try { return typeof x === "string" ? x : String(JSON.stringify(x)); } catch (_) { return String(x); } };
  for (const t of ["log", "info", "warn", "error", "debug"]) {
    const o = console[t];
    console[t] = function (...a) { post({ t, a: a.map(str) }); return o.apply(this, a); };
  }
  addEventListener("error", (e) => post({ err: String(e.message), src: String(e.filename || ""), line: e.lineno | 0 }));
  addEventListener("unhandledrejection", (e) => post({ err: "Uncaught (in promise) " + str(e.reason && e.reason.message || e.reason) }));
})();"#;
/// The view properties a page's header follows.
const OBSERVED: [&str; 5] = ["title", "URL", "loading", "canGoBack", "canGoForward"];
/// How long `Page.navigate` waits for the load to end before answering anyway.
const NAVIGATE_WAIT: Duration = Duration::from_secs(10);

/// What `browser.devtools` tells the person: WebKit's inspector is Safari's.
pub const DEVTOOLS_NOTE: Option<&str> = Some(
    "This page can be inspected now. In Safari, turn on Settings > Advanced > \"Show features for web developers\", then open Develop > this Mac > Herdr's page.",
);

/// FORK(browser-profiles): a page whose profile signs out is blank meanwhile.
/// Its pane keeps the address (`Page.url`) through both stages.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Blank {
    No,
    /// The data is going: `decide_action` lets nothing but a blank page load.
    Held,
    /// The address is loading again, or failed to load; a load that fails still leaves it blank.
    Returning,
    /// A load failed over a page: it goes, and `decide_action` lets nothing but
    /// the blank page load in its place, until the person asks for something.
    Clearing,
}

/// One open page.
struct Wk {
    generation: u64,
    web: Retained<WKWebView>,
    delegate: Retained<Delegate>,
    agent_profile: bool,
    /// FORK(browser-profiles): waiting for Undo, out of sight (`set_held`).
    held: bool,
    /// FORK(browser-profiles): `empty_pages`.
    blank: Blank,
    page: Page,
    /// Committed navigations so far: CDP's `loaderId`.
    loader: u64,
    /// FORK(browser-tabs): some page has shown here, whatever is here now.
    came_up: bool,
    /// FORK(browser-tabs): a load failed over a page here (`clear_failed`), so the
    /// history holds blank pages nobody asked for.
    cleared: bool,
    /// FORK(browser-tabs): the history entry being loaded, or that failed to.
    heading: Option<Retained<WKBackForwardListItem>>,
    /// FORK(browser-tabs): WebKit made it for another page's link and it is in
    /// no pane yet: `open` puts it in one instead of loading its address again.
    child: bool,
    /// FORK(browser-tabs): the page whose link opened it.
    opener: Option<String>,
    /// FORK(browser-tabs): the address the person last asked for, until a page comes.
    asked: Option<String>,
    /// FORK(browser-tabs): where the page on screen came from.
    committed: String,
    /// FORK(browser-tabs): a load is under way that hasn't answered.
    provisional: bool,
    user_agent: String,
    /// An agent's mouse button is down (a move is then a drag).
    buttons_down: bool,
    /// `Page.navigate` requests waiting for the load to end (the proxy's ids).
    waiting: Vec<i64>,
    /// The size the page lays out at (`browser.viewport`, an agent's device
    /// metrics), in CSS pixels; None: it fills its block.
    size: Option<(f64, f64)>,
    /// A full-page screenshot has the page laid out taller for a moment.
    growing: bool,
    /// Number of JS dialogs shown on the current document (resets on navigation).
    js_dialogs_shown: u32,
    /// User checked "Prevent this page from creating additional dialogs" on this document.
    js_dialogs_suppressed: bool,
    /// Last container size fitted by `place_page_in`; cleared when zoom/viewport changes so
    /// steady-state GPUI paint frames skip redundant ObjC `superview`/`pageZoom`/`frame` calls.
    last_fit_room: Option<NSSize>,
    /// FORK(browser): single verified local PDF file allowed on a person-profile pane.
    /// Cleared on any `http(s)` / `about:blank` navigation; never set on agent profile.
    allowed_local_pdf: Option<PathBuf>,
    /// Loads that didn't go through `load`, so one still waiting there is old.
    overtaken: u64,
}

impl Wk {
    fn new(generation: u64, web: Retained<WKWebView>, delegate: Retained<Delegate>, agent_profile: bool, page: Page, allowed_local_pdf: Option<PathBuf>) -> Self {
        Wk {
            generation,
            web,
            delegate,
            agent_profile,
            held: false,
            blank: Blank::No,
            page,
            loader: 0,
            came_up: false,
            cleared: false,
            heading: None,
            child: false,
            opener: None,
            asked: None,
            committed: String::new(),
            provisional: false,
            user_agent: String::new(),
            buttons_down: false,
            waiting: Vec::new(),
            size: None,
            growing: false,
            js_dialogs_shown: 0,
            js_dialogs_suppressed: false,
            last_fit_room: None,
            allowed_local_pdf,
            overtaken: 0,
        }
    }
}

/// An in-flight person-profile download. `WKDownload.delegate` is weak, so we
/// retain both the download and its delegate until `downloadDidFinish:` or
/// `download:didFailWithError:resumeData:`.
struct ActiveDownload {
    page_id: String,
    _generation: u64,
    download: Retained<WKDownload>,
    _delegate: Retained<Delegate>,
    filename: Option<String>,
    dest: Option<PathBuf>,
}

/// A person-profile OAuth/SSO popup window hosting a child `WKWebView` created
/// with WebKit's passed-in configuration (preserving `window.opener`,
/// `postMessage`, cookies, and session state).
struct PopupWindow {
    id: u64,
    parent_id: String,
    window: Retained<NSWindow>,
    web: Retained<WKWebView>,
    _delegate: Retained<PopupDelegate>,
}

#[derive(Default)]
struct State {
    started: bool,
    /// The app is quitting: nothing opens any more.
    down: bool,
    pages: HashMap<String, Wk>,
    /// FORK(browser-tabs): the ids `new_child` takes, issued ahead by the registry.
    child_ids: Vec<String>,
    /// When the person was last told a page opened too many.
    told_too_many: Option<Instant>,
    next_generation: u64,
    /// Active person-profile downloads.
    downloads: Vec<ActiveDownload>,
    /// Open person-profile OAuth/SSO popup windows.
    popups: Vec<PopupWindow>,
    next_popup_id: u64,
    /// Self-signed TLS hosts (`host:port`) explicitly trusted by the person for this session.
    trusted_hosts: HashSet<String>,
    /// The agent profile's store: dedicated persistent store (macOS 14+) or
    /// non-persistent store depending on `browser.persistent_agent_profile`.
    agent_store: Option<Retained<WKWebsiteDataStore>>,
    /// The person's named profiles' stores, by id. Kept until quit: letting
    /// one go would drop its session cookies while the app still runs.
    named_stores: HashMap<String, Retained<WKWebsiteDataStore>>,
    /// Compiled third-party tracker blocker (`privacy::TRACKER_RULES_JSON`).
    tracker_rules: Option<Retained<WKContentRuleList>>,
    /// Whether compilation of `tracker_rules` has already been started.
    tracker_rules_started: bool,
    /// The isolated world agents' DOM calls run in (`isolated_world`).
    world: Option<Retained<WKContentWorld>>,
    /// The isolated world main-scope markdown extraction runs in (`markdown_world`).
    markdown_world: Option<Retained<WKContentWorld>>,
    /// Per-browser KVO burst coalescer (`schedule_refresh`).
    kvo: webkit_helpers::KvoCoalescer,
    fg: Option<gpui::ForegroundExecutor>,
    bg: Option<gpui::BackgroundExecutor>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static EVENTS: RefCell<Option<async_channel::Sender<Event>>> = const { RefCell::new(None) };
    /// Agents' key-downs that still exist (`agent_event`). Weak: an entry
    /// lives exactly as long as someone (WebKit, until it is done with the
    /// key) holds the event, and a dead one never matches a new event at
    /// the same address.
    static AGENT_KEYS: RefCell<Vec<Weak<NSEvent>>> = const { RefCell::new(Vec::new()) };
}

/// `wake` → the foreground task that runs the proxy's queued work.
static WAKE: OnceLock<async_channel::Sender<()>> = OnceLock::new();

pub fn set_events(tx: async_channel::Sender<Event>) {
    EVENTS.with_borrow_mut(|e| *e = Some(tx));
}

fn send(event: Event) {
    EVENTS.with_borrow(|e| {
        if let Some(tx) = e {
            let _ = tx.try_send(event);
        }
    });
}

pub fn clicked_herdr() {
    send(Event::ClickedHerdr);
}

/// A mouse press landed in `id`'s page (view.rs): AppKit makes the view first
/// responder as the press goes through, which WebKit doesn't report, so the
/// press is the person's choice of the page.
pub fn pressed(id: &str) {
    let person = STATE.with_borrow(|s| s.pages.get(id).map(|p| !p.agent_profile));
    if let Some(is_person) = person {
        send(Event::Focused(id.to_owned()));
        if is_person {
            super::webkit_extensions::did_activate_tab(id);
        }
    }
}

/// Herdr's view made the page first responder already; WebKit only needs extension tab activation.
pub fn set_focus(id: &str) {
    let is_person = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| !p.agent_profile));
    if is_person {
        super::webkit_extensions::did_activate_tab(id);
    }
}

/// Called by `webkit_extensions` when a WebExtension activates a person-profile tab.
pub(super) fn focus_from_extension(id: &str) {
    let is_person = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| !p.agent_profile));
    if is_person {
        send(Event::Focused(id.to_owned()));
        super::webkit_extensions::did_activate_tab(id);
    } else if let Some(window) = popup_window(id) {
        window.makeKeyAndOrderFront(None); // `popup_key_window` activates it
    }
}

/// The sign-in window with this extension tab id.
fn popup_window(tab: &str) -> Option<Retained<NSWindow>> {
    let id = webkit_ext_helpers::popup_of_tab(tab)?;
    STATE.with_borrow(|s| s.popups.iter().find(|p| p.id == id).map(|p| p.window.clone()))
}

/// FORK(browser-tabs): called by `webkit_extensions` before a WebExtension loads an address in
/// a page: a failure shown there is over, however fast and untitled the new page is.
pub(super) fn loading_from_extension(id: &str) {
    let page = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id).filter(|p| !p.agent_profile)?;
        p.opener = None; // it is the extension's now, not its link's
        p.overtaken += 1;
        p.heading = None;
        if p.blank == Blank::Clearing {
            p.blank = Blank::Returning;
        }
        Some(Page { loading: true, ..p.page.clone() })
    });
    if let Some(page) = page {
        send(Event::Page { browser: id.to_owned(), page });
    }
}

/// Called by `webkit_extensions` when a WebExtension requests closing a person-profile tab.
pub(super) fn close_from_extension(id: &str) {
    let is_person = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| !p.agent_profile));
    if is_person {
        send(Event::CloseAsked(id.to_owned()));
    } else if let Some(popup) = webkit_ext_helpers::popup_of_tab(id) {
        // After this callback from the extension returns, not inside it.
        after(Duration::ZERO, move || remove_popup(popup, true));
    }
}

/// Called by `webkit_extensions` when a WebExtension requests opening a new person-profile tab.
pub(super) fn open_tab_from_extension(url: String) {
    send(Event::OpenTab { url });
}

/// Called by `webkit_extensions` when the loaded extension set changes so open
/// person-profile browser panes refresh their extension toolbar button.
pub(super) fn notify_extensions_changed() {
    send(Event::ExtensionsChanged);
}

/// The person's pages on screen in the window with this content view, for
/// `page_a11y`. Not an agent's page, one waiting for Undo, or one in a hidden tab.
pub fn pages_in(content: &NSView) -> Vec<Retained<NSView>> {
    let mut pages: Vec<(String, Retained<WKWebView>)> =
        STATE.with_borrow(|s| s.pages.iter().filter(|(_, p)| !p.agent_profile && !p.held && !p.child).map(|(id, p)| (id.clone(), p.web.clone())).collect());
    pages.sort_by(|a, b| a.0.cmp(&b.0)); // one order for every read
    pages.into_iter().filter(|(id, web)| web.isDescendantOf(content) && super::view::is_visible(id)).map(|(_, web)| web.into_super()).collect()
}

/// Whether at least one person-profile WebExtension is currently loaded.
pub fn has_loaded_extensions() -> bool {
    super::webkit_extensions::has_loaded_extensions()
}

/// FORK(browser): whether `id` currently holds a single-file local PDF on a person profile.
pub fn has_local_pdf(id: &str) -> bool {
    STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.allowed_local_pdf.is_some()))
}

/// FORK(browser): loads a pre-validated local PDF with WebKit's read access
/// strictly scoped to that single file URL (passed as both arguments).
fn load_local_pdf_url(web: &WKWebView, path: &std::path::Path) -> Result<(), String> {
    let path_str = path.to_str().ok_or("local PDF path is not valid UTF-8")?;
    let file_url = NSURL::fileURLWithPath_isDirectory(&ns(path_str), false);
    // SAFETY: main-thread WKWebView call with read access sandboxed strictly to `file_url`.
    unsafe {
        let _ = web.loadFileURL_allowingReadAccessToURL(&file_url, &file_url);
    }
    Ok(())
}

fn web(id: &str) -> Option<Retained<WKWebView>> {
    STATE.with_borrow(|s| s.pages.get(id).map(|p| p.web.clone()))
}

fn need(id: &str) -> Result<Retained<WKWebView>, String> {
    web(id).ok_or_else(|| format!("browser {id} is still opening"))
}

/// WebKit applies a viewport's size only (`emulate::size_only`).
pub const VIEWPORT_SIZE_ONLY: bool = true;

/// The view of `id`'s page, if it is open and still `generation`.
fn current(id: &str, generation: u64) -> Option<Retained<WKWebView>> {
    STATE.with_borrow(|s| s.pages.get(id).filter(|p| p.generation == generation).map(|p| p.web.clone()))
}

pub fn page_view(id: &str) -> Option<NonNull<NSView>> {
    web(id).map(|w| NonNull::from(&**w).cast())
}

fn mtm() -> Result<MainThreadMarker, String> {
    MainThreadMarker::new().ok_or_else(|| "not on the main thread".to_owned())
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

fn request(url: &str) -> Option<Retained<NSURLRequest>> {
    NSURL::URLWithString(&ns(url)).map(|u| NSURLRequest::requestWithURL(&u))
}

fn now_secs() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// Starts the engine, once: the proxy's wake task and the quit hook. WebKit
/// itself needs no start.
pub fn start(cx: &mut gpui::App) -> anyhow::Result<()> {
    let ready = STATE.with_borrow(|s| (s.down, s.started));
    match ready {
        (true, _) => anyhow::bail!("the app is quitting"),
        (false, true) => return Ok(()),
        _ => {}
    }
    let fg = cx.foreground_executor().clone();
    let bg = cx.background_executor().clone();
    let (tx, rx) = async_channel::unbounded::<()>();
    if WAKE.set(tx).is_ok() {
        fg.spawn(async move {
            while rx.recv().await.is_ok() {
                while rx.try_recv().is_ok() {}
                proxy::drain();
            }
        })
        .detach();
    }
    cx.on_app_quit(|_| {
        shutdown();
        async {}
    })
    .detach();
    STATE.with_borrow_mut(|s| {
        s.started = true;
        s.fg = Some(fg.clone());
        s.bg = Some(bg);
    });
    super::webkit_extensions::set_executor(fg);
    tracing::info!("browser: WebKit engine ready (the system's WKWebView)");
    Ok(())
}

/// Quit: every agent token and connection ends, every page closes.
fn shutdown() {
    for b in proxy::revoke_all() {
        tracing::info!("{}", super::access_line(false, &b, super::Source::Quit));
    }
    let (ids, downloads, popups): (Vec<String>, Vec<ActiveDownload>, Vec<PopupWindow>) = STATE.with_borrow_mut(|s| {
        s.down = true;
        (
            s.pages.keys().cloned().collect(),
            std::mem::take(&mut s.downloads),
            std::mem::take(&mut s.popups),
        )
    });
    for dl in downloads {
        // SAFETY: main-thread cancellation of an active download during shutdown.
        unsafe { dl.download.cancel(None) };
    }
    for popup in popups {
        detach_and_close_popup(popup, true);
    }
    for id in ids {
        close(&id);
    }
    super::view::remove_all();
    super::webkit_extensions::shutdown();
    super::webkit_cookies::shutdown();
}

/// Runs the proxy's queued work soon, on the main thread (any thread).
pub fn wake() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.try_send(());
    }
}

/// Runs `f` on the main thread after `wait`.
pub(super) fn after(wait: Duration, f: impl FnOnce() + 'static) {
    let Some((fg, bg)) = STATE.with_borrow(|s| s.fg.clone().zip(s.bg.clone())) else { return };
    fg.spawn(async move {
        bg.timer(wait).await;
        f();
    })
    .detach();
}

/// The agent profile's store, made once. Uses a dedicated named persistent
/// store (`WKWebsiteDataStore.dataStoreForIdentifier:`, macOS 14+) when
/// `browser.persistent_agent_profile` is enabled, keeping agent cookies and
/// logins isolated from the person's default store while surviving restarts.
fn agent_store(mtm: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    if let Some(s) = STATE.with_borrow(|s| s.agent_store.clone()) {
        return s;
    }
    let persistent = super::prefs::get().persistent_agent_profile;
    let store = if persistent {
        // SAFETY: runtime selector check for macOS 14+ `dataStoreForIdentifier:`.
        let supported: bool = unsafe { msg_send![objc2::class!(WKWebsiteDataStore), respondsToSelector: sel!(dataStoreForIdentifier:)] };
        if supported {
            let uuid = NSUUID::initWithUUIDString(NSUUID::alloc(), &ns(super::privacy::AGENT_STORE_UUID));
            if let Some(uuid) = uuid {
                tracing::info!("browser: agent profile persistent (WebKit dataStoreForIdentifier)");
                // SAFETY: main-thread WebKit constructor with a valid non-nil UUID.
                unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm) }
            } else {
                // SAFETY: fallback main-thread WebKit constructor.
                unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
            }
        } else {
            tracing::info!("browser: agent profile in memory (macOS < 14 lacks dataStoreForIdentifier)");
            // SAFETY: main-thread WebKit constructor.
            unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
        }
    } else {
        tracing::info!("browser: agent profile in memory (WebKit non-persistent store)");
        // SAFETY: a main-thread WebKit constructor.
        unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
    };
    STATE.with_borrow_mut(|s| s.agent_store = Some(store.clone()));
    store
}

/// FORK(browser-profiles): a held page is out of sight, waiting for Undo. Its
/// media pauses, and it opens no dialog, prompt, download or popup
/// (`is_person_page`): they would look like the page that took its place.
pub fn set_held(id: &str, held: bool) {
    let web = STATE.with_borrow_mut(|s| {
        s.pages.get_mut(id).filter(|p| p.held != held).map(|p| {
            p.held = held;
            p.web.clone()
        })
    });
    if let Some(web) = web {
        // SAFETY: a main-thread call on a live view, always in pairs.
        unsafe { web.setAllMediaPlaybackSuspended_completionHandler(held, None) };
    }
}

/// FORK(browser-profiles): whether this macOS keeps several stores (14+).
pub fn named_profiles() -> bool {
    // SAFETY: a class-level selector check.
    unsafe { msg_send![objc2::class!(WKWebsiteDataStore), respondsToSelector: sel!(dataStoreForIdentifier:)] }
}

/// FORK(browser-profiles): a named profile's store, made once per run. When
/// WebKit can't keep one, the page gets a store that forgets, never the
/// person's default one: a page must not open signed in to another account.
fn named_store(id: &str, mtm: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    if let Some(s) = STATE.with_borrow(|s| s.named_stores.get(id).cloned()) {
        return s;
    }
    let uuid = super::profiles::store_id(id).filter(|_| named_profiles()).and_then(|id| NSUUID::initWithUUIDString(NSUUID::alloc(), &ns(&id)));
    let store = match uuid {
        // SAFETY: main-thread WebKit constructor with a valid non-nil UUID.
        Some(uuid) => unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&uuid, mtm) },
        None => {
            tracing::warn!("browser: a named profile has no store here (macOS 14 or later, and an id, are needed); it forgets its logins");
            // SAFETY: a main-thread WebKit constructor.
            unsafe { WKWebsiteDataStore::nonPersistentDataStore(mtm) }
        }
    };
    STATE.with_borrow_mut(|s| s.named_stores.insert(id.to_owned(), store.clone()));
    store
}

/// FORK(browser-profiles): the store of one of the person's profiles. None: Personal.
pub(super) fn person_store(profile: Option<&str>, mtm: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    match profile {
        Some(id) => named_store(id, mtm),
        // SAFETY: a main-thread WebKit accessor.
        None => unsafe { WKWebsiteDataStore::defaultDataStore(mtm) },
    }
}

pub use super::webkit_profiles::{count as count_sites, delete as delete_profile, sign_out};

/// FORK(browser-profiles): lets go of a deleted profile's store.
pub(super) fn drop_named_store(id: &str) {
    let store = STATE.with_borrow_mut(|s| s.named_stores.remove(id));
    drop(store); // after the borrow
}

/// FORK(browser-profiles): blanks the open pages of `store` and closes their
/// popups. Nothing loads in them until `refill_pages`, so no page can sign
/// itself back in while the data goes. The blank page is not reported.
pub(super) fn empty_pages(store: &WKWebsiteDataStore) {
    let webs: Vec<_> = STATE.with_borrow(|s| s.pages.iter().map(|(id, p)| (id.clone(), p.web.clone())).collect());
    for (id, web) in webs {
        // SAFETY: a main-thread read of a live view.
        if !std::ptr::eq(&*unsafe { web.configuration().websiteDataStore() }, store) {
            continue;
        }
        let popups: Vec<u64> = STATE.with_borrow_mut(|s| {
            if let Some(p) = s.pages.get_mut(&id) {
                p.blank = Blank::Held;
            }
            s.popups.iter().filter(|p| p.parent_id == id).map(|p| p.id).collect()
        });
        popups.into_iter().for_each(|popup| remove_popup(popup, true));
        if let Some(blank) = request("about:blank") {
            // SAFETY: a main-thread call on a live view.
            unsafe { web.loadRequest(&blank) };
        }
    }
}

/// FORK(browser-profiles): loads each blanked page of `store` again from its
/// address. Pages that are back already stay as they are.
pub(super) fn refill_pages(store: &WKWebsiteDataStore) {
    let webs: Vec<_> = STATE.with_borrow(|s| s.pages.iter().filter(|(_, p)| p.blank == Blank::Held).map(|(id, p)| (id.clone(), p.web.clone())).collect());
    for (id, web) in webs {
        // SAFETY: a main-thread read of a live view.
        if !std::ptr::eq(&*unsafe { web.configuration().websiteDataStore() }, store) {
            continue;
        }
        let Some((url, pdf)) = STATE.with_borrow_mut(|s| {
            s.pages.get_mut(&id).map(|p| {
                p.blank = if matches!(p.page.url.as_str(), "" | "about:blank") { Blank::No } else { Blank::Returning };
                (p.page.url.clone(), p.allowed_local_pdf.clone())
            })
        }) else {
            continue;
        };
        overtake(&id);
        // Not reported again until a page is there: a failed load must not leave a spinner.
        changed(&id, |p| p.loading = false);
        if let Some(pdf) = pdf {
            if let Err(e) = load_local_pdf_url(&web, &pdf) {
                tracing::warn!("browser: {} failed to load local PDF: {e}", super::log_safe(&id));
            }
        } else if let Some(r) = request(&url) {
            // SAFETY: a main-thread call on a live view.
            unsafe { web.loadRequest(&r) };
        }
    }
}

/// Compiles the built-in third-party tracker blocker once and attaches it to
/// every open page (and any page opened afterward).
fn ensure_tracker_rules(mtm: MainThreadMarker) {
    if !super::prefs::get().block_trackers {
        return;
    }
    let start = STATE.with_borrow_mut(|s| {
        if s.tracker_rules_started {
            false
        } else {
            s.tracker_rules_started = true;
            true
        }
    });
    if !start {
        return;
    }
    // SAFETY: main-thread WebKit store lookup and async rule compilation.
    unsafe {
        let Some(store) = WKContentRuleListStore::defaultStore(mtm) else { return };
        let done = RcBlock::new(|list: *mut WKContentRuleList, err: *mut NSError| {
            guard::quiet("content rule list compiled", || {
                if !err.is_null() {
                    let msg = (*err).localizedDescription().to_string();
                    tracing::warn!("browser: tracker rule list failed to compile: {msg}");
                    return;
                }
                if let Some(list) = Retained::retain(list) {
                    tracing::info!("browser: WebKit third-party tracker blocker active");
                    let webs: Vec<Retained<WKWebView>> = STATE.with_borrow_mut(|s| {
                        s.tracker_rules = Some(list.clone());
                        s.pages.values().map(|p| p.web.clone()).collect()
                    });
                    for web in webs {
                        web.configuration().userContentController().addContentRuleList(&list);
                    }
                }
            });
        });
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&ns(super::privacy::TRACKER_RULES_ID)),
            Some(&ns(super::privacy::TRACKER_RULES_JSON)),
            Some(&done),
        );
    }
}

/// Opens browser `id` in `parent` at `url` (a reopen replaces its page).
pub fn open(id: &str, parent: Retained<NSView>, url: String, agent_profile: bool, named: Option<&str>) {
    let Ok(mtm) = mtm() else { return };
    if STATE.with_borrow(|s| s.down) {
        return;
    }
    if !agent_profile && place_child(mtm, id, &parent) {
        return;
    }
    close(id);
    // The one URL gate: a saved or restored block can name anything.
    // FORK(browser): person-profile panes may open one verified single-file local PDF.
    let (url, allowed_local_pdf) = if agent::allowed_url(&url) {
        (url, None)
    } else if let Some(pdf_path) = super::pdf::allow_local_pdf_open(&url, agent_profile) {
        (url, Some(pdf_path))
    } else {
        tracing::warn!("browser: {id} opens on about:blank, not {}: only http, https and about:blank pages open", agent::loggable(&url), id = super::log_safe(id));
        (BLANK.to_owned(), None)
    };
    let generation = STATE.with_borrow_mut(|s| {
        s.next_generation += 1;
        s.next_generation
    });
    let delegate = Delegate::new(mtm, id, generation, agent_profile);
    let store = if agent_profile {
        agent_store(mtm)
    } else if let Some(profile) = named {
        named_store(profile, mtm)
    } else {
        // SAFETY: a main-thread WebKit constructor.
        unsafe { WKWebsiteDataStore::defaultDataStore(mtm) }
    };
    ensure_tracker_rules(mtm);
    // The list stays compiled once it was needed, so the setting is asked again for each page.
    let tracker_rules = super::prefs::get().block_trackers.then(|| STATE.with_borrow(|s| s.tracker_rules.clone())).flatten();
    // Person-profile ONLY: agent-profile WKWebViews MUST keep webExtensionController = None.
    let ext_controller = if agent_profile {
        None
    } else {
        super::webkit_extensions::controller_for_person(mtm)
    };
    // SAFETY: WebKit's own configuration and view constructors, on the main
    // thread; the delegate outlives the view's weak references to it (both
    // live in STATE until `close` detaches them).
    let web = unsafe {
        let config = WKWebViewConfiguration::new(mtm);
        config.setWebsiteDataStore(&store);
        if let Some(ctrl) = &ext_controller {
            config.setWebExtensionController(Some(ctrl));
        }
        config.setUpgradeKnownHostsToHTTPS(true);
        let macos_major = NSProcessInfo::processInfo().operatingSystemVersion().majorVersion;
        config.setApplicationNameForUserAgent(Some(&ns(&webkit_helpers::safari_application_name(macos_major))));
        let prefs = config.preferences();
        prefs.setFraudulentWebsiteWarningEnabled(true);
        let has_fullscreen: bool = msg_send![&*prefs, respondsToSelector: sel!(setElementFullscreenEnabled:)];
        if has_fullscreen {
            prefs.setElementFullscreenEnabled(webkit_helpers::fullscreen_enabled(agent_profile));
        }
        let ucc = config.userContentController();
        if let Some(rules) = &tracker_rules {
            ucc.addContentRuleList(rules);
        }
        // Install the CDP helper once per document in the isolated `"herdr-cdp"` world so
        // individual CDP calls do not re-send and re-parse the 13 KB runtime script over XPC.
        let cdp_world = isolated_world(mtm);
        let cdp_script = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
            WKUserScript::alloc(mtm),
            &ns(RUNTIME),
            WKUserScriptInjectionTime::AtDocumentStart,
            true,
            &cdp_world,
        );
        ucc.addUserScript(&cdp_script);
        if agent_profile {
            let page_world = WKContentWorld::pageWorld(mtm);
            let relay = WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                WKUserScript::alloc(mtm),
                &ns(CONSOLE_RELAY),
                WKUserScriptInjectionTime::AtDocumentStart,
                true,
                &page_world,
            );
            ucc.addUserScript(&relay);
            ucc.addScriptMessageHandler_contentWorld_name(ProtocolObject::from_ref(&*delegate), &page_world, &ns("herdrConsole"));
        }
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), parent.bounds().size);
        let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, &config);
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        if agent_profile {
            keep_visible_when_covered(id, &web);
        }
        for key in OBSERVED {
            web.addObserver_forKeyPath_options_context(&delegate, &ns(key), NSKeyValueObservingOptions::New, std::ptr::null_mut());
        }
        web
    };
    super::view::reset_parked(id);
    parent.addSubview(&web);
    let page = Page { url: url.clone(), loading: true, ..Page::default() };
    STATE.with_borrow_mut(|s| {
        s.pages.insert(
            id.to_owned(),
            Wk {
                // FORK(browser-profiles): opened while its profile signs out, it waits too.
                blank: if !agent_profile && super::webkit_profiles::signing_out(named) { Blank::Held } else { Blank::No },
                ..Wk::new(generation, web.clone(), delegate, agent_profile, page.clone(), allowed_local_pdf.clone())
            },
        )
    });
    send(Event::Page { browser: id.to_owned(), page });
    if !agent_profile {
        super::webkit_extensions::did_open_tab(mtm, id, &web);
    }
    tracing::info!("browser: creating {id} at {}{} (WebKit)", agent::loggable(&url), if agent_profile { " (agent profile)" } else if named.is_some() { " (named profile)" } else { "" }, id = super::log_safe(id));
    if let Some(pdf_path) = allowed_local_pdf {
        if let Err(e) = load_local_pdf_url(&web, &pdf_path) {
            tracing::warn!("browser: {} failed to load local PDF: {e}", super::log_safe(id));
        }
    } else if let Some(r) = request(&url) {
        load(id, generation, &web, r);
    }
}

/// Loads `r` in the page once its store's saved sign-ins are back
/// (webkit_cookies.rs) and, in a person's page, the extensions have started
/// (`webkit_extensions::when_started`). Loads that wait run in the order they
/// were asked for, unless the page went somewhere else meanwhile (`overtake`).
fn load(id: &str, generation: u64, web: &WKWebView, r: Retained<NSURLRequest>) {
    let id = id.to_owned();
    // SAFETY: a main-thread read of a live view.
    let store = unsafe { web.configuration().websiteDataStore() };
    let overtaken = |id: &str| STATE.with_borrow(|s| s.pages.get(id).map(|p| p.overtaken));
    let asked = overtaken(&id);
    super::webkit_cookies::when_ready(web.mtm(), &store, move || {
        let agent_profile = STATE.with_borrow(|s| s.pages.get(&id).is_none_or(|p| p.agent_profile));
        let go = move || {
            // None: closed or reopened while it waited.
            if let Some(web) = current(&id, generation).filter(|_| overtaken(&id) == asked) {
                // SAFETY: a main-thread call on a live view.
                unsafe { web.loadRequest(&r) };
            }
        };
        if agent_profile { go() } else { super::webkit_extensions::when_started(go) }
    });
}

/// Page `id` goes somewhere without `load`: one still waiting there won't run.
fn overtake(id: &str) {
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.pages.get_mut(id) {
            p.overtaken += 1;
        }
    });
}

/// Ids kept ready: this many links can open pages at once.
const CHILD_IDS: usize = 3;
/// Pages opened by links and still live, in every pane. A page can open one that
/// opens one, with no click.
const CHILDREN_MAX: usize = 50;

/// Whether to issue one more id for the pages links open. WebKit wants the new view before the
/// window can be asked for one.
/// One a block has come with since (`taken`), from a layout read later, is let go.
pub fn needs_child_id(taken: &[&str]) -> bool {
    STATE.with_borrow_mut(|s| {
        s.child_ids.retain(|id| !taken.contains(&id.as_str()));
        s.child_ids.len() < CHILD_IDS
    })
}

pub fn set_child_id(id: String) {
    STATE.with_borrow_mut(|s| s.child_ids.push(id));
}

/// Puts a page made by `new_child` in its pane; false when `id` isn't one.
fn place_child(mtm: MainThreadMarker, id: &str, parent: &Retained<NSView>) -> bool {
    let child = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id).filter(|p| p.child)?;
        p.child = false;
        Some((p.web.clone(), p.page.clone()))
    });
    let Some((web, page)) = child else { return false };
    super::view::reset_parked(id);
    web.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), parent.bounds().size));
    parent.addSubview(&web);
    send(Event::Page { browser: id.to_owned(), page });
    super::webkit_extensions::did_open_tab(mtm, id, &web);
    tracing::info!("browser: {} opened from a link", super::log_safe(id));
    true
}

/// Whether nothing has come from a link's address yet (`Page::unseen`).
pub fn unseen(id: &str) -> bool {
    STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.page.unseen))
}

/// Drops a page the window found no place for.
pub fn drop_child(id: &str) {
    if STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.child)) {
        close(id);
    }
}

/// A person's page for a link that opens in a new tab, made as WebKit asks: with
/// its configuration, so `window.opener`, the session and the referrer hold. It
/// has its delegate from the start, so its first load passes the same gates as
/// any other. None when there is no id to give it, or links have opened too many.
fn new_child(opener: &str, config: &WKWebViewConfiguration, url: &str) -> Option<Retained<WKWebView>> {
    let mtm = mtm().ok()?;
    if STATE.with_borrow(|s| s.pages.values().filter(|p| p.opener.is_some()).count()) >= CHILDREN_MAX {
        tracing::warn!("browser: {} opened a page past the {CHILDREN_MAX} open from links", super::log_safe(opener));
        let now = Instant::now();
        if STATE.with_borrow_mut(|s| {
            let tell = s.told_too_many.is_none_or(|at| now.duration_since(at) > Duration::from_secs(30));
            if tell {
                s.told_too_many = Some(now);
            }
            tell
        }) {
            send(Event::Notice {
                browser: opener.to_owned(),
                title: "Too many pages open".into(),
                body: format!("Links have opened {CHILDREN_MAX} pages. Close some to open more."),
                error: true,
            });
        }
        return None;
    }
    let (id, generation) = STATE.with_borrow_mut(|s| {
        if s.down {
            return None;
        }
        let id = s.child_ids.pop().filter(|id| !s.pages.contains_key(id))?;
        s.next_generation += 1;
        Some((id, s.next_generation))
    })
    .or_else(|| {
        tracing::warn!("browser: {} opened too many pages at once; this one is dropped", super::log_safe(opener));
        None
    })?;
    let delegate = Delegate::new(mtm, &id, generation, false);
    // SAFETY: main-thread constructors and calls, as in `open`; the delegate
    // lives in STATE beside the view until `close` detaches it.
    let web = unsafe {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0));
        let web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), frame, config);
        web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        web.setUIDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        for key in OBSERVED {
            web.addObserver_forKeyPath_options_context(&delegate, &ns(key), NSKeyValueObservingOptions::New, std::ptr::null_mut());
        }
        web
    };
    let page = Page { url: url.to_owned(), loading: true, unseen: true, ..Page::default() };
    STATE.with_borrow_mut(|s| s.pages.insert(id.clone(), Wk { child: true, opener: Some(opener.to_owned()), ..Wk::new(generation, web.clone(), delegate, false, page, None) }));
    send(Event::Child { browser: id, opener: opener.to_owned(), url: url.to_owned() });
    Some(web)
}

/// An agent drives its page while the person works elsewhere, so the page
/// should not report `document.hidden` just because the window is covered:
/// sites such as X then freeze their controls and refuse every click
/// (CAM-3207). WebKit's window-occlusion detection is turned off for
/// agent-profile pages (`_setWindowOcclusionDetectionEnabled:`, WebKit SPI,
/// checked with `respondsToSelector:` so a WebKit without it only logs). It
/// covers occlusion only: a minimized window, a hidden app or a block that
/// isn't shown still reads hidden, and keyboard focus is a separate matter.
fn keep_visible_when_covered(id: &str, web: &WKWebView) {
    // SAFETY: a main-thread message to a live view, sent only when it answers it.
    let supported: bool = unsafe { msg_send![web, respondsToSelector: sel!(_setWindowOcclusionDetectionEnabled:)] };
    if supported {
        // SAFETY: as above; per WebKit's private header the selector takes one BOOL
        // and returns nothing (not pinned by a test).
        let _: () = unsafe { msg_send![web, _setWindowOcclusionDetectionEnabled: false] };
        tracing::debug!("browser: {id} stays visible to its page while covered (agent profile)", id = super::log_safe(id));
    } else {
        tracing::warn!("browser: this WebKit can't keep {id} visible while covered; agent clicks may need the pane focused", id = super::log_safe(id));
    }
}

/// Closes browser `id`'s page and detaches everything that points at it.
pub fn close(id: &str) {
    let (wk, downloads, popups) = STATE.with_borrow_mut(|s| {
        s.kvo.remove(id);
        let wk = s.pages.remove(id);
        let mut cancelled = Vec::new();
        let mut i = 0;
        while i < s.downloads.len() {
            if s.downloads[i].page_id == id {
                cancelled.push(s.downloads.remove(i));
            } else {
                i += 1;
            }
        }
        let mut closing_popups = Vec::new();
        let mut j = 0;
        while j < s.popups.len() {
            if s.popups[j].parent_id == id {
                closing_popups.push(s.popups.remove(j));
            } else {
                j += 1;
            }
        }
        (wk, cancelled, closing_popups)
    });
    for dl in downloads {
        // SAFETY: main-thread cancellation of an in-flight download for a closing page.
        unsafe { dl.download.cancel(None) };
    }
    for popup in popups {
        detach_and_close_popup(popup, true);
    }
    let Some(wk) = wk else { return };
    if !wk.agent_profile && !wk.child {
        super::webkit_extensions::did_close_tab(id);
    }
    let (web, delegate, agent_profile) = (wk.web, wk.delegate, wk.agent_profile);
    // SAFETY: main-thread calls on a live view; the observers were added in `open`.
    unsafe {
        for key in OBSERVED {
            web.removeObserver_forKeyPath(&delegate, &ns(key));
        }
        web.setNavigationDelegate(None);
        web.setUIDelegate(None);
        // A page opened from a link shares its opener's controller; only an agent
        // test browser, which opens none, has handlers on it.
        if agent_profile {
            web.configuration().userContentController().removeAllScriptMessageHandlers();
        }
        web.stopLoading();
    }
    web.removeFromSuperview();
    tracing::info!("browser: closed {} (WebKit)", super::log_safe(id));
}

/// FORK(browser-profiles): refuses to move a page whose profile is signing out.
fn may_move(id: &str) -> Result<(), String> {
    if STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.blank == Blank::Held)) {
        return Err("this browser profile is signing out: try again in a moment".to_owned());
    }
    Ok(())
}

pub fn navigate(id: &str, url: &str) -> Result<(), String> {
    may_move(id)?;
    let (web, agent_profile, generation) = STATE
        .with_borrow(|s| s.pages.get(id).map(|p| (p.web.clone(), p.agent_profile, p.generation)))
        .ok_or_else(|| format!("browser {id} is still opening"))?;
    if agent::allowed_url(url) {
        // FORK(browser-tabs): another try of a Back or Forward that failed is that step
        // again, so the history stays as it was.
        if let Some(item) = failed_step(id, &web).filter(|_| STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.page.url == url))) {
            go_to(id, &web, &item);
            return Ok(());
        }
        STATE.with_borrow_mut(|s| {
            if let Some(p) = s.pages.get_mut(id) {
                if url.trim() == "about:blank" {
                    p.blank = Blank::No; // FORK(browser-profiles): asked for, so it is the address
                } else if p.blank == Blank::Clearing {
                    p.blank = Blank::Returning;
                }
                if p.page.url != url {
                    p.heading = None; // not another try of the entry that failed
                }
                p.allowed_local_pdf = None;
                p.opener = None; // FORK(browser-tabs): it is the person's now, not its link's
                p.asked = Some(url.to_owned()); // FORK(browser-tabs)
                p.provisional = false;
            }
        });
        let r = request(url).ok_or("not a url WebKit can load")?;
        bound_for(id, url);
        load(id, generation, &web, r);
        return Ok(());
    }
    // FORK(browser): person-profile panes may navigate to one verified single-file local PDF.
    if let Some(pdf_path) = super::pdf::allow_local_pdf_open(url, agent_profile) {
        STATE.with_borrow_mut(|s| {
            if let Some(p) = s.pages.get_mut(id) {
                p.allowed_local_pdf = Some(pdf_path.clone());
                p.heading = None;
                if p.blank == Blank::Clearing {
                    p.blank = Blank::Returning;
                }
            }
        });
        bound_for(id, url);
        overtake(id);
        return load_local_pdf_url(&web, &pdf_path);
    }
    tracing::warn!("browser: {id} not sent to {}: only http, https and about:blank pages open", agent::loggable(url), id = super::log_safe(id));
    Err(format!("only http, https and about:blank pages open, not {}", agent::loggable(url)))
}

/// A load of `url` failed over a page. The page goes, for a blank one, and the
/// pane stands at `url`, out of sight as a link's page is until something comes
/// (`Page::unseen`): so nothing of the old page can show under that address,
/// now or while a new try loads.
fn clear_failed(id: &str, generation: u64, url: &str) {
    let Some(web) = current(id, generation) else { return };
    // SAFETY: a main-thread read of a live view.
    let here = unsafe { web.backForwardList().currentItem() };
    let clear = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id)?;
        let there = !matches!(p.committed.as_str(), "" | BLANK);
        // The step under way may have given way to another load. A page that was
        // loading itself again: its own entry is the one that failed.
        p.heading = p.heading.take().filter(|h| item_url(h) == url).or_else(|| here.filter(|_| there && p.committed == url));
        p.blank = if there { Blank::Clearing } else { Blank::Returning };
        p.cleared = true;
        p.asked = None;
        p.provisional = false;
        Some(there)
    });
    let (back, forward) = (past(id, &web, -1).flatten().is_some(), past(id, &web, 1).flatten().is_some());
    changed(id, |p| *p = Page { url: url.to_owned(), title: String::new(), loading: false, unseen: true, can_go_back: back, can_go_forward: forward, ..p.clone() });
    if clear == Some(true)
        && let Some(blank) = request(BLANK)
    {
        overtake(id);
        // SAFETY: a main-thread call on a live view.
        unsafe { web.loadRequest(&blank) };
    }
}

/// The pane of a blank page names the address it now loads, not the one that failed,
/// and the view stays out of sight until that comes.
fn bound_for(id: &str, url: &str) {
    if STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.blank == Blank::Returning)) {
        changed(id, |p| *p = Page { url: url.to_owned(), title: String::new(), loading: true, unseen: true, ..p.clone() });
    }
}

fn item_url(item: &WKBackForwardListItem) -> String {
    // SAFETY: a main-thread read of a live object.
    unsafe { item.URL() }.absoluteString().map(|u| u.to_string()).unwrap_or_default()
}

/// Where in the history the entry is that failed to load, while the pane says so:
/// 0 is WebKit's current entry.
fn failed_at(id: &str, web: &WKWebView) -> Option<isize> {
    let heading = STATE.with_borrow(|s| s.pages.get(id).filter(|p| p.blank != Blank::No)?.heading.clone())?;
    // SAFETY: main-thread reads of a live view.
    let item = |i: isize| unsafe { web.backForwardList().itemAtIndex(i) };
    let same = |i: &isize| item(*i).is_some_and(|it| it == heading);
    let there = |i: &isize| item(*i).is_some();
    (0..).take_while(there).find(same).or_else(|| (1..).map(|i: isize| -i).take_while(there).find(same))
}

/// Whether the page a load failed over is still there: the blank one that takes
/// its place hasn't come, so WebKit's current entry is still that page.
fn clearing(id: &str) -> bool {
    STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.blank == Blank::Clearing))
}

/// The entry a Back or Forward failed to load, while the pane says so. None for a
/// page that failed to load itself again: its entry is the last one, and going to
/// it could bring the old page back from WebKit's cache.
fn failed_step(id: &str, web: &WKWebView) -> Option<Retained<WKBackForwardListItem>> {
    let last = if clearing(id) { 0 } else { -1 };
    let at = failed_at(id, web).filter(|at| *at != last)?;
    // SAFETY: a main-thread read of a live view.
    unsafe { web.backForwardList().itemAtIndex(at) }
}

/// Where Back (`step` -1) or Forward (1) goes from a load that failed, or over the
/// blank page it left (`registry::past_failed`); Some(None): nowhere. None: neither
/// is in the way, and WebKit's own step is right (it also passes the entries a page
/// added by script to keep people from leaving).
fn past(id: &str, web: &WKWebView, step: isize) -> Option<Option<Retained<WKBackForwardListItem>>> {
    let (blank, here) = STATE.with_borrow(|s| {
        let p = s.pages.get(id).filter(|p| p.cleared)?;
        Some((p.blank, if p.blank == Blank::No { p.committed.clone() } else { String::new() }))
    })?;
    // SAFETY: main-thread reads of a live view.
    let item = |i: isize| unsafe { web.backForwardList().itemAtIndex(i) };
    let url = |i| item(i).map(|it| item_url(&it));
    if blank == Blank::No && url(step).is_none_or(|u| u != BLANK) {
        return None;
    }
    let clearing = blank == Blank::Clearing;
    // The entry that failed is where the pane stands. A page about to go is the one before it,
    // and what was after that goes with it.
    let from = failed_at(id, web).unwrap_or(if clearing { 1 } else { 0 });
    Some(super::registry::past_failed(url, from, step, &here).filter(|i| !clearing || *i <= 0).and_then(item))
}

fn go_to(id: &str, web: &WKWebView, item: &Retained<WKBackForwardListItem>) {
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.pages.get_mut(id) {
            p.heading = Some(item.clone());
            if p.blank == Blank::Clearing {
                p.blank = Blank::Returning;
            }
        }
    });
    bound_for(id, &item_url(item));
    overtake(id);
    // SAFETY: a main-thread call on a live view.
    drop(unsafe { web.goToBackForwardListItem(item) });
}

/// -1 back, 1 forward.
pub fn history(id: &str, step: i32) -> Result<(), String> {
    may_move(id)?;
    let web = need(id)?;
    // FORK(browser-tabs): past the blank page a failed load left.
    if let Some(to) = past(id, &web, step as isize) {
        let item = to.ok_or_else(|| format!("browser {id} has nothing to go {} to", if step < 0 { "back" } else { "forward" }))?;
        go_to(id, &web, &item);
        return Ok(());
    }
    // SAFETY: main-thread calls on a live view.
    unsafe {
        let item = if step < 0 { web.backForwardList().backItem() } else { web.backForwardList().forwardItem() };
        match step {
            -1 if web.canGoBack() => drop(web.goBack()),
            1 if web.canGoForward() => drop(web.goForward()),
            -1 => return Err(format!("browser {id} has nothing to go back to")),
            _ => return Err(format!("browser {id} has nothing to go forward to")),
        }
        STATE.with_borrow_mut(|s| {
            if let Some(p) = s.pages.get_mut(id) {
                p.heading = item;
            }
        });
    }
    Ok(())
}

pub fn reload(id: &str) -> Result<(), String> {
    // FORK(browser-profiles): after a sign-out whose load failed, the address and not the blank page.
    if let Some(url) = STATE.with_borrow(|s| s.pages.get(id).filter(|p| matches!(p.blank, Blank::Returning | Blank::Clearing)).map(|p| p.page.url.clone())) {
        return navigate(id, &url);
    }
    may_move(id)?;
    // SAFETY: a main-thread call on a live view.
    drop(unsafe { need(id)?.reload() });
    Ok(())
}

/// Native find-in-page (`WKWebView.findString:withConfiguration:completionHandler:`).
/// When `clear` is true or `query` is empty, clears the current selection/highlight.
pub fn find(id: &str, query: &str, backwards: bool, case_sensitive: bool, clear: bool) -> Result<(), String> {
    let web = need(id)?;
    let mtm = mtm()?;
    if clear || query.is_empty() {
        // SAFETY: a main-thread call on a live view.
        unsafe { web.evaluateJavaScript_completionHandler(&ns("window.getSelection()?.removeAllRanges()"), None) };
        return Ok(());
    }
    // SAFETY: main-thread WebKit constructor and setters on a live view.
    unsafe {
        let config = WKFindConfiguration::new(mtm);
        config.setBackwards(backwards);
        config.setCaseSensitive(case_sensitive);
        config.setWraps(true);
        let done = RcBlock::new(|_result: NonNull<WKFindResult>| {});
        web.findString_withConfiguration_completionHandler(&ns(query), Some(&config), &done);
    }
    Ok(())
}

/// Invokes a loaded WebExtension's toolbar action on a person-profile page.
/// Agent-profile pages fail closed.
pub fn extension_action(id: &str, extension: Option<&str>) -> Result<Value, String> {
    let agent_profile = STATE
        .with_borrow(|s| s.pages.get(id).map(|p| p.agent_profile))
        .ok_or_else(|| format!("browser {id} is still opening"))?;
    if agent_profile {
        return Err("browser extensions are disabled on the agent profile".to_owned());
    }
    super::webkit_extensions::perform_action(id, extension)
}

/// Opens the native macOS print dialog for a person-profile page.
/// Agent-profile pages fail closed with zero UI.
pub fn print(id: &str) -> Result<(), String> {
    let (web, agent_profile) = STATE
        .with_borrow(|s| s.pages.get(id).map(|p| (p.web.clone(), p.agent_profile)))
        .ok_or_else(|| format!("browser {id} is still opening"))?;
    if !webkit_helpers::allow_person_capability(agent_profile) {
        return Err("browser.print is disabled on the agent profile".to_owned());
    }
    let _mtm = mtm()?;
    let print_info = NSPrintInfo::sharedPrintInfo();
    // SAFETY: main-thread WebKit print operation creation on a live WKWebView.
    let op = unsafe { web.printOperationWithPrintInfo(&print_info) };
    if let Some(window) = web.window() {
        // SAFETY: main-thread sheet presentation on the host window; delegate/selector/context are null.
        unsafe {
            op.runOperationModalForWindow_delegate_didRunSelector_contextInfo(&window, None, None, std::ptr::null_mut());
        }
    } else {
        let _ = op.runOperation();
    }
    Ok(())
}

/// Converts the page to markdown in the isolated world (`markdown.js`); the
/// answer comes back as `Event::Markdown`. The page can't see the converter
/// or its answer.
pub fn markdown(id: &str, scope: super::markdown::Scope) -> Result<(), String> {
    let web = need(id)?;
    let mtm = mtm()?;
    // The main scope runs Defuddle, which changes prototypes as it goes: it gets
    // a world of its own, away from the agent runtime in `WORLD`.
    let world = if world_name(scope) == MARKDOWN_WORLD { markdown_world(mtm) } else { isolated_world(mtm) };
    let browser = id.to_owned();
    call_js(&web, &super::markdown::script(scope), &world, move |answer| send(Event::Markdown { browser, answer }));
    Ok(())
}

/// Makes the page inspectable from Safari's Develop menu, or not (None
/// toggles). WebKit's inspector opens in Safari, not in Herdr: the window
/// shows `DEVTOOLS_NOTE`. No port: Safari reaches the view through the OS.
pub fn devtools(id: &str, open: Option<bool>) -> Result<bool, String> {
    let web = need(id)?;
    // SAFETY: main-thread calls on a live view (macOS 13.3 and later).
    let want = open.unwrap_or(!unsafe { web.isInspectable() });
    unsafe { web.setInspectable(want) };
    tracing::info!("browser: {} is {}inspectable from Safari's Develop menu", super::log_safe(id), if want { "" } else { "no longer " });
    Ok(want)
}

/// The page's zoom in percent (WebKit's `pageZoom`, kept per pane).
pub fn zoom(id: &str) -> Result<f64, String> {
    // SAFETY: a main-thread read on a live view.
    Ok(unsafe { need(id)?.pageZoom() } * 100.0)
}

pub fn set_zoom(id: &str, percent: f64) -> Result<f64, String> {
    let web = need(id)?;
    // SAFETY: a main-thread call on a live view.
    unsafe { web.setPageZoom(percent / 100.0) };
    let now = unsafe { web.pageZoom() } * 100.0;
    changed(id, |p| p.zoom = now);
    // A viewport keeps its CSS size at the new zoom.
    place_page(id);
    Ok(now)
}

/// The page lays out at the viewport's size in CSS pixels, top-centred in
/// its block and cut off where the block ends (None: it fills its block
/// again; `translate::page_frame`). Size only: WebKit has no public
/// pixel-ratio, mobile or touch emulation.
pub fn set_viewport(id: &str, viewport: Option<Viewport>) -> Result<(), String> {
    need(id)?;
    let viewport = viewport.map(super::emulate::size_only);
    let size = viewport.as_ref().map(|v| (f64::from(v.width), f64::from(v.height)));
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.pages.get_mut(id) {
            p.size = size;
        }
    });
    tracing::info!("browser: {} viewport {} (size only on WebKit)", super::log_safe(id), size.map_or_else(|| "fit".to_owned(), |(w, h)| format!("{w}x{h}")));
    changed(id, |p| p.viewport = viewport);
    place_page(id);
    Ok(())
}

/// The block shows `id`'s container at `size` this frame (view.rs). GPUI
/// sizes the container itself, after the frame, so the page goes by `size`.
pub fn fit(id: &str, size: NSSize, resized: bool) {
    if !resized
        && STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.last_fit_room == Some(size)))
    {
        return;
    }
    place_page_in(id, Some(size));
}

/// Puts the page in its container: filling it, or at its viewport's size.
fn place_page(id: &str) {
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.pages.get_mut(id) {
            p.last_fit_room = None;
        }
    });
    place_page_in(id, None);
}

/// `place_page` in a container of `room` (None: the container's size now).
fn place_page_in(id: &str, room: Option<NSSize>) {
    let Some((web, size, growing)) = STATE.with_borrow(|s| s.pages.get(id).map(|p| (p.web.clone(), p.size, p.growing))) else { return };
    if growing {
        return;
    }
    // SAFETY: main-thread reads of the view tree.
    let Some(parent) = (unsafe { web.superview() }) else { return };
    let parked = super::view::is_parked(id);
    let room = if parked {
        room.or_else(|| super::view::container_size(id)).unwrap_or_else(|| parent.bounds().size)
    } else {
        room.unwrap_or_else(|| parent.bounds().size)
    };
    // SAFETY: a main-thread read of a live view.
    let zoom = unsafe { web.pageZoom() };
    if !parked && size.is_some() && !clips(&parent) {
        set_clips(&parent);
    }
    let (x, y, w, h) = translate::page_frame((room.width, room.height), size, zoom);
    let origin = if parked { NSPoint::new(0.0, 0.0) } else { NSPoint::new(x, y) };
    let frame = NSRect::new(origin, NSSize::new(w, h));
    let had = web.frame();
    if had.origin != frame.origin || had.size != frame.size {
        if parked {
            super::view::ensure_host_size(frame.size);
        }
        web.setFrame(frame);
    }
    STATE.with_borrow_mut(|s| {
        if let Some(p) = s.pages.get_mut(id) {
            p.last_fit_room = Some(room);
        }
    });
}

fn clips(view: &NSView) -> bool {
    // SAFETY: `clipsToBounds` exists on every macOS WebKit's engine runs on
    // here (public since 14, there since 10.9); checked first anyway.
    let responds: bool = unsafe { msg_send![view, respondsToSelector: sel!(clipsToBounds)] };
    responds && unsafe { msg_send![view, clipsToBounds] }
}

fn set_clips(view: &NSView) {
    // SAFETY: as `clips`.
    if unsafe { msg_send![view, respondsToSelector: sel!(setClipsToBounds:)] } {
        let _: () = unsafe { msg_send![view, setClipsToBounds: true] };
    }
}

/// An agent's connection to `id` ended: clear every agent-side override in place
/// (custom user agent, emulated viewport, pressed mouse buttons, pending navigate waiters,
/// and isolated-world object handles) WITHOUT destroying or reloading the `WKWebView`, so
/// live DOM state, forms, and open chats survive agent disconnects (herdr-app#231).
pub fn agent_gone(id: &str) {
    let Some((web, generation, had_viewport)) = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id)?;
        p.buttons_down = false;
        p.waiting.clear();
        let had_viewport = p.size.take().is_some() || p.page.viewport.take().is_some();
        Some((p.web.clone(), p.generation, had_viewport))
    }) else {
        return;
    };
    tracing::info!(
        "browser: {id}'s agent session ended; resetting agent overrides in place without reloading",
        id = super::log_safe(id)
    );
    // SAFETY: main-thread call on a live view; clears any Emulation.setUserAgentOverride.
    unsafe { web.setCustomUserAgent(None) };
    user_agent(id, generation, &web);
    if had_viewport {
        changed(id, |p| p.viewport = None);
        place_page(id);
    }
    in_world(&web, "releaseObjectGroup", &json!({}), |_| {});
}

/// Records a page change and tells the window only when a field actually changed.
fn changed(id: &str, change: impl FnOnce(&mut Page)) {
    let page = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id)?;
        let before = p.page.clone();
        change(&mut p.page);
        (p.page != before).then(|| p.page.clone())
    });
    if let Some(page) = page {
        send(Event::Page { browser: id.to_owned(), page });
    }
}

/// Coalesces bursts of KVO property updates per browser per main-run-loop tick.
fn schedule_refresh(id: &str, generation: u64) {
    let schedule = STATE.with_borrow_mut(|s| {
        if s.pages.get(id).is_none_or(|p| p.generation != generation || p.blank != Blank::No) {
            return false;
        }
        s.kvo.mark_dirty(id, generation)
    });
    if schedule {
        let fg = STATE.with_borrow(|s| s.fg.clone());
        if let Some(fg) = fg {
            fg.spawn(async move {
                flush_pending_refreshes();
            })
            .detach();
        } else {
            flush_pending_refreshes();
        }
    }
}

fn flush_pending_refreshes() {
    let batch = STATE.with_borrow_mut(|s| s.kvo.take_all());
    for (id, generation) in batch {
        refresh(&id, generation);
    }
}

/// The view's title, url, loading and history state, read again (KVO said one changed).
fn refresh(id: &str, generation: u64) {
    let Some(web) = current(id, generation) else { return };
    if STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.blank != Blank::No)) {
        return; // FORK(browser-profiles): the blank page is not the pane's address
    }
    // SAFETY: main-thread reads of a live view.
    let (title, url, loading, back, forward, zoom) = unsafe {
        (
            web.title().map(|t| t.to_string()).unwrap_or_default(),
            web.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()),
            web.isLoading(),
            web.canGoBack(),
            web.canGoForward(),
            web.pageZoom() * 100.0,
        )
    };
    // FORK(browser-tabs): not to the blank page a failed load left.
    let (back, forward) = (past(id, &web, -1).map_or(back, |to| to.is_some()), past(id, &web, 1).map_or(forward, |to| to.is_some()));
    // The view gives the address it is loading. Over a page still there, that could name
    // a site that never answers, with the page's words under that name: until a page
    // comes, only the site the person asked for shows early.
    let url = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id)?;
        if !loading {
            p.provisional = false;
            p.asked = None;
            p.committed = url.clone().unwrap_or_default();
        }
        let site = |u: &str| super::agent::site(u);
        // A page that changes its own address while it still loads.
        if let Some(u) = url.as_ref().filter(|u| !p.provisional && site(u) == site(&p.committed)) {
            p.committed.clone_from(u);
        }
        let early = p.provisional && p.came_up && !p.agent_profile && !p.committed.is_empty();
        if early && url.as_deref().zip(p.asked.as_deref()).is_none_or(|(to, asked)| site(to) != site(asked)) { Some(p.committed.clone()) } else { url }
    });
    let moved = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| url.as_ref().is_some_and(|u| *u != p.page.url)));
    if moved && let Some(u) = &url {
        proxy::set_url(id, u);
    }
    changed(id, |p| {
        // A page yet to come up has no title of its own.
        p.title = if p.unseen { String::new() } else { title };
        if let Some(u) = url {
            p.url = u;
        }
        p.loading = loading;
        p.can_go_back = back;
        p.can_go_forward = forward;
        p.zoom = zoom;
    });
}

// ---- agents: one allowed CDP message --------------------------------------------------

/// One DevTools message (JSON, already allowed by the proxy) for `id`'s
/// page: answered now or when WebKit is done. False: no page now.
pub fn send_devtools(id: &str, message: &[u8]) -> bool {
    let Some((web, generation)) = STATE.with_borrow(|s| s.pages.get(id).map(|p| (p.web.clone(), p.generation))) else { return false };
    let Ok(Value::Object(msg)) = serde_json::from_slice::<Value>(message) else { return true };
    let Some(pid) = msg.get("id").and_then(Value::as_i64) else { return true };
    let method = msg.get("method").and_then(Value::as_str).unwrap_or_default();
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let step = STATE.with_borrow(|s| {
        let p = s.pages.get(id)?;
        let ctx = translate::Ctx { url: &p.page.url, loader: p.loader, user_agent: &p.user_agent, buttons_down: p.buttons_down };
        Some(translate::plan(method, &params, &ctx))
    });
    let Some(step) = step else { return false };
    run(id, generation, &web, pid, step, &params);
    true
}

fn reply(id: &str, pid: i64, result: Result<Value, String>) {
    proxy::from_page_value(id, translate::answer(pid, result));
}

fn emit(id: &str, event: &Value) {
    proxy::from_page_value(id, event.clone());
}

fn hidden_pane_error(id: &str) -> String {
    format!(
        "browser {} is in a hidden tab or window and is not drawing: show its tab (or check `visible` in `herdr-app ls`) before sending input or taking screenshots",
        super::log_safe(id)
    )
}

fn is_web_hidden(id: &str, web: &WKWebView) -> bool {
    if web.isHiddenOrHasHiddenAncestor() {
        return true;
    }
    let Some(window) = web.window() else {
        return true;
    };
    if window.isMiniaturized() || !window.isVisible() {
        return true;
    }
    !super::view::container_window_visible_if_parked(id)
}

fn hidden_error_for_step(id: &str, web: &WKWebView, step: &Step) -> Option<String> {
    if matches!(step, Step::Screenshot(_) | Step::Mouse(_) | Step::Key(_) | Step::InsertText(_)) && is_web_hidden(id, web) {
        Some(hidden_pane_error(id))
    } else {
        None
    }
}

fn run(id: &str, generation: u64, web: &WKWebView, pid: i64, step: Step, params: &Value) {
    let owned = id.to_owned();
    let done = move |r: Result<Value, String>| reply(&owned, pid, r);
    if let Some(err) = hidden_error_for_step(id, web, &step) {
        return done(Err(err));
    }
    // A script's answer counts only if the document it ran in is still the
    // page's: a navigation commits a new one (`loader`), and the old one's
    // answer would describe a page the agent can no longer see.
    let document = loader(id, generation);
    let owned = id.to_owned();
    let same_document = move |r: Result<Value, String>| match document {
        Some(d) if loader(&owned, generation) == Some(d) => r,
        _ => Err(NAVIGATED.to_owned()),
    };
    match step {
        Step::Reply(v) => done(Ok(v)),
        Step::Fail(e) => done(Err(e)),
        Step::World(op @ ("evaluate" | "callFunctionOn")) => world_code(web, op, params, move |r| done(same_document(r))),
        // Actions that answer `{}` (and releases) keep their answer: only a
        // value read from the old document is stale.
        Step::World(op @ ("wheel" | "focus" | "scrollIntoViewIfNeeded" | "releaseObject" | "releaseObjectGroup")) => in_world(web, op, params, done),
        Step::World(op) => in_world(web, op, params, move |r| done(same_document(r))),
        Step::AxTree => in_world(web, "getFullAXTree", params, move |r| done(same_document(r).and_then(|raw| translate::ax_tree(&raw)))),
        Step::PageEval => page_eval(web, params, move |r| done(same_document(r))),
        Step::FrameTree(main) => ask_frames(web, "frames", move |r| done(Ok(translate::frame_tree(main, same_document(r).ok().as_ref())))),
        Step::Contexts => {
            let owned = id.to_owned();
            ask_frames(web, "contexts", move |r| {
                let r = same_document(r).ok();
                let page = STATE.with_borrow(|s| s.pages.get(&owned).filter(|p| p.generation == generation).map(|p| (p.page.url.clone(), p.loader)));
                if let Some((url, loader)) = page {
                    for e in translate::contexts(&url, loader, r.as_ref()) {
                        emit(&owned, &e);
                    }
                }
                done(Ok(json!({})));
            });
        }
        Step::Navigate(url) => {
            let Some(r) = request(&url).filter(|_| agent::allowed_url(&url)) else {
                return done(Err(format!("only http, https and about:blank pages open, not {}", agent::loggable(&url))));
            };
            STATE.with_borrow_mut(|s| {
                if let Some(p) = s.pages.get_mut(id) {
                    p.allowed_local_pdf = None;
                    p.waiting.push(pid);
                }
            });
            load(id, generation, &web, r);
            let owned = id.to_owned();
            after(NAVIGATE_WAIT, move || answer_navigations(&owned, generation, Some(pid), None));
        }
        Step::Reload => {
            // Answered at once: agent-browser waits for the load event itself.
            // SAFETY: a main-thread call on a live view.
            drop(unsafe { web.reload() });
            done(Ok(json!({})));
        }
        Step::Mouse(m) => {
            let r = mouse(web, &m);
            let down = match m.kind {
                MouseKind::Down => Some(true),
                MouseKind::Up => Some(false),
                _ => None,
            };
            if let Some(down) = down {
                STATE.with_borrow_mut(|s| s.pages.get_mut(id).map(|p| p.buttons_down = down));
            }
            done(r.map(|()| json!({})));
        }
        Step::Key(k) => done(key(web, &k).map(|()| json!({}))),
        Step::InsertText(text) => {
            // SAFETY: NSResponder's `insertText:`, which WKWebView implements, on the main thread.
            let _: () = unsafe { msg_send![web, insertText: &*ns(&text)] };
            done(Ok(json!({})));
        }
        Step::Screenshot(shot) => screenshot(id, web, shot, done),
        Step::Viewport(size) => {
            let v = size.map(|(width, height)| Viewport { width, height, mobile: false, scale_factor: 0.0, preset: None });
            done(set_viewport(id, v).map(|()| json!({})));
        }
        Step::UserAgent(ua) => {
            // SAFETY: a main-thread call on a live view.
            unsafe { web.setCustomUserAgent(ua.as_deref().map(ns).as_deref()) };
            done(Ok(json!({})));
        }
    }
}

/// What a script call answers when the page committed a navigation (or was
/// reopened) before the script finished: CDP's own message for it.
const NAVIGATED: &str = "Inspected target navigated or closed";

/// The committed-navigation count of `id`'s page, if it is open and still `generation`.
fn loader(id: &str, generation: u64) -> Option<u64> {
    STATE.with_borrow(|s| s.pages.get(id).filter(|p| p.generation == generation).map(|p| p.loader))
}

/// Answers `Page.navigate` requests waiting on `id`: `only` that one (its
/// wait ran out), or all of them (the load ended, with `error` if it failed).
fn answer_navigations(id: &str, generation: u64, only: Option<i64>, error: Option<&str>) {
    let taken = STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id).filter(|p| p.generation == generation)?;
        let taken: Vec<i64> = match only {
            Some(pid) => p.waiting.iter().position(|w| *w == pid).map(|i| vec![p.waiting.remove(i)]).unwrap_or_default(),
            None => std::mem::take(&mut p.waiting),
        };
        Some((taken, p.loader))
    });
    let Some((taken, loader)) = taken else { return };
    for pid in taken {
        reply(id, pid, Ok(translate::navigated(loader, error)));
    }
}

/// WebKit's JavaScript error codes (`WKErrorDomain`).
const JS_THREW: isize = 4;
const JS_RESULT_UNSUPPORTED: isize = 5;

/// The script's own message for a JavaScript error ("SyntaxError: …"), else
/// WebKit's description.
fn js_error(e: &NSError) -> String {
    let message = e.userInfo().objectForKey(&ns("WKJavaScriptExceptionMessage"));
    message.as_deref().and_then(|m| m.downcast_ref::<NSString>()).map_or_else(|| e.localizedDescription().to_string(), |m| m.to_string())
}

/// Runs `body` (a function body; `return` gives its result) in `world`;
/// `done` gets the JSON its string result holds, or WebKit's error
/// (`js_error`: a body that didn't compile says "SyntaxError").
fn call_js(web: &WKWebView, body: &str, world: &WKContentWorld, done: impl FnOnce(Result<Value, String>) + 'static) {
    let done = Cell::new(Some(done));
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        guard::quiet("script answer", || {
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit hands the completion a valid object or null for each.
            if let Some(e) = unsafe { error.as_ref() } {
                return done(Err(js_error(e)));
            }
            let text = unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string());
            done(match text {
                Some(t) => serde_json::from_str(&t).map_err(|e| format!("the page answered with something that isn't JSON: {e}")),
                None => Ok(Value::Null),
            });
        });
    });
    // SAFETY: a main-thread call on a live view; no arguments dictionary
    // (the body carries its parameters as JSON), the main frame.
    unsafe { web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(&ns(body), None, None, world, Some(&block)) };
}

/// The isolated world, made once and kept: WebKit holds a named world only
/// while someone does, and a new one has none of the last one's script
/// state (the node ids an agent got from a snapshot).
fn isolated_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    if let Some(w) = STATE.with_borrow(|s| s.world.clone()) {
        return w;
    }
    // SAFETY: a main-thread WebKit constructor.
    let world = unsafe { WKContentWorld::worldWithName(&ns(WORLD), mtm) };
    STATE.with_borrow_mut(|s| s.world = Some(world.clone()));
    world
}

/// Which world a `browser.markdown` scope converts in: the main scope (Defuddle)
/// in its own, the others in the agent world as before.
fn world_name(scope: super::markdown::Scope) -> &'static str {
    match scope {
        super::markdown::Scope::Main => MARKDOWN_WORLD,
        super::markdown::Scope::Page | super::markdown::Scope::Selection => WORLD,
    }
}

#[cfg(test)]
mod markdown_world_tests {
    use super::super::markdown::Scope;

    #[test]
    fn defuddle_never_runs_in_the_agent_world() {
        assert_ne!(super::MARKDOWN_WORLD, super::WORLD);
        assert_eq!(super::world_name(Scope::Main), super::MARKDOWN_WORLD);
        assert_eq!(super::world_name(Scope::Page), super::WORLD);
        assert_eq!(super::world_name(Scope::Selection), super::WORLD);
    }
}

/// The main-scope markdown world (`MARKDOWN_WORLD`): cached once on `State`
/// so repeated conversions reuse the same named `WKContentWorld` handle.
fn markdown_world(mtm: MainThreadMarker) -> Retained<WKContentWorld> {
    if let Some(w) = STATE.with_borrow(|s| s.markdown_world.clone()) {
        return w;
    }
    // SAFETY: a main-thread WebKit constructor.
    let world = unsafe { WKContentWorld::worldWithName(&ns(MARKDOWN_WORLD), mtm) };
    STATE.with_borrow_mut(|s| s.markdown_world = Some(world.clone()));
    world
}

/// The isolated world's call of `__cdp[op](params, got)`. `code` (an
/// agent's, for "evaluate" and "callFunctionOn") runs first, in its context's
/// window (`translate::spliced_in`). When `include_runtime` is false
/// (the fast path: `WKUserScript` already installed `__cdp` at document start), it omits the
/// 13 KB runtime and returns `{ __missing_cdp: true }` if a pre-navigation document lacks it.
fn world_body(op: &str, params: &Value, code: Option<&str>, include_runtime: bool) -> String {
    let runtime = if include_runtime { format!("{{\n{RUNTIME}\n}}") } else { "return '{\"__missing_cdp\":true}';".to_owned() };
    let (pre, got) = match code {
        Some(code) => (format!("const {} = globalThis.__cdp.scope(__herdr_p);\n{}", translate::SCOPE, translate::spliced_in(code)), translate::GOT),
        None => (String::new(), "undefined"),
    };
    format!(
        "const __herdr_p = {params};\nif (!globalThis.__cdp) {runtime}\ntry {{ {pre}return JSON.stringify(await globalThis.__cdp[{op:?}](__herdr_p, {got})); }} catch (e) {{ return JSON.stringify({{ __error: String(e && e.message || e) }}); }}"
    )
}

/// What the helper answered: its result, or the error it reported.
fn helper_answer(v: Value) -> Result<Value, String> {
    match v.get("__error").and_then(Value::as_str) {
        Some(e) => Err(e.to_owned()),
        None => Ok(v),
    }
}

fn missing_cdp(r: &Result<Value, String>) -> bool {
    matches!(r, Ok(v) if v.get("__missing_cdp").and_then(Value::as_bool) == Some(true))
}

/// `__cdp[op](params)` in the isolated world (`world_body`), retrying once with `RUNTIME`
/// prepended if the document predates the `WKUserScript` injection.
fn in_world(web: &WKWebView, op: &'static str, params: &Value, done: impl FnOnce(Result<Value, String>) + 'static) {
    let Ok(mtm) = mtm() else { return done(Err("not on the main thread".into())) };
    let world = isolated_world(mtm);
    let body = world_body(op, params, None, false);
    let web_ref: Retained<WKWebView> = web.retain();
    let params_fallback = params.clone();
    call_js(web, &body, &world.clone(), move |r| {
        if missing_cdp(&r) {
            let fallback = world_body(op, &params_fallback, None, true);
            call_js(&web_ref, &fallback, &world, move |r| done(r.and_then(helper_answer)));
        } else {
            done(r.and_then(helper_answer));
        }
    });
}

/// How long the page has to name its frames (`ask_frames`).
const FRAMES_WAIT: Duration = Duration::from_secs(1);

/// `op` ("frames" or "contexts") in the isolated world, or an error after
/// `FRAMES_WAIT`: an agent asks for these as it attaches, and a page whose
/// script never yields must not keep it from attaching and navigating away.
fn ask_frames(web: &WKWebView, op: &'static str, done: impl FnOnce(Result<Value, String>) + 'static) {
    let done = Rc::new(Cell::new(Some(done)));
    let late = done.clone();
    in_world(web, op, &json!({}), move |r| {
        if let Some(done) = done.take() {
            done(r);
        }
    });
    after(FRAMES_WAIT, move || {
        if let Some(done) = late.take() {
            done(Err("the page is busy".into()));
        }
    });
}

/// The agent's code in `params[key]`.
fn agent_code(params: &Value, key: &str) -> Result<String, String> {
    params.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| format!("Invalid parameters: {key} must be a string"))
}

/// `Runtime.evaluate` (`op` "evaluate") or `Runtime.callFunctionOn` in the
/// isolated world: the agent's code is spliced into the call
/// (`translate::spliced_in`), so a page's CSP doesn't apply. An expression
/// that is a statement list runs as a script instead (`run_script`, by
/// value); a function that doesn't compile is CDP's exception.
fn world_code(web: &WKWebView, op: &'static str, params: &Value, done: impl FnOnce(Result<Value, String>) + 'static) {
    let Ok(mtm) = mtm() else { return done(Err("not on the main thread".into())) };
    let key = if op == "evaluate" { "expression" } else { "functionDeclaration" };
    let code = match agent_code(params, key) {
        Ok(c) => c,
        Err(e) => return done(Err(e)),
    };
    let world = isolated_world(mtm);
    let script = match translate::context(params) {
        translate::CONTEXT => code.clone(),
        frame => translate::script_in(&format!("globalThis.__cdp.scope({{ contextId: {frame} }})"), &code),
    };
    let body = world_body(op, params, Some(&code), false);
    let web_ref: Retained<WKWebView> = web.retain();
    let params_fallback = params.clone();
    call_js(web, &body, &world.clone(), move |r| match r {
        Ok(v) if v.get("__missing_cdp").and_then(Value::as_bool) == Some(true) => {
            let fallback = world_body(op, &params_fallback, Some(&code), true);
            call_js(&web_ref, &fallback, &world, move |r| done(r.and_then(helper_answer)));
        }
        Err(e) if translate::is_syntax_error(&e) && op == "evaluate" => run_script(&web_ref, &script, &world, done),
        Err(e) if translate::is_syntax_error(&e) => done(Ok(translate::thrown(&e))),
        r => done(r.and_then(helper_answer)),
    });
}

/// `Runtime.evaluate` by value, in the page's own world, as CDP's default
/// context: the agent runs script as the page. The expression is spliced
/// into the call (`translate::spliced`), so a page's CSP doesn't apply; a
/// statement list runs as a script instead (`run_script`).
fn page_eval(web: &WKWebView, params: &Value, done: impl FnOnce(Result<Value, String>) + 'static) {
    let Ok(mtm) = mtm() else { return done(Err("not on the main thread".into())) };
    let code = match agent_code(params, "expression") {
        Ok(c) => c,
        Err(e) => return done(Err(e)),
    };
    let wait = params.get("awaitPromise").and_then(Value::as_bool).unwrap_or(false);
    if translate::context(params) == translate::CONTEXT {
        return page_code(web, mtm, &translate::spliced(&code), code, wait, done);
    }
    // A frame's context: the isolated world knows which window that is.
    let web_ref: Retained<WKWebView> = web.retain();
    in_world(web, "framePath", params, move |r| {
        let window = match r.map(|raw| translate::window_at(&raw)) {
            Ok(Some(w)) => w,
            Ok(None) => return done(Err("Cannot find context with specified id".into())),
            Err(e) => return done(Err(e)),
        };
        let pre = format!("const {} = {window};\n{}", translate::SCOPE, translate::spliced_in(&code));
        page_code(&web_ref, mtm, &pre, translate::script_in(&window, &code), wait, done);
    });
}

/// `page_eval`'s call: `pre` leaves the outcome in `translate::GOT`; `script`
/// runs instead when that doesn't compile.
fn page_code(web: &WKWebView, mtm: MainThreadMarker, pre: &str, script: String, wait: bool, done: impl FnOnce(Result<Value, String>) + 'static) {
    let got = translate::GOT;
    let body = format!(
        r#"{pre}const __herdr_ser = (v) => {{ const t = typeof v; if (v === undefined) return {{ type: "undefined" }}; if (v === null) return {{ type: "object", subtype: "null", value: null }};
  if (t === "string" || t === "boolean" || t === "number") return {{ type: t, value: v }}; let value; try {{ value = JSON.parse(JSON.stringify(v)); }} catch (_) {{}} return {{ type: t === "function" ? "function" : "object", value }}; }};
try {{ if ("err" in {got}) throw {got}.err; let v = {got}.ok; if ({wait}) v = await v; return JSON.stringify({{ result: __herdr_ser(v) }}); }}
catch (e) {{ const d = e instanceof Error ? e.name + ": " + e.message : String(e); return JSON.stringify({{ result: {{ type: "object", subtype: "error", description: d }}, exceptionDetails: {{ exceptionId: 1, text: "Uncaught", lineNumber: 0, columnNumber: 0, exception: {{ type: "object", subtype: "error", description: d }} }} }}); }}"#,
    );
    // SAFETY: a main-thread WebKit constructor.
    let world = unsafe { WKContentWorld::pageWorld(mtm) };
    let web_ref: Retained<WKWebView> = web.retain();
    call_js(web, &body, &world.clone(), move |r| match r {
        Err(e) if translate::is_syntax_error(&e) => run_script(&web_ref, &script, &world, done),
        r => done(r),
    });
}

/// Runs the agent's `script` in `world` as a script, not inside a function
/// body, so a statement list gives its completion value (by value: WebKit
/// passes back only JSON-like values). WebKit compiles it itself: the
/// page's CSP doesn't apply. No `await` at its top level, as in CDP.
fn run_script(web: &WKWebView, script: &str, world: &WKContentWorld, done: impl FnOnce(Result<Value, String>) + 'static) {
    let done = Cell::new(Some(done));
    let block = RcBlock::new(move |result: *mut AnyObject, error: *mut NSError| {
        guard::quiet("isolated-world script answer", || {
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit hands the completion a valid object or null for each.
            if let Some(e) = unsafe { error.as_ref() } {
                let webkit = e.domain().to_string() == "WKErrorDomain";
                return done(match e.code() {
                    JS_THREW if webkit => Ok(translate::thrown(&js_error(e))),
                    JS_RESULT_UNSUPPORTED if webkit => Ok(translate::script_opaque()),
                    _ => Err(js_error(e)),
                });
            }
            done(Ok(match unsafe { result.as_ref() } {
                None => translate::script_result(None),
                Some(v) => to_json(v).map_or_else(translate::script_opaque, |v| translate::script_result(Some(v))),
            }));
        });
    });
    // SAFETY: a main-thread call on a live view, the main frame.
    unsafe { web.evaluateJavaScript_inFrame_inContentWorld_completionHandler(&ns(script), None, world, Some(&block)) };
}

/// A value WebKit passed back (strings, numbers, arrays, dictionaries, null)
/// as JSON; None for anything JSON can't hold (a date, NaN).
fn to_json(value: &AnyObject) -> Option<Value> {
    // In an array: `isValidJSONObject` checks the whole tree and never
    // throws, where `dataWithJSONObject` raises on what it can't write.
    let wrapped = NSArray::from_slice(&[value]);
    // SAFETY: an NSArray is a valid argument for both.
    if !unsafe { NSJSONSerialization::isValidJSONObject(&wrapped) } {
        return None;
    }
    let data = unsafe { NSJSONSerialization::dataWithJSONObject_options_error(&wrapped, NSJSONWritingOptions::empty()) }.ok()?;
    match serde_json::from_slice::<Value>(&data.to_vec()).ok()? {
        Value::Array(mut a) if a.len() == 1 => a.pop(),
        _ => None,
    }
}

fn flags(m: Mods) -> NSEventModifierFlags {
    let mut f = NSEventModifierFlags::empty();
    for (on, flag) in [(m.alt, NSEventModifierFlags::Option), (m.ctrl, NSEventModifierFlags::Control), (m.cmd, NSEventModifierFlags::Command), (m.shift, NSEventModifierFlags::Shift)] {
        if on {
            f |= flag;
        }
    }
    f
}

fn uptime() -> f64 {
    NSProcessInfo::processInfo().systemUptime()
}

/// An agent's mouse event, as an `NSEvent` sent straight to the view: the
/// page sees trusted input, and Herdr's keyboard focus doesn't move.
fn mouse(web: &WKWebView, m: &Mouse) -> Result<(), String> {
    let window = web.window().ok_or("the page isn't in a window")?;
    // CDP's CSS pixels are points times the page's zoom.
    let zoom = unsafe { web.pageZoom() };
    let (x, y) = (m.x * zoom, m.y * zoom);
    let y = if web.isFlipped() { y } else { web.bounds().size.height - y };
    let at = web.convertPoint_toView(NSPoint::new(x, y), None);
    use NSEventType as T;
    let kind = match (m.kind, m.button) {
        (MouseKind::Down, Button::Left) => T::LeftMouseDown,
        (MouseKind::Down, Button::Right) => T::RightMouseDown,
        (MouseKind::Down, Button::Other) => T::OtherMouseDown,
        (MouseKind::Up, Button::Left) => T::LeftMouseUp,
        (MouseKind::Up, Button::Right) => T::RightMouseUp,
        (MouseKind::Up, Button::Other) => T::OtherMouseUp,
        (MouseKind::Drag, Button::Right) => T::RightMouseDragged,
        (MouseKind::Drag, Button::Other) => T::OtherMouseDragged,
        (MouseKind::Drag, Button::Left) => T::LeftMouseDragged,
        (MouseKind::Move | MouseKind::Wheel, _) => T::MouseMoved,
    };
    let pressure = if matches!(m.kind, MouseKind::Down | MouseKind::Drag) { 1.0 } else { 0.0 };
    let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
        kind,
        at,
        flags(m.mods),
        uptime(),
        window.windowNumber(),
        None,
        0,
        m.clicks,
        pressure,
    )
    .ok_or("AppKit made no mouse event")?;
    match kind {
        T::LeftMouseDown => web.mouseDown(&ev),
        T::RightMouseDown => web.rightMouseDown(&ev),
        T::OtherMouseDown => web.otherMouseDown(&ev),
        T::LeftMouseUp => web.mouseUp(&ev),
        T::RightMouseUp => web.rightMouseUp(&ev),
        T::OtherMouseUp => web.otherMouseUp(&ev),
        T::LeftMouseDragged => web.mouseDragged(&ev),
        T::RightMouseDragged => web.rightMouseDragged(&ev),
        T::OtherMouseDragged => web.otherMouseDragged(&ev),
        _ => web.mouseMoved(&ev),
    }
    Ok(())
}

/// Whether `event` is an agent's key-down (`key`) on its way out of the page.
/// WebKit sends a key-down the page didn't handle (no editable focus, no
/// `preventDefault`) back through `[NSApp sendEvent:]`
/// (`WebViewImpl::doneWithKeyEvent`), to the key window's first responder:
/// Herdr's terminal, a keys.json action, the menus. view.rs's monitor drops
/// it there. CEF has no such path.
pub fn agent_event(event: &NSEvent) -> bool {
    AGENT_KEYS.with_borrow_mut(|keys| {
        keys.retain(|k| k.load().is_some());
        keys.iter().any(|k| k.load().is_some_and(|e| std::ptr::eq(&*e, event)))
    })
}

/// An agent's key event, as an `NSEvent` sent straight to the view. A
/// key-down is noted first (`agent_event`), so it can't leave the page.
fn key(web: &WKWebView, k: &Key) -> Result<(), String> {
    let window = web.window().ok_or("the page isn't in a window")?;
    let ev = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
        if k.up { NSEventType::KeyUp } else { NSEventType::KeyDown },
        NSPoint::new(0.0, 0.0),
        flags(k.mods),
        uptime(),
        window.windowNumber(),
        None,
        &ns(&k.chars),
        &ns(&k.plain),
        false,
        k.code,
    )
    .ok_or("AppKit made no key event")?;
    if k.up {
        web.keyUp(&ev);
    } else {
        AGENT_KEYS.with_borrow_mut(|keys| {
            keys.retain(|k| k.load().is_some());
            keys.push(Weak::from_retained(&ev));
        });
        web.keyDown(&ev);
    }
    Ok(())
}

/// `Page.captureScreenshot`: WebKit's snapshot of the view (a clip past the
/// visible page lays the page out taller first, then back), as base64.
fn screenshot(id: &str, web: &WKWebView, shot: Shot, done: impl FnOnce(Result<Value, String>) + 'static) {
    let Ok(mtm) = mtm() else { return done(Err("not on the main thread".into())) };
    // SAFETY: main-thread reads of a live view.
    let zoom = unsafe { web.pageZoom() };
    let view = web.bounds().size;
    if shot.too_big((view.width / zoom, view.height / zoom), zoom) {
        return done(Err("the screenshot is too large: clip it to under 32 million pixels".into()));
    }
    let restore = shot.grow_to((view.width / zoom, view.height / zoom)).map(|(w, h)| {
        STATE.with_borrow_mut(|s| s.pages.get_mut(id).map(|p| p.growing = true));
        let old = web.frame();
        let target = NSSize::new(w * zoom, h * zoom);
        if super::view::is_parked(id) {
            super::view::ensure_host_size(target);
        }
        web.setFrame(NSRect::new(old.origin, target));
        old
    });
    // SAFETY: a main-thread WebKit constructor and setters.
    let config = unsafe { WKSnapshotConfiguration::new(mtm) };
    if let Some((x, y, w, h)) = shot.clip {
        unsafe { config.setRect(NSRect::new(NSPoint::new(x * zoom, y * zoom), NSSize::new(w * zoom, h * zoom))) };
    }
    let owned = id.to_owned();
    let web_ref: Retained<WKWebView> = web.retain();
    let done = Cell::new(Some(done));
    let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        guard::quiet("snapshot taken", || {
            if restore.is_some() {
                STATE.with_borrow_mut(|s| s.pages.get_mut(&owned).map(|p| p.growing = false));
                if let Some(old) = restore {
                    web_ref.setFrame(old);
                }
                place_page(&owned);
            }
            let Some(done) = done.take() else { return };
            // SAFETY: WebKit hands the completion a valid object or null for each.
            if let Some(e) = unsafe { error.as_ref() } {
                return done(Err(format!("WebKit took no snapshot: {}", e.localizedDescription())));
            }
            let Some(image) = (unsafe { image.as_ref() }) else { return done(Err("WebKit took no snapshot".into())) };
            let Some(tiff) = image.TIFFRepresentation() else { return done(Err("the snapshot has no bitmap".into())) };
            let tiff_bytes = tiff.to_vec();
            let jpeg = shot.jpeg;
            let executors = STATE.with_borrow(|s| s.fg.clone().zip(s.bg.clone()));
            if let Some((fg, bg)) = executors {
                fg.spawn(async move {
                    let encoded = bg.spawn(async move { encode_tiff(&tiff_bytes, jpeg) }).await;
                    done(encoded.map(|data| json!({ "data": data })));
                })
                .detach();
            } else {
                done(encode_tiff(&tiff_bytes, jpeg).map(|data| json!({ "data": data })));
            }
        });
    });
    // SAFETY: a main-thread call on a live view.
    unsafe { web.takeSnapshotWithConfiguration_completionHandler(Some(&config), &block) };
}

/// Encodes raw TIFF snapshot bytes as base64 PNG (or JPEG). Safe to run on a background thread
/// so PNG/JPEG compression and base64 encoding never stall the GPUI main UI thread.
fn encode_tiff(tiff_bytes: &[u8], jpeg: bool) -> Result<String, String> {
    objc2::rc::autoreleasepool(|_| {
        let tiff = NSData::with_bytes(tiff_bytes);
        let rep = NSBitmapImageRep::imageRepWithData(&tiff).ok_or("the snapshot has no bitmap")?;
        let kind = if jpeg { NSBitmapImageFileType::JPEG } else { NSBitmapImageFileType::PNG };
        // SAFETY: an empty properties dictionary of the declared type.
        let data: Retained<NSData> = unsafe { rep.representationUsingType_properties(kind, &NSDictionary::new()) }.ok_or("the snapshot didn't encode")?;
        Ok(data.base64EncodedStringWithOptions(NSDataBase64EncodingOptions::empty()).to_string())
    })
}

// ---- WebKit's callbacks ----------------------------------------------------------------------

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    fn SecTrustEvaluateWithError(trust: *mut c_void, error: *mut *mut c_void) -> bool;
}

/// Detaches delegates from a popup window and optionally closes the `NSWindow`.
/// Always called after dropping any `STATE` borrow.
fn detach_and_close_popup(popup: PopupWindow, close_window: bool) {
    super::webkit_extensions::did_close_tab(&webkit_ext_helpers::popup_tab_id(popup.id));
    // SAFETY: main-thread teardown of a live popup NSWindow and WKWebView.
    unsafe {
        popup.window.setDelegate(None);
        popup.web.setNavigationDelegate(None);
        popup.web.setUIDelegate(None);
        popup.web.stopLoading();
    }
    if close_window {
        popup.window.close();
    }
}

/// Removes popup `popup_id` from `STATE.popups` and tears it down.
fn remove_popup(popup_id: u64, close_window: bool) {
    let popup = STATE.with_borrow_mut(|s| {
        let pos = s.popups.iter().position(|p| p.id == popup_id)?;
        Some(s.popups.remove(pos))
    });
    if let Some(popup) = popup {
        detach_and_close_popup(popup, close_window);
    }
}

/// Presents a non-blocking external application deep-link confirmation sheet on
/// a person-profile `WKWebView`. On `"Open"`, hands the URL to `NSWorkspace`.
fn prompt_external_deep_link(web: &WKWebView, scheme: &str, url: &str, log_id: &str) {
    let Ok(mtm) = mtm() else { return };
    let (title, body) = webkit_helpers::format_external_link_prompt(scheme, url);
    let alert = NSAlert::new(mtm);
    alert.setAlertStyle(NSAlertStyle::Informational);
    alert.setMessageText(&ns(&title));
    alert.setInformativeText(&ns(&body));
    // Cancel is first (default button: Return and Esc) so accidental keypresses never launch an external app.
    let cancel = alert.addButtonWithTitle(&ns("Cancel"));
    cancel.setKeyEquivalent(&ns("\r"));
    let open = alert.addButtonWithTitle(&ns("Open"));
    open.setKeyEquivalent(&ns(""));

    let url_owned = url.to_owned();
    let scheme_owned = scheme.to_owned();
    let log_id_owned = log_id.to_owned();
    present_alert(web, alert, move |response, _| {
        if response == NSAlertSecondButtonReturn {
            if let Some(ns_url) = NSURL::URLWithString(&ns(&url_owned)) {
                let opened = NSWorkspace::sharedWorkspace().openURL(&ns_url);
                tracing::info!(
                    "browser: {} external link ({}:) open={opened}",
                    super::log_safe(&log_id_owned),
                    super::log_safe(&scheme_owned)
                );
            } else {
                tracing::warn!(
                    "browser: {} external link ({}:) could not be parsed as NSURL",
                    super::log_safe(&log_id_owned),
                    super::log_safe(&scheme_owned)
                );
            }
        }
    });
}

/// The challenge's protection space, read without objc2's debug-build check.
///
/// WebKit passes a `WKNSURLAuthenticationChallenge`, an `NSProxy` subclass
/// that forwards every message to a real `NSURLAuthenticationChallenge`. The
/// proxy's class has no `protectionSpace` method of its own, so objc2's
/// debug-build check (`msg_send_check`) finds none and panics, which aborts
/// the app on the first HTTPS load. The forwarded send itself works, so send
/// it through `objc_msgSend` directly.
fn challenge_protection_space(challenge: &NSURLAuthenticationChallenge) -> Option<Retained<NSURLProtectionSpace>> {
    type SendFn = unsafe extern "C-unwind" fn(*const AnyObject, objc2::runtime::Sel) -> *mut NSURLProtectionSpace;
    // SAFETY: `objc_msgSend` takes the receiver and selector, then the
    // method's arguments, and returns what the method returns: `protectionSpace`
    // takes none and returns an autoreleased `NSURLProtectionSpace *`.
    let send = unsafe { std::mem::transmute::<unsafe extern "C-unwind" fn(), SendFn>(objc2::ffi::objc_msgSend) };
    let receiver: *const AnyObject = (challenge as *const NSURLAuthenticationChallenge).cast();
    // SAFETY: `receiver` is the live challenge WebKit passed to this callback,
    // on the main thread; the proxy forwards `protectionSpace` to its target.
    let space = unsafe { send(receiver, sel!(protectionSpace)) };
    // SAFETY: an autoreleased (or nil) object returned by the send above.
    unsafe { Retained::retain_autoreleased(space) }
}

/// Handles `webView:didReceiveAuthenticationChallenge:completionHandler:` for
/// both main person-profile pages, person-profile popup windows, and
/// agent-profile pages.
///
/// Security invariants:
/// - Agent-profile / closed pages (`!allow_person_ui`): ZERO UI; cancels
///   HTTPBasic/HTTPDigest/Default and uses `PerformDefaultHandling` for
///   ServerTrust and all others.
/// - Valid HTTPS certificates MUST NEVER prompt: `SecTrustEvaluateWithError` is
///   ALWAYS evaluated first and returns `PerformDefaultHandling` immediately
///   when valid.
/// - Every code path invokes `handler` exactly once.
fn handle_auth_challenge(
    web: &WKWebView,
    challenge: &NSURLAuthenticationChallenge,
    handler: &block2::DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
    allow_person_ui: bool,
    log_id: &str,
) {
    let Some(space) = challenge_protection_space(challenge) else {
        // Unclassifiable: no method to decide on, so cancel on every profile.
        tracing::warn!("browser: {} auth challenge without a protection space; cancelled", super::log_safe(log_id));
        handler.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
        return;
    };
    let method = space.authenticationMethod();
    // SAFETY: Apple static NSString authentication method constants.
    let (is_server_trust, is_http_auth) = unsafe {
        let is_trust = *method == *NSURLAuthenticationMethodServerTrust;
        let is_auth = *method == *NSURLAuthenticationMethodHTTPBasic
            || *method == *NSURLAuthenticationMethodHTTPDigest
            || *method == *NSURLAuthenticationMethodDefault;
        (is_trust, is_auth)
    };

    if !allow_person_ui {
        if is_http_auth {
            handler.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
        } else {
            handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
        }
        return;
    }

    if is_server_trust {
        // SAFETY: `serverTrust` returns the SecTrustRef (nullable) for a ServerTrust protection space.
        let trust: *mut c_void = unsafe { msg_send![&*space, serverTrust] };
        if trust.is_null() {
            handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
            return;
        }
        // CRITICAL: evaluate system trust first; valid HTTPS certs MUST NEVER prompt.
        // SAFETY: `trust` is a non-null SecTrustRef valid for the duration of this call.
        let valid = unsafe { SecTrustEvaluateWithError(trust, std::ptr::null_mut()) };
        if valid {
            handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
            return;
        }

        let host = space.host().to_string();
        let port = space.port();
        let cache_key = webkit_helpers::trusted_host_cache_key(&host, port);
        // SAFETY: creates a session credential wrapping `trust` before returning from this callback.
        let cred: Option<Retained<NSURLCredential>> =
            unsafe { msg_send![objc2::class!(NSURLCredential), credentialForTrust: trust] };

        if let Some(key) = cache_key.as_deref()
            && STATE.with_borrow(|s| s.trusted_hosts.contains(key))
        {
            if let Some(cred) = cred {
                handler.call((
                    NSURLSessionAuthChallengeDisposition::UseCredential,
                    Retained::as_ptr(&cred) as *mut NSURLCredential,
                ));
            } else {
                handler.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
            }
            return;
        }

        let Ok(mtm) = mtm() else {
            handler.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
            return;
        };

        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Warning);
        alert.setMessageText(&ns(&webkit_helpers::format_cert_prompt_title(&host, port)));
        alert.setInformativeText(&ns(
            "The certificate for this server is not trusted. Your connection may not be private. Do you want to continue for this session?",
        ));
        let cancel = alert.addButtonWithTitle(&ns("Cancel"));
        cancel.setKeyEquivalent(&ns("\r"));
        let cont = alert.addButtonWithTitle(&ns("Continue"));
        cont.setKeyEquivalent(&ns(""));

        let completion = handler.copy();
        let log_id_owned = log_id.to_owned();
        present_alert(web, alert, move |response, _| {
            if response == NSAlertSecondButtonReturn
                && let Some(cred) = cred
            {
                if let Some(key) = cache_key {
                    tracing::info!(
                        "browser: {} user trusted certificate for {} for this session",
                        super::log_safe(&log_id_owned),
                        super::log_safe(&key)
                    );
                    STATE.with_borrow_mut(|s| {
                        s.trusted_hosts.insert(key);
                    });
                } else {
                    tracing::info!(
                        "browser: {} user trusted certificate for unnamed host (not cached)",
                        super::log_safe(&log_id_owned),
                    );
                }
                completion.call((
                    NSURLSessionAuthChallengeDisposition::UseCredential,
                    Retained::as_ptr(&cred) as *mut NSURLCredential,
                ));
            } else {
                completion.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
            }
        });
        return;
    }

    if is_http_auth {
        let Ok(mtm) = mtm() else {
            handler.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
            return;
        };
        let host = space.host().to_string();
        let port = space.port();
        let realm = space.realm().map(|r| r.to_string());

        let alert = NSAlert::new(mtm);
        alert.setAlertStyle(NSAlertStyle::Informational);
        alert.setMessageText(&ns(&webkit_helpers::format_auth_prompt_title(&host, port, realm.as_deref())));
        alert.setInformativeText(&ns("Enter your username and password."));
        alert.addButtonWithTitle(&ns("Sign In"));
        alert.addButtonWithTitle(&ns("Cancel"));

        let container = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 58.0)),
        );
        let user_field = NSTextField::initWithFrame(
            NSTextField::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 32.0), NSSize::new(300.0, 24.0)),
        );
        user_field.setPlaceholderString(Some(&ns("Username")));
        let pass_field = NSSecureTextField::initWithFrame(
            NSSecureTextField::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0)),
        );
        pass_field.setPlaceholderString(Some(&ns("Password")));
        container.addSubview(&user_field);
        container.addSubview(&pass_field);
        alert.setAccessoryView(Some(&container));
        alert.window().setInitialFirstResponder(Some(&user_field));

        let completion = handler.copy();
        present_alert(web, alert, move |response, _| {
            if response == NSAlertFirstButtonReturn {
                let user = user_field.stringValue();
                let pass = pass_field.stringValue();
                let cred = NSURLCredential::credentialWithUser_password_persistence(
                    &user,
                    &pass,
                    NSURLCredentialPersistence::ForSession,
                );
                completion.call((
                    NSURLSessionAuthChallengeDisposition::UseCredential,
                    Retained::as_ptr(&cred) as *mut NSURLCredential,
                ));
            } else {
                completion.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut()));
            }
        });
        return;
    }

    handler.call((NSURLSessionAuthChallengeDisposition::PerformDefaultHandling, std::ptr::null_mut()));
}

struct PopupIvars {
    popup_id: u64,
    parent_id: String,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; PopupDelegate has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrWebKitPopup"]
    #[ivars = PopupIvars]
    struct PopupDelegate;

    unsafe impl NSObjectProtocol for PopupDelegate {}

    impl PopupDelegate {
        #[unsafe(method(herdrKeyWindow:))]
        fn popup_key_window(&self, notification: &NSNotification) {
            guard::quiet("popup_key_window", || {
                if let Some(window) = notification.object().and_then(|w| w.downcast::<NSWindow>().ok()) {
                    self.key_window_is(&window);
                }
            });
        }
    }

    unsafe impl WKNavigationDelegate for PopupDelegate {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn popup_decide_action(&self, web: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            reply::reply1("popup_decide_action", handler, |h| h.call((WKNavigationActionPolicy::Cancel,)), |handler| {
                // SAFETY: main-thread reads of the action WebKit passed in.
                let (url, target) = unsafe {
                    let url = action.request().URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
                    (url, action.targetFrame().map(|f| f.isMainFrame()))
                };
                if translate::may_load(&url, target) {
                    handler.call((WKNavigationActionPolicy::Allow,));
                } else {
                    handler.call((WKNavigationActionPolicy::Cancel,));
                    if let Some(scheme) = webkit_helpers::external_link_scheme(&url) {
                        prompt_external_deep_link(web, &scheme, &url, &self.ivars().parent_id);
                    } else {
                        tracing::warn!(
                            "browser: {} popup not sent to {}: only http, https and about:blank pages open",
                            super::log_safe(&self.ivars().parent_id),
                            agent::loggable(&url)
                        );
                    }
                }
            });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn popup_did_finish(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
            guard::quiet("popup_did_finish", || {
                // SAFETY: main-thread reads of a live WKWebView.
                let (title, url) = unsafe {
                    let title = web.title().map(|t| t.to_string()).unwrap_or_default();
                    let url = web.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
                    (title, url)
                };
                let display = if !title.is_empty() {
                    title
                } else {
                    let host = super::public_url(&url);
                    if host.is_empty() { "Popup".to_owned() } else { host }
                };
                if let Some(window) = web.window() {
                    window.setTitle(&ns(&display));
                }
                super::webkit_extensions::did_change_tab_properties(
                    &webkit_ext_helpers::popup_tab_id(self.ivars().popup_id),
                    WKWebExtensionTabChangedProperties::Loading | WKWebExtensionTabChangedProperties::Title,
                );
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn popup_did_commit(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>) {
            guard::quiet("popup_did_commit", || {
                super::webkit_extensions::did_change_tab_properties(
                    &webkit_ext_helpers::popup_tab_id(self.ivars().popup_id),
                    WKWebExtensionTabChangedProperties::URL | WKWebExtensionTabChangedProperties::Loading,
                );
            });
        }

        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn popup_auth_challenge(
            &self,
            web: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            handler: &block2::DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
        ) {
            reply::reply2("popup_auth_challenge", handler, |h| h.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut())), |handler| {
                handle_auth_challenge(web, challenge, handler, true, &self.ivars().parent_id);
            });
        }
    }

    unsafe impl WKUIDelegate for PopupDelegate {
        #[unsafe(method(webViewDidClose:))]
        fn popup_did_close(&self, _web: &WKWebView) {
            guard::quiet("popup_did_close", || {
                let _keep = self.retain();
                remove_popup(self.ivars().popup_id, true);
            });
        }
    }

    unsafe impl NSWindowDelegate for PopupDelegate {
        #[unsafe(method(windowWillClose:))]
        fn popup_window_will_close(&self, _notification: &NSNotification) {
            guard::quiet("popup_window_will_close", || {
                let _keep = self.retain();
                remove_popup(self.ivars().popup_id, false);
            });
        }
    }
);

impl PopupDelegate {
    /// Any window of the app took the keyboard (`watch_key_windows`). Extensions
    /// fill the active tab: that is this sign-in window from when the person comes
    /// to it until they go to a main window. An extension's own popover, or another
    /// app such as 1Password asking for a fingerprint, doesn't end it.
    fn key_window_is(&self, window: &NSWindow) {
        let popup = self.ivars().popup_id;
        let tab = webkit_ext_helpers::popup_tab_id(popup);
        if popup_window(&tab).is_some_and(|own| std::ptr::eq(&*own, window)) {
            super::webkit_extensions::did_activate_tab(&tab);
        } else if window.canBecomeMainWindow() {
            super::webkit_extensions::did_leave_popup(&tab);
        }
    }

    /// The notification center doesn't keep the delegate, and lets go of it by
    /// itself when it is released.
    fn watch_key_windows(&self) {
        // SAFETY: main-thread registration of a selector this class defines.
        unsafe {
            let center: Retained<AnyObject> = msg_send![objc2::class!(NSNotificationCenter), defaultCenter];
            let _: () = msg_send![&*center, addObserver: self, selector: sel!(herdrKeyWindow:), name: &*ns("NSWindowDidBecomeKeyNotification"), object: std::ptr::null::<AnyObject>()];
        }
    }

    fn new(mtm: MainThreadMarker, popup_id: u64, parent_id: &str) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(PopupIvars {
            popup_id,
            parent_id: parent_id.to_owned(),
        });
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

struct Ivars {
    id: String,
    generation: u64,
    agent_profile: bool,
}

/// True only when `id` at `generation` is still open AND belongs to the person
/// profile. Agent-profile pages and closed pages always fail closed.
fn is_person_page(id: &str, generation: u64, agent_profile: bool) -> bool {
    if !webkit_helpers::allow_person_capability(agent_profile) {
        return false;
    }
    STATE.with_borrow(|s| {
        s.pages
            .get(id)
            .is_some_and(|p| p.generation == generation && !p.held && webkit_helpers::allow_person_capability(p.agent_profile))
    })
}

/// Human-readable reason why a person-only capability was skipped.
const fn person_skip_reason(agent_profile: bool) -> &'static str {
    if agent_profile { "agent profile" } else { "page closed or out of sight" }
}

/// Checks whether a person-profile page may show a JS dialog on the current
/// document. Returns `None` if the page is an agent profile, closed, or the
/// user suppressed further dialogs on this document. Otherwise increments
/// `js_dialogs_shown` and returns `Some(show_suppression_checkbox)`.
fn begin_js_dialog(id: &str, generation: u64, agent_profile: bool) -> Option<bool> {
    if !webkit_helpers::allow_person_capability(agent_profile) {
        return None;
    }
    STATE.with_borrow_mut(|s| {
        let p = s.pages.get_mut(id).filter(|p| p.generation == generation)?;
        if !webkit_helpers::allow_person_capability(p.agent_profile) || p.held || p.js_dialogs_suppressed {
            return None;
        }
        p.js_dialogs_shown = p.js_dialogs_shown.saturating_add(1);
        Some(p.js_dialogs_shown > 1)
    })
}

/// Enables the suppression checkbox on subsequent JS dialogs from the same document.
fn configure_js_dialog_suppression(alert: &NSAlert, show_suppression: bool) {
    if show_suppression {
        alert.setShowsSuppressionButton(true);
        if let Some(btn) = alert.suppressionButton() {
            btn.setTitle(&ns("Prevent this page from creating additional dialogs"));
        }
    }
}

/// Records whether the user checked the suppression checkbox on a JS dialog.
fn record_js_dialog_suppression(id: &str, generation: u64, alert: &NSAlert) {
    if alert.suppressionButton().is_some_and(|b| b.state() == NSControlStateValueOn) {
        STATE.with_borrow_mut(|s| {
            if let Some(p) = s.pages.get_mut(id).filter(|p| p.generation == generation) {
                p.js_dialogs_suppressed = true;
            }
        });
    }
}

/// Resolves `<passwd_home>/Downloads` (never `$HOME`) and ensures it exists.
fn downloads_dir() -> Result<PathBuf, String> {
    let dir = crate::fork::astrolabe::account_home()?.join("Downloads");
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create Downloads directory: {e}"))?;
    Ok(dir)
}

/// Presents `alert` as a non-blocking sheet on `web`'s host window when
/// available, or falls back to `runModal()` if the view has no window.
fn present_alert(web: &WKWebView, alert: Retained<NSAlert>, on_response: impl FnOnce(NSModalResponse, &NSAlert) + 'static) {
    if let Some(window) = web.window() {
        let on_response = Cell::new(Some(on_response));
        let alert_ref = alert.clone();
        let block = RcBlock::new(move |response: NSModalResponse| {
            guard::quiet("deep-link sheet answer", || {
                if let Some(f) = on_response.take() {
                    f(response, &alert_ref);
                }
            });
        });
        alert.beginSheetModalForWindow_completionHandler(&window, Some(&block));
    } else {
        let response = alert.runModal();
        on_response(response, &alert);
    }
}

/// Extracts `(protocol, host, port)` from a `WKSecurityOrigin`.
fn origin_parts(origin: &WKSecurityOrigin) -> (String, String, isize) {
    // SAFETY: main-thread reads of a live WKSecurityOrigin.
    unsafe { (origin.protocol().to_string(), origin.host().to_string(), origin.port()) }
}

/// Extracts `(protocol, host, port)` from a `WKFrameInfo`'s security origin.
fn frame_origin_parts(frame: &WKFrameInfo) -> (String, String, isize) {
    // SAFETY: main-thread read of a live WKFrameInfo.
    let origin = unsafe { frame.securityOrigin() };
    origin_parts(&origin)
}

/// Removes and returns the matching `ActiveDownload` entry from `STATE`.
fn take_download(download: &WKDownload) -> Option<ActiveDownload> {
    let target = download as *const WKDownload;
    STATE.with_borrow_mut(|s| {
        let pos = s.downloads.iter().position(|d| Retained::as_ptr(&d.download) == target)?;
        Some(s.downloads.remove(pos))
    })
}

/// Attaches `delegate` to a person-profile `WKDownload` and retains both until
/// finish or failure. On agent profile (defense in depth), cancels immediately.
fn attach_download(delegate: &Delegate, download: &WKDownload) {
    let Ivars { id, generation, agent_profile } = delegate.ivars();
    if !is_person_page(id, *generation, *agent_profile) {
        tracing::info!("browser: {} download refused ({})", super::log_safe(id), person_skip_reason(*agent_profile));
        // SAFETY: main-thread cancellation on a live WKDownload.
        unsafe { download.cancel(None) };
        return;
    }
    // FORK(browser-tabs): a new tab that is only a download goes, and its opener has
    // the download: closing an empty tab must not cancel it.
    let heir = STATE.with_borrow(|s| {
        let opener = s.pages.get(id).filter(|p| !p.came_up)?.opener.as_ref()?;
        let p = s.pages.get(opener).filter(|p| !p.agent_profile && !p.held)?;
        Some((opener.clone(), p.generation, p.delegate.clone()))
    });
    let (id, generation, delegate) = match heir {
        Some((opener, generation, delegate)) => {
            send(Event::ChildDownloaded { browser: id.clone(), opener: opener.clone() });
            (opener, generation, delegate)
        }
        None => (id.clone(), *generation, delegate.retain()),
    };
    // SAFETY: main-thread setter; both download and delegate are retained in STATE.downloads.
    unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&*delegate))) };
    STATE.with_borrow_mut(|s| {
        s.downloads.push(ActiveDownload {
            page_id: id,
            _generation: generation,
            download: download.retain(),
            _delegate: delegate,
            filename: None,
            dest: None,
        });
    });
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; Delegate has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrWebKitPage"]
    #[ivars = Ivars]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl WKNavigationDelegate for Delegate {
        /// The URL gate for the main frame (`translate::may_load`), person-only
        /// external deep-link prompts, and person-only downloads.
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn decide_action(&self, web: &WKWebView, action: &WKNavigationAction, handler: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>) {
            reply::reply1("decide_action", handler, |h| h.call((WKNavigationActionPolicy::Cancel,)), |handler| {
                // SAFETY: main-thread reads of the action WebKit passed in.
                let (url, target, download) = unsafe {
                    let url = action.request().URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
                    (url, action.targetFrame().map(|f| f.isMainFrame()), action.shouldPerformDownload())
                };
                let Ivars { id: raw_id, generation, agent_profile } = self.ivars();
                let id = super::log_safe(raw_id);
                // FORK(browser-profiles): `empty_pages`.
                if url != "about:blank" && STATE.with_borrow(|s| s.pages.get(raw_id).is_some_and(|p| p.blank == Blank::Held || p.blank == Blank::Clearing)) {
                    handler.call((WKNavigationActionPolicy::Cancel,));
                    return;
                }
                if !translate::may_load(&url, target) {
                    let allow_pdf = target == Some(true)
                        && !download
                        && is_person_page(raw_id, *generation, *agent_profile)
                        && STATE.with_borrow(|s| {
                            s.pages.get(raw_id).filter(|p| p.generation == *generation).is_some_and(|p| {
                                super::pdf::matches_allowed_local_pdf(p.allowed_local_pdf.as_deref(), p.agent_profile, &url)
                            })
                        });
                    if allow_pdf {
                        handler.call((WKNavigationActionPolicy::Allow,));
                        return;
                    }
                    handler.call((WKNavigationActionPolicy::Cancel,));
                    if is_person_page(raw_id, *generation, *agent_profile)
                        && let Some(scheme) = webkit_helpers::external_link_scheme(&url)
                    {
                        prompt_external_deep_link(web, &scheme, &url, raw_id);
                    } else {
                        tracing::warn!("browser: {id} not sent to {}: only http, https and about:blank pages open", agent::loggable(&url));
                    }
                    return;
                }
                // FORK(browser-tabs): ⌘-click opens the link in a page behind this one, a link that
                // asks for a new page itself (no target frame) too.
                // SAFETY: main-thread reads of the same action.
                let cmd_click = !download
                    && agent::allowed_url(&url)
                    && unsafe { action.navigationType() == WKNavigationType::LinkActivated && action.modifierFlags().contains(NSEventModifierFlags::Command) }
                    && is_person_page(raw_id, *generation, *agent_profile);
                if cmd_click && webkit_helpers::opens_as_page(&url, None, None) {
                    handler.call((WKNavigationActionPolicy::Cancel,));
                    send(Event::OpenBehind { browser: raw_id.clone(), url });
                    return;
                }
                let policy = if download {
                    if is_person_page(raw_id, *generation, *agent_profile) {
                        tracing::info!("browser: {id} starting download from {}", agent::loggable(&url));
                        WKNavigationActionPolicy::Download
                    } else {
                        tracing::info!("browser: {id} download of {} refused ({})", agent::loggable(&url), person_skip_reason(*agent_profile));
                        WKNavigationActionPolicy::Cancel
                    }
                } else {
                    WKNavigationActionPolicy::Allow
                };
                handler.call((policy,));
            });
        }

        /// HTTP Basic/Digest authentication and self-signed TLS certificate
        /// challenges. Valid HTTPS certs never prompt; agent profile fails
        /// closed with zero UI.
        #[unsafe(method(webView:didReceiveAuthenticationChallenge:completionHandler:))]
        fn did_receive_auth_challenge(
            &self,
            web: &WKWebView,
            challenge: &NSURLAuthenticationChallenge,
            handler: &block2::DynBlock<dyn Fn(NSURLSessionAuthChallengeDisposition, *mut NSURLCredential)>,
        ) {
            reply::reply2("did_receive_auth_challenge", handler, |h| h.call((NSURLSessionAuthChallengeDisposition::CancelAuthenticationChallenge, std::ptr::null_mut())), |handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                let allow_person_ui = is_person_page(id, *generation, *agent_profile);
                handle_auth_challenge(web, challenge, handler, allow_person_ui, id);
            });
        }

        /// A response the view can't show (or with `Content-Disposition: attachment`)
        /// becomes a download on person profile, refused on agent profile.
        #[unsafe(method(webView:decidePolicyForNavigationResponse:decisionHandler:))]
        fn decide_response(&self, _web: &WKWebView, response: &WKNavigationResponse, handler: &block2::DynBlock<dyn Fn(WKNavigationResponsePolicy)>) {
            reply::reply1("decide_response", handler, |h| h.call((WKNavigationResponsePolicy::Cancel,)), |handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                // SAFETY: main-thread reads of the response WebKit passed in.
                let (can_show, is_attachment) = unsafe {
                    let can_show = response.canShowMIMEType();
                    let resp = response.response();
                    let is_attachment = resp
                        .downcast_ref::<NSHTTPURLResponse>()
                        .and_then(|http| http.valueForHTTPHeaderField(&ns("Content-Disposition")))
                        .is_some_and(|v| webkit_helpers::is_attachment_disposition(&v.to_string()));
                    (can_show, is_attachment)
                };
                let policy = if can_show && !is_attachment {
                    WKNavigationResponsePolicy::Allow
                } else if is_person_page(id, *generation, *agent_profile) {
                    tracing::info!("browser: {} starting download ({})", super::log_safe(id), if is_attachment { "Content-Disposition: attachment" } else { "non-viewable MIME type" });
                    WKNavigationResponsePolicy::Download
                } else {
                    tracing::info!("browser: {} download refused ({})", super::log_safe(id), person_skip_reason(*agent_profile));
                    WKNavigationResponsePolicy::Cancel
                };
                handler.call((policy,));
            });
        }

        #[unsafe(method(webView:navigationAction:didBecomeDownload:))]
        fn action_did_become_download(&self, _web: &WKWebView, _action: &WKNavigationAction, download: &WKDownload) {
            guard::quiet("action_did_become_download", || {
                attach_download(self, download);
            });
        }

        #[unsafe(method(webView:navigationResponse:didBecomeDownload:))]
        fn response_did_become_download(&self, _web: &WKWebView, _response: &WKNavigationResponse, download: &WKDownload) {
            guard::quiet("response_did_become_download", || {
                attach_download(self, download);
            });
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn did_start(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>) {
            guard::quiet("did_start", || {
                let Ivars { id, generation, .. } = self.ivars();
                if current(id, *generation).is_some() {
                    STATE.with_borrow_mut(|s| {
                        if let Some(p) = s.pages.get_mut(id) {
                            // A load in place of one that never answered isn't the person's:
                            // theirs starts from `navigate`, which clears this.
                            if std::mem::replace(&mut p.provisional, true) {
                                p.asked = None;
                            }
                        }
                    });
                    schedule_refresh(id, *generation); // the address may have shown early
                    emit(id, &translate::started());
                }
            });
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn did_commit(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
            guard::quiet("did_commit", || {
                let Ivars { id, generation, agent_profile } = self.ivars();
                // SAFETY: a main-thread read of a live view.
                let url = unsafe { web.URL() }.and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
                let loader = STATE.with_borrow_mut(|s| {
                    let p = s.pages.get_mut(id).filter(|p| p.generation == *generation)?;
                    p.loader += 1;
                    p.provisional = false;
                    p.asked = None;
                    p.committed.clone_from(&url);
                    p.came_up |= !url.is_empty() && url != BLANK;
                    p.js_dialogs_shown = 0;
                    p.js_dialogs_suppressed = false;
                    if url != BLANK || p.blank == Blank::No {
                        p.heading = None;
                    }
                    if p.blank == Blank::Clearing {
                        p.blank = Blank::Returning;
                    }
                    if p.blank == Blank::Returning && !matches!(url.as_str(), "" | "about:blank") {
                        p.blank = Blank::No; // FORK(browser-profiles)
                    }
                    if agent::allowed_url(&url) && p.blank == Blank::No {
                        p.allowed_local_pdf = None;
                    }
                    Some(p.loader)
                });
                let Some(loader) = loader else { return };
                // An empty page the person asked for, after a load that failed.
                let empty = url == BLANK && STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.came_up && p.blank == Blank::No));
                changed(id, |p| {
                    p.unseen &= !empty;
                    if !url.is_empty() && url != BLANK {
                        // A page that takes a failed one's place says so, however fast it came.
                        p.loading |= p.unseen;
                        p.unseen = false;
                        p.url.clone_from(&url);
                    }
                });
                schedule_refresh(id, *generation); // nothing was read while the page was blank
                proxy::set_url(id, &url);
                if !*agent_profile {
                    super::webkit_extensions::did_change_tab_properties(
                        id,
                        WKWebExtensionTabChangedProperties::URL | WKWebExtensionTabChangedProperties::Loading,
                    );
                }
                for e in translate::committed(&url, loader) {
                    emit(id, &e);
                }
            });
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn did_finish(&self, web: &WKWebView, _navigation: Option<&WKNavigation>) {
            guard::quiet("did_finish", || {
                let Ivars { id, generation, agent_profile } = self.ivars();
                if current(id, *generation).is_none() {
                    return;
                }
                if !*agent_profile {
                    super::webkit_extensions::did_change_tab_properties(
                        id,
                        WKWebExtensionTabChangedProperties::Loading | WKWebExtensionTabChangedProperties::Title,
                    );
                }
                for e in translate::finished(now_secs()) {
                    emit(id, &e);
                }
                answer_navigations(id, *generation, None, None);
                if STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.user_agent.is_empty())) {
                    user_agent(id, *generation, web);
                }
            });
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn did_fail(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            guard::quiet("did_fail", || {
                self.failed(error, true);
            });
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn did_fail_provisional(&self, _web: &WKWebView, _navigation: Option<&WKNavigation>, error: &NSError) {
            guard::quiet("did_fail_provisional", || {
                self.failed(error, false);
            });
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn crashed(&self, web: &WKWebView) {
            guard::quiet("crashed", || {
                let Ivars { id, generation, .. } = self.ivars();
                if current(id, *generation).is_some() {
                    tracing::warn!("browser: {}'s web content process ended; reloading", super::log_safe(id));
                    // SAFETY: a main-thread call on a live view.
                    drop(unsafe { web.reload() });
                }
            });
        }
    }

    unsafe impl WKDownloadDelegate for Delegate {
        /// Chooses a sanitized, non-clobbering destination inside `<passwd_home>/Downloads`
        /// on person profile; refuses and cancels on agent profile.
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn decide_download_destination(
            &self,
            download: &WKDownload,
            _response: &NSURLResponse,
            suggested_filename: &NSString,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSURL)>,
        ) {
            reply::reply1("decide_download_destination", completion_handler, |h| h.call((std::ptr::null_mut(),)), |completion_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                if !is_person_page(id, *generation, *agent_profile) {
                    tracing::info!("browser: {} download destination refused ({})", super::log_safe(id), person_skip_reason(*agent_profile));
                    completion_handler.call((std::ptr::null_mut(),));
                    // SAFETY: main-thread cancellation on a live WKDownload.
                    unsafe { download.cancel(None) };
                    let _ = take_download(download);
                    return;
                }
                let dir = match downloads_dir() {
                    Ok(dir) => dir,
                    Err(e) => {
                        tracing::warn!("browser: {} download failed: {e}", super::log_safe(id));
                        completion_handler.call((std::ptr::null_mut(),));
                        let _ = take_download(download);
                        send(Event::Notice {
                            browser: id.clone(),
                            title: "Download failed".to_owned(),
                            body: e,
                            error: true,
                        });
                        return;
                    }
                };
                let suggested = suggested_filename.to_string();
                let reserved: Vec<PathBuf> = STATE.with_borrow(|s| s.downloads.iter().filter_map(|d| d.dest.clone()).collect());
                let dest = webkit_helpers::unique_download_path_excluding(&dir, &suggested, &reserved);
                let final_name = dest
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(webkit_helpers::FALLBACK_DOWNLOAD_FILENAME)
                    .to_owned();
                let target = download as *const WKDownload;
                STATE.with_borrow_mut(|s| {
                    if let Some(active) = s.downloads.iter_mut().find(|d| Retained::as_ptr(&d.download) == target) {
                        active.filename = Some(final_name.clone());
                        active.dest = Some(dest.clone());
                    }
                });
                let Some(path_str) = dest.to_str() else {
                    tracing::warn!("browser: {} download destination path is not valid UTF-8", super::log_safe(id));
                    completion_handler.call((std::ptr::null_mut(),));
                    let _ = take_download(download);
                    return;
                };
                let url = NSURL::fileURLWithPath(&ns(path_str));
                tracing::info!("browser: {} downloading {} to Downloads", super::log_safe(id), super::log_safe(&final_name));
                completion_handler.call((Retained::as_ptr(&url) as *mut NSURL,));
            });
        }

        /// Enforces the URL scheme gate on download HTTP redirects and cancels on agent profile.
        #[unsafe(method(download:willPerformHTTPRedirection:newRequest:decisionHandler:))]
        fn download_will_redirect(
            &self,
            _download: &WKDownload,
            _response: &NSHTTPURLResponse,
            request: &NSURLRequest,
            decision_handler: &block2::DynBlock<dyn Fn(WKDownloadRedirectPolicy)>,
        ) {
            reply::reply1("download_will_redirect", decision_handler, |h| h.call((WKDownloadRedirectPolicy::Cancel,)), |decision_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                let url = request.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
                let policy = if !is_person_page(id, *generation, *agent_profile) {
                    tracing::info!("browser: {} download redirect refused ({})", super::log_safe(id), person_skip_reason(*agent_profile));
                    WKDownloadRedirectPolicy::Cancel
                } else if !agent::allowed_url(&url) {
                    tracing::warn!("browser: {} download redirect to {} refused: only http and https allowed", super::log_safe(id), agent::loggable(&url));
                    WKDownloadRedirectPolicy::Cancel
                } else {
                    WKDownloadRedirectPolicy::Allow
                };
                decision_handler.call((policy,));
            });
        }

        #[unsafe(method(downloadDidFinish:))]
        fn download_did_finish(&self, download: &WKDownload) {
            guard::quiet("download_did_finish", || {
                let Ivars { id, .. } = self.ivars();
                let filename = take_download(download)
                    .and_then(|d| d.filename)
                    .unwrap_or_else(|| webkit_helpers::FALLBACK_DOWNLOAD_FILENAME.to_owned());
                tracing::info!("browser: {} download finished: {}", super::log_safe(id), super::log_safe(&filename));
                send(Event::Notice {
                    browser: id.clone(),
                    title: "Download complete".to_owned(),
                    body: format!("Saved {filename} to Downloads"),
                    error: false,
                });
            });
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn download_did_fail(&self, download: &WKDownload, error: &NSError, _resume_data: Option<&NSData>) {
            guard::quiet("download_did_fail", || {
                let Ivars { id, .. } = self.ivars();
                let Some(active) = take_download(download) else {
                    // Already removed and cancelled by `close` or `shutdown`: do not emit a spurious failure toast.
                    return;
                };
                let filename = active
                    .filename
                    .unwrap_or_else(|| webkit_helpers::FALLBACK_DOWNLOAD_FILENAME.to_owned());
                let domain = error.domain().to_string();
                let code = error.code();
                if code == -999 && domain == "NSURLErrorDomain" {
                    tracing::debug!("browser: {} download cancelled: {}", super::log_safe(id), super::log_safe(&filename));
                    return;
                }
                tracing::warn!("browser: {} download failed ({domain} {code}): {}", super::log_safe(id), super::log_safe(&filename));
                send(Event::Notice {
                    browser: id.clone(),
                    title: "Download failed".to_owned(),
                    body: format!("Could not download {filename}"),
                    error: true,
                });
            });
        }
    }

    unsafe impl WKUIDelegate for Delegate {
        /// Person profile: opens a real native popup `NSWindow` hosting a child
        /// `WKWebView` created with WebKit's passed-in `configuration` (keeping
        /// `window.opener`, `postMessage`, cookies, and session state intact
        /// for OAuth/SSO flows).
        /// Agent profile: strict single-pane behavior (never spawns popup windows).
        #[unsafe(method_id(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn popup(
            &self,
            web: &WKWebView,
            config: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            features: &WKWindowFeatures,
        ) -> Option<Retained<WKWebView>> {
            guard::run("popup", || None, || {
                self.create_popup(web, config, action, features)
            })
        }

        /// The page closed itself (`window.close()`): its pane goes.
        #[unsafe(method(webViewDidClose:))]
        fn did_close(&self, _web: &WKWebView) {
            guard::quiet("did_close", || {
                let Ivars { id, generation, .. } = self.ivars();
                if current(id, *generation).is_some() {
                    tracing::info!("browser: {} asked to close", super::log_safe(id));
                    send(Event::CloseAsked(id.clone()));
                }
            });
        }

        /// File upload picker (`<input type="file">`): person profile only; agent profile fails closed with nil.
        #[unsafe(method(webView:runOpenPanelWithParameters:initiatedByFrame:completionHandler:))]
        fn run_open_panel(
            &self,
            web: &WKWebView,
            parameters: &WKOpenPanelParameters,
            _frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSArray<NSURL>)>,
        ) {
            reply::reply1("run_open_panel", completion_handler, |h| h.call((std::ptr::null_mut(),)), |completion_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                if !is_person_page(id, *generation, *agent_profile) {
                    tracing::info!("browser: {} file upload picker refused ({})", super::log_safe(id), person_skip_reason(*agent_profile));
                    completion_handler.call((std::ptr::null_mut(),));
                    return;
                }
                let Ok(mtm) = mtm() else {
                    completion_handler.call((std::ptr::null_mut(),));
                    return;
                };
                let panel = NSOpenPanel::openPanel(mtm);
                // SAFETY: main-thread reads of WKOpenPanelParameters.
                let (allows_multi, allows_dirs) = unsafe { (parameters.allowsMultipleSelection(), parameters.allowsDirectories()) };
                panel.setCanChooseFiles(true);
                panel.setCanChooseDirectories(allows_dirs);
                panel.setAllowsMultipleSelection(allows_multi);

                let completion = Cell::new(Some(completion_handler.copy()));
                let panel_ref = panel.clone();
                let handler = RcBlock::new(move |response: NSModalResponse| {
                    guard::quiet("open panel answer", || {
                        let Some(completion) = completion.take() else { return };
                        if response == NSModalResponseOK {
                            let urls = panel_ref.URLs();
                            completion.call((Retained::as_ptr(&urls) as *mut NSArray<NSURL>,));
                        } else {
                            completion.call((std::ptr::null_mut(),));
                        }
                    });
                });
                if let Some(window) = web.window() {
                    panel.beginSheetModalForWindow_completionHandler(&window, &handler);
                } else {
                    panel.beginWithCompletionHandler(&handler);
                }
            });
        }

        /// `window.alert()`: person profile only; agent profile (or suppressed document) auto-dismisses immediately.
        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn run_js_alert(
            &self,
            web: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn()>,
        ) {
            reply::reply0("run_js_alert", completion_handler, |h| h.call(()), |completion_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                let Some(show_suppression) = begin_js_dialog(id, *generation, *agent_profile) else {
                    completion_handler.call(());
                    return;
                };
                let Ok(mtm) = mtm() else {
                    completion_handler.call(());
                    return;
                };
                let (proto, host, port) = frame_origin_parts(frame);
                let origin = webkit_helpers::format_dialog_origin(&proto, &host, port);
                let body = webkit_helpers::truncate_dialog_message(&message.to_string());
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Informational);
                alert.setMessageText(&ns(&format!("{origin} says")));
                alert.setInformativeText(&ns(&body));
                alert.addButtonWithTitle(&ns("OK"));
                configure_js_dialog_suppression(&alert, show_suppression);

                let (id, generation) = (id.clone(), *generation);
                let completion = completion_handler.copy();
                present_alert(web, alert, move |_, alert| {
                    record_js_dialog_suppression(&id, generation, alert);
                    completion.call(());
                });
            });
        }

        /// `window.confirm()`: person profile only; agent profile (or suppressed document) auto-dismisses with `false`.
        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn run_js_confirm(
            &self,
            web: &WKWebView,
            message: &NSString,
            frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(Bool)>,
        ) {
            reply::reply1("run_js_confirm", completion_handler, |h| h.call((Bool::NO,)), |completion_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                let Some(show_suppression) = begin_js_dialog(id, *generation, *agent_profile) else {
                    completion_handler.call((Bool::NO,));
                    return;
                };
                let Ok(mtm) = mtm() else {
                    completion_handler.call((Bool::NO,));
                    return;
                };
                let (proto, host, port) = frame_origin_parts(frame);
                let origin = webkit_helpers::format_dialog_origin(&proto, &host, port);
                let body = webkit_helpers::truncate_dialog_message(&message.to_string());
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Informational);
                alert.setMessageText(&ns(&format!("{origin} says")));
                alert.setInformativeText(&ns(&body));
                alert.addButtonWithTitle(&ns("OK"));
                alert.addButtonWithTitle(&ns("Cancel"));
                configure_js_dialog_suppression(&alert, show_suppression);

                let (id, generation) = (id.clone(), *generation);
                let completion = completion_handler.copy();
                present_alert(web, alert, move |response, alert| {
                    record_js_dialog_suppression(&id, generation, alert);
                    completion.call((Bool::new(response == NSAlertFirstButtonReturn),));
                });
            });
        }

        /// `window.prompt()`: person profile only; agent profile (or suppressed document) auto-dismisses with `nil`.
        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn run_js_prompt(
            &self,
            web: &WKWebView,
            prompt: &NSString,
            default_text: Option<&NSString>,
            frame: &WKFrameInfo,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSString)>,
        ) {
            reply::reply1("run_js_prompt", completion_handler, |h| h.call((std::ptr::null_mut(),)), |completion_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                let Some(show_suppression) = begin_js_dialog(id, *generation, *agent_profile) else {
                    completion_handler.call((std::ptr::null_mut(),));
                    return;
                };
                let Ok(mtm) = mtm() else {
                    completion_handler.call((std::ptr::null_mut(),));
                    return;
                };
                let (proto, host, port) = frame_origin_parts(frame);
                let origin = webkit_helpers::format_dialog_origin(&proto, &host, port);
                let body = webkit_helpers::truncate_dialog_message(&prompt.to_string());
                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Informational);
                alert.setMessageText(&ns(&format!("{origin} says")));
                alert.setInformativeText(&ns(&body));
                alert.addButtonWithTitle(&ns("OK"));
                alert.addButtonWithTitle(&ns("Cancel"));
                configure_js_dialog_suppression(&alert, show_suppression);

                let field = NSTextField::initWithFrame(
                    NSTextField::alloc(mtm),
                    NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(300.0, 24.0)),
                );
                if let Some(default) = default_text {
                    let text = webkit_helpers::truncate_dialog_message(&default.to_string());
                    field.setStringValue(&ns(&text));
                }
                alert.setAccessoryView(Some(&field));
                alert.window().setInitialFirstResponder(Some(&field));

                let (id, generation) = (id.clone(), *generation);
                let completion = completion_handler.copy();
                present_alert(web, alert, move |response, alert| {
                    record_js_dialog_suppression(&id, generation, alert);
                    if response == NSAlertFirstButtonReturn {
                        let value = field.stringValue();
                        completion.call((Retained::as_ptr(&value) as *mut NSString,));
                    } else {
                        completion.call((std::ptr::null_mut(),));
                    }
                });
            });
        }

        /// Camera/microphone permissions (`getUserMedia`): person profile prompts explicitly;
        /// agent profile denies immediately with zero UI.
        #[unsafe(method(webView:requestMediaCapturePermissionForOrigin:initiatedByFrame:type:decisionHandler:))]
        fn request_media_capture(
            &self,
            web: &WKWebView,
            origin: &WKSecurityOrigin,
            _frame: &WKFrameInfo,
            kind: WKMediaCaptureType,
            decision_handler: &block2::DynBlock<dyn Fn(WKPermissionDecision)>,
        ) {
            reply::reply1("request_media_capture", decision_handler, |h| h.call((WKPermissionDecision::Deny,)), |decision_handler| {
                let Ivars { id, generation, agent_profile } = self.ivars();
                if !is_person_page(id, *generation, *agent_profile) {
                    tracing::info!("browser: {} media capture permission denied ({})", super::log_safe(id), person_skip_reason(*agent_profile));
                    decision_handler.call((WKPermissionDecision::Deny,));
                    return;
                }
                let Ok(mtm) = mtm() else {
                    decision_handler.call((WKPermissionDecision::Deny,));
                    return;
                };
                let (proto, host, port) = origin_parts(origin);
                let origin_str = webkit_helpers::format_permission_origin(&proto, &host, port);
                let capture_kind = if kind == WKMediaCaptureType::Camera {
                    MediaCaptureKind::Camera
                } else if kind == WKMediaCaptureType::Microphone {
                    MediaCaptureKind::Microphone
                } else {
                    MediaCaptureKind::CameraAndMicrophone
                };
                let device = webkit_helpers::media_capture_label(capture_kind);

                let alert = NSAlert::new(mtm);
                alert.setAlertStyle(NSAlertStyle::Warning);
                alert.setMessageText(&ns(&format!("{origin_str} wants to use your {device}")));
                alert.setInformativeText(&ns("Allow this site to access the requested device?"));
                // Deny is first (default button: Return and Esc) so accidental keypresses never grant.
                let deny = alert.addButtonWithTitle(&ns("Deny"));
                deny.setKeyEquivalent(&ns("\r"));
                let allow = alert.addButtonWithTitle(&ns("Allow"));
                allow.setKeyEquivalent(&ns(""));

                let completion = decision_handler.copy();
                present_alert(web, alert, move |response, _| {
                    let decision = if response == NSAlertSecondButtonReturn {
                        WKPermissionDecision::Grant
                    } else {
                        WKPermissionDecision::Deny
                    };
                    completion.call((decision,));
                });
            });
        }
    }

    unsafe impl WKScriptMessageHandler for Delegate {
        /// The console relay (agent pages only): to the agent, if one is connected.
        #[unsafe(method(userContentController:didReceiveScriptMessage:))]
        fn message(&self, _ucc: &WKUserContentController, message: &WKScriptMessage) {
            guard::quiet("message", || {
                let Ivars { id, generation, .. } = self.ivars();
                if current(id, *generation).is_none() {
                    return;
                }
                // The relay runs in the main frame only, but the handler is
                // reachable from every frame: an iframe's post is not the page's.
                // SAFETY: main-thread reads of the message WebKit passed in.
                if !unsafe { message.frameInfo().isMainFrame() } {
                    return;
                }
                let body = unsafe { message.body() };
                let Some(text) = body.downcast_ref::<NSString>().map(|s| s.to_string()) else { return };
                if let Some(event) = translate::console(&text, now_secs() * 1000.0) {
                    emit(id, &event);
                }
            });
        }
    }

    impl Delegate {
        /// KVO on the view's title, url, loading and history state (coalesced per tick).
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(&self, _key: Option<&NSString>, _object: Option<&AnyObject>, _change: Option<&AnyObject>, _context: *mut c_void) {
            guard::quiet("observe", || {
                let Ivars { id, generation, .. } = self.ivars();
                schedule_refresh(id, *generation);
            });
        }
    }
);

impl Delegate {
    fn new(mtm: MainThreadMarker, id: &str, generation: u64, agent_profile: bool) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars { id: id.to_owned(), generation, agent_profile });
        // SAFETY: NSObject's designated initializer.
        unsafe { msg_send![super(this), init] }
    }

    fn create_popup(
        &self,
        web: &WKWebView,
        config: &WKWebViewConfiguration,
        action: &WKNavigationAction,
        features: &WKWindowFeatures,
    ) -> Option<Retained<WKWebView>> {
        let Ivars { id, generation, agent_profile } = self.ivars();
        if current(id, *generation).is_none() || STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.held || p.blank == Blank::Held)) {
            return None;
        }
        // SAFETY: main-thread reads of the action WebKit passed in and of a live view.
        let (url, frame_url, is_main, main_url, gesture) = unsafe {
            let url = action.request().URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
            let source = action.sourceFrame();
            let frame_url = source.as_ref().and_then(|f| f.request().URL()).and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
            let is_main = source.as_ref().is_some_and(|f| f.isMainFrame());
            let main_url = web.URL().and_then(|u| u.absoluteString()).map(|u| u.to_string()).unwrap_or_default();
            // WebKit reports no gesture flag; a clicked link is one.
            (url, frame_url, is_main, main_url, action.navigationType() == WKNavigationType::LinkActivated)
        };

        if !is_person_page(id, *generation, *agent_profile) {
            if url.is_empty() {
                tracing::warn!(
                    "browser: {} popup with empty url dropped on agent pane",
                    super::log_safe(id)
                );
                emit(id, &translate::new_window("about:blank", false, now_secs() * 1000.0));
                send(Event::Notice {
                    browser: id.clone(),
                    title: "Popup blocked".into(),
                    body: "A script tried to open a blank popup window in an agent pane.".into(),
                    error: false,
                });
                return None;
            }
            if agent::popup_allowed(&url, &frame_url, &main_url, is_main, gesture) {
                tracing::info!("browser: {} popup {} opens in its pane", super::log_safe(id), agent::loggable(&url));
                emit(id, &translate::new_window(&agent::loggable(&url), true, now_secs() * 1000.0));
                // After this callback returns, not inside it.
                let (id, generation) = (id.clone(), *generation);
                after(Duration::ZERO, move || {
                    if current(&id, generation).is_some() {
                        let _ = navigate(&id, &url);
                    }
                });
            } else {
                tracing::warn!(
                    "browser: {} popup to {} dropped (link click {gesture}, main frame {is_main}): only http, https and about:blank, and a cross-origin frame needs a click",
                    super::log_safe(id), agent::loggable(&url)
                );
                emit(id, &translate::new_window(&agent::loggable(&url), false, now_secs() * 1000.0));
                send(Event::Notice {
                    browser: id.clone(),
                    title: "Popup blocked".into(),
                    body: "Blocked a popup window in an agent pane (use a direct link click or open in a person pane).".into(),
                    error: false,
                });
            }
            return None;
        }

        let allowed = url.is_empty()
            || url == BLANK
            || agent::popup_allowed(&url, &frame_url, &main_url, is_main, gesture);
        if !allowed {
            tracing::warn!(
                "browser: {} popup window to {} dropped (link click {gesture}, main frame {is_main})",
                super::log_safe(id),
                agent::loggable(&url)
            );
            return None;
        }

        let Ok(mtm) = mtm() else { return None };
        // SAFETY: main-thread reads of WKWindowFeatures.
        let (feat_w, feat_h) = unsafe {
            (
                features.width().map(|n| n.doubleValue()),
                features.height().map(|n| n.doubleValue()),
            )
        };
        // FORK(browser-tabs): a link to a new tab is a page of this pane. One that
        // asks for a size (a sign-in window), or opens empty for a script to fill,
        // stays a window.
        if webkit_helpers::opens_as_page(&url, feat_w, feat_h) {
            // None: not opened. A window instead would come to the front, from a page
            // that may be behind others.
            return new_child(id, config, &url);
        }
        let (w, h) = webkit_helpers::clamp_popup_size(feat_w, feat_h);
        let origin = web.window().map_or(NSPoint::new(120.0, 120.0), |parent| {
            let pf = parent.frame();
            NSPoint::new(pf.origin.x + (pf.size.width - w) * 0.5, pf.origin.y + (pf.size.height - h) * 0.5)
        });
        let content_rect = NSRect::new(origin, NSSize::new(w, h));
        let web_frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h));

        let popup_id = STATE.with_borrow_mut(|s| {
            s.next_popup_id += 1;
            s.next_popup_id
        });
        let popup_delegate = PopupDelegate::new(mtm, popup_id, id);

        // SAFETY: main-thread construction of child WKWebView with WebKit's passed-in configuration
        // and hosting native NSWindow. `setReleasedWhenClosed(false)` prevents double-release with Retained.
        let (popup_window, popup_web) = unsafe {
            let popup_web = WKWebView::initWithFrame_configuration(WKWebView::alloc(mtm), web_frame, config);
            popup_web.setNavigationDelegate(Some(ProtocolObject::from_ref(&*popup_delegate)));
            popup_web.setUIDelegate(Some(ProtocolObject::from_ref(&*popup_delegate)));
            let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable;
            let popup_window = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                content_rect,
                style,
                NSBackingStoreType::Buffered,
                false,
            );
            popup_window.setReleasedWhenClosed(false);
            popup_window.setContentView(Some(&popup_web));
            popup_window.setDelegate(Some(ProtocolObject::from_ref(&*popup_delegate)));
            let initial_title = if !url.is_empty() && url != BLANK {
                let host = super::public_url(&url);
                if host.is_empty() { "Popup".to_owned() } else { host }
            } else {
                "Popup".to_owned()
            };
            popup_window.setTitle(&ns(&initial_title));
            (popup_window, popup_web)
        };

        STATE.with_borrow_mut(|s| {
            s.popups.push(PopupWindow {
                id: popup_id,
                parent_id: id.clone(),
                window: popup_window.clone(),
                web: popup_web.clone(),
                _delegate: popup_delegate.clone(),
            });
        });

        // An extension gets no messages from a page that isn't one of its tabs.
        super::webkit_extensions::did_open_tab(mtm, &webkit_ext_helpers::popup_tab_id(popup_id), &popup_web);
        popup_delegate.watch_key_windows();
        popup_window.makeKeyAndOrderFront(None);
        tracing::info!(
            "browser: {} opened popup window #{popup_id} ({}x{}) for {}",
            super::log_safe(id),
            w as i64,
            h as i64,
            if url.is_empty() { "about:blank".to_owned() } else { agent::loggable(&url) }
        );
        Some(popup_web)
    }

    /// A load failed. `partly`: after some of its page had come.
    fn failed(&self, error: &NSError, partly: bool) {
        let Ivars { id, generation, agent_profile } = self.ivars();
        if current(id, *generation).is_none() {
            return;
        }
        let text = error.localizedDescription().to_string();
        let domain = error.domain().to_string();
        let code = error.code();
        // FORK(browser-profiles): `decide_action` stopped it for a sign-out; the page loads again after.
        // FORK(browser-tabs): or it came from a page that is going (`clear_failed`).
        let held = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| matches!(p.blank, Blank::Held | Blank::Clearing)));
        // NSURLErrorCancelled: a newer navigation replaced this load, which is normal.
        if held || (code == -999 && domain == "NSURLErrorDomain") {
            tracing::debug!("browser: {} load cancelled by a newer one", super::log_safe(id));
            // FORK(browser-tabs): or the page with the link stopped it, and no other
            // load follows: it never came up.
            let (id, generation) = (id.clone(), *generation);
            after(Duration::ZERO, move || {
                // SAFETY: a main-thread read of a live view.
                if current(&id, generation).is_some_and(|web| unsafe { !web.isLoading() })
                    && let Some(url) = STATE.with_borrow(|s| s.pages.get(&id).filter(|p| p.page.unseen && matches!(p.blank, Blank::No | Blank::Returning)).map(|p| p.page.url.clone()))
                {
                    changed(&id, |p| p.loading = false);
                    send(Event::Failed { browser: id, url, why: "The page was stopped before it loaded." });
                }
            });
        } else {
            // The domain and code, never the description: it can quote the failing url.
            tracing::warn!("{}", super::agent::webkit_load_error_line(id, &domain, code));
            let reason = if domain == "NSURLErrorDomain" && (-1206..=-1200).contains(&code) {
                format!("untrusted TLS certificate ({domain} {code})")
            } else {
                format!("{domain} error {code}")
            };
            proxy::set_load_error(id, &reason);
            // FORK(browser-tabs): the person's page itself says why (`Entry::failed`),
            // in place of the page that was there, as browsers do (`clear_failed`). A
            // toast only where part of the new page is on screen, or in an agent's.
            // Also for one that waits for a profile's Undo: it says so when it is back.
            let came_up = STATE.with_borrow(|s| s.pages.get(id).is_some_and(|p| p.came_up));
            let in_pane = !*agent_profile && (!partly || !came_up);
            let failing = error.userInfo().objectForKey(&*ns("NSErrorFailingURLStringKey")).and_then(|u| u.downcast::<NSString>().ok()).map(|u| u.to_string());
            // 102: the load became a download or went to another app.
            let left = domain == "WebKitErrorDomain" && code == 102;
            let unseen = STATE.with_borrow(|s| s.pages.get(id).filter(|p| p.page.unseen).map(|p| p.page.url.clone()));
            if unseen.is_some() {
                changed(id, |p| p.loading = false);
            }
            match failing.filter(|u| agent::allowed_url(u) && !left) {
                None if unseen.is_some() => send(Event::Failed {
                    browser: id.to_owned(),
                    url: unseen.unwrap_or_default(),
                    why: if left { "This link has no page: it is a download or opens another app." } else { super::registry::why_failed(&domain, code) },
                }),
                Some(url) if in_pane => {
                    if came_up {
                        clear_failed(id, *generation, &url);
                    }
                    send(Event::Failed { browser: id.to_owned(), why: super::registry::why_failed_at(&url, &domain, code), url });
                }
                // The page there stays, and what the load became says so itself.
                None if left && !*agent_profile => {}
                failing => send(Event::Notice {
                    browser: id.to_owned(),
                    title: "Page failed to load".into(),
                    body: super::registry::failed_notice(failing.as_deref(), &domain, code),
                    error: true,
                }),
            }
        }
        emit(id, &json!({ "method": "Page.frameStoppedLoading", "params": { "frameId": translate::FRAME } }));
        answer_navigations(id, *generation, None, Some(&text));
    }
}

/// Reads the page's user agent once, for `Browser.getVersion`.
fn user_agent(id: &str, generation: u64, web: &WKWebView) {
    let owned = id.to_owned();
    let block = RcBlock::new(move |result: *mut AnyObject, _error: *mut NSError| {
        guard::quiet("script answer (no error)", || {
            // SAFETY: WebKit hands the completion a valid object or null.
            let Some(ua) = unsafe { result.as_ref() }.and_then(|r| r.downcast_ref::<NSString>()).map(|s| s.to_string()) else { return };
            STATE.with_borrow_mut(|s| s.pages.get_mut(&owned).filter(|p| p.generation == generation).map(|p| p.user_agent = ua));
        });
    });
    // SAFETY: a main-thread call on a live view.
    unsafe { web.evaluateJavaScript_completionHandler(&ns("navigator.userAgent"), Some(&block)) };
}

#[cfg(all(test, target_os = "macos", feature = "browser-webkit"))]
mod background_visibility_tests {
    use super::*;
    use crate::browser::view;
    use base64::Engine as _;
    use objc2_app_kit::NSApplication;
    use objc2_foundation::{NSDate, NSRunLoop};
    use std::rc::Rc;

    fn pump_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let rl = NSRunLoop::mainRunLoop();
        while !done() {
            if Instant::now() >= deadline {
                return false;
            }
            let next = NSDate::dateWithTimeIntervalSinceNow(0.01);
            rl.runUntilDate(&next);
        }
        true
    }

    fn eval_js(web: &WKWebView, js: &str) -> Result<Value, String> {
        let mtm = mtm()?;
        let world = unsafe { WKContentWorld::pageWorld(mtm) };
        let out: Rc<RefCell<Option<Result<Value, String>>>> = Rc::new(RefCell::new(None));
        let slot = out.clone();
        let body = format!("const __v = await ({js}); return JSON.stringify(__v === undefined ? null : __v);");
        call_js(web, &body, &world, move |r| {
            *slot.borrow_mut() = Some(r);
        });
        assert!(
            pump_until(Duration::from_secs(5), || out.borrow().is_some()),
            "JS eval timed out: {js}"
        );
        out.borrow_mut().take().unwrap()
    }

    fn snap_mean_rgb(id: &str, web: &WKWebView) -> (f64, f64, f64) {
        let out: Rc<RefCell<Option<Result<Value, String>>>> = Rc::new(RefCell::new(None));
        let slot = out.clone();
        screenshot(
            id,
            web,
            Shot { jpeg: false, beyond: false, clip: None },
            move |r| {
                *slot.borrow_mut() = Some(r);
            },
        );
        assert!(
            pump_until(Duration::from_secs(5), || out.borrow().is_some()),
            "takeSnapshot timed out for {id}"
        );
        let val = out.borrow_mut().take().unwrap().expect("screenshot succeeded");
        let b64 = val["data"].as_str().expect("base64 data field");
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64).expect("valid base64");
        let img = image::load_from_memory(&bytes).expect("valid PNG").to_rgb8();
        let (mut r_sum, mut g_sum, mut b_sum, mut n) = (0u64, 0u64, 0u64, 0u64);
        for p in img.pixels() {
            r_sum += u64::from(p[0]);
            g_sum += u64::from(p[1]);
            b_sum += u64::from(p[2]);
            n += 1;
        }
        assert!(n > 0, "screenshot image has zero pixels");
        (r_sum as f64 / n as f64, g_sum as f64 / n as f64, b_sum as f64 / n as f64)
    }

    #[test]
    fn hidden_pane_error_names_browser_and_visible_flag() {
        let err = hidden_pane_error("b7");
        assert_eq!(
            err,
            "browser b7 is in a hidden tab or window and is not drawing: show its tab (or check `visible` in `herdr-app ls`) before sending input or taking screenshots"
        );
        let dirty = hidden_pane_error("b7\nfake");
        assert!(!dirty.contains('\n'), "id must be log_safe: {dirty:?}");
    }

    #[test]
    #[ignore = "requires OS main thread for AppKit/WKWebView; libtest runs #[test] on a worker thread"]
    fn background_tab_stays_live_and_fails_closed_when_keep_drawing_off() {
        let mtm = MainThreadMarker::new().expect("AppKit/WKWebView test must run on OS main thread");
        let _app = NSApplication::sharedApplication(mtm);
        let id = "test-bg-vis";
        let rect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(240.0, 180.0));
        // SAFETY: main-thread NSWindow and view creation for test isolation.
        let (window, wrapper) = unsafe {
            let win = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(mtm),
                NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(240.0, 180.0)),
                NSWindowStyleMask::Borderless,
                NSBackingStoreType::Buffered,
                false,
            );
            win.setReleasedWhenClosed(false);
            let wrapper = NSView::initWithFrame(NSView::alloc(mtm), rect);
            win.setContentView(Some(&wrapper));
            win.orderWindow_relativeTo(objc2_app_kit::NSWindowOrderingMode::Below, 0);
            (win, wrapper)
        };

        let container = view::create_container_for_test(id, rect).expect("container created");
        wrapper.addSubview(&container);
        open(id, container.clone(), BLANK.to_owned(), true, None);
        let web = web(id).expect("WKWebView created");
        view::set_keep_drawing(id, true);

        // Load solid red HTML.
        let html = "<!doctype html><html><body style='margin:0;width:100vw;height:100vh;background:#ff0000;'></body></html>";
        unsafe {
            let _ = web.loadHTMLString_baseURL(&ns(html), None);
        }
        assert!(
            pump_until(Duration::from_secs(5), || !unsafe { web.isLoading() }),
            "initial HTML load timed out"
        );
        // Settle initial paint.
        let _ = eval_js(&web, "new Promise(r => requestAnimationFrame(() => requestAnimationFrame(() => r(document.visibilityState))))");
        let (r0, g0, b0) = snap_mean_rgb(id, &web);
        eprintln!("visible red baseline RGB=({r0:.1}, {g0:.1}, {b0:.1})");
        assert!(r0 > 200.0 && g0 < 55.0, "expected red baseline, got ({r0:.1}, {g0:.1}, {b0:.1})");

        // Probe alphaValue candidates empirically while hidden.
        for (idx, (alpha, hex, expect_green)) in [(super::super::offscreen::ALPHA, "#00ff00", true), (0.0_f64, "#0000ff", false), (1.0_f64, "#00ff00", true)]
            .into_iter()
            .enumerate()
        {
            view::set_host_alpha_for_test(alpha);
            container.setHidden(true);
            assert!(!view::is_visible(id), "container hidden => is_visible must be false");
            assert!(view::is_parked(id), "keep_drawing=true => must park in offscreen host");
            assert!(!web.isHiddenOrHasHiddenAncestor(), "parked WKWebView must not be hidden");
            assert!(web.window().is_some(), "parked WKWebView must have a window");

            let stats = view::host_window_stats_for_test();
            let vis = eval_js(
                &web,
                &format!(
                    "new Promise(r => requestAnimationFrame(() => {{ document.documentElement.style.background='{hex}'; document.body.style.background='{hex}'; requestAnimationFrame(() => requestAnimationFrame(() => r(document.visibilityState))); }}))"
                ),
            )
            .expect("rAF eval succeeded");
            let (r, g, b) = snap_mean_rgb(id, &web);
            eprintln!("probe[{idx}] alpha={alpha} host_stats={stats:?} visibilityState={vis} hex={hex} RGB=({r:.1}, {g:.1}, {b:.1})");

            // Check hidden_error_for_step allows screenshots & input while parked.
            assert!(
                hidden_error_for_step(id, &web, &Step::Screenshot(Shot { jpeg: false, beyond: false, clip: None })).is_none(),
                "parked page must remain screenshot-able"
            );

            if alpha == super::super::offscreen::ALPHA {
                assert_eq!(vis.as_str(), Some("visible"), "the default alpha must report document.visibilityState === 'visible'");
                assert!(g > 200.0 && r < 55.0, "the default alpha must render fresh green frame, got ({r:.1}, {g:.1}, {b:.1})");
            } else if expect_green {
                assert_eq!(vis.as_str(), Some("visible"), "alpha={alpha} must report visible");
                assert!(g > 200.0 && r < 55.0, "alpha={alpha} must render fresh green frame, got ({r:.1}, {g:.1}, {b:.1})");
            }

            // Reset to red while visible between probes.
            container.setHidden(false);
            assert!(view::is_visible(id), "unhidden container => is_visible must be true");
            assert!(!view::is_parked(id), "unhidden container => must unpark");
            let superview = unsafe { web.superview() }.expect("web has superview");
            assert!(
                std::ptr::eq(Retained::as_ptr(&superview), Retained::as_ptr(&container)),
                "unhidden web must return to PageContainer"
            );
            let _ = eval_js(&web, "new Promise(r => { document.documentElement.style.background='#ff0000'; document.body.style.background='#ff0000'; requestAnimationFrame(() => requestAnimationFrame(() => r(true))); })");
        }

        // Restore default alpha.
        view::set_host_alpha_for_test(super::super::offscreen::ALPHA);

        // Verify ancestor hide (how GPUI hides a tab) also parks the page.
        wrapper.setHidden(true);
        let ancestor_parked = view::is_parked(id);
        let ancestor_visible = view::is_visible(id);
        eprintln!("ancestor hide: is_visible={ancestor_visible} is_parked={ancestor_parked}");
        assert!(!ancestor_visible, "ancestor hidden => is_visible must be false");
        assert!(ancestor_parked, "ancestor hidden => viewDidHide must park page");
        wrapper.setHidden(false);
        assert!(view::is_visible(id), "ancestor unhidden => is_visible must be true");
        assert!(!view::is_parked(id), "ancestor unhidden => must unpark");

        // Negative control: keep_drawing=false + hidden => fails closed, no host window left.
        view::set_keep_drawing(id, false);
        container.setHidden(true);
        assert!(!view::is_visible(id));
        assert!(!view::is_parked(id));
        assert!(web.isHiddenOrHasHiddenAncestor());
        assert!(is_web_hidden(id, &web));
        assert!(!view::host_window_exists_for_test(), "offscreen host must be released when empty");

        let steps = [
            Step::Screenshot(Shot { jpeg: false, beyond: false, clip: None }),
            Step::Mouse(Mouse { kind: MouseKind::Down, x: 10.0, y: 10.0, button: Button::Left, clicks: 1, mods: Mods::default(), dx: 0.0, dy: 0.0 }),
            Step::Key(Key { up: false, code: 0, chars: "a".into(), plain: "a".into(), mods: Mods::default() }),
            Step::InsertText("hello".into()),
        ];
        for step in &steps {
            let err = hidden_error_for_step(id, &web, step).expect("hidden page must fail closed");
            assert!(err.contains("hidden tab or window"), "unexpected error: {err}");
        }

        // Cleanup.
        close(id);
        view::remove(id);
        assert!(!view::host_window_exists_for_test(), "offscreen host must not linger after cleanup");
        window.orderOut(None);
        window.close();
    }
}

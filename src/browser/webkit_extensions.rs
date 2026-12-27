//! Person-profile-only `WKWebExtensionController` host for `browser-webkit`
//! (macOS 15.4+): loads configured/discovered unpacked WebExtensions, exposes
//! person-profile panes as `WKWebExtensionWindow` / `WKWebExtensionTab`
//! adapters (a sign-in window is a tab too, see `create_popup` in webkit.rs), bridges allowlisted native messaging hosts (such as 1Password)
//! over Chrome's 4-byte LE framed-stdio protocol, and presents native
//! `NSPopover` action popups.
//!
//! Security boundary: agent-profile `WKWebView`s (`agent_profile == true`)
//! NEVER receive this controller, are NEVER registered as tabs, and are NEVER
//! returned by `HerdrExtWindow`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::ptr::NonNull;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyClass, AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread as _, DefinedClass as _, MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send};
use objc2_app_kit::{NSApplication, NSView};
use objc2_foundation::{
    NSArray, NSBundle, NSData, NSDate, NSDictionary, NSError, NSJSONReadingOptions, NSJSONSerialization, NSJSONWritingOptions,
    NSLocalizedDescriptionKey, NSNotFound, NSPoint, NSRect, NSRectEdge, NSSet, NSSize, NSString, NSUInteger, NSURL,
    NSURLRequest, NSUUID,
};
use objc2_web_kit::{
    WKWebExtension, WKWebExtensionAction, WKWebExtensionContext, WKWebExtensionContextPermissionStatus,
    WKWebExtensionController, WKWebExtensionControllerConfiguration, WKWebExtensionControllerDelegate,
    WKWebExtensionMatchPattern, WKWebExtensionMessagePort, WKWebExtensionPermission, WKWebExtensionTab,
    WKWebExtensionTabChangedProperties, WKWebExtensionTabConfiguration, WKWebExtensionWindow,
    WKWebExtensionWindowState, WKWebExtensionWindowType, WKUserScript, WKUserScriptInjectionTime, WKWebView,
};
use serde_json::{Value, json};

use super::prefs::{self, ExtensionEntry};
use super::reply; // FORK(callback-guard)
use crate::fork::guard;
use super::webkit_ext_compat;
use super::webkit_ext_helpers::{self, EXTENSION_CONTROLLER_UUID, NativeHostSpec, StartGate};

/// The longest a page's first load waits for the extensions to start. Once per run
/// of the app; a small extension takes about a second on a slow Mac.
const START_LIMIT: Duration = Duration::from_secs(5);

/// One loaded WebExtension context and its metadata.
struct LoadedExtension {
    unique_id: String,
    display_name: String,
    native_origin: Option<String>,
    context: Retained<WKWebExtensionContext>,
}

/// One active persistent native messaging port (`connectNative`).
struct ActivePort {
    port: Retained<WKWebExtensionMessagePort>,
    /// Dropping the sender closes the writer thread's channel and child stdin.
    writer_tx: Option<mpsc::Sender<Vec<u8>>>,
    child: Arc<Mutex<Option<Child>>>,
}

type ReplyBlock = RcBlock<dyn Fn(*mut AnyObject, *mut NSError)>;

/// One in-flight one-shot `sendNativeMessage` call and its child handle so
/// shutdown can always kill and reap it.
struct PendingReply {
    reply: ReplyBlock,
    child: Arc<Mutex<Option<Child>>>,
}

/// Messages sent from native-messaging background threads back to the macOS main thread.
enum NativeHostEvent {
    Message { port_id: u64, bytes: Vec<u8> },
    Exited { port_id: u64, reason: Option<String> },
    OneShotReply { reply_id: u64, outcome: Result<Option<Vec<u8>>, String> },
}

#[derive(Default)]
struct ExtState {
    initialized: bool,
    down: bool,
    native_tx: Option<async_channel::Sender<NativeHostEvent>>,
    controller: Option<Retained<WKWebExtensionController>>,
    delegate: Option<Retained<HerdrExtensionDelegate>>,
    window: Option<Retained<HerdrExtWindow>>,
    /// Person-profile tabs only, keyed by browser id.
    tabs: HashMap<String, Retained<HerdrExtTab>>,
    /// Stable ordering of open person-profile tabs.
    tab_order: Vec<String>,
    /// Currently active (focused or last-focused) person-profile browser id.
    active_browser: Option<String>,
    /// The page that was active before the sign-in window that is now.
    page_before_popup: Option<String>,
    /// Loaded extension contexts.
    extensions: Vec<LoadedExtension>,
    /// Active persistent native messaging ports, keyed by port id.
    ports: HashMap<u64, ActivePort>,
    next_port_id: u64,
    /// Pending one-shot `sendNativeMessage` reply blocks and child handles.
    pending_replies: HashMap<u64, PendingReply>,
    next_reply_id: u64,
    /// Page loads held until every extension has started.
    start: StartGate<Load>,
}

type Load = Box<dyn FnOnce()>;

thread_local! {
    static EXT_STATE: RefCell<ExtState> = RefCell::new(ExtState::default());
}

fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

/// What a guarded callback (`reply`) tells the extension when its own code panicked.
const BUG: &str = "the browser hit a bug here; crash.log has the details";

/// Answers a completion handler with `BUG` as the error.
fn answer_bug(handler: &block2::DynBlock<dyn Fn(*mut NSError)>) {
    let err = ns_error(-1, BUG);
    handler.call((Retained::as_ptr(&err) as *mut NSError,));
}

fn ns_error(code: isize, message: &str) -> Retained<NSError> {
    let domain = ns("dev.herdr.webkit-extensions");
    let desc = ns(message);
    // SAFETY: NSLocalizedDescriptionKey is a valid static NSString key.
    let key: &NSString = unsafe { NSLocalizedDescriptionKey };
    let desc_obj: &AnyObject = desc.as_ref();
    let user_info = NSDictionary::from_slices(&[key], &[desc_obj]);
    // SAFETY: valid domain, code, and userInfo dictionary.
    unsafe { NSError::errorWithDomain_code_userInfo(&domain, code, Some(&user_info)) }
}

/// Checks whether the running macOS WebKit framework provides `WKWebExtensionController` (macOS 15.4+).
fn runtime_available() -> bool {
    AnyClass::get(c"WKWebExtensionController").is_some()
}

/// Resolves the default extensions auto-discovery directory: `<passwd_home>/.config/herdr/extensions`.
fn default_extensions_dir() -> Option<PathBuf> {
    crate::fork::astrolabe::account_home()
        .ok()
        .map(|home| home.join(".config").join("herdr").join("extensions"))
}

/// Where copies made for WebKit go (`webkit_ext_compat`). None: the app has no
/// bundle id (a bare binary), so there is no folder of its own.
fn copies_dir() -> Option<PathBuf> {
    let bundle_id = NSBundle::mainBundle().bundleIdentifier()?.to_string();
    let home = crate::fork::astrolabe::account_home().ok()?;
    Some(home.join("Library/Caches").join(bundle_id).join("AstrolabeExtensions"))
}

/// Expands a leading `~/` against the account home directory when present.
fn expand_entry_path(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/")
        && let Ok(home) = crate::fork::astrolabe::account_home()
    {
        return home.join(rest);
    }
    PathBuf::from(raw)
}

/// Starts the main-thread dispatcher for native-messaging background threads.
pub fn set_executor(fg: gpui::ForegroundExecutor) {
    let already = EXT_STATE.with_borrow(|s| s.native_tx.is_some());
    if already {
        return;
    }
    let (tx, rx) = async_channel::unbounded::<NativeHostEvent>();
    fg.spawn(async move {
        while let Ok(ev) = rx.recv().await {
            match ev {
                NativeHostEvent::Message { port_id, bytes } => deliver_native_message(port_id, bytes),
                NativeHostEvent::Exited { port_id, reason } => native_host_exited(port_id, reason),
                NativeHostEvent::OneShotReply { reply_id, outcome } => finish_one_shot_reply(reply_id, outcome),
            }
        }
    })
    .detach();
    EXT_STATE.with_borrow_mut(|s| s.native_tx = Some(tx));
}

/// Returns the person-profile `WKWebExtensionController`, lazily initializing it
/// and loading configured/discovered extensions on first person-profile page open.
/// Returns `None` if macOS < 15.4, the app is shutting down, or no extensions
/// are configured or discovered.
pub fn controller_for_person(mtm: MainThreadMarker) -> Option<Retained<WKWebExtensionController>> {
    let existing = EXT_STATE.with_borrow(|s| {
        if s.down {
            Some(None)
        } else if s.initialized {
            Some(s.controller.clone())
        } else {
            None
        }
    });
    if let Some(ctrl) = existing {
        return ctrl;
    }

    let configured: Vec<ExtensionEntry> = prefs::get()
        .extensions
        .into_iter()
        .map(|e| ExtensionEntry {
            path: expand_entry_path(&e.path).to_string_lossy().into_owned(),
            native_origin: e.native_origin,
        })
        .collect();
    let ext_dir = default_extensions_dir();
    let entries = webkit_ext_helpers::discover_extension_entries(&configured, ext_dir.as_deref());

    if entries.is_empty() {
        EXT_STATE.with_borrow_mut(|s| s.initialized = true);
        return None;
    }

    if !runtime_available() {
        tracing::warn!(
            "browser: {} WebExtension(s) configured, but WKWebExtensionController requires macOS 15.4+",
            entries.len()
        );
        EXT_STATE.with_borrow_mut(|s| s.initialized = true);
        return None;
    }

    let delegate = HerdrExtensionDelegate::new(mtm);
    let window = HerdrExtWindow::new(mtm);

    // SAFETY: main-thread WebKit constructors for WKWebExtensionController (checked available above).
    let controller = unsafe {
        let config = NSUUID::initWithUUIDString(NSUUID::alloc(), &ns(EXTENSION_CONTROLLER_UUID))
            .map(|uuid| WKWebExtensionControllerConfiguration::configurationWithIdentifier(&uuid, mtm))
            .unwrap_or_else(|| WKWebExtensionControllerConfiguration::defaultConfiguration(mtm));
        let default_store = objc2_web_kit::WKWebsiteDataStore::defaultDataStore(mtm);
        config.setDefaultWebsiteDataStore(Some(&default_store));
        // Extension pages get the Chrome APIs WebKit lacks (webkit_ext_compat.rs).
        let pages = config.webViewConfiguration();
        let compat = WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            &ns(webkit_ext_compat::SCRIPT),
            WKUserScriptInjectionTime::AtDocumentStart,
            false,
        );
        pages.userContentController().addUserScript(&compat);
        super::webkit_ext_idle::install(mtm, &pages.userContentController());
        config.setWebViewConfiguration(Some(&pages));
        let ctrl = WKWebExtensionController::initWithConfiguration(WKWebExtensionController::alloc(mtm), &config);
        ctrl.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        ctrl
    };

    EXT_STATE.with_borrow_mut(|s| {
        s.initialized = true;
        s.controller = Some(controller.clone());
        s.delegate = Some(delegate);
        s.window = Some(window.clone());
    });

    // Notify WebKit of Herdr's single person-profile window after dropping EXT_STATE borrow.
    // SAFETY: main-thread notification on a live controller.
    unsafe {
        controller.didOpenWindow(ProtocolObject::from_ref(&*window));
        controller.didFocusWindow(Some(ProtocolObject::from_ref(&*window)));
    }

    EXT_STATE.with_borrow_mut(|s| s.start.expect(entries.len()));
    for entry in entries {
        load_extension(mtm, &controller, entry);
    }
    super::webkit::after(START_LIMIT, || {
        if let Some(loads) = EXT_STATE.with_borrow_mut(|s| s.start.give_up()) {
            tracing::warn!("browser: the extensions took over {START_LIMIT:?} to start; {} page(s) load without waiting", loads.len());
            loads.into_iter().for_each(|load| load());
        }
    });

    Some(controller)
}

/// Runs `load`, a **person-profile** page's first load, once the extensions
/// have started. A content script speaks to its background page as soon as its
/// page opens, and WebKit drops what it says before the background listens:
/// 1Password asks for its setup once, so on that page it would stay silent
/// until a reload.
pub fn when_started(load: impl FnOnce() + 'static) {
    if let Some(load) = EXT_STATE.with_borrow_mut(|s| s.start.hold(Box::new(load))) {
        load();
    }
}

/// One extension's start is over when this is dropped, however it went: a
/// return on an error, a panic, or WebKit letting its handler go unanswered.
struct Starting;

impl Drop for Starting {
    fn drop(&mut self) {
        // `try_with`: a handler can outlive this thread's state at exit.
        let loads = EXT_STATE.try_with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.start.one_done())).ok().flatten();
        loads.into_iter().flatten().for_each(|load| load());
    }
}

/// Asynchronously loads one unpacked WebExtension directory into `controller`.
fn load_extension(mtm: MainThreadMarker, controller: &WKWebExtensionController, entry: ExtensionEntry) {
    let starting = Starting;
    let path = PathBuf::from(&entry.path);
    if !path.is_dir() || !path.join("manifest.json").is_file() {
        tracing::warn!(
            "browser: skipping WebExtension {} (missing directory or manifest.json)",
            super::log_safe(&entry.path)
        );
        return;
    }
    // From the extension's own folder, so its saved data stays with it when a copy is loaded.
    let unique_id = webkit_ext_helpers::deterministic_extension_id(&path);
    let folder = match copies_dir() {
        Some(copies) => webkit_ext_compat::loadable(&path, &copies.join(&unique_id)).unwrap_or_else(|e| {
            tracing::warn!("browser: could not prepare WebExtension {}, loading it as it is: {e}", super::log_safe(&entry.path));
            path.clone()
        }),
        None => path.clone(),
    };
    let Some(path_str) = folder.to_str() else {
        tracing::warn!("browser: skipping WebExtension with non-UTF-8 path");
        return;
    };
    let native_origin = entry.native_origin.clone();
    let label_for_log = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("extension")
        .to_owned();
    let controller = controller.retain();
    let url = NSURL::fileURLWithPath_isDirectory(&ns(path_str), true);

    let starting = Cell::new(Some(starting));
    let done = RcBlock::new(move |ext_ptr: *mut WKWebExtension, err_ptr: *mut NSError| {
        guard::quiet("extension loaded", || {
            let starting = starting.take();
            if EXT_STATE.with_borrow(|s| s.down) {
                return;
            }
            if !err_ptr.is_null() {
                // SAFETY: WebKit hands a valid NSError pointer when non-null.
                let msg = unsafe { (*err_ptr).localizedDescription().to_string() };
                tracing::warn!(
                    "browser: failed to parse WebExtension {}: {msg}",
                    super::log_safe(&label_for_log)
                );
                return;
            }
            // SAFETY: WebKit hands a valid WKWebExtension pointer when non-null.
            let Some(ext) = (unsafe { Retained::retain(ext_ptr) }) else {
                tracing::warn!(
                    "browser: WebExtension {} returned nil without error",
                    super::log_safe(&label_for_log)
                );
                return;
            };

            // SAFETY: main-thread WebKit reads and context setup.
            unsafe {
                let errors = ext.errors();
                for err in errors.iter() {
                    tracing::warn!(
                        "browser: WebExtension {} parse warning: {}",
                        super::log_safe(&label_for_log),
                        err.localizedDescription()
                    );
                }

                let display_name = ext
                    .displayName()
                    .map(|s| s.to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| label_for_log.clone());

                let ctx = WKWebExtensionContext::contextForExtension(&ext);
                ctx.setUniqueIdentifier(&ns(&unique_id));
                ctx.setInspectable(cfg!(debug_assertions));

                // Grant permissions requested in manifest.json since the user explicitly
                // installed/configured this extension for their person profile.
                let requested_perms = ext.requestedPermissions();
                for perm in requested_perms.iter() {
                    ctx.setPermissionStatus_forPermission(
                        WKWebExtensionContextPermissionStatus::GrantedExplicitly,
                        &perm,
                    );
                }
                let requested_patterns = ext.requestedPermissionMatchPatterns();
                for pattern in requested_patterns.iter() {
                    ctx.setPermissionStatus_forMatchPattern(
                        WKWebExtensionContextPermissionStatus::GrantedExplicitly,
                        &pattern,
                    );
                }

                // Register before loadExtensionContext_error so any synchronous delegate
                // callbacks during load can resolve this extension's configured native_origin.
                EXT_STATE.with_borrow_mut(|s| {
                    s.extensions.push(LoadedExtension {
                        unique_id: unique_id.clone(),
                        display_name: display_name.clone(),
                        native_origin: native_origin.clone(),
                        context: ctx.clone(),
                    });
                });

                if let Err(err) = controller.loadExtensionContext_error(&ctx) {
                    EXT_STATE.with_borrow_mut(|s| {
                        s.extensions.retain(|e| e.unique_id != unique_id);
                    });
                    tracing::warn!(
                        "browser: failed to load WebExtension {}: {}",
                        super::log_safe(&display_name),
                        err.localizedDescription()
                    );
                    return;
                }

                tracing::info!(
                    "browser: loaded WebExtension {} (id={})",
                    super::log_safe(&display_name),
                    super::log_safe(&unique_id)
                );
                super::webkit::notify_extensions_changed();

                if ext.hasBackgroundContent() {
                    let bg_name = display_name.clone();
                    let starting = Cell::new(starting);
                    let bg_done = RcBlock::new(move |bg_err: *mut NSError| {
                        guard::quiet("background content loaded", || {
                            let _started = starting.take();
                            if !bg_err.is_null() {
                                let msg = (*bg_err).localizedDescription().to_string();
                                tracing::warn!(
                                    "browser: WebExtension {} background failed to load: {msg}",
                                    super::log_safe(&bg_name)
                                );
                            } else {
                                tracing::debug!(
                                    "browser: WebExtension {} background content ready",
                                    super::log_safe(&bg_name)
                                );
                            }
                        });
                    });
                    ctx.loadBackgroundContentWithCompletionHandler(&bg_done);
                }
            }
        });
    });

    // SAFETY: main-thread async WebKit extension loader.
    unsafe {
        WKWebExtension::extensionWithResourceBaseURL_completionHandler(&url, &done, mtm);
    }
}

/// Registers a newly opened **person-profile** page with the extension controller.
/// Caller (`webkit.rs`) MUST ensure `!agent_profile`.
pub fn did_open_tab(mtm: MainThreadMarker, browser_id: &str, web: &WKWebView) {
    let ctrl = EXT_STATE.with_borrow(|s| s.controller.clone());
    let Some(ctrl) = ctrl else { return };

    let tab = HerdrExtTab::new(mtm, browser_id, web);
    let prev_active = EXT_STATE.with_borrow_mut(|s| {
        if let Some(old_pos) = s.tab_order.iter().position(|id| id == browser_id) {
            s.tab_order.remove(old_pos);
        }
        s.tab_order.push(browser_id.to_owned());
        s.tabs.insert(browser_id.to_owned(), tab.clone());
        let prev = s
            .active_browser
            .as_deref()
            .and_then(|id| s.tabs.get(id).cloned());
        if s.active_browser.is_none() {
            s.active_browser = Some(browser_id.to_owned());
        }
        prev
    });

    // SAFETY: main-thread controller notifications after dropping EXT_STATE borrow.
    unsafe {
        ctrl.didOpenTab(ProtocolObject::from_ref(&*tab));
        if prev_active.is_none() {
            ctrl.didActivateTab_previousActiveTab(ProtocolObject::from_ref(&*tab), None);
        }
    }
}

/// Unregisters a closing **person-profile** page from the extension controller.
pub fn did_close_tab(browser_id: &str) {
    let (ctrl, tab, next_active, window_closing) = EXT_STATE.with_borrow_mut(|s| {
        let Some(tab) = s.tabs.remove(browser_id) else {
            return (None, None, None, false);
        };
        if let Some(pos) = s.tab_order.iter().position(|id| id == browser_id) {
            s.tab_order.remove(pos);
        }
        let next = if s.active_browser.as_deref() == Some(browser_id) {
            s.active_browser = webkit_ext_helpers::next_active_tab(s.page_before_popup.take().as_deref(), &s.tab_order);
            s.active_browser.as_deref().and_then(|id| s.tabs.get(id).cloned())
        } else {
            None
        };
        (s.controller.clone(), Some(tab), next, s.down)
    });

    if let (Some(ctrl), Some(tab)) = (ctrl, tab) {
        // SAFETY: main-thread controller notification after dropping EXT_STATE borrow.
        unsafe {
            ctrl.didCloseTab_windowIsClosing(ProtocolObject::from_ref(&*tab), window_closing);
            if let Some(next) = next_active {
                ctrl.didActivateTab_previousActiveTab(
                    ProtocolObject::from_ref(&*next),
                    Some(ProtocolObject::from_ref(&*tab)),
                );
            }
        }
    }
}

/// Marks a **person-profile** page as the active tab for extensions.
pub fn did_activate_tab(browser_id: &str) {
    let (ctrl, activated, previous) = EXT_STATE.with_borrow_mut(|s| {
        let Some(tab) = s.tabs.get(browser_id).cloned() else {
            return (None, None, None);
        };
        if s.active_browser.as_deref() == Some(browser_id) {
            return (None, None, None);
        }
        let prev = s
            .active_browser
            .as_deref()
            .and_then(|id| s.tabs.get(id).cloned());
        let was = s.active_browser.replace(browser_id.to_owned());
        if webkit_ext_helpers::popup_of_tab(browser_id).is_none() {
            s.page_before_popup = None;
        } else if was.as_deref().is_some_and(|id| webkit_ext_helpers::popup_of_tab(id).is_none()) {
            s.page_before_popup = was;
        }
        (s.controller.clone(), Some(tab), prev)
    });

    if let (Some(ctrl), Some(tab)) = (ctrl, activated) {
        // SAFETY: main-thread controller notification after dropping EXT_STATE borrow.
        unsafe {
            let prev_proto = previous.as_deref().map(ProtocolObject::from_ref);
            ctrl.didActivateTab_previousActiveTab(ProtocolObject::from_ref(&*tab), prev_proto);
        }
    }
}

/// The person went from sign-in window `tab` back to a main window: if it is the
/// active tab, the page before it is again.
pub fn did_leave_popup(tab: &str) {
    let next = EXT_STATE.with_borrow(|s| {
        (s.active_browser.as_deref() == Some(tab))
            .then(|| webkit_ext_helpers::next_active_tab(s.page_before_popup.as_deref(), &s.tab_order))
            .flatten()
    });
    if let Some(next) = next {
        did_activate_tab(&next);
    }
}

/// Notifies extensions that properties (URL, title, loading) changed on a **person-profile** tab.
pub fn did_change_tab_properties(browser_id: &str, properties: WKWebExtensionTabChangedProperties) {
    let (ctrl, tab) = EXT_STATE.with_borrow(|s| {
        (s.controller.clone(), s.tabs.get(browser_id).cloned())
    });
    if let (Some(ctrl), Some(tab)) = (ctrl, tab) {
        // SAFETY: main-thread controller notification after dropping EXT_STATE borrow.
        unsafe {
            ctrl.didChangeTabProperties_forTab(properties, ProtocolObject::from_ref(&*tab));
        }
    }
}

/// Returns the number of loaded person-profile WebExtensions.
pub fn loaded_extension_count() -> usize {
    EXT_STATE.with_borrow(|s| s.extensions.len())
}

/// Returns true when at least one person-profile WebExtension is loaded.
pub fn has_loaded_extensions() -> bool {
    loaded_extension_count() > 0
}

/// Invokes a loaded WebExtension's toolbar action for `browser_id` (person profile only).
pub fn perform_action(browser_id: &str, extension: Option<&str>) -> Result<Value, String> {
    let (tab, matched) = EXT_STATE.with_borrow(|s| {
        let tab = s.tabs.get(browser_id).cloned();
        let found = if let Some(query) = extension {
            let needle = query.to_ascii_lowercase();
            s.extensions
                .iter()
                .find(|e| {
                    e.unique_id.eq_ignore_ascii_case(query)
                        || e.display_name.eq_ignore_ascii_case(query)
                        || e.display_name.to_ascii_lowercase().contains(&needle)
                })
                .map(|e| (e.unique_id.clone(), e.display_name.clone(), e.context.clone()))
        } else {
            s.extensions
                .first()
                .map(|e| (e.unique_id.clone(), e.display_name.clone(), e.context.clone()))
        };
        (tab, found)
    });

    let Some((ext_id, ext_name, ctx)) = matched else {
        return Err(match extension {
            Some(q) => format!("no loaded WebExtension matching {q:?}"),
            None => "no WebExtensions are loaded (add unpacked extensions under ~/.config/herdr/extensions/ or settings.json browser.extensions)".to_owned(),
        });
    };
    let Some(tab) = tab else {
        return Err(format!("browser {browser_id} is not registered as a person-profile extension tab"));
    };
    // The extension's popup asks for the active tab, and a press on the header
    // isn't one in the page. A page out of sight can't show the popup.
    if super::view::is_visible(browser_id) {
        did_activate_tab(browser_id);
    }

    // SAFETY: main-thread WebKit action invocation after dropping EXT_STATE borrow.
    unsafe {
        ctx.performActionForTab(Some(ProtocolObject::from_ref(&*tab)));
    }
    Ok(json!({
        "browser": browser_id,
        "extension": ext_name,
        "id": ext_id,
    }))
}

/// Shuts down the extension controller, disconnects all native messaging ports,
/// kills and reaps any spawned native host processes, and fails any pending replies.
pub fn shutdown() {
    let (ctrl, window, contexts, ports, replies) = EXT_STATE.with_borrow_mut(|s| {
        s.down = true;
        s.start = StartGate::default();
        s.native_tx.take();
        let ctrl = s.controller.take();
        let window = s.window.take();
        let _delegate = s.delegate.take();
        s.tabs.clear();
        s.tab_order.clear();
        s.active_browser = None;
        let contexts: Vec<Retained<WKWebExtensionContext>> =
            s.extensions.drain(..).map(|e| e.context).collect();
        let ports: Vec<ActivePort> = s.ports.drain().map(|(_, p)| p).collect();
        let replies: Vec<PendingReply> = s.pending_replies.drain().map(|(_, r)| r).collect();
        (ctrl, window, contexts, ports, replies)
    });

    for mut active in ports {
        active.writer_tx.take();
        kill_and_reap_child(&active.child);
        // SAFETY: main-thread port cleanup during shutdown.
        unsafe {
            active.port.setMessageHandler(None);
            active.port.setDisconnectHandler(None);
            if !active.port.isDisconnected() {
                active.port.disconnect();
            }
        }
    }

    if !replies.is_empty() {
        let err = ns_error(100, "browser is shutting down");
        for pending in replies {
            kill_and_reap_child(&pending.child);
            pending.reply.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
        }
    }

    if let Some(ctrl) = ctrl {
        for ctx in contexts {
            // SAFETY: main-thread unload during shutdown.
            let _ = unsafe { ctrl.unloadExtensionContext_error(&ctx) };
        }
        if let Some(window) = window {
            // SAFETY: main-thread window close notification during shutdown.
            unsafe { ctrl.didCloseWindow(ProtocolObject::from_ref(&*window)) };
        }
        // SAFETY: clear weak delegate pointer.
        unsafe { ctrl.setDelegate(None) };
    }
}

/// Kills and reaps a native messaging child process without blocking the main thread.
fn kill_and_reap_child(slot: &Arc<Mutex<Option<Child>>>) {
    let child = slot.lock().ok().and_then(|mut guard| guard.take());
    if let Some(mut child) = child {
        let _ = child.kill();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

/// Kills and reaps a native messaging child process synchronously on a worker thread.
fn kill_and_reap_child_sync(slot: &Arc<Mutex<Option<Child>>>) {
    let child = slot.lock().ok().and_then(|mut guard| guard.take());
    if let Some(mut child) = child {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Serializes an ObjC JSON-compatible object to UTF-8 JSON bytes.
/// Validates via `isValidJSONObject:` inside a 1-element `NSArray` first so
/// non-JSON values (like `NaN` or `NSDate`) return `Err` instead of throwing an
/// uncaught `NSInvalidArgumentException`.
fn serialize_ns_json(obj: &AnyObject) -> Result<Vec<u8>, String> {
    let wrapper = NSArray::from_slice(&[obj]);
    // SAFETY: `wrapper` is a valid NSArray; isValidJSONObject checks recursively without throwing.
    if !unsafe { NSJSONSerialization::isValidJSONObject(&wrapper) } {
        return Err("message is not valid JSON".to_owned());
    }
    // SAFETY: validated JSON-compatible ObjC object.
    let data = unsafe {
        NSJSONSerialization::dataWithJSONObject_options_error(obj, NSJSONWritingOptions::FragmentsAllowed)
    }
    .map_err(|e| e.localizedDescription().to_string())?;
    Ok(data.to_vec())
}

/// Deserializes UTF-8 JSON bytes into an ObjC JSON object (`NSDictionary`/`NSArray`/etc.).
fn deserialize_ns_json(bytes: &[u8]) -> Result<Retained<AnyObject>, String> {
    let data = NSData::with_bytes(bytes);
    NSJSONSerialization::JSONObjectWithData_options_error(&data, NSJSONReadingOptions::FragmentsAllowed)
        .map_err(|e| e.localizedDescription().to_string())
}

/// Looks up the configured `native_origin` for an extension context, falling
/// back to the allowlisted host's default origin.
fn origin_for_context(ctx: &WKWebExtensionContext, spec: NativeHostSpec) -> String {
    // SAFETY: main-thread read of WKWebExtensionContext.uniqueIdentifier.
    let uid = unsafe { ctx.uniqueIdentifier().to_string() };
    EXT_STATE
        .with_borrow(|s| {
            s.extensions
                .iter()
                .find(|e| e.unique_id == uid)
                .and_then(|e| e.native_origin.clone())
        })
        .unwrap_or_else(|| spec.default_origin.to_owned())
}

/// Delivers one framed JSON message read from a native host back to its `WKWebExtensionMessagePort`
/// on the main thread.
fn deliver_native_message(port_id: u64, bytes: Vec<u8>) {
    let port = EXT_STATE.with_borrow(|s| s.ports.get(&port_id).map(|p| p.port.clone()));
    let Some(port) = port else { return };
    // SAFETY: main-thread check on a live port.
    if unsafe { port.isDisconnected() } {
        return;
    }
    match deserialize_ns_json(&bytes) {
        Ok(obj) => {
            // SAFETY: main-thread send of a valid JSON-serializable ObjC object.
            unsafe {
                port.sendMessage_completionHandler(Some(&obj), None);
            }
        }
        Err(e) => {
            tracing::warn!("browser: native messaging host returned invalid JSON ({e})");
        }
    }
}

/// Cleans up a native messaging port on the main thread when its child process exits or errors.
fn native_host_exited(port_id: u64, reason: Option<String>) {
    let active = EXT_STATE.with_borrow_mut(|s| s.ports.remove(&port_id));
    let Some(mut active) = active else { return };
    active.writer_tx.take();
    kill_and_reap_child(&active.child);
    // SAFETY: main-thread disconnect on a live port.
    unsafe {
        active.port.setMessageHandler(None);
        active.port.setDisconnectHandler(None);
        if !active.port.isDisconnected() {
            if let Some(msg) = reason {
                let err = ns_error(102, &msg);
                active.port.disconnectWithError(Some(&err));
            } else {
                active.port.disconnect();
            }
        }
    }
}

/// Completes a pending one-shot `sendNativeMessage` reply handler on the main thread.
fn finish_one_shot_reply(reply_id: u64, outcome: Result<Option<Vec<u8>>, String>) {
    let pending = EXT_STATE.with_borrow_mut(|s| s.pending_replies.remove(&reply_id));
    let Some(pending) = pending else { return };
    kill_and_reap_child(&pending.child);
    let reply = pending.reply;
    match outcome {
        Ok(Some(bytes)) => match deserialize_ns_json(&bytes) {
            Ok(obj) => reply.call((Retained::as_ptr(&obj) as *mut AnyObject, std::ptr::null_mut())),
            Err(e) => {
                let err = ns_error(103, &format!("invalid JSON from native host: {e}"));
                reply.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
            }
        },
        Ok(None) => reply.call((std::ptr::null_mut(), std::ptr::null_mut())),
        Err(msg) => {
            let err = ns_error(104, &msg);
            reply.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
        }
    }
}

// ---- WKWebExtensionWindow adapter ------------------------------------------

define_class!(
    // SAFETY: NSObject has no subclassing requirements; HerdrExtWindow has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrWebExtensionWindow"]
    struct HerdrExtWindow;

    unsafe impl NSObjectProtocol for HerdrExtWindow {}

    unsafe impl WKWebExtensionWindow for HerdrExtWindow {
        #[unsafe(method_id(tabsForWebExtensionContext:))]
        fn tabs_for_context(
            &self,
            _context: &WKWebExtensionContext,
        ) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionTab>>> {
            guard::run("tabs_for_context", NSArray::new, || {
                let tabs: Vec<Retained<ProtocolObject<dyn WKWebExtensionTab>>> = EXT_STATE.with_borrow(|s| {
                    s.tab_order
                        .iter()
                        .filter_map(|id| s.tabs.get(id).map(|t| ProtocolObject::from_retained(t.clone())))
                        .collect()
                });
                NSArray::from_retained_slice(&tabs)
            })
        }

        #[unsafe(method_id(activeTabForWebExtensionContext:))]
        fn active_tab_for_context(
            &self,
            _context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionTab>>> {
            guard::run("active_tab_for_context", || None, || {
                EXT_STATE.with_borrow(|s| {
                    s.active_browser
                        .as_deref()
                        .and_then(|id| s.tabs.get(id))
                        .or_else(|| webkit_ext_helpers::next_active_tab(None, &s.tab_order).and_then(|id| s.tabs.get(&id)))
                        .map(|t| ProtocolObject::from_retained(t.clone()))
                })
            })
        }

        #[unsafe(method(windowTypeForWebExtensionContext:))]
        fn window_type_for_context(&self, _context: &WKWebExtensionContext) -> WKWebExtensionWindowType {
            WKWebExtensionWindowType::Normal
        }

        #[unsafe(method(windowStateForWebExtensionContext:))]
        fn window_state_for_context(&self, _context: &WKWebExtensionContext) -> WKWebExtensionWindowState {
            WKWebExtensionWindowState::Normal
        }

        #[unsafe(method(isPrivateForWebExtensionContext:))]
        fn is_private_for_context(&self, _context: &WKWebExtensionContext) -> bool {
            false
        }

        #[unsafe(method(frameForWebExtensionContext:))]
        fn frame_for_context(&self, _context: &WKWebExtensionContext) -> NSRect {
            guard::run("frame_for_context", || NSRect::ZERO, || {
                let Some(mtm) = MainThreadMarker::new() else {
                    return NSRect::ZERO;
                };
                NSApplication::sharedApplication(mtm)
                    .mainWindow()
                    .map(|w| w.frame())
                    .unwrap_or(NSRect::ZERO)
            })
        }

        #[unsafe(method(screenFrameForWebExtensionContext:))]
        fn screen_frame_for_context(&self, _context: &WKWebExtensionContext) -> NSRect {
            guard::run("screen_frame_for_context", || NSRect::ZERO, || {
                let Some(mtm) = MainThreadMarker::new() else {
                    return NSRect::ZERO;
                };
                let Some(win) = NSApplication::sharedApplication(mtm).mainWindow() else {
                    return NSRect::ZERO;
                };
                // SAFETY: NSWindow.screen returns NSScreen? and NSScreen.frame returns NSRect.
                let screen: Option<Retained<AnyObject>> = unsafe { msg_send![&*win, screen] };
                match screen {
                    Some(scr) => unsafe { msg_send![&*scr, frame] },
                    None => win.frame(),
                }
            })
        }

        #[unsafe(method(focusForWebExtensionContext:completionHandler:))]
        fn focus_for_context(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("focus_for_context", completion_handler, |h| answer_bug(h), |completion_handler| {
                if let Some(mtm) = MainThreadMarker::new()
                    && let Some(win) = NSApplication::sharedApplication(mtm).mainWindow()
                {
                    win.makeKeyAndOrderFront(None);
                }
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(closeForWebExtensionContext:completionHandler:))]
        fn close_for_context(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("close_for_context", completion_handler, |h| answer_bug(h), |completion_handler| {
                // Do not close the entire Herdr window from an extension call.
                completion_handler.call((std::ptr::null_mut(),));
            });
        }
    }
);

impl HerdrExtWindow {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

// ---- WKWebExtensionTab adapter ---------------------------------------------

struct TabIvars {
    browser_id: String,
    web: Weak<WKWebView>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements; TabIvars drops cleanly.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrWebExtensionTab"]
    #[ivars = TabIvars]
    struct HerdrExtTab;

    unsafe impl NSObjectProtocol for HerdrExtTab {}

    unsafe impl WKWebExtensionTab for HerdrExtTab {
        #[unsafe(method_id(windowForWebExtensionContext:))]
        fn window_for_context(
            &self,
            _context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            guard::run("window_for_context", || None, || {
                EXT_STATE.with_borrow(|s| {
                    s.window
                        .as_ref()
                        .map(|w| ProtocolObject::from_retained(w.clone()))
                })
            })
        }

        #[unsafe(method(indexInWindowForWebExtensionContext:))]
        fn index_in_window(&self, _context: &WKWebExtensionContext) -> NSUInteger {
            guard::run("index_in_window", || NSNotFound as NSUInteger, || {
                let id = &self.ivars().browser_id;
                EXT_STATE.with_borrow(|s| {
                    s.tab_order
                        .iter()
                        .position(|x| x == id)
                        .map_or(NSNotFound as NSUInteger, |idx| idx as NSUInteger)
                })
            })
        }

        #[unsafe(method_id(webViewForWebExtensionContext:))]
        fn web_view_for_context(&self, _context: &WKWebExtensionContext) -> Option<Retained<WKWebView>> {
            guard::run("web_view_for_context", || None, || {
                self.ivars().web.load()
            })
        }

        #[unsafe(method_id(titleForWebExtensionContext:))]
        fn title_for_context(&self, _context: &WKWebExtensionContext) -> Option<Retained<NSString>> {
            guard::run("title_for_context", || None, || {
                // SAFETY: main-thread read of a live WKWebView.
                self.ivars().web.load().and_then(|web| unsafe { web.title() })
            })
        }

        #[unsafe(method_id(urlForWebExtensionContext:))]
        fn url_for_context(&self, _context: &WKWebExtensionContext) -> Option<Retained<NSURL>> {
            guard::run("url_for_context", || None, || {
                // SAFETY: main-thread read of a live WKWebView.
                self.ivars().web.load().and_then(|web| unsafe { web.URL() })
            })
        }

        #[unsafe(method(isLoadingCompleteForWebExtensionContext:))]
        fn is_loading_complete(&self, _context: &WKWebExtensionContext) -> bool {
            guard::run("is_loading_complete", || true, || {
                // SAFETY: main-thread read of a live WKWebView.
                self.ivars().web.load().is_none_or(|web| !unsafe { web.isLoading() })
            })
        }

        #[unsafe(method(isSelectedForWebExtensionContext:))]
        fn is_selected(&self, _context: &WKWebExtensionContext) -> bool {
            guard::run("is_selected", || false, || {
                let id = &self.ivars().browser_id;
                EXT_STATE.with_borrow(|s| s.active_browser.as_deref() == Some(id.as_str()))
            })
        }

        #[unsafe(method(sizeForWebExtensionContext:))]
        fn size_for_context(&self, _context: &WKWebExtensionContext) -> NSSize {
            guard::run("size_for_context", || NSSize::ZERO, || {
                self.ivars()
                    .web
                    .load()
                    .map(|w| w.bounds().size)
                    .unwrap_or(NSSize::ZERO)
            })
        }

        #[unsafe(method(zoomFactorForWebExtensionContext:))]
        fn zoom_factor(&self, _context: &WKWebExtensionContext) -> f64 {
            guard::run("zoom_factor", || 1.0, || {
                let Some(web) = self.ivars().web.load() else { return 1.0 };
                // SAFETY: main-thread read of a live WKWebView.
                unsafe { web.pageZoom() }
            })
        }

        #[unsafe(method(loadURL:forWebExtensionContext:completionHandler:))]
        fn load_url(
            &self,
            url: &NSURL,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("load_url", completion_handler, |h| answer_bug(h), |completion_handler| {
                let url_str = url.absoluteString().map(|s| s.to_string()).unwrap_or_default();
                if !webkit_ext_helpers::allowed_extension_tab_url(&url_str) {
                    let err = ns_error(201, "URL scheme is not allowed for extension tab navigation");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                }
                if let Some(web) = self.ivars().web.load() {
                    super::webkit::loading_from_extension(&self.ivars().browser_id); // FORK(browser-tabs)
                    let req = NSURLRequest::requestWithURL(url);
                    // SAFETY: main-thread navigation on a live WKWebView.
                    unsafe { web.loadRequest(&req) };
                }
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(reloadFromOrigin:forWebExtensionContext:completionHandler:))]
        fn reload_from_origin(
            &self,
            from_origin: bool,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("reload_from_origin", completion_handler, |h| answer_bug(h), |completion_handler| {
                if let Some(web) = self.ivars().web.load() {
                    // SAFETY: main-thread reload on a live WKWebView.
                    unsafe {
                        if from_origin {
                            let _ = web.reloadFromOrigin();
                        } else {
                            let _ = web.reload();
                        }
                    }
                }
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(goBackForWebExtensionContext:completionHandler:))]
        fn go_back(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("go_back", completion_handler, |h| answer_bug(h), |completion_handler| {
                if let Some(web) = self.ivars().web.load() {
                    // SAFETY: main-thread navigation on a live WKWebView.
                    unsafe {
                        if web.canGoBack() {
                            let _ = web.goBack();
                        }
                    }
                }
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(goForwardForWebExtensionContext:completionHandler:))]
        fn go_forward(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("go_forward", completion_handler, |h| answer_bug(h), |completion_handler| {
                if let Some(web) = self.ivars().web.load() {
                    // SAFETY: main-thread navigation on a live WKWebView.
                    unsafe {
                        if web.canGoForward() {
                            let _ = web.goForward();
                        }
                    }
                }
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(activateForWebExtensionContext:completionHandler:))]
        fn activate(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("activate", completion_handler, |h| answer_bug(h), |completion_handler| {
                super::webkit::focus_from_extension(&self.ivars().browser_id);
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(closeForWebExtensionContext:completionHandler:))]
        fn close_tab(
            &self,
            _context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("close_tab", completion_handler, |h| answer_bug(h), |completion_handler| {
                super::webkit::close_from_extension(&self.ivars().browser_id);
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(shouldGrantPermissionsOnUserGestureForWebExtensionContext:))]
        fn should_grant_on_gesture(&self, _context: &WKWebExtensionContext) -> bool {
            true
        }
    }
);

impl HerdrExtTab {
    fn new(mtm: MainThreadMarker, browser_id: &str, web: &WKWebView) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TabIvars {
            browser_id: browser_id.to_owned(),
            web: Weak::from_retained(&web.retain()),
        });
        // SAFETY: NSObject designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

// ---- WKWebExtensionControllerDelegate --------------------------------------

define_class!(
    // SAFETY: NSObject has no subclassing requirements; HerdrExtensionDelegate has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrWebExtensionDelegate"]
    struct HerdrExtensionDelegate;

    unsafe impl NSObjectProtocol for HerdrExtensionDelegate {}

    unsafe impl WKWebExtensionControllerDelegate for HerdrExtensionDelegate {
        #[unsafe(method_id(webExtensionController:openWindowsForExtensionContext:))]
        fn open_windows(
            &self,
            _controller: &WKWebExtensionController,
            _extension_context: &WKWebExtensionContext,
        ) -> Retained<NSArray<ProtocolObject<dyn WKWebExtensionWindow>>> {
            guard::run("open_windows", NSArray::new, || {
                let win = EXT_STATE.with_borrow(|s| {
                    s.window
                        .as_ref()
                        .map(|w| ProtocolObject::from_retained(w.clone()))
                });
                match win {
                    Some(w) => NSArray::from_retained_slice(&[w]),
                    None => NSArray::new(),
                }
            })
        }

        #[unsafe(method_id(webExtensionController:focusedWindowForExtensionContext:))]
        fn focused_window(
            &self,
            _controller: &WKWebExtensionController,
            _extension_context: &WKWebExtensionContext,
        ) -> Option<Retained<ProtocolObject<dyn WKWebExtensionWindow>>> {
            guard::run("focused_window", || None, || {
                EXT_STATE.with_borrow(|s| {
                    s.window
                        .as_ref()
                        .map(|w| ProtocolObject::from_retained(w.clone()))
                })
            })
        }

        #[unsafe(method(webExtensionController:openNewTabUsingConfiguration:forExtensionContext:completionHandler:))]
        fn open_new_tab(
            &self,
            _controller: &WKWebExtensionController,
            configuration: &WKWebExtensionTabConfiguration,
            _extension_context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<
                dyn Fn(*mut ProtocolObject<dyn WKWebExtensionTab>, *mut NSError),
            >,
        ) {
            reply::reply2("open_new_tab", completion_handler, |h| {
                let err = ns_error(-1, BUG);
                h.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
            }, |completion_handler| {
                // SAFETY: main-thread read of WKWebExtensionTabConfiguration.url.
                let url_str = unsafe { configuration.url() }
                    .and_then(|u| u.absoluteString())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| "about:blank".to_owned());

                if !webkit_ext_helpers::allowed_extension_tab_url(&url_str) {
                    tracing::warn!(
                        "browser: WebExtension refused openNewTab to disallowed URL {}",
                        super::agent::loggable(&url_str)
                    );
                    let err = ns_error(202, "URL scheme is not allowed");
                    completion_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                    return;
                }

                if super::agent::allowed_url(&url_str) {
                    // `Event::OpenTab` creates the pane asynchronously via the window event loop,
                    // so we return `(nil, nil)` here rather than blocking the delegate callback.
                    super::webkit::open_tab_from_extension(url_str);
                    completion_handler.call((std::ptr::null_mut(), std::ptr::null_mut()));
                } else {
                    // `webkit-extension://` tabs require a dedicated extension webViewConfiguration;
                    // decline cleanly rather than leaking an extension URL into the tab document.
                    tracing::debug!("browser: WebExtension requested internal extension tab (not yet hosted in pane)");
                    let err = ns_error(203, "opening extension-scheme pages in standalone tabs is not supported");
                    completion_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                }
            });
        }

        #[unsafe(method(webExtensionController:promptForPermissions:inTab:forExtensionContext:completionHandler:))]
        fn prompt_permissions(
            &self,
            _controller: &WKWebExtensionController,
            permissions: &NSSet<WKWebExtensionPermission>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _extension_context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<
                dyn Fn(NonNull<NSSet<WKWebExtensionPermission>>, *mut NSDate),
            >,
        ) {
            completion_handler.call((NonNull::from(permissions), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionToAccessURLs:inTab:forExtensionContext:completionHandler:))]
        fn prompt_urls(
            &self,
            _controller: &WKWebExtensionController,
            urls: &NSSet<NSURL>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _extension_context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(NonNull<NSSet<NSURL>>, *mut NSDate)>,
        ) {
            completion_handler.call((NonNull::from(urls), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:promptForPermissionMatchPatterns:inTab:forExtensionContext:completionHandler:))]
        fn prompt_patterns(
            &self,
            _controller: &WKWebExtensionController,
            match_patterns: &NSSet<WKWebExtensionMatchPattern>,
            _tab: Option<&ProtocolObject<dyn WKWebExtensionTab>>,
            _extension_context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<
                dyn Fn(NonNull<NSSet<WKWebExtensionMatchPattern>>, *mut NSDate),
            >,
        ) {
            completion_handler.call((NonNull::from(match_patterns), std::ptr::null_mut()));
        }

        #[unsafe(method(webExtensionController:didUpdateAction:forExtensionContext:))]
        fn did_update_action(
            &self,
            _controller: &WKWebExtensionController,
            action: &WKWebExtensionAction,
            _context: &WKWebExtensionContext,
        ) {
            guard::quiet("did_update_action", || {
                // SAFETY: main-thread reads of WKWebExtensionAction properties.
                let (label, badge) = unsafe { (action.label().to_string(), action.badgeText().to_string()) };
                tracing::debug!(
                    "browser: WebExtension action updated label={} badge={}",
                    super::log_safe(&label),
                    super::log_safe(&badge)
                );
            });
        }

        #[unsafe(method(webExtensionController:presentPopupForAction:forExtensionContext:completionHandler:))]
        fn present_popup(
            &self,
            _controller: &WKWebExtensionController,
            action: &WKWebExtensionAction,
            context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("present_popup", completion_handler, |h| answer_bug(h), |completion_handler| {
                // SAFETY: main-thread WebKit action popup lookup.
                let popover = unsafe { action.popupPopover() };
                let Some(popover) = popover else {
                    let err = ns_error(301, "extension action has no popup popover");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };

                // Anchor on the associated tab's WKWebView, falling back to the active person-profile tab.
                // SAFETY: main-thread reads of associatedTab and webViewForWebExtensionContext.
                let target_web = unsafe { action.associatedTab() }
                    .and_then(|tab| unsafe { tab.webViewForWebExtensionContext(context) })
                    .or_else(|| {
                        EXT_STATE.with_borrow(|s| {
                            s.active_browser
                                .as_deref()
                                .and_then(|id| s.tabs.get(id))
                                .or_else(|| webkit_ext_helpers::next_active_tab(None, &s.tab_order).and_then(|id| s.tabs.get(&id)))
                                .and_then(|t| t.ivars().web.load())
                        })
                    });

                let Some(web) = target_web else {
                    let err = ns_error(302, "no open person-profile browser view to anchor extension popup");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };

                let view: &NSView = web.as_ref();
                if view.window().is_none() {
                    let err = ns_error(303, "browser view is not attached to a window");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                }

                let bounds = view.bounds();
                let x = (bounds.size.width - 16.0).max(0.0);
                let (anchor, edge) = if view.isFlipped() {
                    (
                        NSRect::new(NSPoint::new(x, 0.0), NSSize::new(1.0, 1.0)),
                        NSRectEdge::NSMaxYEdge,
                    )
                } else {
                    let y = (bounds.size.height - 1.0).max(0.0);
                    (
                        NSRect::new(NSPoint::new(x, y), NSSize::new(1.0, 1.0)),
                        NSRectEdge::NSMinYEdge,
                    )
                };
                popover.showRelativeToRect_ofView_preferredEdge(anchor, view, edge);
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(webExtensionController:connectUsingMessagePort:forExtensionContext:completionHandler:))]
        fn connect_native_port(
            &self,
            _controller: &WKWebExtensionController,
            port: &WKWebExtensionMessagePort,
            extension_context: &WKWebExtensionContext,
            completion_handler: &block2::DynBlock<dyn Fn(*mut NSError)>,
        ) {
            reply::reply1("connect_native_port", completion_handler, |h| answer_bug(h), |completion_handler| {
                // SAFETY: main-thread read of port.applicationIdentifier.
                let app_id = unsafe { port.applicationIdentifier() }
                    .map(|s| s.to_string())
                    .unwrap_or_default();

                let Some(spec) = webkit_ext_helpers::resolve_native_host(&app_id) else {
                    tracing::warn!(
                        "browser: refused native messaging connect for non-allowlisted host {}",
                        super::log_safe(&app_id)
                    );
                    let err = ns_error(403, "native messaging host is not allowlisted");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };

                if !Path::new(spec.binary_path).is_file() {
                    tracing::warn!(
                        "browser: native messaging host binary missing for {}",
                        super::log_safe(&app_id)
                    );
                    let err = ns_error(404, "native messaging host application is not installed");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                }

                let Some(native_tx) = EXT_STATE.with_borrow(|s| (!s.down).then(|| s.native_tx.clone()).flatten()) else {
                    let err = ns_error(500, "browser foreground dispatcher unavailable");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };

                let origin = origin_for_context(extension_context, spec);
                let mut child = match Command::new(spec.binary_path)
                    .arg(&origin)
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                {
                    Ok(child) => child,
                    Err(e) => {
                        tracing::warn!(
                            "browser: failed to spawn native messaging host {}: {e}",
                            super::log_safe(&app_id)
                        );
                        let err = ns_error(501, &format!("failed to start native messaging host: {e}"));
                        completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                        return;
                    }
                };

                let Some(mut stdin) = child.stdin.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    let err = ns_error(502, "native messaging host stdin unavailable");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };
                let Some(mut stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    let err = ns_error(502, "native messaging host stdout unavailable");
                    completion_handler.call((Retained::as_ptr(&err) as *mut NSError,));
                    return;
                };
                let stderr = child.stderr.take();

                let port_id = EXT_STATE.with_borrow_mut(|s| {
                    s.next_port_id += 1;
                    s.next_port_id
                });

                let child_slot = Arc::new(Mutex::new(Some(child)));
                let (writer_tx, writer_rx) = mpsc::channel::<Vec<u8>>();

                // Dedicated writer thread so extension -> native writes never block the main thread.
                std::thread::spawn(move || {
                    while let Ok(frame) = writer_rx.recv() {
                        if stdin.write_all(&frame).is_err() || stdin.flush().is_err() {
                            break;
                        }
                    }
                });

                // Drain stderr so the native host never blocks on a full stderr pipe.
                if let Some(stderr) = stderr {
                    let host_label = app_id.clone();
                    std::thread::spawn(move || {
                        let reader = BufReader::new(stderr);
                        for line in reader.lines().map_while(Result::ok) {
                            tracing::debug!(
                                "browser: native host {} stderr ({} bytes)",
                                super::log_safe(&host_label),
                                line.len()
                            );
                        }
                    });
                }

                // Reader thread: reads framed JSON messages from native host stdout and dispatches to main thread.
                std::thread::spawn(move || {
                    let reason = loop {
                        match webkit_ext_helpers::read_native_message(&mut stdout) {
                            Ok(Some(bytes)) => {
                                if native_tx.send_blocking(NativeHostEvent::Message { port_id, bytes }).is_err() {
                                    break None;
                                }
                            }
                            Ok(None) => break None,
                            Err(e) => break Some(format!("native host read error: {e}")),
                        }
                    };
                    let _ = native_tx.send_blocking(NativeHostEvent::Exited { port_id, reason });
                });

                let msg_tx = writer_tx.clone();
                let msg_handler = RcBlock::new(move |message_ptr: *mut AnyObject, err_ptr: *mut NSError| {
                    guard::quiet("native port message", || {
                        if !err_ptr.is_null() {
                            // SAFETY: WebKit hands a valid NSError pointer when non-null.
                            let msg = unsafe { (*err_ptr).localizedDescription().to_string() };
                            tracing::debug!("browser: native port {port_id} message error: {msg}");
                            return;
                        }
                        // SAFETY: WebKit hands a valid ObjC object when non-null.
                        let Some(obj) = (unsafe { message_ptr.as_ref() }) else { return };
                        match serialize_ns_json(obj).and_then(|json| {
                            webkit_ext_helpers::encode_native_message(&json).map_err(str::to_owned)
                        }) {
                            Ok(frame) => {
                                let _ = msg_tx.send(frame);
                            }
                            Err(e) => {
                                tracing::warn!("browser: failed to encode native message on port {port_id}: {e}");
                            }
                        }
                    });
                });

                let disconnect_fired = Cell::new(false);
                let disc_handler = RcBlock::new(move |_err_ptr: *mut NSError| {
                    guard::quiet("native port disconnected", || {
                        if disconnect_fired.replace(true) {
                            return;
                        }
                        let active = EXT_STATE.with_borrow_mut(|s| s.ports.remove(&port_id));
                        if let Some(mut active) = active {
                            active.writer_tx.take();
                            kill_and_reap_child(&active.child);
                            // SAFETY: clear handler closures to break any retain cycles.
                            unsafe {
                                active.port.setMessageHandler(None);
                                active.port.setDisconnectHandler(None);
                            }
                        }
                    });
                });

                // SAFETY: main-thread setters on a live WKWebExtensionMessagePort.
                unsafe {
                    port.setMessageHandler(Some(&msg_handler));
                    port.setDisconnectHandler(Some(&disc_handler));
                }

                EXT_STATE.with_borrow_mut(|s| {
                    s.ports.insert(
                        port_id,
                        ActivePort {
                            port: port.retain(),
                            writer_tx: Some(writer_tx),
                            child: child_slot,
                        },
                    );
                });

                tracing::info!(
                    "browser: connected WebExtension native messaging port {port_id} to {}",
                    super::log_safe(&app_id)
                );
                completion_handler.call((std::ptr::null_mut(),));
            });
        }

        #[unsafe(method(webExtensionController:sendMessage:toApplicationWithIdentifier:forExtensionContext:replyHandler:))]
        fn send_native_message(
            &self,
            _controller: &WKWebExtensionController,
            message: &AnyObject,
            application_identifier: Option<&NSString>,
            extension_context: &WKWebExtensionContext,
            reply_handler: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSError)>,
        ) {
            reply::reply2("send_native_message", reply_handler, |h| {
                let err = ns_error(-1, BUG);
                h.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
            }, |reply_handler| {
                let app_id = application_identifier.map(|s| s.to_string()).unwrap_or_default();
                let Some(spec) = webkit_ext_helpers::resolve_native_host(&app_id) else {
                    tracing::warn!(
                        "browser: refused one-shot native message for non-allowlisted host {}",
                        super::log_safe(&app_id)
                    );
                    let err = ns_error(403, "native messaging host is not allowlisted");
                    reply_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                    return;
                };

                if !Path::new(spec.binary_path).is_file() {
                    let err = ns_error(404, "native messaging host application is not installed");
                    reply_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                    return;
                }

                let frame = match serialize_ns_json(message).and_then(|json| {
                    webkit_ext_helpers::encode_native_message(&json).map_err(str::to_owned)
                }) {
                    Ok(frame) => frame,
                    Err(e) => {
                        let err = ns_error(400, &format!("could not serialize native message: {e}"));
                        reply_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                        return;
                    }
                };

                let Some(native_tx) = EXT_STATE.with_borrow(|s| (!s.down).then(|| s.native_tx.clone()).flatten()) else {
                    let err = ns_error(500, "browser foreground dispatcher unavailable");
                    reply_handler.call((std::ptr::null_mut(), Retained::as_ptr(&err) as *mut NSError));
                    return;
                };

                let origin = origin_for_context(extension_context, spec);
                let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
                let reply_id = EXT_STATE.with_borrow_mut(|s| {
                    s.next_reply_id += 1;
                    let id = s.next_reply_id;
                    s.pending_replies.insert(
                        id,
                        PendingReply {
                            reply: reply_handler.copy(),
                            child: child_slot.clone(),
                        },
                    );
                    id
                });

                std::thread::spawn(move || {
                    let outcome = match Command::new(spec.binary_path)
                        .arg(&origin)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        Err(e) => Err(format!("failed to start native messaging host: {e}")),
                        Ok(mut child) => {
                            let stdin = child.stdin.take();
                            let stdout = child.stdout.take();
                            if let Ok(mut guard) = child_slot.lock() {
                                *guard = Some(child);
                            } else {
                                let _ = child.kill();
                                let _ = child.wait();
                                let _ = native_tx.send_blocking(NativeHostEvent::OneShotReply {
                                    reply_id,
                                    outcome: Err("native messaging child lock poisoned".to_owned()),
                                });
                                return;
                            }
                            let io_result = (|| -> Result<Option<Vec<u8>>, String> {
                                if let Some(mut stdin) = stdin {
                                    stdin
                                        .write_all(&frame)
                                        .and_then(|()| stdin.flush())
                                        .map_err(|e| format!("failed to write to native host: {e}"))?;
                                }
                                if let Some(mut stdout) = stdout {
                                    webkit_ext_helpers::read_native_message(&mut stdout)
                                        .map_err(|e| format!("failed to read from native host: {e}"))
                                } else {
                                    Ok(None)
                                }
                            })();
                            kill_and_reap_child_sync(&child_slot);
                            io_result
                        }
                    };

                    let _ = native_tx.send_blocking(NativeHostEvent::OneShotReply { reply_id, outcome });
                });
            });
        }
    }
);

impl HerdrExtensionDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject designated initializer.
        unsafe { msg_send![super(this), init] }
    }
}

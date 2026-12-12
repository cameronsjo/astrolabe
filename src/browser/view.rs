//! The native side of a browser block: one container `NSView` per browser,
//! shown through a [`gpui::NativeView`] wherever its block paints it; which
//! page has the keyboard (GPUI's focus, which GPUI keeps AppKit's first
//! responder in step with); and the event monitor that keeps Herdr's global
//! keys working while a page has it and tells a click into a page from CEF
//! taking focus on its own.
//!
//! GPUI owns the container's frame, whether it shows and its order: it shows
//! only in a frame that paints it (`PageSlot` in native.rs), and anything
//! GPUI paints after it (a menu, a dialog, a toast) draws over the live page.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use block2::RcBlock;
use gpui::{App, FocusHandle, Focusable as _, Hsla, NativeView, Pixels, Size, Window};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSResponder, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::keys::{self, Native, Press};
use super::{Responder, engine};
use crate::fork::guard; // FORK(callback-guard)

define_class!(
    // SAFETY: NSView has no subclassing requirements; PageContainer has no
    // ivars and no Drop.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrBrowserPageContainer"]
    struct PageContainer;

    impl PageContainer {
        /// GPUI makes the native view it attached (this container) first
        /// responder when it focuses it; the page inside is what types.
        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// Passes the keyboard on to the page once AppKit has finished
        /// making this container first responder (asking the window again
        /// from inside this call would be undone as it returns).
        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            guard::run("become_first_responder", || true, || {
                // SAFETY: a selector this class defines, sent on the main thread.
                unsafe {
                    let _: () = msg_send![self, performSelector: sel!(herdrPassKeysToPage), withObject: std::ptr::null::<AnyObject>(), afterDelay: 0.0f64];
                }
                true
            })
        }

        #[unsafe(method(herdrPassKeysToPage))]
        fn pass_keys_to_page(&self) {
            guard::quiet("pass_keys_to_page", || {
                pass_to_page(self);
            });
        }
    }
);

impl PageContainer {
    fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSView's designated initializer.
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }
}

/// If the container is the window's first responder, its page (the view
/// the engine put in it) takes the keyboard. The window lets it: the page is
/// inside the native view GPUI has focused.
fn pass_to_page(container: &NSView) {
    let Some(window) = container.window() else { return };
    let holds = window.firstResponder().is_some_and(|r| std::ptr::eq(Retained::as_ptr(&r).cast::<AnyObject>(), (container as *const NSView).cast::<AnyObject>()));
    if !holds {
        return;
    }
    // SAFETY: main-thread reads of the view tree; `subviews` is an NSArray of
    // NSView (read without objc2's NSArray, which this build doesn't enable).
    let page: Option<Retained<NSView>> = unsafe {
        let subviews: Retained<AnyObject> = msg_send![container, subviews];
        msg_send![&*subviews, lastObject]
    };
    if let Some(page) = page {
        window.makeFirstResponder(Some(&page));
    }
}

struct Container {
    view: Retained<PageContainer>,
    native: NativeView,
    /// The size its page was last fitted to.
    size: Option<NSSize>,
    /// The background color last applied to `native`.
    surface: Option<Hsla>,
}

thread_local! {
    static VIEWS: RefCell<HashMap<String, Container>> = RefCell::new(HashMap::new());
    static BINDINGS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    /// The page the last mouse press landed in, and when.
    static PRESSED: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
    /// The page the window last gave the keyboard (inner None: Herdr);
    /// None until it first decided. CEF's focus requests are checked against it.
    static WANTED: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
}

/// How long after a press in a page CEF's "got focus" still counts as that click.
const CLICK_FOCUS: Duration = Duration::from_secs(1);

/// The container a browser fills, made once per browser and attached to the
/// window as a native view, hidden until its block paints it.
pub fn container(id: &str, window: &mut Window, cx: &mut App) -> anyhow::Result<Retained<NSView>> {
    if let Some(v) = existing(id) {
        return Ok(v);
    }
    let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("not on the main thread"))?;
    // A size to start at: CEF sizes its view to the parent's when it creates it.
    let view = PageContainer::new(mtm, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(800.0, 600.0)));
    view.setWantsLayer(true);
    // SAFETY: a live NSView in no view hierarchy. GPUI owns its frame, hidden
    // state and order from here, and nothing here touches them again.
    let native = unsafe { NativeView::new(NonNull::from(&*view).cast(), window, cx) }?;
    let ns: Retained<NSView> = view.clone().into_super();
    VIEWS.with_borrow_mut(|v| v.insert(id.to_owned(), Container { view, native, size: None, surface: None }));
    Ok(ns)
}

/// The native view that shows a browser's container, updating its background color only when
/// `surface` actually changed so steady-state frames skip redundant layer updates.
pub fn native_with_surface(id: &str, surface: Hsla, cx: &mut App) -> Option<NativeView> {
    let (native, changed) = VIEWS.with_borrow_mut(|v| {
        let c = v.get_mut(id)?;
        let changed = c.surface != Some(surface);
        if changed {
            c.surface = Some(surface);
        }
        Some((c.native.clone(), changed))
    })?;
    if changed {
        native.set_background(surface, cx);
    }
    Some(native)
}

/// The block shows the page at `size` this frame: the engine fits the page to
/// it (and refits an emulated viewport when it changed).
pub fn fit(id: &str, size: Size<Pixels>) {
    let size = NSSize::new(f64::from(f32::from(size.width)), f64::from(f32::from(size.height)));
    let resized = VIEWS.with_borrow_mut(|v| {
        let c = v.get_mut(id)?;
        let resized = c.size != Some(size);
        if resized {
            tracing::debug!("browser: {id} shows at {}x{}", size.width, size.height, id = super::log_safe(id));
            c.size = Some(size);
        }
        Some(resized)
    });
    // Every frame, so a page created late still fits.
    if let Some(resized) = resized {
        engine::fit(id, size, resized);
    }
}

/// CEF made a browser's page in its container. A page born in a hidden
/// container reports `visible` until it has been shown once; hiding and
/// showing the container again in the same main-thread turn tells it (GPUI
/// hides the view it put the container in, which this leaves alone).
#[cfg_attr(not(feature = "browser"), allow(dead_code))] // CEF only
pub fn page_created(id: &str) {
    VIEWS.with_borrow(|views| {
        let Some(c) = views.get(id) else { return };
        if !c.view.isHiddenOrHasHiddenAncestor() {
            return;
        }
        c.view.setHidden(true);
        c.view.setHidden(false);
        tracing::debug!("browser: {id}'s page was born hidden (its block isn't shown); told it it's hidden", id = super::log_safe(id));
    });
}

/// The container a browser already has (a reopen keeps it).
pub fn existing(id: &str) -> Option<Retained<NSView>> {
    VIEWS.with_borrow(|v| v.get(id).map(|c| c.view.clone().into_super()))
}

/// The browser closed: its container goes too (the engine removed the page
/// first). GPUI detaches it as its native view drops.
pub fn remove(id: &str) {
    drop(VIEWS.with_borrow_mut(|v| v.remove(id)));
}

/// The page takes the keyboard: GPUI focuses its native view, and the page
/// inside becomes first responder. False while the page doesn't exist yet.
pub fn give_keys(id: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some((view, native)) = VIEWS.with_borrow(|v| v.get(id).map(|c| (c.view.clone(), c.native.clone()))) else { return false };
    if engine::page_view(id).is_none() {
        tracing::debug!("browser: {id} can't take the keyboard yet: no page view", id = super::log_safe(id));
        return false;
    }
    window.focus(&native.focus_handle(cx), cx);
    // GPUI just made the container first responder if it shows; the page
    // takes it now rather than a turn later. A container that isn't shown
    // yet gets it when it first shows, and passes it on then.
    pass_to_page(&view);
    true
}

/// The page whose native view this focus handle is.
pub fn page_of_focus(handle: &FocusHandle, cx: &App) -> Option<String> {
    VIEWS.with_borrow(|views| views.iter().find(|(_, c)| c.native.focus_handle(cx) == *handle).map(|(id, _)| id.clone()))
}

/// Who has the keyboard: a page (GPUI's focus is on its native view, so
/// AppKit's first responder is in it), else Herdr.
pub fn responder(window: &Window, cx: &App) -> Responder {
    window.focused(cx).and_then(|f| page_of_focus(&f, cx)).map_or(Responder::Herdr, Responder::Page)
}

/// The window decided who has the keyboard (None: Herdr).
pub fn set_wanted(page: Option<&str>) {
    WANTED.with_borrow_mut(|w| *w = Some(page.map(str::to_owned)));
}

/// CEF asks whether page `id` may take focus (`super::may_focus`).
#[cfg_attr(not(feature = "browser"), allow(dead_code))] // CEF only
pub fn may_take_focus(id: &str) -> bool {
    let pressed = PRESSED.with_borrow(|p| p.as_ref().is_some_and(|(page, at)| page == id && at.elapsed() < CLICK_FOCUS));
    WANTED.with_borrow(|w| super::may_focus(id, w.as_ref().map(Option::as_deref), pressed))
}

fn page_of(view: &NSView) -> Option<String> {
    VIEWS.with_borrow(|views| views.iter().find(|(_, c)| view.isDescendantOf(&c.view)).map(|(id, _)| id.clone()))
}

/// Whether the person just pressed the mouse in this page: CEF's "got focus"
/// is then their click, not the page taking focus on its own (CEF does that
/// when it creates a browser). Answers once per press.
pub fn clicked(id: &str) -> bool {
    PRESSED.with_borrow_mut(|p| match p.take() {
        Some((page, at)) if page == id && at.elapsed() < CLICK_FOCUS => true,
        other => {
            *p = other;
            false
        }
    })
}

pub fn set_bindings(bindings: Vec<(String, String)>) {
    tracing::debug!("browser: {} key binding(s) stay with Herdr while a page has the keyboard (and the escape hatch)", bindings.len());
    BINDINGS.with_borrow_mut(|b| *b = bindings);
}

/// Once: an event monitor in front of AppKit's dispatch.
/// - Key down an agent sent a page (`engine::agent_event`): dropped. WebKit
///   sends one the page didn't handle back to the app, and it must not reach
///   a terminal, a keys.json action or a menu.
/// - Key down: while a page has the keyboard, a key bound globally in
///   keys.json (or the escape hatch) runs its action in Herdr and never
///   reaches the page.
/// - Mouse down: notes which page was pressed (`clicked`); a press outside
///   every page while one has the keyboard is a click on Herdr, and the
///   window hears of it (a layout block's page stops holding the keyboard).
pub fn install_monitor() {
    if MONITOR.with_borrow(Option::is_some) {
        return;
    }
    let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
        guard::run("key monitor", || event.as_ptr(), || {
            // SAFETY: AppKit hands the monitor a live event, on the main thread.
            let ev = unsafe { event.as_ref() };
            if ev.r#type() != NSEventType::KeyDown {
                pressed(ev);
                return event.as_ptr();
            }
            if engine::agent_event(ev) {
                tracing::debug!("browser: an agent's key the page didn't take stays in the page");
                return std::ptr::null_mut();
            }
            match route(ev) {
                Some(action) => {
                    match keys::native(&action) {
                        Some(native) => {
                            tracing::info!("browser: a page had the keyboard; {} goes to macOS", super::log_safe(&action));
                            run_native(native);
                        }
                        None => {
                            tracing::info!("browser: a page had the keyboard; {} goes to Herdr", super::log_safe(&action));
                            crate::mods::request(crate::mods::Request::Run { name: action, args: serde_json::Value::Null });
                        }
                    }
                    std::ptr::null_mut()
                }
                None => event.as_ptr(),
            }
        })
    });
    // SAFETY: the handler returns the event it was given, or null to drop it.
    let mask = NSEventMask::KeyDown | NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown;
    let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
    MONITOR.with_borrow_mut(|m| *m = monitor);
}

/// Hiding apps: what GPUI's `cx.hide()` and friends do (src/macos.rs binds
/// them natively; the command does nothing).
fn run_native(native: Native) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let app = objc2_app_kit::NSApp(mtm);
    match native {
        Native::Hide => app.hide(None),
        Native::HideOthers => app.hideOtherApplications(None),
        Native::ShowAll => app.unhideAllApplications(None),
    }
}

/// A mouse press: in which page, if any. Asked of the window's view tree, so
/// a press on a menu or dialog GPUI draws over a page lands on GPUI's own
/// view (a press on Herdr), and one on the page itself is the page's.
fn pressed(ev: &NSEvent) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // Another window (DevTools) has its own coordinates and no pages.
    let Some(window) = ev.window(mtm) else { return };
    // `hitTest:` takes a point in its superview's coordinates: the content
    // view's superview is the window's frame view, whose are the window's.
    let at = ev.locationInWindow();
    let page = window.contentView().and_then(|content| content.hitTest(at)).and_then(|hit| page_of(&hit));
    match page {
        Some(id) => {
            PRESSED.with_borrow_mut(|p| *p = Some((id.clone(), Instant::now())));
            engine::pressed(&id);
        }
        None => {
            PRESSED.with_borrow_mut(|p| *p = None);
            let in_page = window.firstResponder().is_some_and(|r| {
                let r: &AnyObject = &r;
                r.downcast_ref::<NSView>().and_then(page_of).is_some()
            });
            if in_page {
                engine::clicked_herdr();
            }
        }
    }
}

/// The action for a key pressed while a page has the keyboard.
fn route(ev: &NSEvent) -> Option<String> {
    let mtm = MainThreadMarker::new()?;
    let responder = ev.window(mtm)?.firstResponder()?;
    let responder: &AnyObject = &responder;
    page_of(responder.downcast_ref::<NSView>()?)?;
    let flags = ev.modifierFlags();
    let text = |s: Option<Retained<objc2_foundation::NSString>>| s.map(|s| s.to_string().to_lowercase()).filter(|s| !s.is_empty());
    let key = keys::named(ev.keyCode())
        .map(str::to_owned)
        .or_else(|| text(ev.charactersByApplyingModifiers(NSEventModifierFlags::empty())))?;
    let press = Press {
        ctrl: flags.contains(NSEventModifierFlags::Control),
        alt: flags.contains(NSEventModifierFlags::Option),
        shift: flags.contains(NSEventModifierFlags::Shift),
        cmd: flags.contains(NSEventModifierFlags::Command),
        key,
        shifted: text(ev.charactersIgnoringModifiers()),
    };
    BINDINGS.with_borrow(|b| keys::find(b, &press).map(str::to_owned))
}

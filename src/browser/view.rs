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
use objc2::{MainThreadMarker, MainThreadOnly, Message as _, define_class, msg_send, sel};
use objc2_app_kit::{
    NSBackingStoreType, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSResponder, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowOrderingMode, NSWindowStyleMask,
};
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

        /// Tab hidden: if agent access keeps this page drawing, park its view
        /// in the offscreen host window so WebKit keeps rendering live frames.
        #[unsafe(method(viewDidHide))]
        fn view_did_hide(&self) {
            guard::quiet("view_did_hide", || {
                // SAFETY: NSView defines viewDidHide with no arguments.
                unsafe {
                    let _: () = msg_send![super(self), viewDidHide];
                }
                if let Some(id) = id_of_container(self) {
                    sync_parking(&id);
                }
            });
        }

        /// Tab shown again: move a parked page back into its container.
        #[unsafe(method(viewDidUnhide))]
        fn view_did_unhide(&self) {
            guard::quiet("view_did_unhide", || {
                // SAFETY: NSView defines viewDidUnhide with no arguments.
                unsafe {
                    let _: () = msg_send![super(self), viewDidUnhide];
                }
                if let Some(id) = id_of_container(self) {
                    sync_parking(&id);
                }
            });
        }

        /// Container attached to or detached from a window.
        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            guard::quiet("view_did_move_to_window", || {
                // SAFETY: NSView defines viewDidMoveToWindow with no arguments.
                unsafe {
                    let _: () = msg_send![super(self), viewDidMoveToWindow];
                }
                if let Some(id) = id_of_container(self) {
                    sync_parking(&id);
                }
            });
        }
    }
);

define_class!(
    // SAFETY: NSWindow has no subclassing requirements; OffscreenHost has no
    // ivars and no Drop.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrBrowserOffscreenHost"]
    struct OffscreenHost;

    impl OffscreenHost {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            guard::run("can_become_key_window", || false, || false)
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            guard::run("can_become_main_window", || false, || false)
        }
    }
);

impl OffscreenHost {
    fn new(mtm: MainThreadMarker, size: NSSize, alpha: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let rect = NSRect::new(NSPoint::new(HOST_ORIGIN, HOST_ORIGIN), size);
        // SAFETY: NSWindow's designated initializer, called on the main thread.
        let win: Retained<Self> = unsafe {
            let win: Retained<Self> = msg_send![
                super(this),
                initWithContentRect: rect,
                styleMask: NSWindowStyleMask::Borderless,
                backing: NSBackingStoreType::Buffered,
                defer: false
            ];
            // Prevent double-release when `Retained<OffscreenHost>` drops after `close()`.
            win.setReleasedWhenClosed(false);
            win
        };
        win.setIgnoresMouseEvents(true);
        win.setExcludedFromWindowsMenu(true);
        win.setHasShadow(false);
        win.setOpaque(false);
        win.setAlphaValue(alpha);
        win.setCollectionBehavior(
            NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::Transient,
        );
        win.orderWindow_relativeTo(NSWindowOrderingMode::Below, 0);
        win
    }
}

/// Offscreen coordinates for the non-activating host window.
const HOST_ORIGIN: f64 = -16000.0;
/// Near-zero non-zero alpha keeps WindowServer/WebKit treating the host window
/// as drawable without visible artifacts.
const DEFAULT_HOST_ALPHA: f64 = 0.01;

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
    if container.isHiddenOrHasHiddenAncestor() || is_parked_container(container) {
        return;
    }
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
    native: Option<NativeView>,
    /// The size its page was last fitted to.
    size: Option<NSSize>,
    /// The background color last applied to `native`.
    surface: Option<Hsla>,
    /// Keep the page drawing offscreen when its tab/container hides (agent access on).
    keep_drawing: bool,
    /// True while the engine's page view is parked in `OFFSCREEN_HOST`.
    parked: bool,
}

thread_local! {
    static VIEWS: RefCell<HashMap<String, Container>> = RefCell::new(HashMap::new());
    static OFFSCREEN_HOST: RefCell<Option<Retained<OffscreenHost>>> = const { RefCell::new(None) };
    static HOST_ALPHA: RefCell<f64> = const { RefCell::new(DEFAULT_HOST_ALPHA) };
    static BINDINGS: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
    static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    /// The page the last mouse press landed in, and when.
    static PRESSED: RefCell<Option<(String, Instant)>> = const { RefCell::new(None) };
    /// The page the window last gave the keyboard (inner None: Herdr);
    /// None until it first decided. CEF's focus requests are checked against it.
    static WANTED: RefCell<Option<Option<String>>> = const { RefCell::new(None) };
}

fn id_of_container(container: &PageContainer) -> Option<String> {
    let ptr = container as *const PageContainer;
    VIEWS.with_borrow(|views| views.iter().find(|(_, c)| Retained::as_ptr(&c.view) == ptr).map(|(id, _)| id.clone()))
}

fn is_parked_container(container: &NSView) -> bool {
    let ptr = (container as *const NSView).cast::<PageContainer>();
    VIEWS.with_borrow(|views| views.values().any(|c| Retained::as_ptr(&c.view) == ptr && c.parked))
}

fn ensure_offscreen_host(size: NSSize) -> Option<Retained<NSView>> {
    let mtm = MainThreadMarker::new()?;
    if objc2_app_kit::NSApp(mtm).isHidden() {
        return None;
    }
    let existing = OFFSCREEN_HOST.with_borrow(|h| h.clone());
    let host = match existing {
        Some(h) => h,
        None => {
            let alpha = HOST_ALPHA.with_borrow(|a| *a);
            let h = OffscreenHost::new(mtm, size, alpha);
            OFFSCREEN_HOST.with_borrow_mut(|slot| *slot = Some(h.clone()));
            h
        }
    };
    let content = host.contentView()?;
    let current = content.bounds().size;
    let needed = NSSize::new(current.width.max(size.width), current.height.max(size.height));
    if needed.width > current.width || needed.height > current.height {
        host.setContentSize(needed);
    }
    if !host.isVisible() {
        host.orderWindow_relativeTo(NSWindowOrderingMode::Below, 0);
    }
    Some(content)
}

/// Ensures the offscreen host window is at least `size` so parked pages and
/// full-page (`beyond: true`) screenshots are not clipped.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn ensure_host_size(size: NSSize) {
    let Some(host) = OFFSCREEN_HOST.with_borrow(|h| h.clone()) else { return };
    let Some(content) = host.contentView() else { return };
    let current = content.bounds().size;
    let needed = NSSize::new(current.width.max(size.width), current.height.max(size.height));
    if needed.width > current.width || needed.height > current.height {
        host.setContentSize(needed);
    }
}

/// Orders out and closes the offscreen host window once no page remains parked.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn release_host_if_empty() {
    let any_parked = VIEWS.with_borrow(|views| views.values().any(|c| c.parked));
    if any_parked {
        return;
    }
    let host = OFFSCREEN_HOST.with_borrow_mut(Option::take);
    if let Some(host) = host {
        host.orderOut(None);
        host.close();
    }
}

/// Ensures `id`'s page view is parked in `OFFSCREEN_HOST` when `keep_drawing`
/// is on, the app and pane's window are shown, and the container itself is hidden;
/// or back in its container otherwise. Drops all `VIEWS` borrows before calling
/// AppKit methods to avoid re-entrancy.
fn sync_parking(id: &str) {
    let Some((view, keep_drawing, parked, last_size)) = VIEWS.with_borrow(|v| {
        let c = v.get(id)?;
        Some((c.view.clone(), c.keep_drawing, c.parked, c.size))
    }) else {
        return;
    };
    let app_hidden = MainThreadMarker::new().is_some_and(|mtm| objc2_app_kit::NSApp(mtm).isHidden());
    let container_window_shown = view.window().is_some_and(|w| !w.isMiniaturized() && w.isVisible());
    let should_park = keep_drawing && !app_hidden && container_window_shown && view.isHiddenOrHasHiddenAncestor();
    if should_park == parked {
        return;
    }

    if should_park {
        let Some(page_ptr) = engine::page_view(id) else {
            return;
        };
        // SAFETY: main-thread retain of the live page view returned by the engine.
        let page = unsafe { page_ptr.as_ref() }.retain();
        let page_size = page.frame().size;
        let container_size = view.bounds().size;
        let target_size = last_size
            .filter(|s| s.width > 0.0 && s.height > 0.0)
            .or_else(|| (container_size.width > 0.0 && container_size.height > 0.0).then_some(container_size))
            .or_else(|| (page_size.width > 0.0 && page_size.height > 0.0).then_some(page_size))
            .unwrap_or(NSSize::new(800.0, 600.0));
        let Some(host_content) = ensure_offscreen_host(target_size) else {
            return;
        };
        let marked = VIEWS.with_borrow_mut(|v| {
            let Some(c) = v.get_mut(id) else { return false };
            if c.parked || !c.keep_drawing {
                return false;
            }
            c.parked = true;
            true
        });
        if !marked {
            release_host_if_empty();
            return;
        }
        host_content.addSubview(&page);
        page.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), target_size));
        tracing::debug!(
            "browser: {id} parked offscreen ({}x{}) to stay live while hidden",
            target_size.width,
            target_size.height,
            id = super::log_safe(id)
        );
    } else {
        let unmarked = VIEWS.with_borrow_mut(|v| {
            let Some(c) = v.get_mut(id) else { return false };
            if !c.parked {
                return false;
            }
            c.parked = false;
            true
        });
        if !unmarked {
            return;
        }
        if let Some(page_ptr) = engine::page_view(id) {
            // SAFETY: main-thread retain of the live page view returned by the engine.
            let page = unsafe { page_ptr.as_ref() }.retain();
            view.addSubview(&page);
            let bounds_size = view.bounds().size;
            let restore_size = last_size
                .filter(|s| s.width > 0.0 && s.height > 0.0)
                .unwrap_or(bounds_size);
            page.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), restore_size));
            engine::fit(id, restore_size, true);
            tracing::debug!("browser: {id} returned from offscreen host to its container", id = super::log_safe(id));
        }
        release_host_if_empty();
    }
}

/// Whether the browser pane's container is currently shown in a visible,
/// unminimized Herdr window (independent of offscreen parking for background
/// agent drawing).
pub fn is_visible(id: &str) -> bool {
    VIEWS.with_borrow(|v| {
        v.get(id).is_some_and(|c| {
            !c.view.isHiddenOrHasHiddenAncestor()
                && c.view.window().is_some_and(|w| !w.isMiniaturized() && w.isVisible())
        })
    })
}

/// For a parked page, checks that the app is not hidden and the pane's host
/// Herdr window is still visible and unminimized.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn container_window_visible_if_parked(id: &str) -> bool {
    if MainThreadMarker::new().is_some_and(|mtm| objc2_app_kit::NSApp(mtm).isHidden()) {
        return false;
    }
    VIEWS.with_borrow(|v| {
        let Some(c) = v.get(id) else { return true };
        if !c.parked {
            return true;
        }
        c.view.window().is_some_and(|w| !w.isMiniaturized() && w.isVisible())
    })
}

/// Clears parked state when the engine replaces/reopens `id`'s page view.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn reset_parked(id: &str) {
    let was_parked = VIEWS.with_borrow_mut(|v| {
        let Some(c) = v.get_mut(id) else { return false };
        let was = c.parked;
        c.parked = false;
        was
    });
    if was_parked {
        release_host_if_empty();
    }
}

/// Whether `id`'s page view is currently parked in the offscreen host window.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn is_parked(id: &str) -> bool {
    VIEWS.with_borrow(|v| v.get(id).is_some_and(|c| c.parked))
}

/// The last container size recorded for `id`.
#[cfg_attr(not(feature = "browser-webkit"), allow(dead_code))]
pub fn container_size(id: &str) -> Option<NSSize> {
    VIEWS.with_borrow(|v| v.get(id).and_then(|c| c.size))
}

/// Keeps `id`'s page drawing in an offscreen host window while its tab/container
/// is hidden (enabled when agent access is turned on).
pub fn set_keep_drawing(id: &str, on: bool) {
    let changed = VIEWS.with_borrow_mut(|v| {
        let Some(c) = v.get_mut(id) else { return false };
        let changed = c.keep_drawing != on;
        c.keep_drawing = on;
        changed
    });
    if changed || on {
        sync_parking(id);
    }
}

#[cfg(test)]
pub(super) fn create_container_for_test(id: &str, frame: NSRect) -> Result<Retained<NSView>, String> {
    let mtm = MainThreadMarker::new().ok_or_else(|| "not on the main thread".to_owned())?;
    let view = PageContainer::new(mtm, frame);
    let ns: Retained<NSView> = view.clone().into_super();
    VIEWS.with_borrow_mut(|v| {
        v.insert(
            id.to_owned(),
            Container {
                view,
                native: None,
                size: Some(frame.size),
                surface: None,
                keep_drawing: false,
                parked: false,
            },
        );
    });
    Ok(ns)
}

#[cfg(test)]
pub(super) fn host_window_exists_for_test() -> bool {
    OFFSCREEN_HOST.with_borrow(Option::is_some)
}

#[cfg(test)]
pub(super) fn set_host_alpha_for_test(alpha: f64) {
    HOST_ALPHA.with_borrow_mut(|a| *a = alpha);
    let host = OFFSCREEN_HOST.with_borrow(|h| h.clone());
    if let Some(host) = host {
        host.setAlphaValue(alpha);
    }
}

#[cfg(test)]
pub(super) fn host_window_stats_for_test() -> Option<(bool, u64, f64)> {
    OFFSCREEN_HOST.with_borrow(|h| {
        h.as_ref().map(|w| (w.isVisible(), w.occlusionState().bits() as u64, w.alphaValue()))
    })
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
    VIEWS.with_borrow_mut(|v| {
        v.insert(
            id.to_owned(),
            Container { view, native: Some(native), size: None, surface: None, keep_drawing: false, parked: false },
        )
    });
    Ok(ns)
}

/// The native view that shows a browser's container, updating its background color only when
/// `surface` actually changed so steady-state frames skip redundant layer updates.
pub fn native_with_surface(id: &str, surface: Hsla, cx: &mut App) -> Option<NativeView> {
    let (native, changed) = VIEWS.with_borrow_mut(|v| {
        let c = v.get_mut(id)?;
        let native = c.native.as_ref()?.clone();
        let changed = c.surface != Some(surface);
        if changed {
            c.surface = Some(surface);
        }
        Some((native, changed))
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
    let view = VIEWS.with_borrow(|views| {
        let c = views.get(id)?;
        c.view.isHiddenOrHasHiddenAncestor().then(|| c.view.clone())
    });
    let Some(view) = view else { return };
    view.setHidden(true);
    view.setHidden(false);
    tracing::debug!("browser: {id}'s page was born hidden (its block isn't shown); told it it's hidden", id = super::log_safe(id));
}

/// The container a browser already has (a reopen keeps it).
pub fn existing(id: &str) -> Option<Retained<NSView>> {
    VIEWS.with_borrow(|v| v.get(id).map(|c| c.view.clone().into_super()))
}

/// The browser closed: its container goes too (the engine removed the page
/// first). GPUI detaches it as its native view drops.
pub fn remove(id: &str) {
    let removed = VIEWS.with_borrow_mut(|v| v.remove(id));
    let was_parked = removed.as_ref().is_some_and(|c| c.parked);
    // Dropped with `VIEWS` free: detaching the container calls
    // `viewDidMoveToWindow`, which reads it.
    drop(removed);
    if was_parked {
        if let Some(page_ptr) = engine::page_view(id) {
            // SAFETY: main-thread detach from the offscreen host view.
            unsafe { page_ptr.as_ref() }.removeFromSuperview();
        }
    }
    release_host_if_empty();
}

/// Quit: every container goes now, while the window and this thread's state are
/// alive, and the offscreen host window with them. One left in `VIEWS` is
/// dropped by `exit()` as thread-locals are torn down; detaching it there runs
/// code that uses them, and a panic in a thread-local's drop aborts the app.
pub fn remove_all() {
    // Taken out first, as in `remove`.
    let all = VIEWS.with_borrow_mut(std::mem::take);
    guard::quiet("browser containers released at quit", || {
        drop(all);
        release_host_if_empty();
    });
}

/// The page takes the keyboard: GPUI focuses its native view, and the page
/// inside becomes first responder. False while the page doesn't exist yet.
pub fn give_keys(id: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some((view, native)) = VIEWS.with_borrow(|v| {
        let c = v.get(id)?;
        Some((c.view.clone(), c.native.as_ref()?.clone()))
    }) else {
        return false;
    };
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
    VIEWS.with_borrow(|views| {
        views
            .iter()
            .find(|(_, c)| c.native.as_ref().is_some_and(|n| n.focus_handle(cx) == *handle))
            .map(|(id, _)| id.clone())
    })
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

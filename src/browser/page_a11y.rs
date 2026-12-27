//! FORK(browser): shows the person's web pages to macOS accessibility.
//!
//! GPUI draws its own controls, so AccessKit describes them to macOS: it gives
//! each window's content view a subclass whose accessibility methods answer with
//! GPUI's controls and nothing else. The pages are native views in that same
//! content view, so no accessibility client saw them: not VoiceOver, and not the
//! 1Password app, which fills a sign-in form in any app by reading it this way. A
//! sign-in window has no GPUI content, so there it worked.
//!
//! `show` adds to AccessKit's three methods. The pages on screen come after
//! GPUI's controls, and the page that has the keyboard, or is under the point
//! asked for, answers for itself. Which pages those are is the caller's to say:
//! `webkit.rs` leaves out the agents' pages: they are for test sign-ins, not the
//! person's. Leaving one out only keeps it off this list. AppKit may still ask it
//! directly while it has the keyboard, and one kept drawing in the helper window
//! (`offscreen.rs`) is in that window's own tree, both as before this file.
//!
//! `tests/fork_native_view.rs` includes this file and checks it on a real window.

use std::sync::OnceLock;

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{ClassType as _, msg_send, sel};
use objc2_app_kit::NSView;
use objc2_foundation::{NSArray, NSPoint};

use crate::fork::guard; // FORK(callback-guard)

/// The page views in this content view that a person can see now.
pub type Pages = fn(&NSView) -> Vec<Retained<NSView>>;

type Children = unsafe extern "C-unwind" fn(&NSView, Sel) -> *mut AnyObject;
type HitTest = unsafe extern "C-unwind" fn(&NSView, Sel, NSPoint) -> *mut AnyObject;

/// AccessKit's class, its own methods, and who names the pages.
struct Shown {
    class: &'static AnyClass,
    children: Children,
    focused: Children,
    hit_test: HitTest,
    pages: Pages,
}

static SHOWN: OnceLock<Shown> = OnceLock::new();

/// Adds pages to what `content`, a window's content view, tells accessibility
/// clients. Every window shares AccessKit's class, so the first call does it for
/// all. Nothing to do when AccessKit isn't there: AppKit then finds the pages.
pub fn show(content: &NSView, pages: Pages) {
    let object: &AnyObject = content;
    // AppKit may have put a class of its own on top (key-value observing).
    let mut class = object.class();
    while !class.name().to_bytes().starts_with(b"AccessKitSubclassOf") {
        let Some(above) = class.superclass() else { return };
        class = above;
    }
    if let Some(shown) = SHOWN.get() {
        if shown.class != class {
            tracing::warn!("browser: a window's pages stay hidden from accessibility: its content view is a {:?}", class.name());
        }
        return;
    }
    let methods = [sel!(accessibilityChildren), sel!(accessibilityFocusedUIElement), sel!(accessibilityHitTest:)].map(|sel| {
        // One AccessKit no longer overrides would be NSView's, shared by every view.
        class.instance_method(sel).filter(|m| NSView::class().instance_method(sel) != Some(*m))
    });
    let [Some(children), Some(focused), Some(hit_test)] = methods else {
        tracing::warn!("browser: web pages stay hidden from accessibility: AccessKit's view has other methods now");
        return;
    };
    // SAFETY: the signatures are the selectors' own; AccessKit's methods take the
    // view, the selector and (`accessibilityHitTest:`) a point, and return an
    // autoreleased object or null.
    unsafe {
        let shown = Shown {
            class,
            children: std::mem::transmute::<Imp, Children>(children.implementation()),
            focused: std::mem::transmute::<Imp, Children>(focused.implementation()),
            hit_test: std::mem::transmute::<Imp, HitTest>(hit_test.implementation()),
            pages,
        };
        // Set before the methods can be called.
        if SHOWN.set(shown).is_ok() {
            children.set_implementation(std::mem::transmute::<Children, Imp>(children_with_pages));
            focused.set_implementation(std::mem::transmute::<Children, Imp>(focused_with_pages));
            hit_test.set_implementation(std::mem::transmute::<HitTest, Imp>(hit_test_with_pages));
        }
    }
}

unsafe extern "C-unwind" fn children_with_pages(this: &NSView, cmd: Sel) -> *mut AnyObject {
    let Some(shown) = SHOWN.get() else { return std::ptr::null_mut() };
    // SAFETY: AccessKit's own method, called as AppKit would.
    let own = unsafe { (shown.children)(this, cmd) };
    guard::run("children_with_pages", || own, || {
        let pages = (shown.pages)(this);
        if pages.is_empty() {
            return own;
        }
        // SAFETY: AccessKit returns an NSArray or null.
        let own: Option<Retained<NSArray<AnyObject>>> = unsafe { Retained::retain(own.cast()) };
        let mut all: Vec<Retained<AnyObject>> = own.iter().flat_map(|own| own.iter()).collect();
        all.extend(pages.into_iter().map(Retained::<AnyObject>::from));
        Retained::autorelease_return(NSArray::from_retained_slice(&all)).cast()
    })
}

unsafe extern "C-unwind" fn focused_with_pages(this: &NSView, cmd: Sel) -> *mut AnyObject {
    let Some(shown) = SHOWN.get() else { return std::ptr::null_mut() };
    let page = guard::run("focused_with_pages", || None, || {
        let responder = this.window()?.firstResponder()?.downcast::<NSView>().ok()?;
        let page = (shown.pages)(this).into_iter().find(|page| responder.isDescendantOf(page))?;
        // SAFETY: a main-thread read of a live view.
        let inside: Option<Retained<AnyObject>> = unsafe { msg_send![&*page, accessibilityFocusedUIElement] };
        // None: WebKit has paused the page's process.
        Some(inside.unwrap_or_else(|| page.into()))
    });
    match page {
        Some(element) => Retained::autorelease_return(element),
        // SAFETY: AccessKit's own method, called as AppKit would.
        None => unsafe { (shown.focused)(this, cmd) },
    }
}

/// `point` is on the screen, from its bottom left.
unsafe extern "C-unwind" fn hit_test_with_pages(this: &NSView, cmd: Sel, point: NSPoint) -> *mut AnyObject {
    let Some(shown) = SHOWN.get() else { return std::ptr::null_mut() };
    let page = guard::run("hit_test_with_pages", || None, || {
        let pages = (shown.pages)(this);
        if pages.is_empty() {
            return None;
        }
        let window = this.window()?;
        // SAFETY: main-thread calls on live views; `hitTest:` takes a point in the
        // superview's coordinates. GPUI's view answers for whatever it draws over
        // a page (a menu, a dialog) and lets the rest through.
        unsafe {
            let superview: Option<Retained<NSView>> = msg_send![this, superview];
            let at = window.convertPointFromScreen(point);
            let at = superview.map_or(at, |s| s.convertPoint_fromView(at, None));
            let hit: Option<Retained<NSView>> = msg_send![this, hitTest: at];
            let hit = hit?;
            let page = pages.into_iter().find(|page| hit.isDescendantOf(page))?;
            let inside: Option<Retained<AnyObject>> = msg_send![&*page, accessibilityHitTest: point];
            Some(inside.unwrap_or_else(|| page.into()))
        }
    });
    match page {
        Some(element) => Retained::autorelease_return(element),
        // SAFETY: AccessKit's own method, called as AppKit would.
        None => unsafe { (shown.hit_test)(this, cmd, point) },
    }
}

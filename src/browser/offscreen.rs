//! The helper window that keeps a hidden browser pane's page drawing while an
//! agent uses it (`sync_parking` in view.rs moves the page here and back).
//!
//! The person must never see it. It sits far off every screen, but macOS can
//! move a window onto a screen, so its opacity is also too low to change a
//! pixel wherever it is. Zero is not used: a fully clear window may count as
//! not drawn. `tests/fork_native_view.rs` includes this file and checks that a
//! page still draws in it.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::{NSBackingStoreType, NSResponder, NSWindow, NSWindowCollectionBehavior, NSWindowOrderingMode, NSWindowStyleMask};
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use crate::fork::guard; // FORK(callback-guard)

/// Where the window belongs, on both axes: far below and left of any screen.
const HOME: f64 = -16000.0;

/// Not zero, and too low to move any 8-bit color channel by one step.
pub const ALPHA: f64 = 0.001;
const _: () = assert!(ALPHA > 0.0 && ALPHA * 255.0 < 0.5);

define_class!(
    // SAFETY: NSWindow has no subclassing requirements; OffscreenHost has no
    // ivars and no Drop.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "HerdrBrowserOffscreenHost"]
    pub struct OffscreenHost;

    impl OffscreenHost {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key_window(&self) -> bool {
            guard::run("can_become_key_window", || false, || false)
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main_window(&self) -> bool {
            guard::run("can_become_main_window", || false, || false)
        }

        /// AppKit asks where the window may go so that it stays on a screen;
        /// this one stays where it was put.
        #[unsafe(method(constrainFrameRect:toScreen:))]
        fn constrain_frame_rect(&self, frame: NSRect, _screen: Option<&AnyObject>) -> NSRect {
            guard::run("constrain_frame_rect", || frame, || frame)
        }

        /// A display was added, removed or rearranged: macOS may have moved
        /// the window onto one that is left.
        #[unsafe(method(herdrScreensChanged:))]
        fn screens_changed(&self, _notification: Option<&AnyObject>) {
            guard::quiet("screens_changed", || self.send_home());
        }
    }
);

impl OffscreenHost {
    pub fn new(mtm: MainThreadMarker, size: NSSize, alpha: f64) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        let rect = NSRect::new(NSPoint::new(HOME, HOME), size);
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
            NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle | NSWindowCollectionBehavior::Transient,
        );
        // SAFETY: a selector this class defines, taking the notification. The
        // center holds the window weakly, so nothing has to unregister it.
        unsafe {
            let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = NSString::from_str("NSApplicationDidChangeScreenParametersNotification");
            let _: () = msg_send![&*center, addObserver: &*win, selector: sel!(herdrScreensChanged:), name: &*name, object: std::ptr::null::<AnyObject>()];
        }
        win.orderWindow_relativeTo(NSWindowOrderingMode::Below, 0);
        win.send_home();
        win
    }

    /// Puts the window back off screen if anything moved it.
    pub fn send_home(&self) {
        let at = self.frame().origin;
        if at.x == HOME && at.y == HOME {
            return;
        }
        // Growing the window moves its bottom edge down, which is no news.
        if at.x > HOME / 2.0 || at.y > HOME / 2.0 {
            tracing::info!("browser: the helper window for hidden pages had moved to {}, {}; put back off screen", at.x, at.y);
        }
        self.setFrameOrigin(NSPoint::new(HOME, HOME));
    }

    /// Grows the window to hold a page of `size`; it never shrinks.
    pub fn grow_to(&self, size: NSSize) {
        let Some(content) = self.contentView() else { return };
        let now = content.bounds().size;
        if size.width > now.width || size.height > now.height {
            self.setContentSize(NSSize::new(now.width.max(size.width), now.height.max(size.height)));
            self.send_home();
        }
    }
}

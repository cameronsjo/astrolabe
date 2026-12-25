//! Tells an extension how long the Mac has been idle, and whether its screen is
//! locked, for the `chrome.idle` that `webkit_ext_compat.js` fills in. 1Password
//! locks itself on these answers, so they have to be the real ones.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_foundation::{NSDictionary, NSNumber, NSString};
use objc2_web_kit::{WKContentWorld, WKScriptMessage, WKScriptMessageHandlerWithReply, WKUserContentController};

use super::reply;

/// The handler's name in `webkit_ext_compat.js`.
const NAME: &str = "astrolabeIdle";
/// The answer while the screen is locked; otherwise it is a number of seconds.
const LOCKED: f64 = -1.0;

/// Lets the extension pages of `pages` ask; the controller keeps the handler.
pub fn install(mtm: MainThreadMarker, pages: &WKUserContentController) {
    let this = IdleHandler::alloc(mtm).set_ivars(());
    // SAFETY: NSObject's designated initializer, and a main-thread call on a live controller.
    unsafe {
        let handler: Retained<IdleHandler> = msg_send![super(this), init];
        pages.addScriptMessageHandlerWithReply_contentWorld_name(
            ProtocolObject::from_ref(&*handler),
            &WKContentWorld::pageWorld(mtm),
            &NSString::from_str(NAME),
        );
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and the class has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AstrolabeExtensionIdleHandler"]
    #[ivars = ()]
    struct IdleHandler;

    unsafe impl NSObjectProtocol for IdleHandler {}

    unsafe impl WKScriptMessageHandlerWithReply for IdleHandler {
        #[unsafe(method(userContentController:didReceiveScriptMessage:replyHandler:))]
        fn asked(
            &self,
            _pages: &WKUserContentController,
            message: &WKScriptMessage,
            answer: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>,
        ) {
            reply::reply2("extension idle", answer, |answer| refuse(answer, "Astrolabe could not read the idle time"), |answer| {
                // A website framed in an extension's page may not know when you are away.
                // SAFETY: main-thread reads of a live message.
                let scheme = unsafe { message.frameInfo().securityOrigin().protocol() }.to_string();
                if scheme != "webkit-extension" {
                    return refuse(answer, "only extensions may ask");
                }
                let seconds = NSNumber::new_f64(answer_for(screen_locked(), idle_seconds()));
                answer.call((Retained::as_ptr(&seconds) as *mut AnyObject, std::ptr::null_mut()));
            });
        }
    }
);

fn refuse(answer: &block2::DynBlock<dyn Fn(*mut AnyObject, *mut NSString)>, why: &str) {
    let why = NSString::from_str(why);
    answer.call((std::ptr::null_mut(), Retained::as_ptr(&why) as *mut NSString));
}

/// Whole seconds since the last key press, click or pointer move: anything finer
/// would tell an extension when each key was pressed. A failed read stays "not a
/// number", which the script takes for idle.
fn idle_seconds() -> f64 {
    const COMBINED_SESSION_STATE: i32 = 0;
    const ANY_INPUT: u32 = u32::MAX;
    // SAFETY: takes two plain numbers.
    unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT) }.floor()
}

/// Not knowing whether the screen is locked is not a number either.
fn answer_for(locked: Option<bool>, idle: f64) -> f64 {
    match locked {
        Some(true) => LOCKED,
        Some(false) => idle,
        None => f64::NAN,
    }
}

/// None when macOS doesn't say.
fn screen_locked() -> Option<bool> {
    // SAFETY: returns null or a dictionary this code owns; CFDictionary is NSDictionary.
    let session = unsafe { NonNull::new(CGSessionCopyCurrentDictionary()).and_then(|d| Retained::from_raw(d.as_ptr().cast::<NSDictionary<NSString, AnyObject>>())) }?;
    // The key is there only while the screen is locked.
    let locked = session.objectForKey(&NSString::from_str("CGSSessionScreenIsLocked")).and_then(|v| v.downcast::<NSNumber>().ok());
    Some(locked.is_some_and(|v| v.boolValue()))
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> *mut c_void;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mac_answers() {
        assert!(idle_seconds() >= 0.0);
        // Only that the read works: a test Mac can be locked or not.
        let _ = screen_locked();
        assert_eq!(answer_for(Some(true), 3.0), LOCKED);
        assert_eq!(answer_for(Some(false), 3.0), 3.0);
        assert!(answer_for(None, 3.0).is_nan());
        assert!(super::super::webkit_ext_compat::SCRIPT.contains(&format!("messageHandlers.{NAME}.")));
    }
}

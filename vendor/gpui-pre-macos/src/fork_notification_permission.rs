//! FORK(app-notify): whether macOS lets this app show notifications, for
//! `herdr-app do app.notify` (`src/fork/app_notify.rs` in the app). It only
//! reads the setting: nothing here asks the person for permission.

use std::ptr::NonNull;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::autoreleasepool;
use objc2::runtime::AnyObject;
use objc2_foundation::NSBundle;
use objc2_user_notifications::UNUserNotificationCenter;

/// Calls `answer` with macOS's `UNAuthorizationStatus` (0 not asked yet,
/// 1 denied, 2 authorized, 3 provisional), on a thread of macOS's choosing.
/// `None`: this process runs outside an app bundle, where the notification
/// center can't be used. The call can wait on the notification service, so
/// make it off the main thread.
pub fn notification_authorization_status(answer: impl Fn(Option<isize>) + Send + Sync + 'static) {
    autoreleasepool(|_| {
        // UserNotifications aborts outside an app bundle.
        if NSBundle::mainBundle().bundleIdentifier().is_none() {
            return answer(None);
        }
        let completion = RcBlock::new(move |settings: NonNull<AnyObject>| {
            // SAFETY: macOS passes a valid `UNNotificationSettings`, whose
            // `authorizationStatus` is an `NSInteger` enum. objc2's typed
            // binding needs a crate feature this crate doesn't turn on.
            let status: isize = unsafe { msg_send![settings.as_ref(), authorizationStatus] };
            answer(Some(status));
        });
        let center = UNUserNotificationCenter::currentNotificationCenter();
        // SAFETY: the selector takes one block of type
        // `void (^)(UNNotificationSettings *)`, which it copies; the block's
        // captures are `Send + Sync`.
        let _: () = unsafe {
            msg_send![&*center, getNotificationSettingsWithCompletionHandler: &*completion]
        };
    });
}

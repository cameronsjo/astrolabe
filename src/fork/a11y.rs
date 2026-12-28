//! FORK(astrolabe): the operator's accessibility settings the review modal
//! follows, and that mods read as a shared value. Kept out of `hardware.rs`,
//! which is part of the Approve gate: this only changes how things draw and
//! move, never when anything sends.

use std::cell::Cell;
use std::time::{Duration, Instant};

/// The shared value mods read (`shared("a11y.reduceMotion")`, `true` or
/// `false`); `tokens.js` in each astrolabe mod turns rises into fades by it.
pub const REDUCE_MOTION_KEY: &str = "a11y.reduceMotion";

/// How often the setting is read again: it can change while the app runs.
const RECHECK: Duration = Duration::from_secs(5);

thread_local! {
    static LAST_READ: Cell<Option<Instant>> = const { Cell::new(None) };
    static CALM: Cell<bool> = const { Cell::new(false) };
}

/// Reduce motion as last read by [`publish_reduce_motion`]: for native views
/// that draw every frame and shouldn't ask macOS each time.
pub fn calm() -> bool {
    CALM.with(Cell::get)
}

/// Publishes Reduce motion for mods, at most every [`RECHECK`]. Called from
/// the window's tick. `set_shared` refreshes mods only when the value changed.
pub fn publish_reduce_motion() {
    let now = Instant::now();
    let due = LAST_READ.with(|last| match last.get() {
        Some(at) if now.duration_since(at) < RECHECK => false,
        _ => {
            last.set(Some(now));
            true
        }
    });
    if due {
        let on = reduce_motion();
        CALM.with(|calm| calm.set(on));
        crate::mods::set_shared(REDUCE_MOTION_KEY.into(), serde_json::Value::Bool(on));
    }
}

/// Publishes it again right away: the person changed it in Settings.
pub fn motion_changed() {
    LAST_READ.with(|last| last.set(None));
    publish_reduce_motion();
}

/// Whether motion is reduced: what the person picked in Settings, else macOS's own setting.
pub fn reduce_motion() -> bool {
    super::custom_look::reduce_motion().unwrap_or_else(system_reduce_motion)
}

/// macOS's Reduce motion setting (Accessibility > Display). `false` when it
/// can't be read, and off macOS.
#[cfg(target_os = "macos")]
fn system_reduce_motion() -> bool {
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    let Some(class) = AnyClass::get(c"NSWorkspace") else {
        return false;
    };
    // SAFETY: `+[NSWorkspace sharedWorkspace]` takes no arguments and returns
    // the shared instance (autoreleased, never owned here) or nil; it is only
    // read on this thread, before the pointer is dropped.
    let workspace: *mut AnyObject = unsafe { objc2::msg_send![class, sharedWorkspace] };
    if workspace.is_null() {
        return false;
    }
    // SAFETY: `accessibilityDisplayShouldReduceMotion` is a read-only BOOL
    // property of NSWorkspace (macOS 10.12+) and takes no arguments.
    let reduce: Bool = unsafe { objc2::msg_send![workspace, accessibilityDisplayShouldReduceMotion] };
    reduce.as_bool()
}

#[cfg(not(target_os = "macos"))]
fn system_reduce_motion() -> bool {
    false
}

#[cfg(test)]
mod tests {
    /// Reading the setting never panics and gives a plain answer on any machine.
    #[test]
    fn reduce_motion_reads_without_panicking() {
        let _: bool = super::reduce_motion();
    }
}

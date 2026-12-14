//! FORK(astrolabe): what the approval modal checks about the operator's press
//! and the screen around it, outside GPUI.
//!
//! - Which press. A local NSEvent monitor sees every left mouse-down before
//!   GPUI dispatches it and notes the event's source pid (`kCGEventSourceUnixProcessID`,
//!   CGEvent field 41), its window number and its location in that window.
//!   The modal reads that record for each left mouse-down GPUI dispatches in
//!   its window ([`judge_dispatch`], which clears it), and a press counts as
//!   the trackpad's or mouse's only when the record is that exact event: same
//!   window, same position within 0.5 px. A mouse-down GPUI makes itself (its
//!   accessibility Click fallback) finds no record of its own and is Unknown.
//!   Measured on macOS 27.3 (2026-12-02), from a process macOS trusts for
//!   Accessibility: an event posted to the HID tap, the session tap or a pid
//!   carries the poster's pid, rewritten when it is posted, so a poster that
//!   sets it to 0 still shows its own pid. Field 45 (source state id) can be
//!   forged and is not used. A real click's pid was not captured; it is taken
//!   to be 0 or the WindowServer's. Anything else, or no record, is refused.
//! - Which moves. The monitor also records each mouse-move and drag the
//!   same way; the modal counts a move toward Approve's aim only when it is
//!   the trackpad's or mouse's ([`judge_move`]). Any other move resets the aim.
//! - What covers the modal. At the press, any on-screen window above Herdr's
//!   that another process owns, is not fully transparent and overlaps the
//!   panel ([`overlay_refusal`]); and any enabled, active (not listen-only)
//!   event tap that sees mouse events, on every process or on Herdr, whose
//!   owner is not one of the exact macOS programs in [`TAP_OWNERS`]
//!   ([`tap_refusal`]). Either refuses the press. Both are detection, not a
//!   boundary: a tap can turn itself off before the list is read, and an
//!   overlay can come and go between checks. See `docs/fork/CHANGES.md`
//!   § Astrolabe approvals, Limits.
//!
//! The monitor and the window lookups need the browser features (`block2`,
//! `raw-window-handle`): without them, and off macOS, no press is known to be
//! hardware and the screen can't be checked, so Approve refuses every click.

// Without the browser features the screen checks are compiled out; their
// pure decisions stay (and stay tested) for the build that has them.
#![cfg_attr(not(all(target_os = "macos", feature = "browser-pane")), allow(dead_code))]

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui::{Bounds, Pixels, Point, Window};

/// The WindowServer's executable: a hardware event may carry its pid.
pub const WINDOW_SERVER: &str = "/System/Library/PrivateFrameworks/SkyLight.framework/Resources/WindowServer";

/// A press record older than this is stale: the monitor and GPUI's dispatch
/// run in the same turn of the run loop, so the press being dispatched is newer.
const FRESH: Duration = Duration::from_millis(250);

/// How far a GPUI press may sit from the event the monitor saw (window points).
const SAME_SPOT: f32 = 0.5;

/// Where a left mouse-down came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Hardware,
    /// Posted by this process id.
    Posted(i64),
    /// No record of this exact press: no monitor, no CGEvent, another
    /// window, another position, or a press GPUI made itself.
    Unknown,
}

/// The source of a press whose CGEvent named `pid` (None: no record).
pub fn classify(pid: Option<i64>, window_server: impl Fn(i64) -> bool) -> Source {
    match pid {
        Some(0) => Source::Hardware,
        Some(p) if p > 0 && window_server(p) => Source::Hardware,
        Some(p) => Source::Posted(p),
        None => Source::Unknown,
    }
}

/// Whether a press from `source` may approve.
pub fn allowed(source: Source) -> Result<(), String> {
    match source {
        Source::Hardware => Ok(()),
        Source::Posted(pid) => Err(format!("refused: process {pid} posted that click; Approve takes a press on the trackpad or mouse")),
        Source::Unknown => Err("refused: Herdr could not tell that click came from the trackpad or mouse".into()),
    }
}

/// One left mouse-down as the monitor saw it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Record {
    /// Source pid, or -1 when the event had no CGEvent.
    pub pid: i64,
    /// The NSWindow's number.
    pub window: i64,
    /// `locationInWindow`: points from the window's bottom left.
    pub x: f64,
    pub y: f64,
    pub at: Instant,
}

/// The source of the GPUI press at `position` (window points from the top
/// left) in the window numbered `window`, whose content is `height` points
/// tall, given the monitor's last `record`. Only that exact event counts.
pub fn match_press(record: Option<Record>, position: Point<Pixels>, window: Option<i64>, height: f32, now: Instant, window_server: impl Fn(i64) -> bool) -> Source {
    let Some(r) = record else {
        return Source::Unknown;
    };
    // GPUI's own conversion (gpui-pre-macos events.rs): x as is, y from the top of the content.
    let (x, y) = (r.x as f32, height - r.y as f32);
    let here = window == Some(r.window)
        && now.saturating_duration_since(r.at) < FRESH
        && (x - f32::from(position.x)).abs() <= SAME_SPOT
        && (y - f32::from(position.y)).abs() <= SAME_SPOT;
    if !here || r.pid < 0 {
        return Source::Unknown;
    }
    classify(Some(r.pid), window_server)
}

thread_local! {
    /// The last left mouse-down the monitor saw. Read once.
    static LAST_DOWN: Cell<Option<Record>> = const { Cell::new(None) };
    /// The last mouse-move or drag the monitor saw. Read once.
    static LAST_MOVE: Cell<Option<Record>> = const { Cell::new(None) };
}

/// Judges the left mouse-down GPUI is dispatching now at `position` in
/// `window`, and clears the monitor's record so nothing later can reuse it.
pub fn judge_dispatch(position: Point<Pixels>, window: &Window) -> Source {
    let record = LAST_DOWN.take();
    match_press(record, position, window_number(window), f32::from(window.viewport_size().height), Instant::now(), is_window_server)
}

/// Judges the mouse-move GPUI is dispatching now at `position` in `window`
/// against the monitor's record of that exact move, and clears it.
pub fn judge_move(position: Point<Pixels>, window: &Window) -> Source {
    let record = LAST_MOVE.take();
    match_press(record, position, window_number(window), f32::from(window.viewport_size().height), Instant::now(), is_window_server)
}

/// Forgets the monitor's records (the modal opening, say).
pub fn forget() {
    LAST_DOWN.take();
    LAST_MOVE.take();
}

fn exe_of(pid: i64) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let pid = libc::c_int::try_from(pid).ok()?;
        let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: buf is valid for writes of its full length, which is what the call is told.
        let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) };
        (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        None
    }
}

fn is_window_server(pid: i64) -> bool {
    exe_of(pid).as_deref() == Some(WINDOW_SERVER)
}

/// The programs whose active event taps don't refuse Approve: exact paths
/// of macOS programs seen holding taps on macOS 27.3 (2026-12-02), and the
/// WindowServer. Not directories: a directory such as `/System/` holds
/// interpreters (Ruby with Fiddle, for one) that run any code. A tap owned by
/// anything else, an interpreter included, refuses (fails closed).
pub const TAP_OWNERS: &[&str] = &[
    WINDOW_SERVER,
    "/System/Library/CoreServices/Siri.app/Contents/MacOS/Siri",
    "/System/Library/CoreServices/Siri.app/Contents/XPCServices/SiriNCService.xpc/Contents/MacOS/SiriNCService",
    "/System/Library/PrivateFrameworks/ViewBridge.framework/Versions/A/XPCServices/ViewBridgeAuxiliary.xpc/Contents/MacOS/ViewBridgeAuxiliary",
    "/usr/sbin/universalaccessd",
];

/// Whether a tap owned by `path` is one of [`TAP_OWNERS`].
pub fn allowed_tap_owner(path: &str) -> bool {
    TAP_OWNERS.contains(&path)
}

/// A rectangle in global screen points, top left origin (CGWindow bounds).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }
}

/// An on-screen window above Herdr's.
#[derive(Clone, Debug, PartialEq)]
pub struct Win {
    pub pid: i64,
    pub alpha: f64,
    pub bounds: Rect,
}

/// Why a press is refused because another process's window covers `panel`.
pub fn overlay_refusal(own_pid: i64, above: &[Win], panel: Rect, name: impl Fn(i64) -> String) -> Option<String> {
    let w = above.iter().find(|w| w.pid != own_pid && w.alpha > 0.0 && w.bounds.overlaps(&panel))?;
    Some(format!("refused: a window of {} (pid {}) is over the review window; close it and press Approve again", name(w.pid), w.pid))
}

/// One event tap, as `CGGetEventTapList` reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tap {
    pub enabled: bool,
    pub listen_only: bool,
    pub events: u64,
    pub tapper: i32,
    /// 0: every process.
    pub tapped: i32,
}

/// The mouse event types (CGEventType) a tap could rewrite a click with.
pub const MOUSE_EVENTS: u64 = (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 25) | (1 << 26) | (1 << 27);

/// Why a press is refused because a tap that could rewrite it is active.
pub fn tap_refusal(taps: &[Tap], own_pid: i32, exe: impl Fn(i32) -> Option<String>) -> Option<String> {
    let t = taps.iter().find(|t| {
        t.enabled && !t.listen_only && t.events & MOUSE_EVENTS != 0 && (t.tapped == 0 || t.tapped == own_pid) && !exe(t.tapper).is_some_and(|p| allowed_tap_owner(&p))
    })?;
    let who = exe(t.tapper).unwrap_or_else(|| "an unknown program".into());
    Some(format!("refused: {who} (pid {}) is intercepting mouse events and could move this click; quit it and press Approve again", t.tapper))
}

/// The screen at a press on Approve: Ok when nothing covers the panel
/// (`panel`, window points) and no tap could rewrite the click.
pub fn screen_check(window: &Window, panel: Option<Bounds<Pixels>>) -> Result<(), String> {
    let panel = panel.ok_or("refused: the review window has not been drawn yet")?;
    os::screen_check(window, panel)
}

fn window_number(window: &Window) -> Option<i64> {
    os::window_number(window)
}

/// Starts noting every left mouse-down (once; main thread).
pub fn install() {
    os::install();
}

#[cfg(not(all(target_os = "macos", feature = "browser-pane")))]
mod os {
    use gpui::{Bounds, Pixels, Window};

    pub fn install() {}

    pub fn window_number(_window: &Window) -> Option<i64> {
        None
    }

    pub fn screen_check(_window: &Window, _panel: Bounds<Pixels>) -> Result<(), String> {
        Err("refused: this build of Herdr can't check the screen around the review window".into())
    }
}

#[cfg(all(target_os = "macos", feature = "browser-pane"))]
mod os {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::ptr::NonNull;
    use std::time::Instant;

    use block2::RcBlock;
    use crate::fork::guard; // FORK(callback-guard)
    use gpui::{Bounds, Pixels, Window};
    use objc2::encode::{Encoding, RefEncode};
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSEvent, NSEventMask, NSEventType, NSView};
    use objc2_foundation::NSString;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    use super::{Rect, Record, Tap, Win};

    /// CoreGraphics' `CGEvent`, behind `-[NSEvent CGEvent]`.
    #[repr(C)]
    struct CGEvent {
        _opaque: [u8; 0],
    }

    // SAFETY: CGEventRef is a pointer to the opaque struct __CGEvent, which is how the runtime encodes it.
    unsafe impl RefEncode for CGEvent {
        const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
    }

    /// `CGEventTapInformation` (48 bytes, measured).
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct TapInformation {
        event_tap_id: u32,
        tap_point: u32,
        options: u32,
        events_of_interest: u64,
        tapping_process: i32,
        process_being_tapped: i32,
        enabled: bool,
        min_usec_latency: f32,
        avg_usec_latency: f32,
        max_usec_latency: f32,
    }

    const _: () = assert!(std::mem::size_of::<TapInformation>() == 48);

    /// kCGEventSourceUnixProcessID.
    const SOURCE_PID: u32 = 41;
    const ON_SCREEN_ABOVE_WINDOW: u32 = 1 << 1;
    const INCLUDING_WINDOW: u32 = 1 << 3;
    const LISTEN_ONLY: u32 = 1;

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventGetIntegerValueField(event: *const CGEvent, field: u32) -> i64;
        fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut c_void;
        fn CGGetEventTapList(max: u32, list: *mut TapInformation, count: *mut u32) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }

    #[cfg(test)]
    mod tests {
        /// The real lists read without a type mismatch (objc2 checks message encodings in debug builds).
        #[test]
        fn the_window_and_tap_lists_read_here() {
            let windows = super::windows(0, 0).expect("window list");
            let taps = super::taps().expect("tap list");
            let refusal = super::super::tap_refusal(&taps, std::process::id() as i32, |pid| super::super::exe_of(pid.into()));
            eprintln!("{} windows, {} taps, tap refusal here: {refusal:?}", windows.len(), taps.len());
            for t in &taps {
                eprintln!("tap owner={:?} enabled={} listen_only={} events={:#x}", super::super::exe_of(t.tapper.into()), t.enabled, t.listen_only, t.events);
            }
        }
    }

    thread_local! {
        static MONITOR: RefCell<Option<Retained<AnyObject>>> = const { RefCell::new(None) };
    }

    pub fn install() {
        if MONITOR.with_borrow(Option::is_some) {
            return;
        }
        let handler = RcBlock::new(|event: NonNull<NSEvent>| -> *mut NSEvent {
            guard::run("mouse monitor", || event.as_ptr(), || {
                // SAFETY: AppKit hands the monitor a live event, on the main thread.
                let ev = unsafe { event.as_ref() };
                // SAFETY: CGEvent is an NSEvent getter; it returns null or a CGEvent the event owns.
                let cg: *const CGEvent = unsafe { objc2::msg_send![ev, CGEvent] };
                // SAFETY: cg is non-null and lives as long as ev, for this call.
                let pid = if cg.is_null() { -1 } else { unsafe { CGEventGetIntegerValueField(cg, SOURCE_PID) } };
                let at = ev.locationInWindow();
                let record = Some(Record { pid, window: ev.windowNumber() as i64, x: at.x, y: at.y, at: Instant::now() });
                if ev.r#type() == NSEventType::LeftMouseDown {
                    super::LAST_DOWN.set(record);
                } else {
                    super::LAST_MOVE.set(record);
                }
                event.as_ptr()
            })
        });
        let mask = NSEventMask::LeftMouseDown | NSEventMask::MouseMoved | NSEventMask::LeftMouseDragged | NSEventMask::RightMouseDragged | NSEventMask::OtherMouseDragged;
        // SAFETY: the handler returns the event it was given.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &handler) };
        MONITOR.with_borrow_mut(|m| *m = monitor);
    }

    pub fn window_number(window: &Window) -> Option<i64> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI's window handle is its live GPUIView, used on the main thread while the window lives.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        view.window().map(|w| w.windowNumber() as i64)
    }

    /// The windows `CGWindowListCopyWindowInfo(option, relative_to)` lists.
    fn windows(option: u32, relative_to: u32) -> Result<Vec<Win>, String> {
        // SAFETY: a plain query; it returns a new CFArray (or null) the caller releases.
        let array = unsafe { CGWindowListCopyWindowInfo(option, relative_to) };
        if array.is_null() {
            return Err("refused: macOS did not list the windows on screen".into());
        }
        let key = |k: &str| NSString::from_str(k);
        let (pid_key, alpha_key, bounds_key) = (key("kCGWindowOwnerPID"), key("kCGWindowAlpha"), key("kCGWindowBounds"));
        let (x_key, y_key, w_key, h_key) = (key("X"), key("Y"), key("Width"), key("Height"));
        // SAFETY: a CFArray of CFDictionary is toll-free bridged to NSArray of NSDictionary.
        let list: &AnyObject = unsafe { &*array.cast::<AnyObject>() };
        let number = |dict: &AnyObject, k: &NSString| -> Option<f64> {
            // SAFETY: objectForKey: on a live dictionary; the value is an NSNumber or nil.
            let v: *mut AnyObject = unsafe { objc2::msg_send![dict, objectForKey: k] };
            // SAFETY: v is a live NSNumber owned by dict.
            (!v.is_null()).then(|| unsafe { objc2::msg_send![&*v, doubleValue] })
        };
        // SAFETY: count on a live NSArray.
        let count: usize = unsafe { objc2::msg_send![list, count] };
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            // SAFETY: i < count; the element is a live NSDictionary owned by list.
            let dict: *mut AnyObject = unsafe { objc2::msg_send![list, objectAtIndex: i] };
            if dict.is_null() {
                continue;
            }
            // SAFETY: dict is non-null and owned by list, which lives until CFRelease below.
            let dict = unsafe { &*dict };
            // SAFETY: objectForKey: on a live dictionary.
            let b: *mut AnyObject = unsafe { objc2::msg_send![dict, objectForKey: &*bounds_key] };
            if b.is_null() {
                continue;
            }
            // SAFETY: b is a live NSDictionary owned by dict.
            let b = unsafe { &*b };
            out.push(Win {
                pid: number(dict, &pid_key).unwrap_or(-1.0) as i64,
                alpha: number(dict, &alpha_key).unwrap_or(1.0),
                bounds: Rect {
                    x: number(b, &x_key).unwrap_or(0.0),
                    y: number(b, &y_key).unwrap_or(0.0),
                    w: number(b, &w_key).unwrap_or(0.0),
                    h: number(b, &h_key).unwrap_or(0.0),
                },
            });
        }
        // SAFETY: array came from a Copy function and is released once.
        unsafe { CFRelease(array) };
        Ok(out)
    }

    fn taps() -> Result<Vec<Tap>, String> {
        let mut count = 0u32;
        // SAFETY: a null list with max 0 asks only for the count.
        if unsafe { CGGetEventTapList(0, std::ptr::null_mut(), &mut count) } != 0 {
            return Err("refused: macOS did not list the event taps".into());
        }
        let mut list = vec![TapInformation::default(); count as usize + 8];
        let mut got = 0u32;
        // SAFETY: list holds list.len() entries, which is the max passed.
        if unsafe { CGGetEventTapList(list.len() as u32, list.as_mut_ptr(), &mut got) } != 0 {
            return Err("refused: macOS did not list the event taps".into());
        }
        list.truncate((got as usize).min(list.len()));
        Ok(list
            .iter()
            .map(|t| Tap {
                enabled: t.enabled,
                listen_only: t.options == LISTEN_ONLY,
                events: t.events_of_interest,
                tapper: t.tapping_process,
                tapped: t.process_being_tapped,
            })
            .collect())
    }

    pub fn screen_check(window: &Window, panel: Bounds<Pixels>) -> Result<(), String> {
        let number = window_number(window).ok_or("refused: Herdr could not find its own window")?;
        let number32 = u32::try_from(number).map_err(|_| "refused: Herdr could not find its own window")?;
        let own = i64::from(std::process::id());
        let me = windows(INCLUDING_WINDOW, number32)?.into_iter().next().ok_or("refused: macOS did not list Herdr's window")?.bounds;
        // The content sits at the bottom of the frame (a title bar, if any, is above it).
        let top = me.y + (me.h - f64::from(f32::from(window.viewport_size().height)));
        let rect = Rect {
            x: me.x + f64::from(f32::from(panel.origin.x)),
            y: top + f64::from(f32::from(panel.origin.y)),
            w: f64::from(f32::from(panel.size.width)),
            h: f64::from(f32::from(panel.size.height)),
        };
        let name = |pid: i64| super::exe_of(pid).unwrap_or_else(|| "an unknown program".into());
        if let Some(reason) = super::overlay_refusal(own, &windows(ON_SCREEN_ABOVE_WINDOW, number32)?, rect, name) {
            return Err(reason);
        }
        match super::tap_refusal(&taps()?, own as i32, |pid| super::exe_of(pid.into())) {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{point, px};

    fn record(x: f64, y: f64) -> Record {
        Record { pid: 0, window: 7, x, y, at: Instant::now() }
    }

    #[test]
    fn only_a_hardware_press_may_approve() {
        let ws = |pid: i64| pid == 88;
        assert_eq!(classify(Some(0), ws), Source::Hardware);
        assert_eq!(classify(Some(88), ws), Source::Hardware, "the WindowServer's pid");
        assert_eq!(classify(Some(4242), ws), Source::Posted(4242));
        assert_eq!(classify(None, ws), Source::Unknown);
        assert!(allowed(Source::Hardware).is_ok());
        assert!(allowed(Source::Posted(4242)).unwrap_err().contains("4242"));
        assert!(allowed(Source::Unknown).is_err());
    }

    /// The record counts only for its own event: same window, same spot, fresh.
    #[test]
    fn a_record_counts_only_for_the_exact_press() {
        let now = Instant::now();
        let none = |_: i64| false;
        // Content 600 points tall: the monitor's (100, 450) is GPUI's (100, 150).
        assert_eq!(match_press(Some(record(100.0, 450.0)), point(px(100.0), px(150.0)), Some(7), 600.0, now, none), Source::Hardware);
        assert_eq!(match_press(Some(record(100.0, 450.0)), point(px(100.4), px(150.4)), Some(7), 600.0, now, none), Source::Hardware);
        assert_eq!(match_press(Some(record(100.0, 450.0)), point(px(101.0), px(150.0)), Some(7), 600.0, now, none), Source::Unknown);
        assert_eq!(match_press(Some(record(100.0, 450.0)), point(px(100.0), px(150.0)), Some(8), 600.0, now, none), Source::Unknown, "another window");
        assert_eq!(match_press(Some(record(100.0, 450.0)), point(px(100.0), px(150.0)), None, 600.0, now, none), Source::Unknown);
        assert_eq!(match_press(None, point(px(100.0), px(150.0)), Some(7), 600.0, now, none), Source::Unknown);
        let stale = Record { at: now - FRESH, ..record(100.0, 450.0) };
        assert_eq!(match_press(Some(stale), point(px(100.0), px(150.0)), Some(7), 600.0, now, none), Source::Unknown);
        let posted = Record { pid: 4242, ..record(100.0, 450.0) };
        assert_eq!(match_press(Some(posted), point(px(100.0), px(150.0)), Some(7), 600.0, now, none), Source::Posted(4242));
        let no_cg = Record { pid: -1, ..record(100.0, 450.0) };
        assert_eq!(match_press(Some(no_cg), point(px(100.0), px(150.0)), Some(7), 600.0, now, none), Source::Unknown);
    }

    /// Security I1: the operator presses Deny; GPUI's accessibility Click
    /// fallback then dispatches a mouse-down at Approve's centre. That press
    /// borrows nothing: the record is Deny's spot, and it was read once already.
    #[test]
    fn a_synthetic_press_at_approve_cannot_borrow_denys_record() {
        let now = Instant::now();
        let none = |_: i64| false;
        let deny = record(300.0, 100.0); // GPUI (300, 500)
        let approve_centre = point(px(200.0), px(500.0));
        assert_eq!(match_press(Some(deny), approve_centre, Some(7), 600.0, now, none), Source::Unknown);
        // Through the thread-local: the first dispatch (Deny's own) takes the record.
        LAST_DOWN.set(Some(deny));
        let first = LAST_DOWN.take();
        assert_eq!(match_press(first, point(px(300.0), px(500.0)), Some(7), 600.0, now, none), Source::Hardware);
        assert_eq!(match_press(LAST_DOWN.take(), approve_centre, Some(7), 600.0, now, none), Source::Unknown, "read once");
    }

    #[test]
    fn a_window_over_the_panel_refuses_the_press() {
        let panel = Rect { x: 100.0, y: 100.0, w: 400.0, h: 300.0 };
        let name = |pid: i64| format!("prog{pid}");
        let w = |pid, alpha, x, y| Win { pid, alpha, bounds: Rect { x, y, w: 50.0, h: 50.0 } };
        assert_eq!(overlay_refusal(1, &[], panel, name), None);
        assert_eq!(overlay_refusal(1, &[w(1, 1.0, 120.0, 120.0)], panel, name), None, "Herdr's own window");
        assert_eq!(overlay_refusal(1, &[w(2, 0.0, 120.0, 120.0)], panel, name), None, "fully transparent");
        assert_eq!(overlay_refusal(1, &[w(2, 1.0, 0.0, 0.0)], panel, name), None, "beside the panel");
        assert_eq!(overlay_refusal(1, &[w(2, 1.0, 600.0, 120.0)], panel, name), None);
        let r = overlay_refusal(1, &[w(2, 0.01, 480.0, 380.0)], panel, name).expect("an overlay");
        assert!(r.contains("prog2") && r.contains("pid 2"), "{r}");
    }

    #[test]
    fn an_active_mouse_tap_not_on_the_allowlist_refuses_the_press() {
        const RUBY: &str = "/System/Library/Frameworks/Ruby.framework/Versions/2.6/usr/bin/ruby";
        let exe = |pid: i32| {
            Some(match pid {
                50 => "/usr/sbin/universalaccessd".to_owned(),
                60 => RUBY.to_owned(),
                61 => "/usr/bin/osascript".to_owned(),
                _ => format!("/Users/me/bin/x{pid}"),
            })
        };
        let tap = |tapper, listen_only, events, enabled, tapped| Tap { enabled, listen_only, events, tapper, tapped };
        let click = 1 << 1;
        assert_eq!(tap_refusal(&[], 9, exe), None);
        assert_eq!(tap_refusal(&[tap(500, true, click, true, 0)], 9, exe), None, "listen-only");
        assert_eq!(tap_refusal(&[tap(500, false, 1 << 10, true, 0)], 9, exe), None, "keys only");
        assert_eq!(tap_refusal(&[tap(500, false, click, false, 0)], 9, exe), None, "disabled");
        assert_eq!(tap_refusal(&[tap(50, false, click, true, 0)], 9, exe), None, "an allowlisted macOS program");
        assert_eq!(tap_refusal(&[tap(500, false, click, true, 77)], 9, exe), None, "another process's events");
        assert!(tap_refusal(&[tap(500, false, click, true, 0)], 9, exe).unwrap().contains("/Users/me/bin/x500"));
        // An interpreter under /System runs any code: refused, and named.
        assert!(tap_refusal(&[tap(60, false, click, true, 0)], 9, exe).unwrap().contains(RUBY));
        assert!(tap_refusal(&[tap(61, false, click, true, 0)], 9, exe).is_some(), "osascript");
        assert!(tap_refusal(&[tap(500, false, u64::MAX, true, 9)], 9, exe).is_some(), "a tap on Herdr itself");
        assert!(tap_refusal(&[tap(500, false, 1 << 5, true, 0)], 9, |_| None).unwrap().contains("unknown"), "no path: not allowed");
        assert!(allowed_tap_owner("/usr/sbin/universalaccessd") && allowed_tap_owner(WINDOW_SERVER));
        for path in [RUBY, "/usr/bin/osascript", "/usr/bin/swift", "/usr/sbin/", "/System/Library/CoreServices/Siri.app", "/usr/local/bin/x"] {
            assert!(!allowed_tap_owner(path), "{path}");
        }
    }
}

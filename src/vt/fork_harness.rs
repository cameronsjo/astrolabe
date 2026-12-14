//! FORK(harness-alerts): a program's own desktop notice (OSC 9, OSC 777), the
//! way Claude Code or Codex says it needs the person. Upstream leaves the VT's
//! callback unset, so these were dropped. The callback keeps them in a table
//! keyed by the terminal handle (upstream's `Shared` stays as it is) until the
//! terminal view takes them with [`Vt::take_harness_notes`]. `src/vt.rs`
//! carries three seams: the `mod` line, [`install`] in `Vt::new` and
//! [`forget`] in `Drop`.

use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// One notice, as the program sent it. `title` is empty for OSC 9.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarnessNote {
    pub title: String,
    pub body: String,
}

/// Notices kept per terminal until taken; older ones go first.
const MAX_NOTES: usize = 8;
/// Characters kept of a title or body: a toast shows one line of it.
const MAX_CHARS: usize = 400;

static NOTES: Mutex<Option<HashMap<usize, Vec<HarnessNote>>>> = Mutex::new(None);
/// Lock-free count of queued notes across all terminals so `take_harness_notes` on every
/// PTY chunk skips the global mutex when no OSC 9/777 notice is pending.
static PENDING_NOTES: AtomicUsize = AtomicUsize::new(0);

fn with_notes<R>(f: impl FnOnce(&mut HashMap<usize, Vec<HarnessNote>>) -> R) -> R {
    let mut guard = NOTES.lock().unwrap_or_else(|e| e.into_inner());
    f(guard.get_or_insert_with(HashMap::new))
}

fn text(s: &GhosttyString) -> String {
    if s.ptr.is_null() || s.len == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(s.ptr, s.len) };
    String::from_utf8_lossy(bytes).chars().filter(|c| !c.is_control() && !invisible(*c)).take(MAX_CHARS).collect::<String>().trim().to_owned()
}

/// Zero-width and direction marks, which would make a toast read out of order.
fn invisible(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

/// Whether a notice is one of ConEmu's other OSC 9 commands (`9;1;…` and
/// kin), which ghostty passes on as a bare number: not something to show.
fn conemu_command(note: &HarnessNote) -> bool {
    note.title.is_empty() && note.body.chars().all(|c| c.is_ascii_digit() || c == ';')
}

unsafe extern "C" fn on_desktop_notification(term: GhosttyTerminal, _userdata: *mut c_void, notification: *const GhosttyTerminalDesktopNotification) {
    // FORK(callback-guard): ghostty calls this from C; a panic must not abort the app.
    crate::fork::guard::quiet("desktop notification", || {
        let Some(n) = (unsafe { notification.as_ref() }) else { return };
        // A sized struct: read only the fields it says it has.
        if n.size < std::mem::size_of::<GhosttyTerminalDesktopNotification>() {
            return;
        }
        let note = HarnessNote { title: text(&n.title), body: text(&n.body) };
        if (note.title.is_empty() && note.body.is_empty()) || conemu_command(&note) {
            return;
        }
        with_notes(|notes| {
            let list = notes.entry(term as usize).or_default();
            if list.len() == MAX_NOTES {
                list.remove(0);
            } else {
                PENDING_NOTES.fetch_add(1, Ordering::Release);
            }
            list.push(note);
        });
    });
}

/// Turns the callback on for a new terminal.
pub(super) fn install(term: GhosttyTerminal) {
    let f: GhosttyTerminalDesktopNotificationFn = Some(on_desktop_notification);
    unsafe { ghostty_terminal_set(term, GHOSTTY_TERMINAL_OPT_DESKTOP_NOTIFICATION, f.map_or(std::ptr::null(), |f| f as *const c_void)) };
}

/// Drops what a freed terminal left untaken, so a new terminal at the same
/// address never gets it.
pub(super) fn forget(term: GhosttyTerminal) {
    if PENDING_NOTES.load(Ordering::Acquire) == 0 {
        return;
    }
    if let Some(removed) = with_notes(|notes| notes.remove(&(term as usize))) {
        PENDING_NOTES.fetch_sub(removed.len(), Ordering::AcqRel);
    }
}

impl Vt {
    /// The notices the program sent since the last call, oldest first.
    pub fn take_harness_notes(&mut self) -> Vec<HarnessNote> {
        if PENDING_NOTES.load(Ordering::Acquire) == 0 {
            return Vec::new();
        }
        let taken = with_notes(|notes| notes.remove(&(self.term as usize))).unwrap_or_default();
        if !taken.is_empty() {
            PENDING_NOTES.fetch_sub(taken.len(), Ordering::AcqRel);
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::{HarnessNote, MAX_NOTES};
    use crate::vt::Vt;

    fn note(title: &str, body: &str) -> HarnessNote {
        HarnessNote { title: title.into(), body: body.into() }
    }

    #[test]
    fn both_notice_forms_are_kept_once() {
        let mut vt = Vt::new(20, 3);
        vt.write(b"\x1b]9;Claude needs your permission\x07");
        vt.write(b"\x1b]777;notify;Codex;Approve a command\x1b\\");
        assert_eq!(vt.take_harness_notes(), [note("", "Claude needs your permission"), note("Codex", "Approve a command")]);
        assert!(vt.take_harness_notes().is_empty(), "taken once");
    }

    #[test]
    fn a_progress_report_or_other_conemu_command_is_not_a_notice() {
        let mut vt = Vt::new(20, 3);
        vt.write(b"\x1b]9;4;1;50\x07\x1b]9;1;100\x07\x1b]9;5\x07");
        assert!(vt.take_harness_notes().is_empty());
    }

    #[test]
    fn direction_marks_are_dropped() {
        let mut vt = Vt::new(20, 3);
        vt.write("\x1b]9;Allow\u{202E}Bash\u{200B}?\x07".as_bytes());
        assert_eq!(vt.take_harness_notes(), [note("", "AllowBash?")]);
    }

    #[test]
    fn terminals_keep_their_own_notices_and_only_the_latest_few() {
        let (mut a, mut b) = (Vt::new(20, 3), Vt::new(20, 3));
        for i in 0..MAX_NOTES + 2 {
            a.write(format!("\x1b]9;n{i}\x07").as_bytes());
        }
        let got = a.take_harness_notes();
        assert_eq!(got.len(), MAX_NOTES);
        assert_eq!(got[0].body, "n2", "the oldest went first");
        assert!(b.take_harness_notes().is_empty());
    }
}

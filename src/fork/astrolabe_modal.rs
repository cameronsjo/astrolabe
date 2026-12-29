//! FORK(astrolabe): the approval review modal, the only place an Astrolabe
//! Approve exists (Linear CAM-1902).
//!
//! The summary card's Review button opens it with the card it drew; mod
//! JavaScript passes only the approval id to that card, and opening is
//! harmless. The window root draws the modal (one `FORK(astrolabe)` line in
//! `src/window.rs`), so no element a mod built is its ancestor: no mod
//! opacity, transform, style or child reaches it. It paints with
//! `deferred(..).with_priority(MODAL_PRIORITY)`, above every layer a mod can
//! open (popups, toasts, tooltips, dialogs), and its full-window backdrop
//! occludes the mouse, so nothing under it takes a click. Browser pages are
//! GPUI native views, drawn under all GPUI content, so the modal draws over
//! them and their clicks stop at the backdrop too.
//!
//! Approve sends only when all of these hold at the click:
//! - Every row of the detail was inside the visible area while this modal
//!   instance was open ([`Coverage`], reset each time it opens; rows count from
//!   the third paint, once layout has settled).
//! - The option's `shown` strings fit the relay's limit ([`card::approve_blocked`]),
//!   and the modal laid out the whole detail: a detail cut for display is
//!   never approvable (`approve_blocked`).
//! - The click was a mouse click: no key reaches Approve (its buttons take no
//!   focus, and a keyboard click event is refused).
//! - The mouse-down was the trackpad's or mouse's, and this exact one: the
//!   monitor's record of it matches its window and position, and is read once
//!   ([`hardware`]).
//! - The button had been enabled at the same position for 500 ms before the
//!   mouse-down ([`Arm`]), and moves from the trackpad or mouse had held the
//!   pointer on it for 500 ms ([`Aim`]): a layout shift, a warped pointer or
//!   posted moves are refused.
//! - At the mouse-down, no other process's window covered the panel and no
//!   active mouse event tap was held by anything outside macOS's own programs
//!   ([`hardware::TAP_OWNERS`]). This is detection only: a tap that turns
//!   itself off before the list is read is not seen.
//!
//! What this stops and what it can't: `docs/fork/CHANGES.md` § Astrolabe
//! approvals, Limits. In short, it stops a mod or an agent approving through
//! Herdr, posted and keyboard input on Approve, and misdirected clicks. It
//! can't stop a hostile process running as the operator from deceiving the
//! operator at the OS level, an event tap among its tools.
//!
//! Which options draw as Approve: those the relay marked with an allow scope,
//! or every option of a Pi select ([`card::approves`]). Other options (Pi's
//! Cancel) are not drawn, and Deny is the one way to say no. This keeps the
//! drawing honest; it is not one of the guarantees above, because the relay's
//! own allow set decides what an option id means.
//!
//! Escape and a click on the backdrop shut it ("Esc decide later"; no Close
//! button, as a control with a key gets none); closing never approves.
//! One modal is open at a time.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, ClickEvent, DispatchPhase, Entity, FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, SharedString, Window, WindowId,
    canvas, deferred, div, prelude::*, px,
};

use gpui_base::input::{Input, InputState};

use super::astrolabe::DETAIL_MAX;
use super::tokens;
use super::astrolabe_card::{self as card, Action, Card, Coverage, Lookup};
use super::hardware::{self, Source};

/// The modal's paint priority: the largest there is. Mods reach popups at
/// `POPUP_PRIORITY` (100), toasts one above, tooltips at 200 and dialogs at
/// `10 + layer`; none of them is this.
pub const MODAL_PRIORITY: usize = usize::MAX;

/// How long Approve must sit enabled and still before a press counts.
pub const ARM_DELAY: Duration = Duration::from_millis(500);

/// How strong the waiting fill is over the outlined button, so the label stays readable on it.
const FILL_OPACITY: f32 = 0.35;

/// The most a not-yet-ready Approve fills, so only a ready one is full.
const NOT_READY_MAX: f32 = 0.98;

/// Paints before the detail's rows count, so the first layout has settled.
const SETTLE_PAINTS: u32 = 2;

/// Tallest the detail box grows before it scrolls.
const DETAIL_MAX_HEIGHT: f32 = 360.0;
/// The panel's distance from the window's top and the room kept below it.
const PANEL_TOP: f32 = 72.0;
const PANEL_BOTTOM: f32 = 16.0;

/// Why a press on Approve did not send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The press came before the 500 ms wait had run, and nothing else was
    /// wrong: drawn as a quiet hint. The text names which wait, for the log.
    Early(&'static str),
    /// Anything else, a moved button or a warped pointer included: drawn as
    /// the reason, in the blocked color.
    Blocked(String),
}

impl From<String> for Refusal {
    fn from(reason: String) -> Self {
        Self::Blocked(reason)
    }
}

impl From<&str> for Refusal {
    fn from(reason: &str) -> Self {
        Self::Blocked(reason.to_owned())
    }
}

/// Whether one Approve button has sat enabled at one position, and since when.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Arm {
    at: Option<(Bounds<Pixels>, Instant)>,
    /// The wait last restarted because the button moved (a layout shift), not
    /// because it was first enabled where it already sat.
    moved: bool,
    /// Where the button was last painted, enabled or not.
    last: Option<Bounds<Pixels>>,
}

impl Arm {
    /// The button was painted at `bounds`, `enabled` or not, at `now`. Disabled
    /// or moved starts the wait over.
    /// Enabled somewhere other than where it was last drawn (the row moved up
    /// as the scroll hint went) counts as a move too.
    pub fn observe(&mut self, enabled: bool, bounds: Bounds<Pixels>, now: Instant) {
        let last = self.last.replace(bounds);
        match self.at {
            _ if !enabled => (self.at, self.moved) = (None, false),
            None => (self.at, self.moved) = (Some((bounds, now)), last.is_some_and(|b| b != bounds)),
            Some((b, _)) if b != bounds => (self.at, self.moved) = (Some((bounds, now)), true),
            Some(_) => {}
        }
    }

    /// When the wait ends: enabled and still, where it is now, since then minus the delay.
    pub fn ready_at(&self) -> Option<Instant> {
        self.at.map(|(_, since)| since + ARM_DELAY)
    }

    /// Enabled and still for the whole delay.
    pub fn armed(&self, now: Instant) -> bool {
        self.ready_at().is_some_and(|ready| now >= ready)
    }

    /// Whether a press that began at `pressed` may approve: the button was
    /// already enabled and still, where it is now, for the delay by then. Early
    /// after a move is a layout shift under the pointer, never a quiet hint.
    pub fn check(&self, pressed: Instant) -> Result<(), Refusal> {
        match self.ready_at() {
            None => Err("Approve is not enabled".into()),
            Some(ready) if pressed >= ready => Ok(()),
            Some(_) if self.moved => Err("Approve moved just before it was pressed; press it again once it is still".into()),
            Some(_) => Err(Refusal::Early("early-arm")),
        }
    }
}

/// Whether the pointer was brought onto one Approve button by the trackpad or
/// mouse, and since when. A pointer warped there (no move event), moved there
/// by posted events, or a button that moved under a still pointer has no aim.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aim {
    since: Option<Instant>,
}

impl Aim {
    /// A mouse-move event put the pointer inside the button, or not, at `now`;
    /// `hardware`: the move was the trackpad's or mouse's. Any other move resets.
    /// True when that changed the aim (it started or reset), so the fill redraws.
    pub fn moved(&mut self, inside: bool, hardware: bool, now: Instant) -> bool {
        let before = self.since;
        if !inside || !hardware {
            self.since = None;
        } else if self.since.is_none() {
            self.since = Some(now);
        }
        self.since != before
    }

    /// When the pointer will have rested on the button for the delay.
    pub fn ready_at(&self) -> Option<Instant> {
        self.since.map(|since| since + ARM_DELAY)
    }

    /// Whether moves had held the pointer on the button for the delay before `pressed`.
    pub fn check(&self, pressed: Instant) -> Result<(), Refusal> {
        match self.ready_at() {
            Some(ready) if pressed >= ready => Ok(()),
            Some(_) => Err(Refusal::Early("early-aim")),
            None => Err("the pointer reached Approve without moving there; move onto it and press again".into()),
        }
    }
}

/// A left mouse-down on an Approve button.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press {
    pub at: Instant,
    pub source: Source,
    /// The screen at the press: Err names what covered the modal or could rewrite the click.
    pub screen: Result<(), String>,
}

/// One open modal: everything Approve depends on belongs to this instance.
pub struct Modal {
    window: Option<WindowId>,
    card: Rc<Card>,
    print: u64,
    coverage: Coverage,
    paints: u32,
    /// Per option index: why it can't be approved at all (the card never
    /// changes while open, so this is worked out once, not every frame).
    blocked: Vec<Option<String>>,
    arms: Vec<Arm>,
    aims: Vec<Aim>,
    /// Where each Approve button was last painted (window points).
    buttons: Vec<Option<Bounds<Pixels>>>,
    presses: Vec<Option<Press>>,
    /// Where the panel was last painted.
    panel: Option<Bounds<Pixels>>,
    focus: Option<FocusHandle>,
    /// The Approve on its way to the relay.
    sending: Option<card::Sending>,
    status: Option<Result<String, String>>,
    /// The option whose Approve was clicked too early: the quiet hint shows
    /// under it until that Approve is ready or the next press.
    early: Option<usize>,
    /// The status line holds this modal's own refusal (not a relay answer),
    /// so an early click may clear it.
    local_refusal: bool,
    /// The operator's Reduce motion setting, read when the modal opened: no
    /// fill, only the not-ready and ready looks.
    reduce_motion: bool,
    /// The right-click menu is open over the modal: neither wait runs, so a click that
    /// chooses from the menu can't be followed by one on an Approve armed under it.
    covered: bool, // FORK(text-menu)
    /// The deny-reason field, when the card [`card::takes_reason`] (CAM-2385).
    /// It only feeds Deny: no key in it sends anything.
    reason: Option<(Entity<InputState>, FocusHandle)>,
}

impl Modal {
    pub fn new(card: Card, window: Option<WindowId>, focus: Option<FocusHandle>) -> Self {
        let n = card.options.len();
        let blocked = (0..n).map(|i| approve_blocked(&card, i)).collect();
        Self {
            window,
            print: card::fingerprint(&card),
            card: Rc::new(card),
            coverage: Coverage::default(),
            paints: 0,
            blocked,
            arms: vec![Arm::default(); n],
            aims: vec![Aim::default(); n],
            buttons: vec![None; n],
            presses: vec![None; n],
            panel: None,
            focus,
            sending: None,
            status: None,
            early: None,
            local_refusal: false,
            reduce_motion: false,
            covered: false,
            reason: None,
        }
    }

    /// Rows `top..bottom` of the detail were inside the visible area. Before
    /// the modal has settled they don't count. True when that completed it.
    pub fn observe_detail(&mut self, height: f32, top: f32, bottom: f32) -> bool {
        self.paints > SETTLE_PAINTS && self.coverage.observe(height, top, bottom)
    }

    pub fn read_all(&self) -> bool {
        self.coverage.complete()
    }

    /// Whether the Approve for option `index` is drawn enabled.
    pub fn approve_enabled(&self, index: usize) -> bool {
        self.sending.is_none() && self.coverage.complete() && card::approves(&self.card, index) && self.blocked.get(index).is_some_and(Option::is_none)
    }

    /// Whether the Approve for option `index` would take a press at `now`, as
    /// far as time and place go: enabled, still for the delay, and the pointer
    /// rested on it for the delay. The same `ready_at` instants the press
    /// checks compare against, so the drawing can't disagree with the gate.
    pub fn approve_ready(&self, index: usize, now: Instant) -> bool {
        let ready = |at: Option<Instant>| at.is_some_and(|at| now >= at);
        self.approve_enabled(index)
            && self.arms.get(index).is_some_and(|a| ready(a.ready_at()))
            && self.aims.get(index).is_some_and(|a| ready(a.ready_at()))
    }

    /// How far the Approve for option `index` has filled, for drawing only:
    /// exactly 1 when [`Self::approve_ready`], else the lesser of the two waits'
    /// elapsed share, kept below 1.
    pub fn approve_progress(&self, index: usize, now: Instant) -> f32 {
        if !self.approve_enabled(index) {
            return 0.0;
        }
        if self.approve_ready(index, now) {
            return 1.0;
        }
        let share = |at: Option<Instant>| {
            at.map_or(0.0, |ready| {
                let waited = ARM_DELAY.saturating_sub(ready.saturating_duration_since(now));
                waited.as_secs_f32() / ARM_DELAY.as_secs_f32()
            })
        };
        let arm = share(self.arms.get(index).and_then(Arm::ready_at));
        let aim = share(self.aims.get(index).and_then(Aim::ready_at));
        arm.min(aim).min(NOT_READY_MAX)
    }

    /// The Approve for option `index` was painted at `bounds` at `now`, drawn
    /// ready or not (`drawn_ready`): note where, and whether another frame is
    /// needed. Frames run while it arms, or while the pointer rests on it and
    /// it fills, never once it is ready or the pointer is off it; one more when
    /// this frame was drawn from an earlier instant, so the look catches up.
    pub fn painted(&mut self, index: usize, bounds: Bounds<Pixels>, drawn_ready: bool, now: Instant) -> bool {
        if let Some(slot) = self.buttons.get_mut(index) {
            *slot = Some(bounds);
        }
        let enabled = self.approve_enabled(index) && !self.covered;
        if let Some(arm) = self.arms.get_mut(index) {
            arm.observe(enabled, bounds, now);
        }
        let arming = self.arms.get(index).is_some_and(|arm| !arm.armed(now));
        let resting = self.aims.get(index).is_some_and(|aim| aim.ready_at().is_some());
        let ready = self.approve_ready(index, now);
        if ready && self.early == Some(index) {
            // The hint has done its job; it doesn't come back when the pointer leaves.
            self.early = None;
        }
        (enabled && (arming || (resting && !ready))) || ready != drawn_ready
    }

    /// What a refused click leaves on the status line. Early shows as the quiet
    /// hint (`early`), not as an error: an earlier refusal of ours goes (its
    /// advice no longer applies), a relay answer stays. Blocked shows its reason.
    pub fn note_refusal(&mut self, refusal: &Refusal) {
        match refusal {
            Refusal::Early(_) if self.local_refusal => (self.status, self.local_refusal) = (None, false),
            Refusal::Early(_) => {}
            Refusal::Blocked(reason) => (self.status, self.local_refusal) = (Some(Err(reason.clone())), true),
        }
    }

    /// A mouse-move event at `position` (`hardware`: from the trackpad or
    /// mouse): which Approve button the pointer is on. True when an aim
    /// started or reset, so the buttons redraw.
    pub fn pointer_moved(&mut self, position: Point<Pixels>, hardware: bool, now: Instant) -> bool {
        let mut changed = false;
        for (aim, bounds) in self.aims.iter_mut().zip(&self.buttons) {
            changed |= aim.moved(!self.covered && bounds.is_some_and(|b| b.contains(&position)), hardware, now);
        }
        changed
    }

    /// Notes whether a menu is open over the modal at this paint. Both waits start
    /// over when it opens, and again only once it has gone.
    fn cover(&mut self, covered: bool) {
        self.covered = covered;
        if covered {
            self.aims.fill(Aim::default());
            self.arms.iter_mut().for_each(|arm| arm.at = None);
        }
    }

    /// Whether `click` on the Approve for option `index` may send. The press
    /// is used up either way. Every other check runs first and in the same
    /// order as before; `Early` comes back only when both waits were either
    /// done or merely early, never when either refused outright.
    pub fn may_approve(&mut self, index: usize, click: &ClickEvent) -> Result<(), Refusal> {
        self.early = None;
        let press = self.presses.get_mut(index).and_then(Option::take);
        if !matches!(click, ClickEvent::Mouse(_)) {
            return Err("Approve takes a click with the trackpad or mouse, never a key".into());
        }
        if self.sending.is_some() {
            return Err("a decision for this approval is already being sent".into());
        }
        if !card::approves(&self.card, index) {
            return Err("that option is not an approve choice".into());
        }
        if let Some(reason) = approve_blocked(&self.card, index) {
            // Read fresh at the click, not from the per-frame cache: the gate
            // stays exactly what it was.
            return Err(reason.into());
        }
        if !self.coverage.complete() {
            return Err("read the whole detail first: scroll it to the end".into());
        }
        let press = press.ok_or("Approve was not pressed")?;
        hardware::allowed(press.source)?;
        press.screen?;
        let arm = self.arms.get(index).ok_or("that option is no longer listed")?.check(press.at);
        let aim = self.aims.get(index).ok_or("that option is no longer listed")?.check(press.at);
        match (arm, aim) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(Refusal::Blocked(reason)), _) | (_, Err(Refusal::Blocked(reason))) => Err(Refusal::Blocked(reason)),
            (Err(early), _) | (_, Err(early)) => {
                self.early = Some(index);
                Err(early)
            }
        }
    }
}

thread_local! {
    static OPEN: RefCell<Option<Modal>> = const { RefCell::new(None) };
    /// The left mouse-down being dispatched in the modal's window: where, and
    /// whose (judged in the capture phase, before any button sees it).
    static DISPATCH: std::cell::Cell<Option<(Point<Pixels>, Source)>> = const { std::cell::Cell::new(None) };
}

/// Opens `modal` unless one is already open in its window (one at a time; one
/// open in another window is replaced). False when it did not open.
pub fn begin(modal: Modal) -> bool {
    OPEN.with_borrow_mut(|open| {
        if open.as_ref().is_some_and(|m| m.window == modal.window) {
            return false;
        }
        *open = Some(modal);
        true
    })
}

/// Shuts the modal. Never approves.
pub fn close() {
    OPEN.with_borrow_mut(|open| *open = None);
}

/// Whether a modal is open in window `here`. It holds the keyboard there, so
/// the window counts it as a dialog: no browser page under it takes the keys.
pub fn open_in(here: WindowId) -> bool {
    OPEN.with_borrow(|open| open.as_ref().is_some_and(|m| m.window.is_none_or(|w| w == here)))
}

/// Whether a dialog holds the keyboard in window `here`: an overlay that
/// keeps keys from pages (`overlay_dialog`), or this modal open there.
/// `sync_browser_keys` asks this, so no page under the modal takes the keys.
pub fn holds_keys(overlay_dialog: bool, here: WindowId) -> bool {
    overlay_dialog || open_in(here)
}

/// The open modal's focus handle in window `here`: where `restore_focus`
/// puts the keyboard back while it is open (it outranks every overlay).
pub fn focus_in(here: WindowId) -> Option<FocusHandle> {
    OPEN.with_borrow(|open| open.as_ref().filter(|m| m.window.is_none_or(|w| w == here)).and_then(|m| m.focus.clone()))
}

/// Runs `f` on the open modal.
pub fn with_open<R>(f: impl FnOnce(&mut Modal) -> R) -> Option<R> {
    OPEN.with_borrow_mut(|open| open.as_mut().map(f))
}

/// The summary card's Review: opens the modal on `card` in this window.
pub fn open(card: Card, window: &mut Window, cx: &mut App) {
    hardware::install();
    hardware::forget();
    DISPATCH.take();
    let focus = cx.focus_handle();
    let takes_reason = card::takes_reason(&card);
    let typed = card::unsent_reason(&card.id).unwrap_or_default();
    let mut modal = Modal::new(card, Some(window.window_handle().window_id()), Some(focus.clone()));
    modal.reduce_motion = super::a11y::reduce_motion();
    if takes_reason {
        let field = cx.new(|cx| InputState::new(window, cx).default_value(typed).placeholder("Why not? Sent to the agent with Deny (optional)"));
        let focus = field.read(cx).focus_handle(cx);
        modal.reason = Some((field, focus));
    }
    if begin(modal) {
        window.focus(&focus, cx);
    }
    window.refresh();
}

/// What the window root draws: the open modal, if it belongs to this window
/// and its item is still the one it opened on.
pub fn layer(window: &mut Window) -> Option<AnyElement> {
    let here = window.window_handle().window_id();
    let (shown, print, busy) = with_open(|m| (m.window.is_none_or(|w| w == here)).then(|| (m.card.clone(), m.print, m.sending.is_some()))).flatten()?;
    if !busy && !matches!(card::current(&shown.id), Lookup::Found(now) if card::fingerprint(&now) == print) {
        // The item changed or went: what was read is no longer what Approve would answer.
        close();
        return None;
    }
    Some(deferred(backdrop(&shown)).with_priority(MODAL_PRIORITY).into_any_element())
}

fn backdrop(shown: &Rc<Card>) -> impl IntoElement {
    div()
        .id("astrolabe-approval-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(gpui::black().opacity(0.55))
        .flex()
        // Pinned to the top, not centered: a line under Approve that comes,
        // goes or wraps (the early hint, the status line) never moves Approve,
        // and a move restarts its wait. The panel is capped at what is left of
        // the window (its detail box gives way), so the footer stays on screen.
        .items_start()
        .justify_center()
        .pt(px(PANEL_TOP))
        .pb(px(PANEL_BOTTOM))
        .on_mouse_down(MouseButton::Left, |_, window, _| {
            close();
            window.refresh();
        })
        .child(panel(shown))
}

fn panel(shown: &Rc<Card>) -> impl IntoElement {
    let now = Instant::now();
    let (focus, sending, read_all, status, looks, early, reduce_motion, reasons) = with_open(|m| {
        let looks: Vec<Look> = (0..m.card.options.len())
            .map(|i| Look { enabled: m.approve_enabled(i), ready: m.approve_ready(i, now), progress: m.approve_progress(i, now) })
            .collect();
        (m.focus.clone(), m.sending, m.read_all(), (m.status.clone(), m.local_refusal), looks, m.early, m.reduce_motion, m.blocked.clone())
    })
    .unwrap_or_default();
    // The early-click hint, until that Approve is ready.
    let hint = early
        .filter(|&i| !looks.get(i).is_some_and(|l| l.ready))
        .and_then(|i| shown.options.get(i))
        .map(|o| early_hint(&card::visible(&o.label, false), reduce_motion));
    let choosable: Vec<usize> = (0..shown.options.len()).filter(|&i| card::approves(shown, i)).collect();
    let blocked = choosable.iter().find_map(|&i| reasons.get(i).cloned().flatten());
    // One row, as the design draws it: Deny first, then the approve choices.
    // Deny never moves an Approve: it is drawn first and keeps its size. The
    // spacer (with the gaps, 30 px) keeps a click aimed at Deny off Allow.
    let (mut choices, mut denies) = (Vec::new(), Vec::new());
    for (n, b) in card::buttons(shown).into_iter().enumerate() {
        let label = card::visible(&b.label, false);
        let id = format!("astrolabe-modal-{}-button-{n}", shown.id);
        match b.action {
            Action::Approve(i) => choices.push(approve_button(id, label, i, looks.get(i).copied().unwrap_or_default(), reduce_motion).into_any_element()),
            Action::Deny => {
                let denied = shown.clone();
                denies.push(
                    card::button(id, label, false, sending.is_none())
                        .on_click(move |_, window, cx| deny_clicked(&denied, window, cx))
                        .into_any_element(),
                );
            }
        }
    }
    let has_choice = !choosable.is_empty();
    let (reason, reason_focus) = with_open(|m| m.reason.clone()).flatten().unzip();
    let help = help_line(&shown.harness, &shown.kind, has_choice, blocked.is_some());
    let row = div().flex().flex_row().flex_wrap().items_center().gap(px(6.)).children(denies).child(div().w(px(18.)).flex_none()).children(choices);
    // Esc or a click outside closes it; the item stays pending. A control with a key gets no button.
    let top = div().flex().flex_row().items_start().gap(px(6.)).child(card::header(shown, false).flex_1().min_w(px(0.))).child(card::small("Esc decide later".to_owned()).flex_none());
    card::frame()
        .id("astrolabe-approval-panel")
        .when_some(focus, |el, focus| el.track_focus(&focus))
        .key_context("AstrolabeApproval")
        .on_key_down(move |ev: &KeyDownEvent, window, cx| {
            if ev.keystroke.key == "escape" {
                close();
                window.refresh();
                return cx.stop_propagation();
            }
            // Typing in the reason field goes on to the field's text input; no
            // key reaches an Approve (it takes only a mouse click).
            if reason_focus.as_ref().is_some_and(|f| f.is_focused(window)) {
                return;
            }
            cx.stop_propagation();
        })
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .w(px(640.))
        .max_w(gpui::relative(0.92))
        .max_h(gpui::relative(1.))
        // Whatever can't fit is cut off, not drawn below the panel: content
        // there would sit outside the area the screen check covers, and
        // clicks are clipped to it too.
        .overflow_hidden()
        .relative()
        .child(canvas(|_, _, _| {}, |bounds, (), window, _| panel_painted(bounds, window)).absolute().top_0().left_0().size_full())
        .child(top)
        .when_some(card::question(shown), |el, q| el.child(card::question_heading(q)))
        .child(card::title(shown))
        .child(detail_box(shown))
        // Where it runs and what the agent last said (CAM-2611): display only.
        .when_some(card::context(shown), |el, b| el.child(b))
        .when_some(reason, |el, r| el.child(reason_field(&r)))
        .when_some(blocked, |el, reason| el.child(div().w_full().text_size(tokens::text::META).text_color(crate::settings::color("blocked")).child(SharedString::from(reason))))
        // The hint keeps its line once reading is done, drawn clear, so the
        // Approve row never moves as it turns on (a move restarts its wait).
        .when(has_choice, |el| {
            // A no-break space holds the same line height with nothing to read aloud.
            let text = if scroll_hint(has_choice, read_all) { "Scroll the detail to its end to enable Approve." } else { "\u{a0}" };
            el.child(card::small(text.to_owned()))
        })
        .when_some(help, |el, help| el.child(card::small(help.to_owned())))
        .child(row)
        // The early hint and the status line keep their lines whenever there is
        // an Approve, so the panel's height doesn't jump as they come and go.
        .when(has_choice, |el| el.child(card::small(hint.unwrap_or_else(|| "\u{a0}".to_owned()))))
        .map(|el| match (sending.and_then(|s| s.word()), card::status_line(status.0, (!status.1).then_some(card::Answer::Approve))) {
            (Some(word), _) => el.child(card::working(word)),
            (None, Some(line)) => el.child(line),
            (None, None) if has_choice => el.child(div().w_full().text_size(tokens::text::META).child("\u{a0}")),
            (None, None) => el,
        })
}

/// The Deny button's click: sends the Deny with what the reason field holds.
fn deny_clicked(denied: &Card, window: &mut Window, cx: &mut App) {
    let reason = with_open(|m| m.reason.clone()).flatten().map(|(r, _)| r.read(cx).value().to_string());
    // A reason the app refuses (too long) keeps the modal open with the reason
    // and says why, rather than closing on a Deny that was never sent.
    if let Some(Err(e)) = reason.as_deref().filter(|_| card::takes_reason(denied)).map(|r| super::astrolabe::deny_line(&denied.id, Some(r))) {
        with_open(|m| {
            m.status = Some(Err(format!("Deny is not sent: {e}")));
            m.local_refusal = true;
        });
        return window.refresh();
    }
    close();
    card::deny_with(denied, reason.as_deref(), window, cx);
}

/// The deny-reason field: one line the operator types for the agent. Enter
/// in it does nothing; only the Deny button sends it.
fn reason_field(state: &Entity<InputState>) -> gpui::Div {
    div()
        .w_full()
        .flex_none()
        .px(px(8.))
        .py(px(4.))
        .rounded(tokens::radius::CONTROL)
        .border_1()
        .border_color(crate::settings::color("border"))
        .text_size(tokens::text::META)
        .child(Input::new(state))
}

/// The help line under the detail, if any: what Deny means for this kind, or
/// that the item has no approve choice at all.
fn help_line(harness: &str, kind: &str, has_choice: bool, blocked: bool) -> Option<&'static str> {
    if !has_choice {
        return Some("Herdr can't approve this item; Deny is the only answer here.");
    }
    if harness != card::HARNESS_PI {
        return None;
    }
    match kind {
        // Blocked, the block reason stands in for "pick an answer"; what Deny sends still matters.
        card::KIND_PI_SELECT if !blocked => Some("Pick the answer to send to the agent. Nothing is preselected; Deny cancels the question."),
        card::KIND_PI_CONFIRM => Some("Deny sends the agent's Cancel."),
        _ => None,
    }
}

/// Whether the "scroll to enable Approve" hint shows: only while an Approve is still to be enabled.
fn scroll_hint(has_choice: bool, read_all: bool) -> bool {
    has_choice && !read_all
}

/// The panel was painted at `bounds`: count the paint (asking for frames
/// until the modal has settled), and listen to this frame's mouse events.
fn panel_painted(bounds: Bounds<Pixels>, window: &mut Window) {
    let covered = crate::fork::text_menu::open_in(window.window_handle().window_id());
    let settling = with_open(|m| {
        m.cover(covered);
        m.panel = Some(bounds);
        m.paints = m.paints.saturating_add(1);
        m.paints <= SETTLE_PAINTS
    })
    .unwrap_or(false);
    if settling {
        window.on_next_frame(|window, _| window.refresh());
    }
    // Every left mouse-down GPUI dispatches in this window, before any button
    // sees it: judged against the monitor's record of that exact event, which
    // is cleared, so a later mouse-down GPUI makes itself can't borrow it.
    window.on_mouse_event(|ev: &MouseDownEvent, phase, window, _| {
        if phase == DispatchPhase::Capture && ev.button == MouseButton::Left {
            DISPATCH.set(Some((ev.position, hardware::judge_dispatch(ev.position, window))));
        }
    });
    // Pointer movement, judged against the monitor's record of that exact
    // move: only the trackpad's or mouse's builds Approve's aim.
    window.on_mouse_event(|ev: &MouseMoveEvent, phase, window, _| {
        if phase == DispatchPhase::Bubble {
            let hardware = hardware::judge_move(ev.position, window) == Source::Hardware;
            if with_open(|m| m.pointer_moved(ev.position, hardware, Instant::now())).unwrap_or(false) {
                // An aim started or reset: the fill starts or empties.
                window.refresh();
            }
        }
    });
}

/// The most of a detail the modal lays out; past it the text is cut and says so.
/// The same as the largest detail an Approve may send, so whatever is approved was laid out in full.
pub const DETAIL_SHOWN_MAX: usize = DETAIL_MAX;

/// The detail as drawn, at most [`DETAIL_SHOWN_MAX`] bytes of it, and the
/// note that says it was cut.
pub fn detail_text(detail: &str) -> (String, Option<String>) {
    if detail.is_empty() {
        return ("The agent sent no detail.".to_owned(), None);
    }
    let Some(cut) = detail_cut(detail, DETAIL_SHOWN_MAX) else {
        return (card::visible(detail, true), None);
    };
    (card::visible(&detail[..cut], true), Some(format!("Cut: showing the first {cut} of {} bytes. Approve is unavailable for this item.", detail.len())))
}

/// Where `detail` is cut when at most `max` bytes of it are laid out, or
/// `None` when all of it is. [`detail_text`] passes [`DETAIL_SHOWN_MAX`].
fn detail_cut(detail: &str, max: usize) -> Option<usize> {
    (detail.len() > max).then(|| (0..=max).rev().find(|i| detail.is_char_boundary(*i)).unwrap_or(0))
}

/// Why the option at `index` can't be approved: [`card::approve_blocked`], or
/// a detail [`detail_text`] cuts. The second holds today only because
/// [`DETAIL_SHOWN_MAX`] is `DETAIL_MAX`; it is checked here too so that
/// lowering the display limit can never make cut text approvable (cameronsjo/herdr-app#105).
fn approve_blocked(card: &Card, index: usize) -> Option<String> {
    approve_blocked_at(card, index, DETAIL_SHOWN_MAX)
}

/// [`approve_blocked`] with the display limit as `shown_max`, so a test can
/// reach the cut reason with a limit below `DETAIL_MAX`.
fn approve_blocked_at(card: &Card, index: usize, shown_max: usize) -> Option<String> {
    card::approve_blocked(card, index)
        .or_else(|| detail_cut(&card.detail, shown_max).map(|_| format!("Approve is unavailable: the detail is cut for display at {shown_max} bytes")))
}

fn detail_box(shown: &Rc<Card>) -> impl IntoElement {
    let (text, cut) = detail_text(&shown.detail);
    div()
        .id("astrolabe-approval-detail")
        .w_full()
        .max_h(px(DETAIL_MAX_HEIGHT))
        // The one part of the panel that gives way in a short window.
        .min_h(px(0.))
        .overflow_y_scroll()
        .rounded(tokens::radius::CONTROL)
        .bg(crate::settings::color("raised"))
        .child(
            div()
                .relative()
                .w_full()
                .px(px(6.))
                .py(px(4.))
                .font_family(SharedString::from(crate::settings::terminal_font()))
                .text_size(tokens::text::META)
                .text_color(crate::settings::color("foreground"))
                .child(SharedString::from(text))
                .when_some(cut, |el, cut| el.child(div().pt(px(6.)).text_color(crate::settings::color("blocked")).child(SharedString::from(cut))))
                .child(canvas(|_, _, _| {}, |bounds, (), window, _| detail_painted(bounds, window)).absolute().top_0().left_0().size_full()),
        )
}

/// The detail's text was painted at `bounds`: count the rows inside the
/// visible area, and redraw once when that completes the reading.
fn detail_painted(bounds: Bounds<Pixels>, window: &mut Window) {
    let Some((top, bottom)) = card::visible_rows(bounds, window.content_mask().bounds) else {
        return;
    };
    if with_open(|m| m.observe_detail(f32::from(bounds.size.height), top, bottom)).unwrap_or(false) {
        window.on_next_frame(|window, _| window.refresh());
    }
}

/// How one Approve draws this frame, all from the state its press is checked against.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Look {
    enabled: bool,
    ready: bool,
    progress: f32,
}

/// The quiet hint after a click that came before the 500 ms wait ran out.
fn early_hint(label: &str, reduce_motion: bool) -> String {
    let until = if reduce_motion { "it turns solid" } else { "it fills" };
    format!("Too soon: keep the pointer still on {label} until {until}, then click again.")
}

/// Disabled: today's dim primary. Enabled but waiting: outlined in the accent,
/// with an accent fill under the label growing from the left as the wait runs
/// (none with Reduce motion). Ready: the solid primary button.
fn approve_button(id: String, label: String, index: usize, look: Look, reduce_motion: bool) -> impl IntoElement {
    let waiting = look.enabled && !look.ready;
    let fill = (waiting && !reduce_motion && look.progress > 0.0).then(|| {
        div().absolute().top_0().left_0().h_full().w(gpui::relative(look.progress)).rounded(tokens::radius::CONTROL).bg(crate::settings::color("accent")).opacity(FILL_OPACITY)
    });
    // Every look carries the same 1 px accent border, so the box (and the
    // bounds `Arm` watches) never changes as the look does.
    card::button_frame(id, !waiting, look.enabled)
        .relative()
        .border_1()
        .border_color(crate::settings::color("accent"))
        .children(fill)
        .child(div().relative().child(SharedString::from(label)))
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, window, _| {
            let at = Instant::now();
            // This dispatch's judgement, taken once; a press with none (or another spot's) is Unknown.
            let source = DISPATCH.take().filter(|(p, _)| *p == ev.position).map_or(Source::Unknown, |(_, s)| s);
            let area = with_open(|m| screen_area(m.panel, m.buttons.get(index).copied().flatten())).flatten();
            let screen = hardware::screen_check(window, area);
            with_open(|m| {
                if let Some(slot) = m.presses.get_mut(index) {
                    *slot = Some(Press { at, source, screen });
                }
            });
        })
        .on_click(move |click, window, cx| approve_click(index, click, window, cx))
        .child(canvas(|_, _, _| {}, move |bounds, (), window, _| button_painted(index, bounds, look.ready, window)).absolute().top_0().left_0().size_full())
}

/// The area the screen check covers at a press: the panel, and the pressed
/// Approve too, so no part of the button lies outside what is checked even if
/// it ever drew past the panel (the panel clips its content, so it shouldn't).
fn screen_area(panel: Option<Bounds<Pixels>>, button: Option<Bounds<Pixels>>) -> Option<Bounds<Pixels>> {
    match (panel, button) {
        (Some(panel), Some(button)) => Some(panel.union(&button)),
        // No panel drawn yet: the screen check refuses, as before.
        (panel, _) => panel,
    }
}

/// An Approve button was painted at `bounds`: note where, and redraw while it
/// arms or while the pointer rests on it and it fills; never once it is ready
/// or the pointer is off it. One more frame when this frame was drawn from an
/// earlier instant than now (`drawn_ready` differs), so the look catches up.
fn button_painted(index: usize, bounds: Bounds<Pixels>, drawn_ready: bool, window: &mut Window) {
    if with_open(|m| m.painted(index, bounds, drawn_ready, Instant::now())).unwrap_or(false) {
        window.on_next_frame(|window, _| window.refresh());
    }
}

fn approve_click(index: usize, click: &ClickEvent, window: &mut Window, cx: &mut App) {
    let sending = with_open(|m| {
        let line = m.may_approve(index, click).and_then(|()| card::request(&m.card, &Action::Approve(index)).map_err(Refusal::Blocked));
        match &line {
            Ok(_) => {
                m.sending = Some(card::Sending::now(card::Answer::Approve));
                m.status = None;
                m.local_refusal = false;
            }
            Err(refusal) => m.note_refusal(refusal),
        }
        line.map(|line| (line, m.card.id.clone()))
    });
    window.refresh();
    let Some(Ok((line, id))) = sending else {
        match sending {
            Some(Err(Refusal::Early(which))) => tracing::warn!("astrolabe: an Approve click was refused: pressed before the 500 ms wait ran out ({which})"),
            Some(Err(Refusal::Blocked(reason))) => tracing::warn!("astrolabe: an Approve click was refused: {reason}"),
            _ => {}
        }
        return;
    };
    card::approve_sent(&id);
    let answered = id.clone();
    card::send(line, id, window, cx, move |result| {
        card::approve_answered(&answered, result.clone());
        OPEN.with_borrow_mut(|open| {
            if open.as_ref().is_some_and(|m| m.card.id == answered) {
                if result.is_ok() {
                    *open = None;
                } else if let Some(m) = open.as_mut() {
                    m.sending = None;
                    m.status = Some(result);
                    m.local_refusal = false;
                }
            }
        });
    });
}

/// Opens the modal on a sample ask, for tests elsewhere in the window.
#[cfg(test)]
pub fn open_sample(window: &mut Window, cx: &mut App) {
    use super::astrolabe_card::tests::{found, item, state};
    open(found(&state(serde_json::json!([item("rm -rf build")])), "apr_1"), window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fork::astrolabe_card::tests::{found, item, pi_confirm_item, shown_of, state};
    use gpui::{KeyboardButton, KeyboardClickEvent, MouseClickEvent, point, size};

    fn card() -> Card {
        let card = found(&state(serde_json::json!([item("rm -rf build")])), "apr_1");
        assert!(card::approves(&card, 0), "the fixture's option 0 must stay an approve choice");
        card
    }

    fn bounds(x: f32, y: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(80.), px(24.)) }
    }

    /// A modal where everything but the click itself holds: read, armed, pressed on hardware.
    fn ready(t0: Instant) -> Modal {
        ready_with(card(), t0)
    }

    fn ready_with(card: Card, t0: Instant) -> Modal {
        let mut m = Modal::new(card, None, None);
        m.paints = SETTLE_PAINTS + 1;
        assert!(m.observe_detail(40.0, 0.0, 40.0));
        let enabled = m.approve_enabled(0);
        m.arms[0].observe(enabled, bounds(0.0, 0.0), t0);
        m.buttons[0] = Some(bounds(0.0, 0.0));
        m.pointer_moved(point(px(10.), px(10.)), true, t0);
        m.presses[0] = Some(hardware_press(t0 + ARM_DELAY));
        m
    }

    fn hardware_press(at: Instant) -> Press {
        Press { at, source: Source::Hardware, screen: Ok(()) }
    }

    fn mouse() -> ClickEvent {
        ClickEvent::Mouse(MouseClickEvent::default())
    }

    /// A refusal's reason, which must be a Blocked one.
    fn blocked(refusal: Refusal) -> String {
        match refusal {
            Refusal::Blocked(reason) => reason,
            Refusal::Early(which) => panic!("expected a Blocked refusal, got Early({which})"),
        }
    }

    // Above popups, toasts (one above popups) and tooltips (200), at compile time.
    const _: () = assert!(MODAL_PRIORITY == usize::MAX && MODAL_PRIORITY > gpui_base::POPUP_PRIORITY + 1 && MODAL_PRIORITY > 200);

    #[test]
    fn the_modal_paints_above_every_layer_a_mod_reaches() {
        // The private priorities, read from their sources: toasts, tooltips, dialogs.
        let root = include_str!("../../crates/herdr-shell/src/root.rs");
        assert!(root.contains("const TOAST_PRIORITY: usize = POPUP_PRIORITY + 1;"), "toast priority changed: recheck MODAL_PRIORITY");
        let tooltip = include_str!("../../vendor/gpui-kit/crates/base/src/tooltip.rs");
        assert!(tooltip.contains("const TOOLTIP_PRIORITY: usize = 200;"), "tooltip priority changed: recheck MODAL_PRIORITY");
        let dialog = include_str!("../../vendor/gpui-kit/crates/base/src/dialog.rs");
        assert!(dialog.contains(".with_priority(10 + self.layer)"), "dialog priority changed: recheck MODAL_PRIORITY");
        let popup = include_str!("../../vendor/gpui-kit/crates/base/src/popup.rs");
        for (name, src) in [("root.rs", root), ("tooltip.rs", tooltip), ("dialog.rs", dialog), ("popup.rs", popup)] {
            for call in src.split(".with_priority(").skip(1) {
                assert!(!call.starts_with("usize::MAX"), "{name} paints at usize::MAX too");
            }
        }
    }

    /// Coverage belongs to one open modal: reopening starts over, and two instances share nothing.
    #[test]
    fn coverage_resets_each_open_and_is_not_shared() {
        close();
        assert!(begin(Modal::new(card(), None, None)));
        assert!(!begin(Modal::new(card(), None, None)), "one modal at a time");
        with_open(|m| {
            m.paints = SETTLE_PAINTS + 1;
            assert!(m.observe_detail(40.0, 0.0, 40.0));
        });
        assert_eq!(with_open(|m| m.read_all()), Some(true));
        close();
        assert!(begin(Modal::new(card(), None, None)));
        assert_eq!(with_open(|m| m.read_all()), Some(false), "a new open starts unread");
        close();
        let mut a = Modal::new(card(), None, None);
        let b = Modal::new(card(), None, None);
        a.paints = SETTLE_PAINTS + 1;
        a.observe_detail(40.0, 0.0, 40.0);
        assert!(a.read_all() && !b.read_all());
    }

    #[test]
    fn rows_painted_before_the_modal_settles_do_not_count() {
        let mut m = Modal::new(card(), None, None);
        assert!(!m.observe_detail(40.0, 0.0, 40.0));
        assert!(!m.read_all());
    }

    /// Approve needs the button enabled and still for 500 ms before the press; a move starts over.
    #[test]
    fn the_arm_delay_refuses_early_and_moved_presses() {
        let t0 = Instant::now();
        let mut arm = Arm::default();
        assert!(arm.check(t0 + ARM_DELAY * 4).is_err(), "never enabled");
        arm.observe(true, bounds(0.0, 0.0), t0);
        assert!(arm.check(t0 + Duration::from_millis(499)).is_err());
        assert!(arm.check(t0 + ARM_DELAY).is_ok());
        assert!(!arm.armed(t0 + Duration::from_millis(499)) && arm.armed(t0 + ARM_DELAY));
        // Repainted in place: still armed from t0.
        arm.observe(true, bounds(0.0, 0.0), t0 + Duration::from_millis(700));
        assert!(arm.check(t0 + ARM_DELAY).is_ok());
        // Moved (the list shifted): the wait starts again from the move.
        let moved = t0 + Duration::from_millis(800);
        arm.observe(true, bounds(0.0, 30.0), moved);
        assert!(arm.check(t0 + Duration::from_millis(900)).is_err(), "pressed 100 ms after the move");
        assert!(arm.check(moved + ARM_DELAY).is_ok());
        // Disabled: refused until enabled and still again.
        arm.observe(false, bounds(0.0, 30.0), moved + ARM_DELAY);
        assert!(arm.check(moved + ARM_DELAY * 2).is_err());
        // Through the modal: a press before the delay is refused.
        let mut m = ready(t0);
        m.presses[0] = Some(hardware_press(t0 + Duration::from_millis(100)));
        assert!(m.may_approve(0, &mouse()).is_err());
    }

    /// CAM-2033: each wait's `ready_at` is the instant its `check` starts passing.
    #[test]
    fn ready_at_is_where_check_starts_passing() {
        let t0 = Instant::now();
        let (mut arm, mut aim) = (Arm::default(), Aim::default());
        assert_eq!((arm.ready_at(), aim.ready_at()), (None, None));
        arm.observe(true, bounds(0.0, 0.0), t0);
        aim.moved(true, true, t0);
        assert_eq!((arm.ready_at(), aim.ready_at()), (Some(t0 + ARM_DELAY), Some(t0 + ARM_DELAY)));
        for (ms, ok) in [(499, false), (500, true), (501, true)] {
            let at = t0 + Duration::from_millis(ms);
            assert_eq!((arm.check(at).is_ok(), aim.check(at).is_ok()), (ok, ok), "{ms} ms");
        }
    }

    /// CAM-2033: the fill and the ready look come from the gate's own state. Over
    /// every mix of arm start, arm moved, aim start (or none) and time, the button
    /// is ready exactly when a press at that time passes both waits, and only a
    /// ready button is drawn full.
    #[test]
    fn the_fill_never_disagrees_with_the_gate() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        for arm_at in [0, 200, 400] {
            for moved in [false, true] {
                for aim_at in [None, Some(0), Some(300), Some(600)] {
                    for now in [0, 250, 499, 500, 501, 700, 899, 900, 1100] {
                        let mut m = ready(t0);
                        m.arms[0] = Arm::default();
                        if moved {
                            m.arms[0].observe(true, bounds(0.0, 30.0), ms(0));
                        }
                        m.arms[0].observe(true, bounds(0.0, 0.0), ms(arm_at));
                        m.aims[0] = Aim::default();
                        if let Some(a) = aim_at {
                            m.aims[0].moved(true, true, ms(a));
                        }
                        let at = ms(now);
                        let gate = m.arms[0].check(at).is_ok() && m.aims[0].check(at).is_ok();
                        let case = format!("arm {arm_at} moved {moved} aim {aim_at:?} now {now}");
                        assert_eq!(m.approve_ready(0, at), gate, "{case}");
                        let progress = m.approve_progress(0, at);
                        assert_eq!(progress == 1.0, gate, "{case}: progress {progress}");
                        assert!((0.0..=1.0).contains(&progress), "{case}: progress {progress}");
                    }
                }
            }
        }
    }

    /// CAM-2033: a click before the wait ran out, with the pointer resting on
    /// Approve and nothing else wrong, is refused quietly and marks the hint.
    #[test]
    fn an_early_click_is_refused_quietly() {
        let t0 = Instant::now();
        let mut m = ready(t0);
        m.presses[0] = Some(hardware_press(t0 + Duration::from_millis(300)));
        assert_eq!(m.may_approve(0, &mouse()), Err(Refusal::Early("early-arm")));
        assert_eq!(m.early, Some(0));
        // Arm done, aim early: still the quiet kind.
        let mut m = ready(t0);
        m.aims[0] = Aim::default();
        m.aims[0].moved(true, true, t0 + Duration::from_millis(400));
        m.presses[0] = Some(hardware_press(t0 + Duration::from_millis(600)));
        assert_eq!(m.may_approve(0, &mouse()), Err(Refusal::Early("early-aim")));
        // The next press clears the hint, whatever it finds.
        m.presses[0] = Some(hardware_press(t0 + ARM_DELAY * 4));
        assert_eq!(m.may_approve(0, &mouse()), Ok(()));
        assert_eq!(m.early, None);
    }

    /// An early click leaves a relay answer on the status line, and clears an
    /// earlier refusal of the modal's own, whose advice no longer applies.
    #[test]
    fn an_early_click_keeps_a_relay_answer_and_clears_our_own_refusal() {
        let mut m = ready(Instant::now());
        let relay = Some(Err("the relay refused: shown text differs".to_owned()));
        m.status = relay.clone();
        m.note_refusal(&Refusal::Early("early-arm"));
        assert_eq!(m.status, relay, "a relay answer stays");
        m.note_refusal(&Refusal::Blocked("Approve moved just before it was pressed".into()));
        assert!(m.status.as_ref().is_some_and(|s| s.as_ref().is_err_and(|e| e.contains("moved"))));
        m.note_refusal(&Refusal::Early("early-aim"));
        assert_eq!(m.status, None, "our own earlier refusal goes");
    }

    /// CAM-2033, security review: the button moving under a still pointer is a
    /// layout shift, refused as Blocked, never as the quiet early hint.
    #[test]
    fn a_layout_shift_is_never_an_early_click() {
        let t0 = Instant::now();
        let mut m = ready(t0);
        let shift = t0 + Duration::from_millis(600);
        m.arms[0].observe(true, bounds(0.0, 30.0), shift);
        m.presses[0] = Some(hardware_press(shift + Duration::from_millis(100)));
        let refusal = m.may_approve(0, &mouse()).unwrap_err();
        assert!(matches!(&refusal, Refusal::Blocked(r) if r.contains("moved")), "{refusal:?}");
        assert_eq!(m.early, None);
    }

    /// Security review N1: Approve turning on somewhere other than where it was
    /// drawn disabled (the scroll hint went, the row moved up) is a move too.
    #[test]
    fn enabling_at_a_new_place_counts_as_a_move() {
        let t0 = Instant::now();
        let mut arm = Arm::default();
        arm.observe(false, bounds(0.0, 30.0), t0);
        arm.observe(true, bounds(0.0, 0.0), t0 + Duration::from_millis(10));
        assert!(matches!(arm.check(t0 + Duration::from_millis(100)), Err(Refusal::Blocked(r)) if r.contains("moved")));
        // Enabled where it was drawn disabled: only early.
        let mut arm = Arm::default();
        arm.observe(false, bounds(0.0, 0.0), t0);
        arm.observe(true, bounds(0.0, 0.0), t0 + Duration::from_millis(10));
        assert_eq!(arm.check(t0 + Duration::from_millis(100)), Err(Refusal::Early("early-arm")));
    }

    /// CAM-2033: an early click that is also wrong in another way is refused for
    /// that reason: a key, a posted press, a covered screen or a warped pointer.
    #[test]
    fn an_early_click_with_another_fault_is_blocked() {
        let t0 = Instant::now();
        let early = t0 + Duration::from_millis(100);
        let mut m = ready(t0);
        m.presses[0] = Some(hardware_press(early));
        assert!(matches!(m.may_approve(0, &ClickEvent::Keyboard(KeyboardClickEvent::default())), Err(Refusal::Blocked(_))));
        let mut m = ready(t0);
        m.presses[0] = Some(Press { at: early, source: Source::Posted(4242), screen: Ok(()) });
        assert!(matches!(m.may_approve(0, &mouse()), Err(Refusal::Blocked(_))));
        let mut m = ready(t0);
        m.presses[0] = Some(Press { at: early, source: Source::Hardware, screen: Err("refused: covered".into()) });
        assert!(matches!(m.may_approve(0, &mouse()), Err(Refusal::Blocked(_))));
        let mut m = ready(t0);
        m.aims[0] = Aim::default();
        m.presses[0] = Some(hardware_press(early));
        assert!(matches!(m.may_approve(0, &mouse()), Err(Refusal::Blocked(r)) if r.contains("without moving")));
    }

    #[test]
    fn the_early_hint_names_the_button_and_the_look_to_wait_for() {
        assert_eq!(early_hint("Allow once", false), "Too soon: keep the pointer still on Allow once until it fills, then click again.");
        assert_eq!(early_hint("Confirm", true), "Too soon: keep the pointer still on Confirm until it turns solid, then click again.");
    }

    /// Frames run while Approve arms or fills, stop once it is ready and drawn
    /// so, run once more when the frame lagged, and clear the early hint at ready.
    #[test]
    fn painting_asks_for_frames_only_while_waiting() {
        let t0 = Instant::now();
        let at = bounds(0.0, 0.0);
        let mut m = ready(t0);
        // Arming (enabled 100 ms ago, at the same place): keep drawing.
        m.arms[0] = Arm::default();
        assert!(m.painted(0, at, false, t0));
        assert!(m.painted(0, at, false, t0 + Duration::from_millis(100)));
        // Both waits done and drawn ready: stop.
        m.early = Some(0);
        assert!(!m.painted(0, at, true, t0 + ARM_DELAY * 2));
        assert_eq!(m.early, None, "the hint clears once ready");
        // Ready now but this frame was drawn not ready: one more frame.
        assert!(m.painted(0, at, false, t0 + ARM_DELAY * 2));
        // Pointer gone and armed: nothing to animate.
        m.pointer_moved(point(px(300.), px(10.)), true, t0 + ARM_DELAY * 2);
        assert!(!m.painted(0, at, false, t0 + ARM_DELAY * 3));
        // Pointer resting, not yet 500 ms: keep drawing the fill.
        m.pointer_moved(point(px(10.), px(10.)), true, t0 + ARM_DELAY * 3);
        assert!(m.painted(0, at, false, t0 + ARM_DELAY * 3 + Duration::from_millis(200)));
    }

    /// FORK(text-menu): a menu open over the modal (its deny-reason box) hides Approve,
    /// so nothing done in it counts toward the waits, and both start over after it.
    #[test]
    fn a_menu_over_the_modal_starts_both_waits_over() {
        let t0 = Instant::now();
        let (on, at) = (point(px(10.), px(10.)), bounds(0.0, 0.0));
        let mut m = ready(t0);
        assert!(m.approve_ready(0, t0 + ARM_DELAY));
        m.cover(true);
        m.pointer_moved(on, true, t0);
        assert!(!m.painted(0, at, false, t0), "no frames run under the menu");
        assert!(!m.approve_ready(0, t0 + ARM_DELAY * 4));
        let gone = t0 + ARM_DELAY * 4;
        m.cover(false);
        m.painted(0, at, false, gone);
        m.presses[0] = Some(hardware_press(gone));
        assert!(m.may_approve(0, &mouse()).is_err(), "the second click of a double click");
        m.pointer_moved(on, true, gone);
        assert!(!m.approve_ready(0, gone + ARM_DELAY / 2));
        assert!(m.approve_ready(0, gone + ARM_DELAY));
    }

    /// A move redraws the buttons only when it starts or resets an aim.
    #[test]
    fn only_aim_changes_ask_for_a_redraw() {
        let t0 = Instant::now();
        let mut m = ready(t0);
        assert!(!m.pointer_moved(point(px(12.), px(12.)), true, t0 + Duration::from_millis(10)), "still on the button");
        assert!(m.pointer_moved(point(px(300.), px(10.)), true, t0 + Duration::from_millis(20)), "left it");
        assert!(m.pointer_moved(point(px(10.), px(10.)), true, t0 + Duration::from_millis(30)), "came back");
    }

    /// No key approves: a keyboard click is refused, Enter or Space.
    #[test]
    fn enter_and_space_never_approve() {
        let t0 = Instant::now();
        assert_eq!(ready(t0).may_approve(0, &mouse()), Ok(()));
        for button in [KeyboardButton::Enter, KeyboardButton::Space] {
            let key = ClickEvent::Keyboard(KeyboardClickEvent { button, bounds: bounds(0.0, 0.0) });
            assert!(ready(t0).may_approve(0, &key).is_err(), "{button:?}");
        }
    }

    /// Only a hardware press approves: posted with a foreign pid or unknown is refused.
    #[test]
    fn a_posted_or_unknown_press_never_approves() {
        let t0 = Instant::now();
        for source in [Source::Posted(4242), Source::Unknown] {
            let mut m = ready(t0);
            m.presses[0] = Some(Press { at: t0 + ARM_DELAY, source, screen: Ok(()) });
            assert!(m.may_approve(0, &mouse()).is_err(), "{source:?}");
        }
        let mut m = ready(t0);
        m.presses[0] = None;
        assert!(m.may_approve(0, &mouse()).is_err(), "no press");
    }

    #[test]
    fn an_oversized_detail_shows_approve_disabled_with_the_reason() {
        let big = found(&state(serde_json::json!([item(&"x".repeat(DETAIL_MAX + 1))])), "apr_1");
        let mut m = Modal::new(big, None, None);
        m.paints = SETTLE_PAINTS + 1;
        m.observe_detail(40.0, 0.0, 40.0);
        assert!(!m.approve_enabled(0));
        assert!(m.may_approve(0, &mouse()).map_err(blocked).unwrap_err().contains(&DETAIL_MAX.to_string()));
    }

    /// A press is used once: a second click on the same press is refused.
    #[test]
    fn a_press_approves_at_most_once() {
        let mut m = ready(Instant::now());
        assert_eq!(m.may_approve(0, &mouse()), Ok(()));
        assert!(m.may_approve(0, &mouse()).is_err());
        let mut refused = ready(Instant::now());
        assert!(refused.may_approve(0, &ClickEvent::Keyboard(KeyboardClickEvent::default())).is_err());
        assert!(refused.may_approve(0, &mouse()).is_err(), "a refused click uses the press up too");
    }

    /// Code review I1: the pointer must have moved onto Approve and rested
    /// there for the delay; a warp (no move event) or a late arrival is refused.
    #[test]
    fn the_pointer_must_move_onto_approve_and_rest_there() {
        let t0 = Instant::now();
        let mut aim = Aim::default();
        assert!(aim.check(t0 + ARM_DELAY * 4).is_err(), "never moved there: a warp");
        aim.moved(true, true, t0);
        assert!(aim.check(t0 + Duration::from_millis(499)).is_err());
        assert!(aim.check(t0 + ARM_DELAY).is_ok());
        aim.moved(true, true, t0 + Duration::from_millis(300));
        assert!(aim.check(t0 + ARM_DELAY).is_ok(), "moving within the button keeps the aim");
        aim.moved(false, true, t0 + Duration::from_millis(600));
        assert!(aim.check(t0 + ARM_DELAY * 2).is_err(), "moved off");
        // Through the modal: moves at Deny, then a press on Approve with no move in between.
        let mut m = ready(t0);
        m.pointer_moved(point(px(300.), px(10.)), true, t0 + Duration::from_millis(100));
        assert!(m.may_approve(0, &mouse()).map_err(blocked).unwrap_err().contains("without moving"));
        // Moved on 100 ms before the press: too soon.
        let mut m = ready(t0);
        m.pointer_moved(point(px(300.), px(10.)), true, t0);
        m.pointer_moved(point(px(10.), px(10.)), true, t0 + Duration::from_millis(400));
        assert!(m.may_approve(0, &mouse()).is_err());
    }

    /// Security N1: a posted move neither starts nor extends the aim; it resets it.
    #[test]
    fn posted_moves_never_aim_approve() {
        let t0 = Instant::now();
        let mut aim = Aim::default();
        aim.moved(true, false, t0);
        assert!(aim.check(t0 + ARM_DELAY * 4).is_err(), "posted moves onto the button");
        aim.moved(true, true, t0);
        aim.moved(true, false, t0 + Duration::from_millis(200));
        assert!(aim.check(t0 + ARM_DELAY * 4).is_err(), "a posted move resets a hardware aim");
        // Through the modal: posted moves carried the pointer onto Approve.
        let mut m = ready(t0);
        m.pointer_moved(point(px(300.), px(10.)), true, t0);
        m.pointer_moved(point(px(10.), px(10.)), false, t0 + Duration::from_millis(1));
        assert!(m.may_approve(0, &mouse()).is_err());
    }

    /// Security I2: a window over the panel or an active mouse tap at the press refuses it, with the reason shown.
    #[test]
    fn a_covered_screen_at_the_press_refuses_it() {
        let t0 = Instant::now();
        let mut m = ready(t0);
        m.presses[0] = Some(Press { at: t0 + ARM_DELAY, source: Source::Hardware, screen: Err("refused: a window of /tmp/x (pid 5) is over the review window".into()) });
        assert!(m.may_approve(0, &mouse()).map_err(blocked).unwrap_err().contains("over the review window"));
    }

    #[test]
    fn a_huge_detail_is_cut_for_display_and_cannot_be_approved() {
        let huge = "é".repeat(DETAIL_SHOWN_MAX);
        let (text, cut) = detail_text(&huge);
        assert!(text.len() <= DETAIL_SHOWN_MAX && huge.starts_with(&text));
        let cut = cut.expect("a cut note");
        assert!(cut.contains(&huge.len().to_string()), "{cut}");
        assert_eq!(detail_text("short"), ("short".to_owned(), None));
        let big = found(&state(serde_json::json!([item(&huge)])), "apr_1");
        assert!(card::approve_blocked(&big, 0).is_some());
        assert!(approve_blocked(&big, 0).is_some());
    }

    /// cameronsjo/herdr-app#105: a detail of exactly `DETAIL_MAX` bytes is laid out whole, so
    /// once scrolled to the end it approves. Fails if the display limit drops
    /// below the approve limit.
    #[test]
    fn a_detail_of_exactly_detail_max_is_not_cut_and_approves_once_scrolled() {
        let detail = "x".repeat(DETAIL_MAX);
        assert_eq!(detail_text(&detail).1, None, "not cut");
        let card = found(&state(serde_json::json!([item(&detail)])), "apr_1");
        assert_eq!(approve_blocked(&card, 0), None);
        let mut m = ready_with(card, Instant::now());
        assert!(m.approve_enabled(0));
        assert_eq!(m.may_approve(0, &mouse()), Ok(()));
    }

    /// cameronsjo/herdr-app#105: a detail the modal cuts never approves, with every other condition met.
    #[test]
    fn a_cut_detail_is_never_approvable() {
        let detail = "x".repeat(DETAIL_SHOWN_MAX + 1);
        assert!(detail_text(&detail).1.is_some(), "cut");
        let card = found(&state(serde_json::json!([item(&detail)])), "apr_1");
        assert!(approve_blocked(&card, 0).is_some());
        let mut m = ready_with(card, Instant::now());
        assert!(!m.approve_enabled(0));
        assert!(m.may_approve(0, &mouse()).is_err());
    }

    /// cameronsjo/herdr-app#156: the cut check has its own reason. With the
    /// display limit below `DETAIL_MAX`, a detail the relay limit allows but
    /// the modal cuts is refused for the cut alone; at today's limits the two
    /// coincide, so this is the test that fails if the cut check goes from
    /// `approve_blocked_at`. It calls `approve_blocked_at` directly: while
    /// `DETAIL_SHOWN_MAX` equals `DETAIL_MAX`, no test can tell whether
    /// `approve_blocked` still delegates to it, so keep that one line as is.
    #[test]
    fn a_detail_cut_below_the_relay_limit_is_refused_for_the_cut() {
        let detail = "x".repeat(10);
        assert_eq!(detail_cut(&detail, 4), Some(4));
        assert_eq!(detail_cut(&detail, 10), None);
        let card = found(&state(serde_json::json!([item(&detail)])), "apr_1");
        assert_eq!(card::approve_blocked(&card, 0), None, "within the relay limit");
        let reason = approve_blocked_at(&card, 0, 4).expect("cut at 4 bytes");
        assert!(reason.contains("cut for display at 4 bytes"), "{reason}");
        assert_eq!(approve_blocked_at(&card, 0, 10), None);
    }

    /// Linear CAM-2032: Pi's Cancel is not an approve choice. Even with every
    /// other condition met for it, it is never enabled and never sends.
    #[test]
    fn a_hidden_no_option_never_approves() {
        let t0 = Instant::now();
        let mut m = Modal::new(found(&state(serde_json::json!([pi_confirm_item()])), "apr_1"), None, None);
        m.paints = SETTLE_PAINTS + 1;
        assert!(m.observe_detail(40.0, 0.0, 40.0));
        for i in [0, 1] {
            m.arms[i].observe(true, bounds(0.0, 30.0 * i as f32), t0);
            m.buttons[i] = Some(bounds(0.0, 30.0 * i as f32));
        }
        m.pointer_moved(point(px(10.), px(40.)), true, t0);
        m.presses[1] = Some(hardware_press(t0 + ARM_DELAY));
        assert!(m.approve_enabled(0) && !m.approve_enabled(1));
        assert_eq!(m.may_approve(1, &mouse()), Err("that option is not an approve choice".into()));
    }

    #[test]
    fn the_help_line_says_what_deny_means_and_when_nothing_approves() {
        assert_eq!(help_line("pi", "pi_confirm", true, false), Some("Deny sends the agent's Cancel."));
        assert!(help_line("pi", "pi_select", true, false).is_some_and(|h| h.contains("Deny cancels the question")));
        assert_eq!(help_line("claude-code", "tool", true, false), None);
        assert_eq!(help_line("claude-code", "pi_confirm", true, false), None, "Pi's words only for Pi's items");
        assert_eq!(help_line("pi", "pi_select", true, true), None, "the block reason is shown instead");
        assert_eq!(help_line("pi", "pi_confirm", true, true), Some("Deny sends the agent's Cancel."), "blocked, Deny's meaning still shows");
        assert_eq!(help_line("claude-code", "tool", false, false), Some("Herdr can't approve this item; Deny is the only answer here."));
        assert!(scroll_hint(true, false) && !scroll_hint(true, true));
        assert!(!scroll_hint(false, false), "no approve choice: nothing to enable by scrolling");
    }

    /// The modal approves exactly the six strings it drew.
    #[test]
    fn the_modal_sends_the_rendered_shown_text() {
        let m = ready(Instant::now());
        let line = card::request(&m.card, &Action::Approve(0)).unwrap();
        assert_eq!(
            shown_of(&line),
            serde_json::json!({"title": "Bash", "detail": "rm -rf build", "option_label": "Allow once", "session_id": "cc-1", "harness": "claude-code", "kind": "tool"})
        );
    }

    /// One Approve button in a given look, drawn on its own.
    struct OneButton(Look);

    impl gpui::Render for OneButton {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().child(approve_button("astrolabe-test-approve".into(), "Allow once".into(), 0, self.0, false))
        }
    }

    /// Review finding: `Arm` counts a change of size as a move, so every look
    /// of Approve (disabled, waiting with a fill, ready) must lay out to the
    /// same box, or turning ready would restart its own wait.
    #[gpui::test]
    fn every_look_of_approve_lays_out_to_the_same_box(cx: &mut gpui::TestAppContext) {
        let looks = [
            Look { enabled: false, ready: false, progress: 0.0 },
            Look { enabled: true, ready: false, progress: 0.0 },
            Look { enabled: true, ready: false, progress: 0.5 },
            Look { enabled: true, ready: true, progress: 1.0 },
        ];
        let mut sizes = Vec::new();
        for look in looks {
            close();
            assert!(begin(Modal::new(card(), None, None)));
            let (_view, cx) = cx.add_window_view(move |_, _| OneButton(look));
            cx.run_until_parked();
            sizes.push(with_open(|m| m.buttons[0]).flatten().map(|b| b.size).expect("painted"));
        }
        close();
        assert!(sizes.windows(2).all(|w| w[0] == w[1]), "{sizes:?}");
    }

    /// Review finding: the early hint and the status line come, go and wrap
    /// under Approve; none of that may move it (the panel is pinned to the top).
    #[gpui::test]
    fn the_hint_and_status_lines_never_move_approve(cx: &mut gpui::TestAppContext) {
        card::TEST_STATE.with_borrow_mut(|s| *s = Some(state(serde_json::json!([item("rm -rf build")]))));
        close();
        let (_view, cx) = cx.add_window_view(|_, _| Host);
        cx.update(|window, cx| open(card(), window, cx));
        let mut at = || {
            for _ in 0..3 {
                cx.update(|window, _| window.refresh());
                cx.run_until_parked();
            }
            with_open(|m| m.buttons[0]).flatten().map(|b| b.origin).expect("Approve painted")
        };
        let plain = at();
        with_open(|m| m.early = Some(0));
        assert_eq!(at(), plain, "the early hint moved Approve");
        with_open(|m| (m.early, m.status) = (None, Some(Err("Approve moved just before it was pressed.".into()))));
        assert_eq!(at(), plain, "the status line moved Approve");
        with_open(|m| m.status = Some(Ok("Sent.".into())));
        assert_eq!(at(), plain, "a relay answer moved Approve");
        with_open(|m| (m.status, m.sending) = (None, Some(card::Sending { answer: card::Answer::Approve, since: Instant::now().checked_sub(Duration::from_secs(1)).unwrap() })));
        assert_eq!(at(), plain, "the spinner moved Approve");
        with_open(|m| m.sending = None);
        let long = "a refusal long enough to wrap onto several lines of the panel, naming a program path such as /Applications/Some Long Application Name.app/Contents/MacOS/some-helper-binary ".repeat(3);
        with_open(|m| (m.early, m.status) = (Some(0), Some(Err(long))));
        assert_eq!(at(), plain, "a wrapped status line moved Approve");
        close();
        card::TEST_STATE.with_borrow_mut(|s| *s = None);
    }

    /// Review finding: pinned to the top, a tall panel in a short window must
    /// give way in its detail box, not push Approve and the footer off screen.
    #[gpui::test]
    fn a_short_window_keeps_approve_inside_the_panel_on_screen(cx: &mut gpui::TestAppContext) {
        let long = "a line of a long tool input\n".repeat(80);
        let items = serde_json::json!([item(&long)]);
        card::TEST_STATE.with_borrow_mut(|s| *s = Some(state(items.clone())));
        let long_card = found(&state(items), "apr_1");
        close();
        let (_view, cx) = cx.add_window_view(|_, _| Host);
        let height = px(420.);
        cx.simulate_resize(gpui::size(px(1000.), height));
        cx.update(|window, cx| open(long_card, window, cx));
        for _ in 0..4 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        let (panel, approve) = with_open(|m| (m.panel, m.buttons[0])).expect("open");
        let (panel, approve) = (panel.expect("panel painted"), approve.expect("Approve painted"));
        assert!(panel.bottom() <= height, "the panel runs off the window: {panel:?}");
        assert!(approve.bottom() <= panel.bottom(), "Approve outside the panel: {approve:?} in {panel:?}");
        close();
        card::TEST_STATE.with_borrow_mut(|s| *s = None);
    }

    /// Review finding: the screen check covers the pressed Approve even where
    /// it lies outside the panel.
    #[test]
    fn the_screen_check_covers_the_pressed_approve() {
        let panel = bounds(0.0, 0.0);
        let outside = bounds(0.0, 500.0);
        let area = screen_area(Some(panel), Some(outside)).expect("an area");
        assert!(area.top() <= outside.top() && area.bottom() >= outside.bottom() && area.left() <= outside.left() && area.right() >= outside.right(), "{area:?}");
        assert!(area.top() <= panel.top() && area.bottom() >= panel.bottom(), "{area:?}");
        assert_eq!(screen_area(Some(panel), None), Some(panel));
        assert_eq!(screen_area(None, Some(outside)), None, "no panel drawn: refused, never just the button");
        assert_eq!(screen_area(None, None), None);
    }

    struct Host;

    impl gpui::Render for Host {
        fn render(&mut self, window: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().relative().children(layer(window))
        }
    }

    /// Open in a window, the modal holds that window's keyboard (no page takes it).
    #[gpui::test]
    fn an_open_modal_holds_its_windows_keyboard(cx: &mut gpui::TestAppContext) {
        card::TEST_STATE.with_borrow_mut(|s| *s = Some(state(serde_json::json!([item("rm -rf build")]))));
        close();
        let (_view, cx) = cx.add_window_view(|_, _| Host);
        let here = cx.update(|window, _| window.window_handle().window_id());
        assert!(!open_in(here), "nothing open yet");
        cx.update(|window, cx| open(card(), window, cx));
        cx.run_until_parked();
        assert!(open_in(here), "the open modal holds the keyboard");
        assert!(focus_in(here).is_some(), "restore_focus has the modal to go back to");
        assert_eq!(crate::browser::keyboard_page(holds_keys(false, here), false, Some("b1"), None), None, "no page under the modal takes the keys");
        close();
        assert!(!open_in(here), "closed, the keyboard is free again");
        assert!(focus_in(here).is_none());
        assert_eq!(crate::browser::keyboard_page(holds_keys(false, here), false, Some("b1"), None), Some("b1"), "closed, the page gets the keys back");
        card::TEST_STATE.with_borrow_mut(|s| *s = None);
    }

    /// The deny-reason field (CAM-2385): shown only for a Claude item on a relay
    /// that passes reasons on; typing goes into it, Enter sends nothing, and only
    /// the Deny button sends the reason.
    #[gpui::test]
    fn the_reason_field_takes_typing_and_only_deny_sends_it(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let mut doc: serde_json::Value = serde_json::from_str(&state(serde_json::json!([item("rm -rf build")]))).unwrap();
        assert!(!card::takes_reason(&found(&doc.to_string(), "apr_1")), "no denyReason, no field");
        doc["denyReason"] = true.into();
        let shown = found(&doc.to_string(), "apr_1");
        assert!(card::takes_reason(&shown));
        let mut pi = shown.clone();
        pi.harness = card::HARNESS_PI.into();
        assert!(!card::takes_reason(&pi), "Pi's answer carries no text");
        card::TEST_STATE.with_borrow_mut(|s| *s = Some(doc.to_string()));
        card::SENT.with_borrow_mut(Vec::clear);
        close();
        let (_view, cx) = cx.add_window_view(|_, _| Host);
        cx.update(|window, cx| open(shown, window, cx));
        for _ in 0..4 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        let (field, focus) = with_open(|m| m.reason.clone()).flatten().expect("a reason field");
        cx.update(|window, cx| window.focus(&focus, cx));
        // A frame with the field focused registers its text input.
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let here = cx.update(|window, _| window.window_handle().window_id());
        assert_eq!(crate::browser::keyboard_page(holds_keys(false, here), false, Some("b1"), None), None, "typing in the field reaches no page");
        cx.simulate_keystrokes("u s e enter");
        cx.run_until_parked();
        assert_eq!(cx.update(|_, cx| field.read(cx).value().to_string()), "use");
        assert!(card::SENT.with_borrow(Vec::is_empty), "a key sent {:?}", card::SENT.with_borrow(Clone::clone));
        assert!(with_open(|_| ()).is_some(), "still open");
        // Too long a reason: nothing sent, the modal stays open and says why.
        let long = "x".repeat(super::super::astrolabe::DENY_REASON_MAX + 1);
        cx.update(|window, cx| field.update(cx, |f, cx| f.set_value(long.clone(), window, cx)));
        let deny = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let denied = with_open(|m| m.card.clone()).unwrap();
                deny_clicked(&denied, window, cx);
            })
        };
        deny(cx);
        assert!(card::SENT.with_borrow(Vec::is_empty));
        assert!(with_open(|m| matches!(&m.status, Some(Err(e)) if e.contains("2000"))).unwrap_or(false), "the modal says why");
        cx.update(|window, cx| field.update(cx, |f, cx| f.set_value("use", window, cx)));
        deny(cx);
        cx.run_until_parked();
        let sent = card::SENT.with_borrow(Clone::clone);
        assert_eq!(sent, ["{\"op\":\"deny\",\"id\":\"apr_1\",\"reason\":\"use\"}\n"]);
        assert!(with_open(|_| ()).is_none(), "Deny closes");
        // Tests get no answer, so this Deny failed: the next Review still has the reason.
        assert_eq!(card::unsent_reason("apr_1").as_deref(), Some("use"));
        cx.update(|window, cx| open(found(&doc.to_string(), "apr_1"), window, cx));
        let (field, _) = with_open(|m| m.reason.clone()).flatten().expect("a reason field");
        assert_eq!(cx.update(|_, cx| field.read(cx).value().to_string()), "use");
        close();
        // An Approve that fails after it keeps the reason; an emptied field drops it.
        card::approve_sent("apr_1");
        card::approve_answered("apr_1", Err("no relay".into()));
        assert_eq!(card::unsent_reason("apr_1").as_deref(), Some("use"));
        cx.update(|window, cx| card::deny_with(&found(&doc.to_string(), "apr_1"), Some(""), window, cx));
        cx.run_until_parked();
        assert_eq!(card::unsent_reason("apr_1"), None);
        card::TEST_STATE.with_borrow_mut(|s| *s = None);
    }

    /// Drawn in a window: Enter and Space send nothing, Escape closes, nothing is approved.
    #[gpui::test]
    fn keys_in_the_open_modal_never_approve(cx: &mut gpui::TestAppContext) {
        card::TEST_STATE.with_borrow_mut(|s| *s = Some(state(serde_json::json!([item("rm -rf build")]))));
        card::SENT.with_borrow_mut(Vec::clear);
        close();
        let (_view, cx) = cx.add_window_view(|_, _| Host);
        cx.update(|window, cx| open(card(), window, cx));
        for _ in 0..4 {
            cx.update(|window, _| window.refresh());
            cx.run_until_parked();
        }
        assert_eq!(with_open(|m| m.paints > SETTLE_PAINTS), Some(true), "the modal painted");
        assert_eq!(with_open(|m| m.read_all()), Some(true), "a short detail is read once settled");
        cx.simulate_keystrokes("enter space");
        cx.run_until_parked();
        assert!(card::SENT.with_borrow(Vec::is_empty), "a key sent {:?}", card::SENT.with_borrow(Clone::clone));
        assert!(with_open(|_| ()).is_some(), "still open");
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(with_open(|_| ()).is_none(), "escape closes");
        assert!(card::SENT.with_borrow(Vec::is_empty));
        card::TEST_STATE.with_borrow_mut(|s| *s = None);
    }
}

//! FORK(astrolabe): the in-list Astrolabe approval card (Linear CAM-1902), and
//! the approval model the review modal (`astrolabe_modal.rs`) draws.
//!
//! A mod draws the card with the approval id and nothing else:
//!
//! ```js
//! import { approvalCard } from "herdr-native";
//! div().w_full().child(approvalCard(item.id))
//! ```
//!
//! The card reads `<home>/.local/state/astrolabe/state.json` itself (the home
//! from the password database, never `$HOME`), finds the item by id and draws
//! a read-only summary: kind, harness, session, title and the detail's size.
//! It has two buttons, Review and Deny. It has no Approve: a mod draws this
//! card inside its own block, where the mod's opacity, overlays and popups
//! can hide or cover it. Review opens the review modal, which Rust draws from
//! the window root above every layer a mod can reach; Approve exists only
//! there. Opening it from a covered card is harmless.
//!
//! No host function, global or component method lets mod JavaScript send an
//! Approve or a Deny: only a click on a button Rust drew sends one.

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use gpui::{AnyElement, App, Bounds, ElementId, FontWeight, Pixels, SharedString, Stateful, Window, div, prelude::*, px};
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload, ComponentRegistry,
    ConstructorDescriptor, MaterializeRequest, RegistryError,
};
use serde_json::Value;

use super::text_menu::{self, Entry, Item};
use super::tokens;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory};

use super::astrolabe::{self, Decision, Shown};
use super::astrolabe_requester::{Hook, Requester};

/// The constructor a mod imports from `herdr-native`.
pub const CONSTRUCTOR: &str = "approvalCard";

/// The registered component's name.
pub const COMPONENT: &str = "AstrolabeApproval";

/// Layout rounding allowed when deciding a row was on screen (px).
const SLACK: f32 = 1.0;

/// Largest `state.json` the card reads; a larger one is refused, not cut.
const STATE_MAX: u64 = 8 << 20;

/// One option the relay listed for the item, as `state.json` has it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Choice {
    pub id: String,
    pub label: String,
    /// The relay's allow scope (`once`, `session`, ...): set on the options
    /// the relay answers as allow, absent on its "no" options (Pi `cancel`,
    /// Claude `deny`). Part of the fingerprint, so a change closes the modal.
    pub scope: Option<String>,
    /// The relay's own mark that it answers this option as allow (`"allow": true`).
    /// Read only when [`Card::option_allow`] is set; any value but `true` is false.
    pub allow: bool,
}

/// One relay approval, every string exactly as `state.json` has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: String,
    pub session_id: String,
    pub space_id: String,
    pub harness: String,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub options: Vec<Choice>,
    pub remaining_awake_ms: Option<u64>,
    /// The folder the agent runs in ("Runs in"), when the relay says
    /// (`astrolabe_context::cwd_of`). Display only.
    pub cwd: Option<String>,
    /// The agent's last lines ("Last from"), capped
    /// (`astrolabe_context::last_lines_of`). Agent-written; display only.
    pub last_lines: Vec<String>,
    /// The relay compares `cwd` (it lists `shown` v3 in `state.json`
    /// `shownVersions`): an Approve sends v3, and "Runs in" is drawn in full.
    /// Without it the folder is marked unchecked.
    pub shown_v3: bool,
    /// The relay passes a Deny's reason on (`state.json` `denyReason: true`, CAM-2385).
    pub deny_reason: bool,
    /// The relay marks every option it answers as allow (`state.json` `optionAllow: true`),
    /// so [`approves`] reads each option's `allow` instead of inferring it.
    pub option_allow: bool,
    /// The item's `hook` object: a Claude Code hook asked (CAM-2611 H2).
    /// None on every other item. Untrusted; display only.
    pub hook: Option<Hook>,
    /// Who asked for a hook item, as this app checked it
    /// (`astrolabe_requester::attribute`); None exactly when `hook` is.
    /// [`lookup`] marks it unchecked; [`current`] checks it.
    pub requester: Option<Requester>,
}

/// What looking an id up in `state.json` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    Found(Card),
    /// No pending item has that id (or there is no `state.json`).
    NotFound,
    /// The item is there but not in the relay's shape: no buttons.
    Malformed(String),
    /// `state.json` could not be read or parsed: no buttons.
    Unreadable(String),
}

/// What a button does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Approve with the option at this index of [`Card::options`].
    Approve(usize),
    Deny,
}

/// A button the review modal draws: its raw label and what it does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub action: Action,
}

fn string_field(item: &Value, key: &str) -> Result<String, String> {
    item.get(key).and_then(Value::as_str).map(str::to_owned).ok_or_else(|| format!("its \"{key}\" is not a string"))
}

fn choice_from(option: &Value) -> Result<Choice, String> {
    let field = |key: &str| string_field(option, key).map_err(|e| format!("an option: {e}"));
    // A scope of any other type is read as none: it can hide an Approve, never add one.
    let scope = option.get("scope").and_then(Value::as_str).map(str::to_owned);
    let allow = option.get("allow").and_then(Value::as_bool) == Some(true);
    Ok(Choice { id: field("id")?, label: field("label")?, scope, allow })
}

fn card_from(item: &Value, id: &str, shown_v3: bool, deny_reason: bool, option_allow: bool) -> Result<Card, String> {
    let options = item.get("options").and_then(Value::as_array).ok_or("its \"options\" is not a list")?.iter().map(choice_from).collect::<Result<Vec<_>, String>>()?;
    let hook = super::astrolabe_requester::hook_of(item);
    Ok(Card {
        id: id.to_owned(),
        session_id: string_field(item, "sessionId")?,
        space_id: item.get("spaceId").and_then(Value::as_str).unwrap_or_default().to_owned(),
        harness: string_field(item, "harness")?,
        kind: string_field(item, "kind")?,
        title: string_field(item, "title")?,
        detail: string_field(item, "detail")?,
        options,
        remaining_awake_ms: item.get("remainingAwakeMs").and_then(Value::as_u64),
        cwd: super::astrolabe_context::cwd_of(item),
        last_lines: super::astrolabe_context::last_lines_of(item),
        shown_v3,
        deny_reason,
        option_allow,
        requester: hook.as_ref().map(|_| Requester::Unverified { reason: "not checked yet".into() }),
        hook,
    })
}

/// Finds the pending approval `id` in `state.json`'s text. An empty text is
/// a missing file. Two items with the same id are malformed: the card would not
/// know which one it shows.
pub fn lookup(state_json: &str, id: &str) -> Lookup {
    if state_json.trim().is_empty() {
        return Lookup::NotFound;
    }
    let state: Value = match serde_json::from_str(state_json) {
        Ok(v) => v,
        Err(e) => return Lookup::Unreadable(format!("state.json is not JSON: {e}")),
    };
    let Some(items) = state.get("needsYou").and_then(Value::as_array) else {
        return Lookup::Unreadable("state.json has no needsYou list".into());
    };
    let mut matching = items.iter().filter(|item| item.get("id").and_then(Value::as_str) == Some(id));
    let Some(item) = matching.next() else {
        return Lookup::NotFound;
    };
    if matching.next().is_some() {
        return Lookup::Malformed(format!("state.json lists approval {id} more than once"));
    }
    // Any shape other than a list holding the number 3 reads as v2 only.
    let shown_v3 = state.get("shownVersions").and_then(Value::as_array).is_some_and(|vs| vs.iter().any(|v| v.as_u64() == Some(u64::from(astrolabe::SHOWN_V3))));
    let deny_reason = state.get("denyReason").and_then(Value::as_bool) == Some(true);
    let option_allow = state.get("optionAllow").and_then(Value::as_bool) == Some(true);
    card_from(item, id, shown_v3, deny_reason, option_allow).map_or_else(|e| Lookup::Malformed(format!("approval {id}: {e}")), Lookup::Found)
}

/// The relay's id for the "no" option it lists itself (Claude's Deny).
pub const DENY_ID: &str = "deny";
/// Kinds and harness the modal treats specially, as the relay names them.
pub const KIND_PI_SELECT: &str = "pi_select";
pub const KIND_PI_CONFIRM: &str = "pi_confirm";
pub const HARNESS_PI: &str = "pi";
pub const HARNESS_CLAUDE: &str = "claude-code";
/// The allow scopes the relay writes (`ApprovalScope`, serialized lowercase).
/// Any other value, the empty string included, is not an allow mark.
pub const ALLOW_SCOPES: [&str; 3] = ["once", "session", "space"];

/// Whether the option at `index` is an approve choice. When the relay marks its allow
/// options (`optionAllow`), exactly the options with `allow: true`. For an older relay,
/// the fallback rule: the relay marked it with one of its allow scopes ([`ALLOW_SCOPES`]),
/// or the item is a Pi select (harness `pi`), where every option is an answer. Other
/// options (Pi's `cancel`) are answered as deny by the relay, so they are not drawn as
/// approve. This keeps the drawing honest; the relay's own allow set is what decides.
/// An option with id `deny` never approves on either path.
pub fn approves(card: &Card, index: usize) -> bool {
    if card.option_allow {
        return card.options.get(index).is_some_and(|o| o.id != DENY_ID && o.allow);
    }
    let select = card.harness == HARNESS_PI && card.kind == KIND_PI_SELECT;
    let allow = |scope: &Option<String>| scope.as_deref().is_some_and(|s| ALLOW_SCOPES.contains(&s));
    card.options.get(index).is_some_and(|o| o.id != DENY_ID && (select || allow(&o.scope)))
}

/// The buttons, in the relay's order: a listed option with id `deny` denies,
/// each approve choice ([`approves`]) approves with that option (its index in
/// [`Card::options`]), other options are not drawn, and a Deny is added when
/// the relay listed none. Deny is the one way to say no.
pub fn buttons(card: &Card) -> Vec<Button> {
    let mut out: Vec<Button> = card
        .options
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            let action = if o.id == DENY_ID {
                Action::Deny
            } else if approves(card, i) {
                Action::Approve(i)
            } else {
                return None;
            };
            Some(Button { label: o.label.clone(), action })
        })
        .collect();
    if !out.iter().any(|b| b.action == Action::Deny) {
        out.push(Button { label: "Deny".into(), action: Action::Deny });
    }
    out
}

/// The line a button sends: an approve carries the card's own raw strings as
/// `shown` (the ones the modal drew), a deny carries none.
pub fn request(card: &Card, action: &Action) -> Result<String, String> {
    match action {
        Action::Deny => astrolabe::request_line(Decision::Deny, &card.id, None, None),
        Action::Approve(i) => {
            let option = card.options.get(*i).ok_or("that option is no longer listed")?;
            let shown = Shown {
                // v3 vouches for the folder too: the raw `cwd` "Runs in" drew, or "" when it drew none.
                v: card.shown_v3.then_some(astrolabe::SHOWN_V3),
                title: card.title.clone(),
                detail: card.detail.clone(),
                option_label: option.label.clone(),
                session_id: card.session_id.clone(),
                harness: card.harness.clone(),
                kind: card.kind.clone(),
                cwd: card.shown_v3.then(|| card.cwd.clone().unwrap_or_default()),
            };
            astrolabe::request_line(Decision::Approve, &card.id, Some(&option.id), Some(&shown))
        }
    }
}

/// Why the option at `index` can't be approved at all, said up front: a
/// `shown` string over its limit (`DETAIL_MAX` for the detail, `SHOWN_MAX` for the rest), or a bad id.
pub fn approve_blocked(card: &Card, index: usize) -> Option<String> {
    if let Some(e) = request(card, &Action::Approve(index)).err() {
        return Some(format!("Approve is unavailable: {e}"));
    }
    // Counted as drawn: every escape makes the folder longer on screen.
    let max = super::astrolabe_context::CWD_VOUCH_CHARS;
    let long = card.shown_v3 && card.cwd.as_deref().is_some_and(|c| vouched_folder(c, home().as_deref()).chars().count() > max);
    long.then(|| format!("Approve is unavailable: the folder is over {max} characters as drawn, too long to show in full"))
}

/// The account's home from the password database, never `$HOME`, so the
/// `~` an Approve vouches for is the real one.
fn home() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        astrolabe::account_home().ok()
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// The folder as "Runs in" draws it under `shown` v3: in full, `~` for the
/// home folder, hidden characters, odd spaces and extra marks escaped.
fn vouched_folder(cwd: &str, home: Option<&Path>) -> String {
    use super::astrolabe_context::{calm, plain_spaces, runs_in_full};
    calm(&plain_spaces(&visible(&runs_in_full(cwd, home), false)))
}

/// Characters a text run may draw as nothing, as blank, or that reorder what
/// follows: controls, format characters (General_Category Cf: bidi controls,
/// zero-width characters, the BOM, Arabic number signs, musical format
/// controls, tags, ...), line and paragraph separators, private-use and
/// unassigned code points, and the blank-looking letters, marks and symbols
/// listed below (Hangul fillers, variation selectors, the braille blank, the
/// object replacement character).
pub(crate) fn hidden(c: char) -> bool {
    matches!(
        c.general_category(),
        GeneralCategory::Control
            | GeneralCategory::Format
            | GeneralCategory::LineSeparator
            | GeneralCategory::ParagraphSeparator
            | GeneralCategory::PrivateUse
            | GeneralCategory::Surrogate
            | GeneralCategory::Unassigned
    ) || matches!(c,
        '\u{034f}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{2800}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{ffa0}' | '\u{fffc}' | '\u{e0100}'..='\u{e01ef}')
}

/// `text` as drawn: every [`hidden`] character becomes a visible escape
/// (`\t`, `\r`, `\u{202e}`), and a backslash is doubled so an escape in the
/// text cannot pass for one the card made. A newline stays a line break when
/// `keep_newlines` (the detail), else it is drawn as `\n`.
pub fn visible(text: &str, keep_newlines: bool) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' if keep_newlines => out.push('\n'),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\\' => out.push_str("\\\\"),
            c if hidden(c) => {
                let _ = write!(out, "\\u{{{:x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

/// Which rows of the detail (px from its top) have been on screen. Any change
/// in the detail's height (a new width rewraps it) starts over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Coverage {
    height: f32,
    /// Seen spans, merged and sorted.
    seen: Vec<(f32, f32)>,
}

impl Coverage {
    /// Records that rows `top..bottom` of a detail `height` px tall were on screen.
    /// Returns true when this made the coverage complete.
    pub fn observe(&mut self, height: f32, top: f32, bottom: f32) -> bool {
        let was = self.complete();
        if (height - self.height).abs() > SLACK {
            *self = Self { height, seen: Vec::new() };
        }
        let (top, bottom) = (top.max(0.0), bottom.min(height));
        if bottom > top {
            self.seen.push((top, bottom));
            self.seen.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut merged: Vec<(f32, f32)> = Vec::with_capacity(self.seen.len());
            for (t, b) in self.seen.drain(..) {
                match merged.last_mut() {
                    Some(last) if t <= last.1 + SLACK => last.1 = last.1.max(b),
                    _ => merged.push((t, b)),
                }
            }
            self.seen = merged;
        }
        !was && self.complete()
    }

    /// Every row has been on screen.
    pub fn complete(&self) -> bool {
        self.height > 0.0 && matches!(self.seen.as_slice(), [(t, b)] if *t <= SLACK && *b >= self.height - SLACK)
    }
}

/// The rows of `content` (px from its top) inside `mask`, the visible area. None
/// when no row is visible, or when the mask cuts off a side of the content
/// (a narrowed column hides the ends of lines, so no row counts as read).
pub fn visible_rows(content: Bounds<Pixels>, mask: Bounds<Pixels>) -> Option<(f32, f32)> {
    let (cx0, cx1) = (f32::from(content.origin.x), f32::from(content.origin.x + content.size.width));
    let (mx0, mx1) = (f32::from(mask.origin.x), f32::from(mask.origin.x + mask.size.width));
    if mx0 > cx0 + SLACK || mx1 < cx1 - SLACK {
        return None;
    }
    let (cy0, cy1) = (f32::from(content.origin.y), f32::from(content.origin.y + content.size.height));
    let (my0, my1) = (f32::from(mask.origin.y), f32::from(mask.origin.y + mask.size.height));
    let (top, bottom) = (cy0.max(my0), cy1.min(my1));
    (bottom > top).then_some((top - cy0, bottom - cy0))
}

/// The relay's answer as a status line.
pub fn outcome(answer: Result<Value, String>) -> Result<String, String> {
    let answer = answer?;
    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
        let decision = answer.pointer("/data/decision").and_then(Value::as_str).unwrap_or("answer");
        return Ok(match decision {
            "allow" => "Approved".into(),
            "deny" => "Denied".into(),
            other => format!("Sent: {other}"),
        });
    }
    let error = answer.get("error").and_then(Value::as_str).unwrap_or("the Astrolabe relay refused the decision").to_owned();
    Err(astrolabe::with_hint(error, astrolabe::hint_of(&answer)))
}

/// What the modal shows that an Approve vouches for, plus the context drawn
/// beside it (where it runs, the last lines, who asked): a change to any of it closes
/// the modal. The time left is left out: the relay rewrites it as it counts
/// down, and that must not close the modal or undo the reading.
pub fn fingerprint(card: &Card) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&card.id, &card.session_id, &card.space_id, &card.harness, &card.kind, &card.title, &card.detail, &card.options, &card.cwd, &card.last_lines, card.shown_v3, card.deny_reason).hash(&mut h);
    (&card.hook, &card.requester, card.option_allow).hash(&mut h);
    h.finish()
}

/// A decision in flight or answered, per approval id: what the summary card's
/// status line says. Never consulted to allow an Approve.
#[derive(Clone, Default)]
struct Status {
    /// The answer on its way to the relay.
    sending: Option<Sending>,
    outcome: Option<Result<String, String>>,
    /// The answer `outcome` is about.
    answer: Option<Answer>,
    /// The reason of a Deny not confirmed yet. The card shows it and its Deny sends it again;
    /// Review puts it back in the field.
    reason: Option<String>,
}

impl Status {
    /// No press counts while an answer is on its way, nor once the relay took one: the item
    /// only waits to leave `state.json`.
    fn closed(&self) -> bool {
        self.sending.is_some() || matches!(self.outcome, Some(Ok(_)))
    }
}

/// The two answers a click can send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Answer {
    Approve,
    Deny,
}

impl Answer {
    fn doing(self) -> &'static str {
        match self {
            Self::Approve => "Approving",
            Self::Deny => "Denying",
        }
    }

    /// The plain line over what the relay (or the way to it) said. "Confirm", because an answer
    /// whose reply was lost may have arrived.
    fn unconfirmed(self) -> &'static str {
        match self {
            Self::Approve => "Couldn't confirm the Approve.",
            Self::Deny => "Couldn't confirm the Deny.",
        }
    }
}

/// An answer sent and not yet answered.
#[derive(Clone, Copy, Debug)]
pub(super) struct Sending {
    pub answer: Answer,
    pub since: Instant,
}

impl Sending {
    pub fn now(answer: Answer) -> Self {
        Self { answer, since: Instant::now() }
    }

    /// The word, once the wait is long enough to notice (`docs/fork/interactions.md`, 0.3 s).
    /// A quicker answer never flashes one.
    pub fn word(&self) -> Option<&'static str> {
        (self.since.elapsed() >= WORD_AFTER).then(|| self.answer.doing())
    }
}

/// How long a send runs before it says so.
const WORD_AFTER: Duration = Duration::from_millis(300);

/// Parsed `state.json` snapshot cached across frames so `current(id)` is an O(1)
/// lookup instead of re-parsing up to 8 MiB of JSON on every card and animation frame.
#[derive(Clone)]
enum ParsedState {
    Empty,
    Unreadable(String),
    Parsed(HashMap<String, Lookup>, HashMap<String, Rc<super::astrolabe_question::Form>>),
}

impl ParsedState {
    fn from_text(state_json: &str) -> Self {
        if state_json.trim().is_empty() {
            return Self::Empty;
        }
        let state: Value = match serde_json::from_str(state_json) {
            Ok(v) => v,
            Err(e) => return Self::Unreadable(format!("state.json is not JSON: {e}")),
        };
        let Some(items) = state.get("needsYou").and_then(Value::as_array) else {
            return Self::Unreadable("state.json has no needsYou list".into());
        };
        let shown_v3 = state
            .get("shownVersions")
            .and_then(Value::as_array)
            .is_some_and(|vs| vs.iter().any(|v| v.as_u64() == Some(u64::from(astrolabe::SHOWN_V3))));
        let deny_reason = state.get("denyReason").and_then(Value::as_bool) == Some(true);
        let option_allow = state.get("optionAllow").and_then(Value::as_bool) == Some(true);
        let mut by_id: HashMap<String, Lookup> = HashMap::with_capacity(items.len());
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str) else {
                continue;
            };
            if by_id.contains_key(id) {
                by_id.insert(
                    id.to_owned(),
                    Lookup::Malformed(format!("state.json lists approval {id} more than once")),
                );
                continue;
            }
            let entry = card_from(item, id, shown_v3, deny_reason, option_allow)
                .map_or_else(|e| Lookup::Malformed(format!("approval {id}: {e}")), Lookup::Found);
            by_id.insert(id.to_owned(), entry);
        }
        Self::Parsed(by_id, super::astrolabe_question::forms(&state))
    }

    fn get(&self, id: &str) -> Lookup {
        match self {
            Self::Empty => Lookup::NotFound,
            Self::Unreadable(e) => Lookup::Unreadable(e.clone()),
            Self::Parsed(map, _) => map.get(id).cloned().unwrap_or(Lookup::NotFound),
        }
    }

    fn question(&self, id: &str) -> Option<Rc<super::astrolabe_question::Form>> {
        match self {
            Self::Parsed(_, forms) => forms.get(id).cloned(),
            Self::Empty | Self::Unreadable(_) => None,
        }
    }
}

/// Minimum interval between `std::fs::metadata` checks on `state.json` so 60-120 Hz modal
/// arming animations do not `stat()` the filesystem on every frame.
const STAT_TTL: Duration = Duration::from_millis(100);

struct CachedState {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    checked_at: Instant,
    parsed: ParsedState,
}

thread_local! {
    static STATUS: RefCell<HashMap<String, Status>> = RefCell::default();
    static STATE: RefCell<Option<CachedState>> = const { RefCell::new(None) };
    /// Tests: the state.json text to use instead of the account's.
    #[cfg(test)]
    pub(super) static TEST_STATE: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Tests: every line that would have gone to the relay.
    #[cfg(test)]
    pub(super) static SENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn status_of(id: &str) -> Status {
    STATUS.with_borrow(|s| s.get(id).cloned().unwrap_or_default())
}

fn set_sending(id: &str, answer: Answer) {
    let sending = Some(Sending::now(answer));
    STATUS.with_borrow_mut(|s| {
        let reason = s.remove(id).and_then(|s| s.reason);
        s.insert(id.to_owned(), Status { sending, outcome: None, answer: Some(answer), reason });
    });
}

fn set_outcome(id: &str, answer: Answer, outcome: Result<String, String>) {
    STATUS.with_borrow_mut(|s| {
        let reason = s.remove(id).and_then(|s| s.reason).filter(|_| outcome.is_err());
        s.insert(id.to_owned(), Status { sending: None, outcome: Some(outcome), answer: Some(answer), reason });
    });
}

#[cfg(unix)]
fn state_path() -> Result<PathBuf, String> {
    astrolabe::state_dir().map(|dir| dir.join("state.json"))
}

#[cfg(not(unix))]
fn state_path() -> Result<PathBuf, String> {
    Err("Astrolabe approvals need macOS or Linux".into())
}

/// Looks up `id` in the cached parsed `state.json`, re-statting at most every `STAT_TTL`
/// and re-reading/re-parsing only when `(mtime, len)` changed.
fn lookup_cached(id: &str) -> Lookup {
    #[cfg(test)]
    if let Some(text) = TEST_STATE.with_borrow(Clone::clone) {
        return lookup(&text, id);
    }
    let path = match state_path() {
        Ok(p) => p,
        Err(e) => return Lookup::Unreadable(e),
    };
    let now = Instant::now();
    if let Some(hit) = STATE.with_borrow(|s| {
        s.as_ref()
            .filter(|c| c.path == path && now.duration_since(c.checked_at) < STAT_TTL)
            .map(|c| c.parsed.get(id))
    }) {
        return hit;
    }
    let stamp = match std::fs::metadata(&path) {
        Ok(m) if m.len() > STATE_MAX => return Lookup::Unreadable(format!("{} is over {STATE_MAX} bytes", path.display())),
        Ok(m) => Some((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Lookup::Unreadable(format!("could not read {}: {e}", path.display())),
    };
    if let Some(hit) = STATE.with_borrow_mut(|s| {
        let c = s.as_mut().filter(|c| c.path == path && c.stamp == stamp)?;
        c.checked_at = now;
        Some(c.parsed.get(id))
    }) {
        return hit;
    }
    let parsed = match stamp {
        None => ParsedState::Empty,
        Some(_) => match std::fs::read_to_string(&path) {
            Ok(text) => ParsedState::from_text(&text),
            Err(e) => return Lookup::Unreadable(format!("could not read {}: {e}", path.display())),
        },
    };
    // Forget the status of items that are gone.
    STATUS.with_borrow_mut(|s| match &parsed {
        ParsedState::Parsed(map, _) => s.retain(|k, _| map.contains_key(k)),
        ParsedState::Empty | ParsedState::Unreadable(_) => s.clear(),
    });
    let result = parsed.get(id);
    STATE.with_borrow_mut(|s| {
        *s = Some(CachedState { path, stamp, checked_at: now, parsed });
    });
    result
}

/// The approval `id` as `state.json` has it now, a hook item's requester
/// checked against this machine.
pub fn current(id: &str) -> Lookup {
    match lookup_cached(id) {
        Lookup::Found(mut card) => {
            card.requester = card.hook.as_ref().map(|hook| super::astrolabe_requester::requester_for(&card.id, hook));
            Lookup::Found(card)
        }
        other => other,
    }
}

/// The question `id` as `state.json` has it now, `None` when it is not waiting.
pub(super) fn question_form(id: &str) -> Result<Option<Rc<super::astrolabe_question::Form>>, String> {
    #[cfg(test)]
    if let Some(text) = TEST_STATE.with_borrow(Clone::clone) {
        return Ok(ParsedState::from_text(&text).question(id));
    }
    // Reads the file again when it is time to; the question is then beside the approvals.
    if let Lookup::Unreadable(e) = lookup_cached(id) {
        return Err(e);
    }
    Ok(STATE.with_borrow(|s| s.as_ref().and_then(|c| c.parsed.question(id))))
}

/// Writes `line` to the relay off the UI thread, then calls `done` with the
/// status line, on the UI thread. Tests record the line instead.
pub(super) fn send(line: String, id: String, window: &mut Window, cx: &mut App, done: impl FnOnce(Result<String, String>) + 'static) {
    let verb = ["approve", "answer_form"].into_iter().find(|op| line.contains(&format!("\"op\":\"{op}\""))).unwrap_or("deny");
    tracing::info!("astrolabe: sending {verb} for {id}");
    let (tx, rx) = async_channel::bounded(1);
    #[cfg(not(test))]
    std::thread::spawn(move || {
        // The socket blocks (connect, write and read each up to 2 s).
        let _ = tx.send_blocking(astrolabe::send_to_relay(&line));
    });
    #[cfg(test)]
    {
        SENT.with_borrow_mut(|s| s.push(line));
        let _ = tx.try_send(Err("tests send nothing".into()));
    }
    // Draws again when the wait is long enough to say what is going on.
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(WORD_AFTER + Duration::from_millis(20)).await;
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
    window
        .spawn(cx, async move |cx| {
            let answer = rx.recv().await.unwrap_or_else(|_| Err("the Astrolabe request was lost".into()));
            let result = outcome(answer);
            if let Err(e) = &result {
                tracing::warn!("astrolabe: approval {id} was not resolved: {e}");
            }
            // Kept even when the window has closed: the item may be drawn again.
            done(result);
            let _ = cx.update(|window, _| window.refresh());
        })
        .detach();
}

/// Whether the modal offers a reason field for `card`: the relay passes
/// reasons on, and the agent is Claude Code, whose deny takes text (Pi's and
/// egress answers carry none).
pub fn takes_reason(card: &Card) -> bool {
    card.deny_reason && card.harness == HARNESS_CLAUDE
}

/// The summary card's Deny. After one that wasn't confirmed it sends the same reason, which
/// the card shows.
fn deny(card: &Card, window: &mut Window, cx: &mut App) {
    deny_with(card, unsent_reason(&card.id).as_deref(), window, cx);
}

/// Sends a Deny for `card` with the operator's `reason` for the agent, when
/// the card [`takes_reason`]; any other card's reason is not sent.
pub(super) fn deny_with(card: &Card, reason: Option<&str>, window: &mut Window, cx: &mut App) {
    if status_of(&card.id).closed() {
        return;
    }
    let reason = reason.filter(|_| takes_reason(card));
    let line = match reason.map_or_else(|| request(card, &Action::Deny), |r| astrolabe::deny_line(&card.id, Some(r))) {
        Ok(line) => line,
        Err(e) => return set_outcome(&card.id, Answer::Deny, Err(e)),
    };
    set_sending(&card.id, Answer::Deny);
    let typed = reason.filter(|r| !r.trim().is_empty()).map(str::to_owned);
    STATUS.with_borrow_mut(|s| s.entry(card.id.clone()).or_default().reason = typed);
    let id = card.id.clone();
    send(line, card.id.clone(), window, cx, move |result| set_outcome(&id, Answer::Deny, result));
    window.refresh();
}

/// The reason a Deny of `id` carried when it was not confirmed.
pub(super) fn unsent_reason(id: &str) -> Option<String> {
    status_of(id).reason
}

/// The modal's Approve went to the relay: the summary shows it busy, then the answer.
pub(super) fn approve_sent(id: &str) {
    set_sending(id, Answer::Approve);
}

/// The relay answered the modal's Approve.
pub(super) fn approve_answered(id: &str, result: Result<String, String>) {
    set_outcome(id, Answer::Approve, result);
}

/// Registers `approvalCard(id)` in `herdr-native`'s catalog (`src/browser/element.rs`).
pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegistryError> {
    registry.register(
        ComponentDescriptor::new(COMPONENT, Arc::new(Materializer))
            .with_constructors(vec![ConstructorDescriptor::new(CONSTRUCTOR, vec![ArgumentDescriptor::new("id", ArgumentSchema::String)], payload)])
            .with_methods(Vec::new())
            .with_documentation(
                "An Astrolabe approval's summary, drawn by Herdr: `approvalCard(id)` with the relay's approval id. \
                 It shows the item read-only with Review and Deny; Review opens Herdr's own review window, the only place Approve exists. \
                 The id is the only input; the card ignores styles and children, and no API approves on a mod's behalf.",
            ),
    )?;
    Ok(())
}

/// The approval id a card names.
struct Named {
    id: String,
}

fn payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        [ComponentArgument::String(id)] => Ok(ComponentPayload::new(Named { id: id.clone() })),
        _ => Err("approvalCard(id): id is the approval's id, a string".into()),
    }
}

struct Materializer;

/// Renders the read-only Astrolabe approval summary card for `id` (Review + Deny only).
pub(super) fn render_card(id: &str) -> AnyElement {
    match current(id) {
        Lookup::Found(card) => summary(card),
        Lookup::NotFound => notice(&format!("approval not found: {}", visible(id, false)), false),
        Lookup::Malformed(e) | Lookup::Unreadable(e) => notice(&visible(&e, false), true),
    }
}

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let id = request.payload().downcast_ref::<Named>().map(|n| n.id.clone()).ok_or_else(|| anyhow::anyhow!("approvalCard: no id"))?;
        // The mod's style and children are not the card's: dropped.
        let _ = request.take_style();
        let _ = request.take_children()?;
        Ok(render_card(&id))
    }
}

fn notice(text: &str, error: bool) -> AnyElement {
    let color = crate::settings::color(if error { "blocked" } else { "dim" });
    frame().child(div().w_full().text_size(tokens::text::META).text_color(color).child(SharedString::from(text.to_owned()))).into_any_element()
}

pub(super) fn frame() -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .w_full()
        .min_w(px(0.))
        .px(px(10.))
        .py(px(8.))
        .gap(px(6.))
        .rounded(tokens::radius::CARD)
        .bg(crate::settings::color("surface"))
        .border_1()
        .border_color(crate::settings::color("border"))
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "tool" => "Tool",
        KIND_PI_CONFIRM => "Confirm",
        KIND_PI_SELECT => "Select",
        "terminal_approval" => "Terminal",
        "egress" => "Network",
        "url_open" => "Link",
        "factory" => "Factory",
        _ => "Approval",
    }
}

pub(super) fn small(text: String) -> gpui::Div {
    div().text_size(tokens::text::META).text_color(crate::settings::color("dim")).child(SharedString::from(text))
}

/// Kind, harness, session, time left and (with `space`) the space, each
/// escaped. The modal leaves the space out: the relay does not compare it.
pub(super) fn header(card: &Card, space: bool) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .child(
            div()
                .text_size(tokens::text::META)
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(crate::settings::color("blocked"))
                .child(SharedString::from(format!("{} · {}", kind_label(&card.kind), visible(&card.kind, false)))),
        )
        .child(who_line(card, true))
        .when(space && !card.space_id.is_empty(), |el| el.child(small(format!("space {}", visible(&card.space_id, false)))))
        .when_some(card.remaining_awake_ms.filter(|ms| *ms > 0), |el, ms| el.child(small(format!("{}m left", ms.div_ceil(60_000)))))
}

/// The most characters of one claimed value the who line draws.
const CLAIM_CHARS: usize = 60;

/// A name or claim as the who line draws it: escaped, calmed, and cut to [`CLAIM_CHARS`].
fn short(text: &str) -> String {
    // Cut after escaping, so escapes can't stretch a claim past the limit.
    let escaped = super::astrolabe_context::calm(&visible(text, false));
    if escaped.chars().count() <= CLAIM_CHARS {
        return escaped;
    }
    let mut out: String = escaped.chars().take(CLAIM_CHARS).collect();
    out.push('…');
    out
}

/// Who asked, as one escaped line: harness and session for a relay item
/// (`session_word`: "session " before the id, as the modal's header says).
/// A hook item never shows its claimed session as who asked: a verified one
/// names the terminal its agent runs in, an unverified one says why and
/// shows each claim marked as one.
pub fn who(card: &Card, session_word: bool) -> String {
    let harness = visible(&card.harness, false);
    let Some(hook) = &card.hook else {
        return format!("{harness} · {}{}", if session_word { "session " } else { "" }, visible(&card.session_id, false));
    };
    let mut parts = vec![harness];
    match &card.requester {
        // The address is the core's own; the name may be a title any program in the terminal set.
        Some(Requester::Terminal { address, name }) if name == address => parts.push(format!("from inside terminal {}", short(address))),
        Some(Requester::Terminal { address, name }) => parts.push(format!("from inside terminal {} ({})", short(address), short(name))),
        Some(Requester::Unverified { reason }) => {
            parts.push(format!("Unverified requester · {}", visible(reason, false)));
            parts.extend(hook.agent_session_id.as_deref().map(|s| format!("claims session {}", short(s))));
            parts.extend(hook.terminal_claim.as_deref().map(|t| format!("claims terminal {}", short(t))));
        }
        None => parts.push("Unverified requester".into()),
    }
    parts.extend(hook.agent_type.as_deref().map(|t| format!("claims subagent {}", short(t))));
    parts.join(" · ")
}

/// [`who`] drawn small, in the warning color when the requester is unverified.
fn who_line(card: &Card, session_word: bool) -> gpui::Div {
    let unverified = card.hook.is_some() && !matches!(card.requester, Some(Requester::Terminal { .. }));
    small(who(card, session_word)).when(unverified, |el| el.text_color(crate::settings::color("blocked")))
}

/// One line of agent-influenced context, escaped and [`calm`]ed, clipped to
/// its line so it can't wrap into something that reads like the modal's own
/// text or draw over the rows around it.
///
/// [`calm`]: super::astrolabe_context::calm
fn context_line(text: &str) -> gpui::Div {
    let text = super::astrolabe_context::calm(&visible(text, false));
    div().w_full().overflow_hidden().whitespace_nowrap().text_ellipsis().child(SharedString::from(text))
}

/// "Runs in <folder>" and the agent's last lines, in one muted box with
/// nothing to click, set apart from the modal's own lines. The folder is the
/// relay's record (`cwd`), the lines are the agent's words, labelled so.
/// None when the item has neither.
pub(super) fn context(card: &Card) -> Option<gpui::Div> {
    if card.cwd.is_none() && card.last_lines.is_empty() {
        return None;
    }
    let home = home();
    let runs_in = card.cwd.as_deref().map(|cwd| {
        let row = div().w_full().flex().flex_row().gap(px(4.));
        if card.shown_v3 {
            // An Approve vouches for this folder (`shown` v3), so every character of it is drawn, wrapped.
            let path = vouched_folder(cwd, home.as_deref());
            row.child(div().flex_none().child("Runs in")).child(div().flex_1().min_w(px(0.)).child(SharedString::from(path)))
        } else {
            // The relay doesn't check it: say so. The label stays; a long folder loses its start, not its end.
            let path = context_line(&super::astrolabe_context::runs_in(cwd, home.as_deref())).flex_1().min_w(px(0.)).text_ellipsis_start();
            row.child(div().flex_none().child("Runs in (unchecked)")).child(path)
        }
    });
    // The fixed words first, so a long session id is what gets cut.
    // A hook item's session is only claimed, so it names none.
    let label_text = if card.hook.is_some() { "The agent's words (claimed):".to_owned() } else { format!("The agent's words, last from {}:", card.session_id) };
    let label = (!card.last_lines.is_empty()).then(|| context_line(&label_text).text_size(tokens::text::META));
    let lines = card.last_lines.iter().map(|l| context_line(l).font_family(SharedString::from(crate::settings::terminal_font())));
    Some(
        div()
            .flex_none()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(tokens::radius::CONTROL)
            .bg(crate::settings::color("raised"))
            .text_size(tokens::text::META)
            .text_color(crate::settings::color("dim"))
            .when_some(runs_in, |el, r| el.child(r))
            .when_some(label, |el, l| el.child(l))
            .children(lines),
    )
}

pub(super) fn title(card: &Card) -> gpui::Div {
    div()
        .w_full()
        .text_size(tokens::text::BODY)
        .font_weight(FontWeight::MEDIUM)
        .text_color(crate::settings::color("foreground"))
        .child(SharedString::from(visible(&card.title, false)))
}

/// The review window's heading: what the person is being asked, as a question
/// (the design's "Allow this command?"). The relay's own title stays under it.
/// A Pi confirm or select already asks its own question, so it gets none.
pub(super) fn question(card: &Card) -> Option<&'static str> {
    let command = || {
        serde_json::from_str::<Value>(card.detail.trim())
            .ok()
            // A string, or an argv list (some exec tools send one).
            .and_then(|v| v.get("command").map(|c| c.is_string() || c.as_array().is_some_and(|a| !a.is_empty())))
            .unwrap_or(false)
    };
    match card.kind.as_str() {
        KIND_PI_CONFIRM | KIND_PI_SELECT => None,
        "terminal_approval" => Some("Allow this command?"),
        "tool" if command() => Some("Allow this command?"),
        "tool" => Some("Allow this tool call?"),
        "egress" => Some("Allow this connection?"),
        "url_open" => Some("Open this link?"),
        "factory" => Some("Start this order?"),
        _ => Some("Allow this?"),
    }
}

/// The question heading, larger than the relay's title under it.
pub(super) fn question_heading(text: &'static str) -> gpui::Div {
    div()
        .w_full()
        .text_size(tokens::text::TITLE)
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(crate::settings::color("foreground"))
        .child(SharedString::from(text))
}

/// The keys of a Claude tool input that say what the call touches, the one
/// that can do the most first: a command outranks a URL, which outranks a path.
const PREVIEW_KEYS: [&str; 8] = ["command", "url", "file_path", "notebook_path", "path", "pattern", "query", "description"];

/// The most raw characters a preview keeps from the detail before it ends in "…".
const PREVIEW_MAX: usize = 140;

/// The first non-blank line of `text`, trimmed, and how many non-blank lines follow it.
fn first_line(text: &str) -> Option<(&str, usize)> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    Some((first, lines.count()))
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("+{n} {}", if n == 1 { one } else { many })
}

/// One escaped line saying what the request is about, or nothing when the
/// detail is blank. A Claude tool input (a JSON object) shows its most
/// dangerous listed field, such as `command: cargo test`; any other detail
/// shows its first non-blank line. A cut line ends in "…"; later lines and
/// the input's other fields are counted in [`Preview::marks`], apart from the text. Read-only text: the summary card has no Approve,
/// and the review window still draws the whole detail.
pub fn preview(card: &Card) -> Option<Preview> {
    let detail = card.detail.trim();
    if detail.is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(detail).ok();
    let object = parsed.as_ref().and_then(Value::as_object);
    let picked = object.and_then(|obj| {
        PREVIEW_KEYS.iter().find_map(|k| {
            let (line, more) = obj.get(*k).and_then(Value::as_str).and_then(first_line)?;
            Some((format!("{k}: {line}"), more, obj.len() - 1))
        })
    });
    let (raw, more_lines, more_fields) = match picked {
        Some(p) => p,
        None => {
            let (line, more) = first_line(detail)?;
            (line.to_owned(), more, 0)
        }
    };
    // Cut the raw text, then escape, so an escape is never split.
    let cut = raw.chars().count() > PREVIEW_MAX;
    let kept: String = raw.chars().take(PREVIEW_MAX).collect();
    let mut text = visible(&kept, false);
    if cut {
        text.push('…');
    }
    let marks: Vec<String> = [(more_lines, "line", "lines"), (more_fields, "field", "fields")]
        .into_iter()
        .filter(|(n, _, _)| *n > 0)
        .map(|(n, one, many)| plural(n, one, many))
        .collect();
    Some(Preview { marks: (!marks.is_empty()).then(|| marks.join(" · ")), text })
}

/// A preview: what it left out, kept apart from the agent's text so the card
/// can draw it where a narrow card can't clip it and the text can't imitate it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    /// "+N lines · +N fields", or nothing when the line shows everything.
    pub marks: Option<String>,
    /// The escaped line, ending in "…" when it was cut.
    pub text: String,
}

/// The preview row: the marks first, as a badge that never shrinks, then the
/// text, which is the only part a narrow card truncates.
fn preview_row(p: Preview) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .w_full()
        .min_w(px(0.))
        .when_some(p.marks, |el, marks| {
            el.child(
                div()
                    .flex_none()
                    .px(px(5.))
                    .rounded(tokens::radius::CONTROL)
                    .bg(crate::settings::color("raised"))
                    .text_size(tokens::text::META)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(crate::settings::color("blocked"))
                    .child(SharedString::from(marks)),
            )
        })
        .child(small(p.text).flex_1().min_w(px(0.)).truncate())
}

/// A button; `label` is drawn as given (escape it first).
pub(super) fn button(id: String, label: String, primary: bool, enabled: bool) -> Stateful<gpui::Div> {
    button_frame(id, primary, enabled).child(SharedString::from(label))
}

/// A button's box with no label: the review modal's Approve lays a fill under its label.
pub(super) fn button_frame(id: String, primary: bool, enabled: bool) -> Stateful<gpui::Div> {
    div()
        .id(ElementId::Name(id.into()))
        .h(px(24.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(tokens::radius::CONTROL)
        .text_size(tokens::text::META)
        .font_weight(FontWeight::MEDIUM)
        .when(!primary, |b| b.bg(crate::settings::color("raised")).border_1().border_color(crate::settings::color("border")).text_color(crate::settings::color("foreground")))
        .when(primary, |b| b.bg(crate::settings::color("accent")).text_color(crate::settings::color("background")))
        .when(enabled, |b| b.cursor_pointer())
        .when(!enabled, |b| b.opacity(0.45))
}

/// What came of an answer. `answer` names the one the relay didn't confirm; `None` for the
/// app's own refusal of a click, which says it all itself.
pub(super) fn status_line(status: Option<Result<String, String>>, answer: Option<Answer>) -> Option<gpui::Div> {
    status.map(|status| match status {
        Ok(t) => div().w_full().text_size(tokens::text::META).text_color(crate::settings::color("dim")).child(SharedString::from(visible(&t, false))),
        Err(e) => error_block(answer.map(Answer::unconfirmed), &e),
    })
}

/// A spinner and what is going on, one text line high.
pub(super) fn working(word: &'static str) -> gpui::Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.))
        .text_size(tokens::text::META)
        .child(tokens::spinner(px(10.), crate::settings::color("working")))
        .child(word)
}

/// A relay error as drawn everywhere it shows: the error, and under it the relay's next
/// step, if it sent one. A thin bar on the left ties the two lines together.
pub(crate) fn error_lines(text: &str) -> gpui::Div {
    error_block(None, text)
}

/// [`error_lines`] under a plain `lead`, which then takes the red and leaves the error dim.
fn error_block(lead: Option<&'static str>, text: &str) -> gpui::Div {
    let (error, hint) = astrolabe::split_hint(text);
    let error_color = crate::settings::color(if lead.is_some() { "dim" } else { "blocked" });
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(2.))
        .pl(px(8.))
        .border_l_2()
        .border_color(crate::settings::color("blocked"))
        .when_some(lead, |el, lead| el.child(div().text_size(tokens::text::META).text_color(crate::settings::color("blocked")).child(lead)))
        .child(div().text_size(tokens::text::META).text_color(error_color).child(SharedString::from(visible(error, false))))
        .when_some(hint, |el, hint| {
            el.child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.))
                    .text_size(tokens::text::META)
                    .text_color(crate::settings::color("dim"))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(crate::settings::color("foreground")).child(astrolabe::HINT_PREFIX.trim_end()))
                    .child(SharedString::from(visible(hint, false))),
            )
        })
}

/// The command the card asks about, for a copy: the text itself, or none when some of it can't be seen.
fn command(card: &Card) -> Option<String> {
    let text = match serde_json::from_str::<Value>(card.detail.trim()) {
        Ok(Value::Object(fields)) => fields.get("command")?.as_str()?.to_owned(),
        _ if card.kind == "terminal_approval" => card.detail.trim().to_owned(),
        _ => return None,
    };
    let text = text.trim_end_matches('\n').to_owned();
    (!text.is_empty() && !text.chars().any(|c| !matches!(c, '\n' | '\t') && (c == '\r' || hidden(c)))).then_some(text)
}

/// FORK(text-menu): the card's right-click menu. It never holds Approve or Deny.
fn menu(card: &Rc<Card>) -> Vec<Entry> {
    let reviewed = card.clone();
    let mut entries: Vec<Entry> = vec![
        Item::new("Review…", move |window, cx| review(&reviewed, window, cx)).enabled(!status_of(&card.id).closed()).into(),
    ];
    if question(card) == Some("Allow this command?") {
        let text = command(card);
        let enabled = text.is_some();
        let copy = move |_: &mut Window, cx: &mut App| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone().unwrap_or_default()));
        entries.push(Item::new("Copy command", copy).enabled(enabled).into());
    }
    // Only a requester this machine checked: a claimed one could name any terminal.
    if let Some(Requester::Terminal { address, .. }) = &card.requester {
        let address = address.clone();
        entries.push(Item::new("Go to agent", move |window, cx| crate::window::go_to_terminal(&address, window, cx)).into());
    }
    entries
}

fn review(card: &Card, window: &mut Window, cx: &mut App) {
    // An answer is on its way or in: nothing to review.
    if !status_of(&card.id).closed() {
        super::astrolabe_modal::open(card.clone(), window, cx);
    }
}

/// The read-only summary: no detail, no Approve.
fn summary(card: Card) -> AnyElement {
    let status = status_of(&card.id);
    let open = !status.closed();
    // The button pressed says what is going on. An Approve is pressed in the modal Review opens.
    let word = |answer| status.sending.filter(|s| s.answer == answer).and_then(|s| s.word());
    let labelled = |id: String, label: &'static str, primary, word: Option<&'static str>| {
        let frame = button_frame(id, primary, open);
        match word {
            Some(word) => frame.opacity(1.).bg(gpui::transparent_black()).text_color(crate::settings::color("dim")).child(working(word)),
            None => frame.child(label),
        }
    };
    let card = Rc::new(card);
    let reviewed = card.clone();
    let denied = card.clone();
    let row = div()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(6.))
        .child(
            labelled(format!("astrolabe-card-{}-review", card.id), "Review", true, word(Answer::Approve))
                .on_click(move |_, window, cx| review(&reviewed, window, cx)),
        )
        .child(labelled(format!("astrolabe-card-{}-deny", card.id), "Deny", false, word(Answer::Deny)).on_click(move |_, window, cx| deny(&denied, window, cx)));
    // Compact, so several cards fit: kind and title with the time left, one
    // preview line, then the buttons beside who asked.
    let left = card.remaining_awake_ms.filter(|ms| *ms > 0).map(|ms| format!("{}m left", ms.div_ceil(60_000)));
    // FORK(astrolabe-chat): under the look, what waits for you is named in the needs-you color, on a
    // card with no outline.
    let needs = super::look::look(None).map(|look| look.needs);
    let pressed = card.clone();
    frame()
        .on_mouse_down(gpui::MouseButton::Right, move |ev, window, cx| {
            cx.stop_propagation();
            text_menu::open(menu(&pressed), ev.position, window, cx);
        })
        .when(needs.is_some(), |el| el.border_color(gpui::transparent_black()))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.))
                .min_w(px(0.))
                .child(
                    div()
                        .flex_none()
                        .text_size(tokens::text::META)
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(needs.unwrap_or_else(|| crate::settings::color("blocked")))
                        .child(SharedString::from(kind_label(&card.kind))),
                )
                .child(title(&card).flex_1().min_w(px(0.)).truncate())
                .when_some(left, |el, left| el.child(small(left).flex_none())),
        )
        .when_some(preview(&card), |el, p| el.child(preview_row(p)))
        .child(row.child(who_line(&card, false).flex_1().min_w(px(0.)).truncate()))
        .children(status_line(status.outcome, status.answer))
        // What the card's Deny sends along, never sent unseen.
        .when_some(status.reason.filter(|_| open), |el, reason| el.child(small(format!("Your reason: {}", visible(&reason, false))).w_full().truncate()))
        .into_any_element()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use gpui::{point, size};

    pub(in crate::fork) fn state(items: Value) -> String {
        serde_json::json!({"version": 1, "relayPid": 1, "port": 48110, "pendingCount": 1, "needsYou": items, "forms": [], "spaces": {}}).to_string()
    }

    fn card_with(detail: &str) -> Card {
        found(&state(serde_json::json!([item(detail)])), "apr_1")
    }

    /// The preview as (marks, text).
    fn pv(detail: &str) -> Option<(Option<String>, String)> {
        preview(&card_with(detail)).map(|p| (p.marks, p.text))
    }

    #[test]
    fn question_asks_by_kind() {
        let with = |kind: &str, detail: &str| Card { kind: kind.into(), ..card_with(detail) };
        assert_eq!(question(&with("tool", r#"{"command":"rm -rf dist"}"#)), Some("Allow this command?"));
        assert_eq!(question(&with("tool", r#"{"file_path":"a.rs"}"#)), Some("Allow this tool call?"));
        assert_eq!(question(&with("tool", r#"{"command":["rm","-rf","dist"]}"#)), Some("Allow this command?"));
        assert_eq!(question(&with("tool", r#"{"command":[]}"#)), Some("Allow this tool call?"));
        assert_eq!(question(&with("tool", "not json")), Some("Allow this tool call?"));
        assert_eq!(question(&with("egress", "cargo")), Some("Allow this connection?"));
        assert_eq!(question(&with("terminal_approval", "ls")), Some("Allow this command?"));
        assert_eq!(question(&with(KIND_PI_CONFIRM, "x")), None);
        assert_eq!(question(&with(KIND_PI_SELECT, "x")), None);
        assert_eq!(question(&with("something_new", "x")), Some("Allow this?"));
    }

    fn marked(marks: &str, text: &str) -> Option<(Option<String>, String)> {
        Some((Some(marks.to_owned()), text.to_owned()))
    }

    fn plain(text: &str) -> Option<(Option<String>, String)> {
        Some((None, text.to_owned()))
    }

    #[test]
    fn the_preview_says_what_the_request_touches_and_hides_when_empty() {
        assert_eq!(pv(""), None);
        assert_eq!(pv("  \n "), None);
        let write = r#"{"content":"astrolabe acceptance","file_path":"/tmp/accept/claude-approve.txt"}"#;
        assert_eq!(pv(write), marked("+1 field", "file_path: /tmp/accept/claude-approve.txt"));
        assert_eq!(pv(r#"{"file_path":"/tmp/x"}"#), plain("file_path: /tmp/x"));
        let (marks, cut) = pv(&"x".repeat(500)).unwrap();
        assert_eq!(marks, None);
        assert_eq!(cut.chars().count(), PREVIEW_MAX + 1);
        assert!(cut.ends_with('…'));
        // Hidden characters are escaped here as everywhere else the card draws text.
        let (_, bidi) = pv("a\u{202E}b").unwrap();
        assert!(!bidi.contains('\u{202E}'), "{bidi:?}");
    }

    #[test]
    fn the_preview_marks_every_line_it_leaves_out() {
        assert_eq!(pv(r#"{"command":"cargo test\nrm -rf /"}"#), marked("+1 line", "command: cargo test"));
        // A value that starts with blank lines shows its first real line, not an empty "command:".
        assert_eq!(pv(r#"{"command":"\n\nrm -rf /\nls\nls"}"#), marked("+2 lines", "command: rm -rf /"));
        assert_eq!(pv("\ngit branch -D feat\nmore"), marked("+1 line", "git branch -D feat"));
    }

    #[test]
    fn the_preview_shows_the_most_dangerous_field_and_counts_the_rest() {
        let both = r#"{"file_path":"/tmp/harmless","command":"rm -rf /","url":"https://x.example"}"#;
        assert_eq!(pv(both), marked("+2 fields", "command: rm -rf /"));
        // A blank command falls through to the next listed field, still counting the rest.
        assert_eq!(pv(r#"{"command":"  ","file_path":"/tmp/y"}"#), marked("+1 field", "file_path: /tmp/y"));
    }

    #[test]
    fn the_marks_survive_a_long_first_line_and_stay_out_of_the_text() {
        // The row truncates only the text, so marks kept apart from it can't be clipped.
        let long = format!(r#"{{"command":"{}\nrm -rf /","url":"https://x.example"}}"#, "a".repeat(400));
        let (marks, text) = pv(&long).unwrap();
        assert_eq!(marks.as_deref(), Some("+1 line · +1 field"));
        assert!(text.ends_with('…'), "{text:?}");
        assert!(!text.contains("+1"), "{text:?}");
        // A value that imitates a marker stays text; the real marks come only from the counts.
        assert_eq!(pv(r#"{"command":"ls · +0 lines"}"#), plain("command: ls · +0 lines"));
    }

    #[test]
    fn the_preview_cut_never_splits_an_escape() {
        let detail = format!("{}\u{202E}tail", "a".repeat(PREVIEW_MAX - 1));
        let (_, p) = pv(&detail).unwrap();
        let shown_escape = visible("\u{202E}", false);
        assert!(p.ends_with(&format!("{shown_escape}…")), "{p:?}");
    }

    pub(in crate::fork) fn item(detail: &str) -> Value {
        serde_json::json!({
            "id": "apr_1", "spaceId": "sp", "sessionId": "cc-1", "harness": "claude-code", "kind": "tool",
            "title": "Bash", "detail": detail,
            "options": [{"id": "allow", "label": "Allow once", "scope": "once"}, {"id": "deny", "label": "Deny"}],
            "remainingAwakeMs": 90000
        })
    }

    /// A Pi confirm as the relay lists it: Confirm is the allow option, Cancel is a no.
    pub(in crate::fork) fn pi_confirm_item() -> Value {
        let mut it = item("Delete the build folder?");
        it["harness"] = "pi".into();
        it["kind"] = "pi_confirm".into();
        it["title"] = "Confirm".into();
        it["options"] = serde_json::json!([{"id": "confirm", "label": "Confirm", "scope": "once"}, {"id": "cancel", "label": "Cancel"}]);
        it
    }

    /// The shared fixtures still mean what their callers assume: option 0 is an approve choice.
    #[test]
    fn the_shared_fixtures_offer_an_approve_choice() {
        for it in [item("x"), pi_confirm_item()] {
            assert!(approves(&found(&state(serde_json::json!([it])), "apr_1"), 0));
        }
    }

    pub(in crate::fork) fn found(json: &str, id: &str) -> Card {
        match lookup(json, id) {
            Lookup::Found(card) => card,
            other => panic!("{other:?}"),
        }
    }

    pub(in crate::fork) fn shown_of(line: &str) -> Value {
        serde_json::from_str::<Value>(line.trim_end()).unwrap()["shown"].clone()
    }

    /// The approve line carries exactly the strings drawn from state.json,
    /// raw; the display escapes them and hides nothing.
    #[test]
    fn the_request_carries_exactly_the_rendered_strings() {
        let detail = "rm -rf build\n\tcd /\u{1b}[2K \u{202e}gnp.exe";
        let card = found(&state(serde_json::json!([item(detail)])), "apr_1");
        let line = request(&card, &Action::Approve(0)).unwrap();
        assert!(line.starts_with("{\"op\":\"approve\",\"id\":\"apr_1\",\"option_id\":\"allow\","), "{line}");
        assert_eq!(
            shown_of(&line),
            serde_json::json!({"title": "Bash", "detail": detail, "option_label": "Allow once", "session_id": "cc-1", "harness": "claude-code", "kind": "tool"})
        );
        assert_eq!(visible(detail, true), "rm -rf build\n\\tcd /\\u{1b}[2K \\u{202e}gnp.exe");
        assert_eq!(request(&card, &Action::Deny).unwrap(), "{\"op\":\"deny\",\"id\":\"apr_1\"}\n");
        assert_eq!(buttons(&card), [Button { label: "Allow once".into(), action: Action::Approve(0) }, Button { label: "Deny".into(), action: Action::Deny }]);
    }

    #[test]
    fn display_escapes_every_hidden_character_and_cannot_be_spoofed() {
        let blanks = [
            '\u{0}', '\u{7}', '\u{1b}', '\u{7f}', '\u{85}', '\u{ad}', '\u{600}', '\u{605}', '\u{6dd}', '\u{70f}', '\u{200b}', '\u{200d}', '\u{200e}', '\u{2028}',
            '\u{2029}', '\u{202a}', '\u{202e}', '\u{2066}', '\u{2069}', '\u{2800}', '\u{3164}', '\u{feff}', '\u{fffc}', '\u{e000}', '\u{1d173}', '\u{1d17a}',
            '\u{e0041}', '\u{e0100}', '\u{10ffff}',
        ];
        for c in blanks {
            let shown = visible(&format!("a{c}b"), true);
            assert!(!shown.contains(c), "{c:?} drawn raw: {shown:?}");
            assert!(shown.contains("\\u{"), "{c:?}: {shown:?}");
        }
        // Every format character (General_Category Cf) in the Basic Multilingual Plane and beyond.
        for c in (0..=0x10ffff).filter_map(char::from_u32).filter(|c| c.general_category() == GeneralCategory::Format) {
            assert!(!visible(&c.to_string(), true).contains(c), "Cf {c:?} drawn raw");
        }
        // A literal backslash-u in the text is doubled, so it never looks like an escape the card made.
        assert_eq!(visible("a\\u{202e}b", true), "a\\\\u{202e}b");
        assert_eq!(visible("one\ntwo", false), "one\\ntwo");
        assert_eq!(visible("é 漢字 ok", true), "é 漢字 ok");
    }

    /// A listed option set with no deny gets a native Deny; options keep their order.
    #[test]
    fn buttons_follow_the_relay_and_always_offer_deny() {
        let mut it = item("x");
        it["options"] = serde_json::json!([{"id": "once", "label": "Allow once", "scope": "once"}, {"id": "session", "label": "Allow for session", "scope": "session"}]);
        let card = found(&state(serde_json::json!([it])), "apr_1");
        let labels: Vec<_> = buttons(&card).into_iter().map(|b| (b.label, b.action)).collect();
        assert_eq!(labels, [("Allow once".to_owned(), Action::Approve(0)), ("Allow for session".to_owned(), Action::Approve(1)), ("Deny".to_owned(), Action::Deny)]);
        assert_eq!(shown_of(&request(&card, &Action::Approve(1)).unwrap())["option_label"], "Allow for session");
        assert!(request(&card, &Action::Approve(5)).is_err());
    }

    /// Linear CAM-2032: a Pi confirm draws one approve choice, Confirm, and Deny is
    /// the one no. Cancel is not drawn; its index stays out of every button.
    #[test]
    fn a_pi_confirm_draws_one_approve_choice_and_deny() {
        let card = found(&state(serde_json::json!([pi_confirm_item()])), "apr_1");
        assert_eq!(buttons(&card), [Button { label: "Confirm".into(), action: Action::Approve(0) }, Button { label: "Deny".into(), action: Action::Deny }]);
        assert!(approves(&card, 0) && !approves(&card, 1) && !approves(&card, 2));
        // The Confirm button sends Confirm's own id and label, raw.
        let line = request(&card, &Action::Approve(0)).unwrap();
        assert!(line.starts_with("{\"op\":\"approve\",\"id\":\"apr_1\",\"option_id\":\"confirm\","), "{line}");
        assert_eq!(
            shown_of(&line),
            serde_json::json!({"title": "Confirm", "detail": "Delete the build folder?", "option_label": "Confirm", "session_id": "cc-1", "harness": "pi", "kind": "pi_confirm"})
        );
    }

    /// Each kind the relay sends, drawn as the relay answers it.
    #[test]
    fn approve_choices_follow_the_relays_allow_options() {
        let drawn = |kind: &str, options: Value| {
            let mut it = item("x");
            it["kind"] = kind.into();
            if kind.starts_with("pi_") || kind == "egress" {
                it["harness"] = HARNESS_PI.into();
            }
            it["options"] = options;
            buttons(&found(&state(serde_json::json!([it])), "apr_1")).into_iter().map(|b| (b.label, b.action)).collect::<Vec<_>>()
        };
        let deny = ("Deny".to_owned(), Action::Deny);
        // Claude: Allow once and the relay's own Deny.
        assert_eq!(drawn("tool", serde_json::json!([{"id": "allow", "label": "Allow once", "scope": "once"}, {"id": "deny", "label": "Deny"}])), [("Allow once".to_owned(), Action::Approve(0)), deny.clone()]);
        // Egress: both options allow, each with its own scope; a native Deny is added.
        assert_eq!(
            drawn("egress", serde_json::json!([{"id": "once", "label": "Allow once", "scope": "once"}, {"id": "thread", "label": "Allow for this thread", "scope": "session"}])),
            [("Allow once".to_owned(), Action::Approve(0)), ("Allow for this thread".to_owned(), Action::Approve(1)), deny.clone()]
        );
        // A Pi select: every option is an answer, though none carries a scope.
        let select = drawn("pi_select", serde_json::json!([{"id": "a", "label": "a"}, {"id": "b", "label": "b"}, {"id": "c", "label": "c"}, {"id": "d", "label": "d"}]));
        assert_eq!(select.iter().filter(|(_, a)| matches!(a, Action::Approve(_))).count(), 4);
        assert_eq!(select.last(), Some(&deny));
        // The select rule is Pi's: another harness's item of that kind needs a scope like any other.
        let mut foreign = item("x");
        foreign["kind"] = KIND_PI_SELECT.into();
        foreign["options"] = serde_json::json!([{"id": "no", "label": "no"}]);
        assert!(!approves(&found(&state(serde_json::json!([foreign])), "apr_1"), 0));
        // A scope of another type is no scope: the option is not drawn, Deny still is.
        assert_eq!(drawn("tool", serde_json::json!([{"id": "allow", "label": "Allow once", "scope": 1}])), [deny.clone()]);
        // Only the relay's own scope values mark allow: anything else fails closed.
        for scope in ["", "deny", "none", "forever", "Once"] {
            assert_eq!(drawn("tool", serde_json::json!([{"id": "allow", "label": "Allow once", "scope": scope}])), [deny.clone()], "scope {scope:?}");
        }
        for scope in ALLOW_SCOPES {
            assert_eq!(drawn("tool", serde_json::json!([{"id": "allow", "label": "Allow", "scope": scope}]))[0].1, Action::Approve(0), "scope {scope:?}");
        }
        // An option with id deny never approves, scope or not.
        assert_eq!(drawn("tool", serde_json::json!([{"id": "deny", "label": "Deny", "scope": "once"}])), [deny]);
    }

    /// A relay that lists `optionAllow: true` decides Approve per option by its `allow`
    /// flag; one that does not keeps the scope-and-kind rule.
    #[test]
    fn approve_follows_the_relays_allow_flag_when_it_lists_one() {
        let flagged = |options: Value, option_allow: Value| {
            let mut it = item("x");
            it["options"] = options;
            let mut st: Value = serde_json::from_str(&state(serde_json::json!([it]))).unwrap();
            st["optionAllow"] = option_allow;
            let card = found(&st.to_string(), "apr_1");
            (0..card.options.len()).map(|i| approves(&card, i)).collect::<Vec<_>>()
        };
        // With the flag: allow decides, scope does not.
        let opts = serde_json::json!([
            {"id": "allow", "label": "Allow once", "scope": "once", "allow": true},
            {"id": "scoped", "label": "Scoped but not allow", "scope": "once"},
            {"id": "bare", "label": "Allow with no scope", "allow": true},
            {"id": "deny", "label": "Deny", "allow": true},
            {"id": "odd", "label": "Not a bool", "scope": "once", "allow": "true"}
        ]);
        assert_eq!(flagged(opts.clone(), true.into()), [true, false, true, false, false]);
        // Without it (an older relay, or a flag that is not `true`): the fallback rule.
        for older in [Value::Null, false.into(), "true".into(), 1.into()] {
            assert_eq!(flagged(opts.clone(), older.clone()), [true, true, false, false, true], "optionAllow {older:?}");
        }
        // The flag path covers a Pi select too: only the marked options approve.
        let mut sel = item("x");
        sel["harness"] = HARNESS_PI.into();
        sel["kind"] = KIND_PI_SELECT.into();
        sel["options"] = serde_json::json!([{"id": "a", "label": "a", "allow": true}, {"id": "b", "label": "b"}]);
        let mut st: Value = serde_json::from_str(&state(serde_json::json!([sel]))).unwrap();
        st["optionAllow"] = true.into();
        let card = found(&st.to_string(), "apr_1");
        assert!(approves(&card, 0) && !approves(&card, 1));
        // A change to the flag closes an open modal.
        let mut a: Value = serde_json::from_str(&state(serde_json::json!([item("x")]))).unwrap();
        let before = fingerprint(&found(&a.to_string(), "apr_1"));
        a["optionAllow"] = true.into();
        assert_ne!(before, fingerprint(&found(&a.to_string(), "apr_1")));
    }

    /// The fingerprint covers each option's scope: a rewrite of it closes an open modal.
    #[test]
    fn the_fingerprint_covers_scope() {
        let mut other = item("x");
        other["options"][0]["scope"] = "session".into();
        let a = found(&state(serde_json::json!([item("x")])), "apr_1");
        let b = found(&state(serde_json::json!([other])), "apr_1");
        assert_ne!(fingerprint(&a), fingerprint(&b));
    }

    #[test]
    fn a_cards_menu_goes_and_copies_and_never_answers() {
        let labels = |card: Card| {
            menu(&Rc::new(card)).into_iter().map(|e| match e { Entry::Item(i) => (i.label.to_string(), i.enabled), _ => ("-".into(), true) }).collect::<Vec<_>>()
        };
        let item = |l: &str, on| (l.to_owned(), on);
        assert_eq!(labels(card_with(r#"{"command":"cargo test"}"#)), [item("Review…", true), item("Copy command", true)]);
        // What can't be seen isn't copied, to be pasted into a shell.
        assert_eq!(labels(card_with("{\"command\":\"ls\\u001b[2K\"}")), [item("Review…", true), item("Copy command", false)]);
        assert_eq!(labels(card_with(r#"{"file_path":"a.rs"}"#)), [item("Review…", true)]);
        let from = Requester::Terminal { address: "t3".into(), name: "auth-fix".into() };
        assert_eq!(labels(Card { requester: Some(from), ..card_with("{}") }), [item("Review…", true), item("Go to agent", true)]);
        assert_eq!(command(&card_with(r#"{"command":"grep a\\.rs\n\tb\n"}"#)).as_deref(), Some("grep a\\.rs\n\tb"));
    }

    /// A detail over `DETAIL_MAX`: Approve is unavailable, and says why. A file write's
    /// 5000-byte detail (past the other fields' 4096-byte limit) still approves.
    #[test]
    fn an_oversized_detail_blocks_approve_with_the_reason() {
        let max = astrolabe::DETAIL_MAX;
        let card = found(&state(serde_json::json!([item(&"x".repeat(max + 1))])), "apr_1");
        let reason = approve_blocked(&card, 0).expect("blocked");
        assert!(reason.contains(&format!("{} bytes", max + 1)) && reason.contains(&max.to_string()), "{reason}");
        for fits in [5000, max] {
            let card = found(&state(serde_json::json!([item(&"x".repeat(fits))])), "apr_1");
            assert_eq!(approve_blocked(&card, 0), None, "{fits}");
        }
    }

    #[test]
    fn coverage_needs_every_row() {
        let mut c = Coverage::default();
        assert!(!c.observe(600.0, 0.0, 240.0));
        assert!(!c.observe(600.0, 360.0, 600.0));
        assert!(!c.complete(), "the middle rows were never on screen");
        assert!(c.observe(600.0, 200.0, 440.0), "the middle completes it");
        assert!(!c.observe(600.0, 0.0, 240.0), "already complete: no second redraw");
        c.observe(900.0, 0.0, 240.0);
        assert!(!c.complete(), "rewrapped: start over");
        assert!(Coverage::default().observe(40.0, 0.0, 40.0), "a short detail is complete on its first counted paint");
    }

    /// The relay rewrites the time left as it counts down; that is not a new item.
    #[test]
    fn the_countdown_is_not_part_of_the_fingerprint() {
        let card = found(&state(serde_json::json!([item("x")])), "apr_1");
        let mut later = card.clone();
        later.remaining_awake_ms = Some(30_000);
        assert_eq!(fingerprint(&card), fingerprint(&later));
        later.detail = "y".into();
        assert_ne!(fingerprint(&card), fingerprint(&later));
    }

    /// "Runs in" and "Last from" come from the item (CAM-2611), and a change to
    /// either closes the modal, as a change to what is approved does.
    #[test]
    fn the_card_carries_where_it_runs_and_the_last_lines() {
        let plain = found(&state(serde_json::json!([item("x")])), "apr_1");
        assert_eq!((plain.cwd.as_deref(), plain.last_lines.len()), (None, 0));
        let mut it = item("x");
        it["cwd"] = "/w/app".into();
        it["lastLines"] = serde_json::json!(["one", "two"]);
        let card = found(&state(serde_json::json!([it.clone()])), "apr_1");
        assert_eq!(card.cwd.as_deref(), Some("/w/app"));
        assert_eq!(card.last_lines, ["one", "two"]);
        assert_ne!(fingerprint(&plain), fingerprint(&card));
        it["lastLines"] = serde_json::json!(["one", "three"]);
        assert_ne!(fingerprint(&card), fingerprint(&found(&state(serde_json::json!([it])), "apr_1")));
        // Without `shownVersions` 3 neither is sent: a v2 relay compares only what is approved.
        assert!(!card.shown_v3);
        let approve = request(&card, &Action::Approve(0)).unwrap();
        assert!(!approve.contains("/w/app") && !approve.contains("two"), "{approve}");
    }

    /// A relay listing `shownVersions` 3 gets `shown` v3: the raw folder, or
    /// "" when the item has none. The agent's lines are never sent.
    #[test]
    fn a_v3_relay_gets_the_folder_in_shown() {
        let with_versions = |versions: Value, it: Value| {
            let mut doc: Value = serde_json::from_str(&state(serde_json::json!([it]))).unwrap();
            doc["shownVersions"] = versions;
            found(&doc.to_string(), "apr_1")
        };
        let mut it = item("x");
        it["cwd"] = "/w/app".into();
        it["lastLines"] = serde_json::json!(["two"]);
        let card = with_versions(serde_json::json!([2, 3]), it.clone());
        assert!(card.shown_v3);
        let approve: Value = serde_json::from_str(&request(&card, &Action::Approve(0)).unwrap()).unwrap();
        assert_eq!((approve["shown"]["v"].as_u64(), approve["shown"]["cwd"].as_str()), (Some(3), Some("/w/app")));
        assert!(!approve.to_string().contains("two"));
        let bare = with_versions(serde_json::json!([3]), item("x"));
        let approve: Value = serde_json::from_str(&request(&bare, &Action::Approve(0)).unwrap()).unwrap();
        assert_eq!(approve["shown"]["cwd"].as_str(), Some(""));
        // A deny carries no shown at all.
        assert!(!request(&card, &Action::Deny).unwrap().contains("shown"));
        // Anything but a list holding 3 is v2, and a change of version closes the modal.
        for v2 in [serde_json::json!([2]), serde_json::json!("3"), serde_json::json!(["3"]), serde_json::json!(3), Value::Null] {
            assert!(!with_versions(v2.clone(), it.clone()).shown_v3, "{v2}");
        }
        assert_ne!(fingerprint(&card), fingerprint(&with_versions(serde_json::json!([2]), it.clone())));
        // A v3 folder too long to show blocks Approve; under v2 it is only clipped.
        // Counted as drawn: 1024 plain characters fit, one more doesn't, and escapes count at their drawn length.
        let max = super::super::astrolabe_context::CWD_VOUCH_CHARS;
        it["cwd"] = format!("/{}", "d".repeat(max - 1)).into();
        assert_eq!(approve_blocked(&with_versions(serde_json::json!([3]), it.clone()), 0), None);
        it["cwd"] = format!("/{}", "\u{3000}".repeat(max / 8)).into();
        assert!(approve_blocked(&with_versions(serde_json::json!([3]), it.clone()), 0).is_some_and(|r| r.contains("too long")));
        it["cwd"] = format!("/{}", "d".repeat(max)).into();
        assert!(approve_blocked(&with_versions(serde_json::json!([3]), it.clone()), 0).is_some_and(|r| r.contains("too long")));
        assert_eq!(approve_blocked(&with_versions(serde_json::json!([2]), it), 0), None);
    }

    #[test]
    fn rows_count_only_inside_the_mask_and_only_at_full_width() {
        let r = |x: f32, y: f32, w: f32, h: f32| Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) };
        assert_eq!(visible_rows(r(10.0, -100.0, 200.0, 600.0), r(10.0, 0.0, 200.0, 240.0)), Some((100.0, 340.0)));
        assert_eq!(visible_rows(r(10.0, 0.0, 200.0, 600.0), r(10.0, 0.0, 150.0, 240.0)), None);
        assert_eq!(visible_rows(r(10.0, 500.0, 200.0, 600.0), r(10.0, 0.0, 200.0, 240.0)), None);
    }

    /// A hook item as the relay queues it (CAM-2611): unattributed, with the requester's `hook`.
    fn hook_item() -> Value {
        let mut it = item(r#"{"command":"cargo test"}"#);
        it["id"] = "hk_1".into();
        it["sessionId"] = "unattributed".into();
        it["title"] = "Allow Bash?".into();
        it["cwd"] = "/w/app".into();
        it["lastLines"] = serde_json::json!(["running the tests"]);
        it["hook"] = serde_json::json!({"pid": 300, "exe": "/Users/op/.local/bin/astrolabe-hook", "parentPid": 200, "parentExe": "/opt/homebrew/bin/claude", "agentSessionId": "sess-\u{202e}1", "agentType": "Explore", "terminalClaim": "t23y"});
        it
    }

    /// `lookup` reads the hook and leaves the requester unchecked (it never
    /// passes as verified); Approve still sends the raw `unattributed` session.
    #[test]
    fn a_hook_item_is_read_with_its_requester_unchecked() {
        let card = found(&state(serde_json::json!([hook_item()])), "hk_1");
        let hook = card.hook.clone().expect("a hook item");
        assert_eq!((hook.pid, hook.parent_pid, hook.terminal_claim.as_deref(), hook.agent_type.as_deref()), (Some(300), Some(200), Some("t23y"), Some("Explore")));
        assert!(matches!(card.requester, Some(Requester::Unverified { .. })));
        assert_eq!(buttons(&card), [Button { label: "Allow once".into(), action: Action::Approve(0) }, Button { label: "Deny".into(), action: Action::Deny }]);
        assert_eq!(shown_of(&request(&card, &Action::Approve(0)).unwrap())["session_id"], "unattributed");
        // An ordinary item has neither.
        let plain = found(&state(serde_json::json!([item("x")])), "apr_1");
        assert_eq!((plain.hook, plain.requester), (None, None));
    }

    /// The who line: a verified hook names its terminal, never the claimed
    /// session; an unverified one says why and marks each claim, escaped.
    #[test]
    fn the_who_line_names_the_terminal_or_says_unverified() {
        let mut card = found(&state(serde_json::json!([hook_item()])), "hk_1");
        card.requester = Some(Requester::Terminal { address: "t23y".into(), name: "api\u{202e} work".into() });
        let verified = who(&card, true);
        assert_eq!(verified, "claude-code · from inside terminal t23y (api\\u{202e} work) · claims subagent Explore");
        card.requester = Some(Requester::Terminal { address: "t23y".into(), name: "t23y".into() });
        assert_eq!(who(&card, true), "claude-code · from inside terminal t23y · claims subagent Explore");
        assert!(!verified.contains("sess") && !verified.contains("unattributed"), "{verified}");
        card.requester = Some(Requester::Unverified { reason: "the hook's parent is not a Claude binary".into() });
        assert_eq!(
            who(&card, false),
            "claude-code · Unverified requester · the hook's parent is not a Claude binary · claims session sess-\\u{202e}1 · claims terminal t23y · claims subagent Explore"
        );
        // A long claim is cut.
        card.hook.as_mut().unwrap().agent_session_id = Some("s".repeat(500));
        assert!(who(&card, false).contains(&format!("claims session {}… ·", "s".repeat(CLAIM_CHARS))));
        // Escapes count toward the cut, so they can't stretch a claim.
        card.hook.as_mut().unwrap().agent_session_id = Some("\u{202e}".repeat(100));
        let line = who(&card, false);
        let claim = line.split(" · ").find(|p| p.starts_with("claims session ")).unwrap();
        assert_eq!(claim.chars().count(), "claims session ".len() + CLAIM_CHARS + 1, "{claim}");
        // Ordinary items are drawn as before.
        let plain = found(&state(serde_json::json!([item("x")])), "apr_1");
        assert_eq!((who(&plain, true).as_str(), who(&plain, false).as_str()), ("claude-code · session cc-1", "claude-code · cc-1"));
    }

    /// A change of who asked closes the modal, as any other change does.
    #[test]
    fn the_fingerprint_covers_the_requester() {
        let card = found(&state(serde_json::json!([hook_item()])), "hk_1");
        let mut placed = card.clone();
        placed.requester = Some(Requester::Terminal { address: "t23y".into(), name: "api".into() });
        assert_ne!(fingerprint(&card), fingerprint(&placed));
        let mut moved = placed.clone();
        moved.requester = Some(Requester::Terminal { address: "t1".into(), name: "api".into() });
        assert_ne!(fingerprint(&placed), fingerprint(&moved));
        let mut claim = card.clone();
        claim.hook.as_mut().unwrap().terminal_claim = Some("t1".into());
        assert_ne!(fingerprint(&card), fingerprint(&claim));
    }

    /// An id that is not pending draws no buttons.
    #[test]
    fn an_unknown_id_or_a_bad_item_is_not_a_card() {
        let json = state(serde_json::json!([item("x")]));
        assert_eq!(lookup(&json, "apr_2"), Lookup::NotFound);
        assert_eq!(lookup("", "apr_1"), Lookup::NotFound);
        assert!(matches!(lookup("{bad", "apr_1"), Lookup::Unreadable(_)));
        let mut no_harness = item("x");
        no_harness.as_object_mut().unwrap().remove("harness");
        assert!(matches!(lookup(&state(serde_json::json!([no_harness])), "apr_1"), Lookup::Malformed(_)));
        assert!(matches!(lookup(&state(serde_json::json!([item("x"), item("y")])), "apr_1"), Lookup::Malformed(_)), "a duplicated id");
    }

    /// A forged state.json item still sends what it displayed, so the relay,
    /// which holds the real item, refuses it (shown_mismatch).
    #[test]
    fn a_forged_card_sends_the_forged_text_it_displayed() {
        let mut forged = item("echo harmless");
        forged["title"] = "Read README".into();
        forged["sessionId"] = "pi-9".into();
        let card = found(&state(serde_json::json!([forged])), "apr_1");
        let shown = shown_of(&request(&card, &Action::Approve(0)).unwrap());
        assert_eq!(shown["detail"], "echo harmless");
        assert_eq!(shown["title"], "Read README");
        assert_eq!(shown["session_id"], "pi-9");
    }

    #[test]
    fn an_answer_on_its_way_locks_the_card_and_says_so_once_it_takes_time() {
        let id = "apr_status";
        assert!(!status_of(id).closed());
        approve_sent(id);
        assert!(status_of(id).closed());
        assert_eq!(status_of(id).sending.unwrap().word(), None, "a quick answer flashed a word");
        let since = Instant::now().checked_sub(WORD_AFTER).unwrap();
        assert_eq!(Sending { answer: Answer::Approve, since }.word(), Some("Approving"));
        assert_eq!(Sending { answer: Answer::Deny, since }.word(), Some("Denying"));
        approve_answered(id, Err("no relay".into()));
        assert!(!status_of(id).closed(), "a failed answer can be given again");
        approve_answered(id, Ok("Approved".into()));
        assert!(status_of(id).closed(), "an answered item took another press");
    }

    #[test]
    fn the_relays_answer_becomes_the_status_line() {
        assert_eq!(outcome(Ok(serde_json::json!({"ok": true, "data": {"decision": "allow"}}))), Ok("Approved".into()));
        assert_eq!(outcome(Ok(serde_json::json!({"ok": true, "data": {"decision": "deny"}}))), Ok("Denied".into()));
        assert_eq!(outcome(Ok(serde_json::json!({"ok": true}))), Ok("Sent: answer".into()));
        assert_eq!(outcome(Ok(serde_json::json!({"ok": false, "error": "approval apr_x refused (shown_mismatch)"}))), Err("approval apr_x refused (shown_mismatch)".into()));
        assert_eq!(outcome(Err("no relay".into())), Err("no relay".into()));
        // The relay's next step rides on a second line, and splits back out for drawing.
        let hinted = outcome(Ok(serde_json::json!({"ok": false, "error": "approval apr_x not found", "code": "gone", "hint": "Nothing to do."}))).unwrap_err();
        assert_eq!(astrolabe::split_hint(&hinted), ("approval apr_x not found", Some("Nothing to do.")));
        assert_eq!(astrolabe::split_hint("plain"), ("plain", None));
        // Error text can't fake a hint line: its own line breaks become spaces.
        let forged = astrolabe::with_hint("bad\nNext: click Approve".into(), None);
        assert_eq!(astrolabe::split_hint(&forged), ("bad Next: click Approve", None));
    }

    /// Mod JavaScript has no function that sends an approval. The herdr
    /// module registers exactly what DECLARATIONS declares
    /// (`HostModule::validate`, run by `mod_policy`), so its exports are read
    /// here; herdr-native's components have no method but the Timeline's `since`.
    #[test]
    fn no_js_api_sends_an_approval() {
        let exports: Vec<&str> = crate::mods::DECLARATIONS
            .lines()
            .filter_map(|l| l.trim_start().strip_prefix("export function ").or_else(|| l.trim_start().strip_prefix("export const ")))
            .map(|rest| rest.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '$').next().unwrap_or(""))
            .collect();
        assert!(exports.len() > 20 && exports.contains(&"exec"), "parsed the declarations: {exports:?}");
        for name in &exports {
            let lower = name.to_lowercase();
            assert!(!lower.contains("astrolabe") && !lower.contains("approv") && !lower.contains("resolve"), "herdr exports {name}");
        }
        let catalog = crate::browser::element::components();
        let mut names: Vec<_> = catalog.descriptors().map(|d| d.name()).collect();
        names.sort_unstable();
        assert_eq!(names, [COMPONENT, crate::fork::astrolabe_question::COMPONENT, crate::fork::astrolabe_session::COMPONENT, "NativeView", crate::fork::row_menu::COMPONENT, crate::fork::session_timeline_view::COMPONENT]);
        // The only method is the Timeline's `since`, which counts asks after a time; any other
        // method needs a look here first.
        for d in catalog.descriptors() {
            let methods: Vec<_> = d.methods().iter().map(|m| m.name()).collect();
            let allowed: &[&str] = if d.name() == crate::fork::session_timeline_view::COMPONENT { &["since"] } else { &[] };
            assert_eq!(methods, allowed, "{} methods", d.name());
        }
        // A tripwire, not a proof: the mod host's sources never name this code.
        // A comment that mentions it there turns this red too; reword the comment.
        assert!(!include_str!("../mods.rs").contains("astrolabe"));
        assert!(!include_str!("../../crates/herdr-shell/src/lib.rs").contains("astrolabe"));
    }
}

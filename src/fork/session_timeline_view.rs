//! FORK(session-timeline): the Timeline pane's list, `sessionTimeline(path, offset)` in
//! `herdr-native`. The `astrolabe-timeline` mod draws the pane's header and passes the
//! transcript path from the agent terminal's `transcript_path` label; this view reads
//! the transcript in Rust ([`super::session_timeline::Reader`]), so a transcript of any
//! size never passes through mod JavaScript.
//!
//! The view polls every [`POLL`] on a background thread, and again at once while a
//! long backlog remains. It stops reading while nothing draws it (it asks for a redraw
//! each tick instead, which only a shown view gets), so a closed pane's retained view
//! costs a timer and nothing else. New rows scroll into view when the list was at its end.
//!
//! A recap: `.since(atMs)` and children pin a card above the list. Herdr draws the card's
//! frame and its "Recap · HH:MM" line with how many asks came after `atMs`; the children
//! (the recap's text, drawn by the mod) are its body. That line is its own small view that
//! redraws whenever the list's view does, so the count follows new asks without a mod draw.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use gpui::{AnyElement, Context, Entity, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window, WindowId, div, prelude::*, px};
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload,
    ComponentRegistry, ConstructorDescriptor, MaterializeRequest, MethodDescriptor, RegistryError,
};

use super::session_timeline::{Ask, Entry, Made, MadeKind, Reader, Timeline, transcript_from_label};
use super::tokens;

/// The constructor a mod imports from `herdr-native`.
pub const CONSTRUCTOR: &str = "sessionTimeline";
/// The registered component's name.
pub const COMPONENT: &str = "SessionTimeline";

/// How often a shown timeline reads new bytes.
const POLL: Duration = Duration::from_secs(2);
/// A view nobody drew for this long stops polling until it is drawn again.
const IDLE: Duration = Duration::from_secs(10);
/// Most retained views per window; the least recently drawn goes first.
const MAX_VIEWS: usize = 16;

thread_local! {
    /// Views by window and transcript, so a mod re-render keeps the reader's place and scroll.
    static VIEWS: RefCell<HashMap<(WindowId, PathBuf), Entity<TimelineView>>> = RefCell::default();
    /// One close hook per window, which drops that window's views.
    static CLOSE_HOOKS: RefCell<HashMap<WindowId, Subscription>> = RefCell::default();
}

/// Registers `sessionTimeline(path, offset)` in `herdr-native`'s catalog (`src/browser/element.rs`).
pub fn register(registry: &mut ComponentRegistry) -> Result<(), RegistryError> {
    registry.register(
        ComponentDescriptor::new(COMPONENT, Arc::new(Materializer))
            .with_constructors(vec![ConstructorDescriptor::new(
                CONSTRUCTOR,
                vec![ArgumentDescriptor::new("path", ArgumentSchema::String), ArgumentDescriptor::new("offset", ArgumentSchema::Number)],
                payload,
            )])
            .with_methods(vec![
                MethodDescriptor::new("since", vec![ArgumentDescriptor::new("atMs", ArgumentSchema::Number)], since_payload)
                    .with_documentation(
                        "Pins a recap card above the list: Herdr draws \"Recap · HH:MM\" for `atMs` (ms since the epoch) \
                         and how many asks came after it; the element's children are the card's body.",
                    ),
            ])
            .with_documentation(
                "A Claude Code session's timeline, drawn by Herdr: `sessionTimeline(path, offset)`. `path` is the transcript \
                 (an absolute `.../projects/<folder>/<uuid>.jsonl`, as the terminal's `transcript_path` label gives it; anything \
                 else draws a note), `offset` the minutes to add to UTC for shown times (`-new Date().getTimezoneOffset()`). \
                 One row per message the person typed or another session sent, compactions, and the pull requests and issues \
                 each row created. No transcript text passes through the mod.",
            ),
    )?;
    Ok(())
}

struct Args {
    path: String,
    offset_min: i64,
}

/// A recap's time, in ms since the epoch.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Since(i64);

fn since_payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        [ComponentArgument::Number(at)] if at.is_finite() && *at >= 0.0 && *at < 1e15 => Ok(ComponentPayload::new(Since(at.round() as i64))),
        _ => Err("since(atMs): atMs is a time in ms since the epoch".into()),
    }
}

fn payload(args: &[ComponentArgument]) -> Result<ComponentPayload, String> {
    match args {
        [ComponentArgument::String(path), ComponentArgument::Number(offset)] if offset.is_finite() => {
            Ok(ComponentPayload::new(Args { path: path.clone(), offset_min: (offset.round() as i64).clamp(-14 * 60, 14 * 60) }))
        }
        _ => Err("sessionTimeline(path, offset): path is a transcript path string, offset minutes from UTC".into()),
    }
}

struct Materializer;

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let args = request.payload().downcast_ref::<Args>().ok_or_else(|| anyhow::anyhow!("sessionTimeline: no arguments"))?;
        let (label, offset_min) = (args.path.clone(), args.offset_min);
        let since = request.methods().filter(|m| m.name() == "since").filter_map(|m| m.payload().downcast_ref::<Since>().copied()).last();
        let _ = request.take_style();
        let body = request.take_children()?;
        let Some(path) = transcript_from_label(&label) else {
            let note = if label.trim().is_empty() { "No transcript for this agent yet." } else { "That isn't a Claude Code transcript path." };
            return Ok(note_element(note));
        };
        request.with_window_app(|window, cx| {
            let key = (window.window_handle().window_id(), path.clone());
            if let Some(view) = VIEWS.with_borrow(|map| map.get(&key).cloned()) {
                view.update(cx, |v, cx| {
                    if v.offset_min != offset_min {
                        v.offset_min = offset_min;
                        cx.notify();
                    }
                });
                return Ok(with_recap(view, since, body, cx));
            }
            let window_id = key.0;
            if CLOSE_HOOKS.with_borrow(|hooks| !hooks.contains_key(&window_id)) {
                let hook = cx.on_window_closed(move |cx, closed| {
                    if closed == window_id {
                        evict_window(closed);
                        cx.defer(move |_| CLOSE_HOOKS.with_borrow_mut(|hooks| drop(hooks.remove(&closed))));
                    }
                });
                CLOSE_HOOKS.with_borrow_mut(|hooks| hooks.insert(window_id, hook));
            }
            let view = cx.new(|cx| TimelineView::new(path, offset_min, window, cx));
            VIEWS.with_borrow_mut(|map| {
                if map.keys().filter(|(w, _)| *w == key.0).count() >= MAX_VIEWS {
                    let oldest = map
                        .iter()
                        .filter(|((w, _), _)| *w == key.0)
                        .min_by_key(|(_, v)| v.read(cx).drawn)
                        .map(|(k, _)| k.clone());
                    if let Some(oldest) = oldest {
                        map.remove(&oldest);
                    }
                }
                map.insert(key, view.clone());
            });
            Ok(with_recap(view, since, body, cx))
        })
    }
}

/// The list, with the recap card pinned above it when the mod gave one.
fn with_recap(view: Entity<TimelineView>, since: Option<Since>, body: Vec<AnyElement>, cx: &mut gpui::App) -> AnyElement {
    let Some(Since(at)) = since else {
        return view.into_any_element();
    };
    // One head per list view, kept on it so it lives and goes with the view.
    let head = match view.read(cx).head.clone() {
        Some(head) => {
            head.update(cx, |h, cx| {
                if h.at != at {
                    h.at = at;
                    cx.notify();
                }
            });
            head
        }
        None => {
            let list = view.clone();
            let head = cx.new(|cx| RecapHead { _redraw: cx.observe(&list, |_, _, cx| cx.notify()), list: list.downgrade(), at });
            view.update(cx, |v, _| v.head = Some(head.clone()));
            head
        }
    };
    let card = div()
        .flex_none()
        .flex()
        .flex_col()
        .mx(px(8.))
        .mt(px(8.))
        .p(px(10.))
        .rounded(tokens::radius::CARD)
        .border_1()
        .border_color(crate::settings::color("border"))
        .bg(crate::settings::color("raised"))
        .child(head)
        .children(body);
    div().size_full().min_h(px(0.)).flex().flex_col().child(card).child(div().flex_1().min_h(px(0.)).child(view)).into_any_element()
}

/// The recap card's "Recap · HH:MM" line and how many asks came after it.
struct RecapHead {
    list: WeakEntity<TimelineView>,
    at: i64,
    /// Redraws this line whenever the list's view redraws (a new ask, a new offset).
    _redraw: Subscription,
}

impl Render for RecapHead {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (after, offset_min) = self.list.read_with(cx, |v, _| (asks_after(&v.shown, self.at), v.offset_min)).unwrap_or((0, 0));
        let mut head = div().flex().flex_row().gap(px(8.)).text_size(tokens::text::META).text_color(crate::settings::color("dim")).mb(px(6.)).child(
            div().flex_1().min_w(px(0.)).child(SharedString::from(format!("Recap · {}", clock(self.at, offset_min)))),
        );
        if after > 0 {
            head = head.child(
                div().flex_none().text_color(crate::settings::color("accent")).child(SharedString::from(format!("{after} {} since", if after == 1 { "ask" } else { "asks" }))),
            );
        }
        head
    }
}

/// Asks (typed or sent) whose time is after `at`.
fn asks_after(t: &Timeline, at: i64) -> usize {
    t.entries.iter().filter(|e| matches!(e, Entry::Ask(a) if a.at_ms.is_some_and(|ms| ms > at))).count()
}

/// Drops every retained view for a closed window.
fn evict_window(window_id: WindowId) {
    VIEWS.with_borrow_mut(|map| map.retain(|(w, _), _| *w != window_id));
}

pub struct TimelineView {
    /// The last timeline read, shown until the next change.
    shown: Timeline,
    error: Option<String>,
    offset_min: i64,
    scroll: ScrollHandle,
    /// When this view last drew: polling parks after [`IDLE`] without a draw and
    /// resumes via `wake_tx` the next time `render` runs.
    drawn: Instant,
    parked: bool,
    wake_tx: async_channel::Sender<()>,
    /// The recap card's head line, made the first time the mod pins a recap.
    head: Option<Entity<RecapHead>>,
    _poll: Task<()>,
}

impl TimelineView {
    fn new(path: PathBuf, offset_min: i64, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reader = Arc::new(Mutex::new(Reader::new(path)));
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let poll = cx.spawn({
            let reader = reader.clone();
            async move |weak, cx| {
                loop {
                    let Ok(shown_recently) = weak.update(cx, |v: &mut Self, _cx| {
                        let shown = v.drawn.elapsed() < IDLE;
                        v.parked = !shown;
                        shown
                    }) else {
                        break;
                    };
                    if !shown_recently {
                        // Hidden view: park with zero wakeups until `render()` draws it again.
                        if wake_rx.recv().await.is_err() {
                            break;
                        }
                        continue;
                    }
                    let reader = reader.clone();
                    let read = cx
                        .background_executor()
                        .spawn(async move {
                            let mut r = reader.lock().unwrap_or_else(|e| e.into_inner());
                            let polled = r.poll();
                            let changed = matches!(polled, Ok(true));
                            (polled.err().map(|e| e.to_string()), r.behind(), changed.then(|| r.timeline().clone()))
                        })
                        .await;
                    // After an error, wait a tick rather than retry at once.
                    let behind = read.1 && read.0.is_none();
                    let alive = weak.update(cx, |v, cx| {
                        let mut redraw = v.error != read.0;
                        v.error = read.0;
                        if let Some(t) = read.2 {
                            if t.entries.len() > v.shown.entries.len() && v.at_end() {
                                v.scroll.scroll_to_bottom();
                            }
                            v.shown = t;
                            redraw = true;
                        }
                        if redraw {
                            cx.notify();
                        }
                    });
                    if alive.is_err() {
                        break;
                    }
                    if !behind {
                        cx.background_executor().timer(POLL).await;
                    }
                }
            }
        });
        Self { shown: Timeline::default(), error: None, offset_min, scroll: ScrollHandle::new(), drawn: Instant::now(), parked: false, wake_tx, head: None, _poll: poll }
    }

    /// The list shows its last row (within a few pixels), or has never been laid out.
    fn at_end(&self) -> bool {
        let max = self.scroll.max_offset().y;
        max <= px(0.) || -self.scroll.offset().y >= max - px(8.)
    }

    fn clock(&self, ms: Option<i64>) -> String {
        ms.map(|ms| clock(ms, self.offset_min)).unwrap_or_default()
    }
}

impl Render for TimelineView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = Instant::now();
        if self.parked {
            self.parked = false;
            let _ = self.wake_tx.try_send(());
        }
        let dim = crate::settings::color("dim");
        let fg = crate::settings::color("foreground");
        let mut list = div().id(("timeline-rows", cx.entity_id())).track_scroll(&self.scroll).size_full().min_h(px(0.)).flex().flex_col().px(px(8.)).pb(px(8.)).overflow_y_scroll();

        let facts = &self.shown.facts;
        let mut line: Vec<(String, &str)> = Vec::new();
        if facts.started_ms.is_some() {
            line.push((self.clock(facts.started_ms), "Started "));
        }
        if let Some(b) = &facts.branch {
            line.push((b.clone(), ""));
        }
        line.push((facts.asks.to_string(), if facts.asks == 1 { " ask" } else { " asks" }));
        if facts.compactions > 0 {
            line.push((facts.compactions.to_string(), if facts.compactions == 1 { " compaction" } else { " compactions" }));
        }
        if !facts.prs.is_empty() {
            line.push((facts.prs.len().to_string(), if facts.prs.len() == 1 { " PR" } else { " PRs" }));
        }
        let mut facts_row = div().flex().flex_row().flex_wrap().gap(px(4.)).px(px(8.)).py(px(6.)).text_size(tokens::text::META).text_color(dim);
        for (i, (value, word)) in line.into_iter().enumerate() {
            if i > 0 {
                facts_row = facts_row.child("·");
            }
            let (before, after) = if word == "Started " { (word, "") } else { ("", word) };
            facts_row = facts_row.child(
                div().flex().flex_row().child(before).child(div().text_color(fg).child(SharedString::from(value))).child(after),
            );
        }
        list = list.child(facts_row);

        if let Some(e) = &self.error {
            list = list.child(div().px(px(8.)).py(px(4.)).text_size(tokens::text::META).text_color(crate::settings::color("blocked")).child(SharedString::from(format!("Can't read the transcript: {e}"))));
        }
        if self.shown.entries.is_empty() && self.error.is_none() {
            list = list.child(div().px(px(8.)).py(px(6.)).text_size(tokens::text::META).text_color(dim).child("Nothing asked yet."));
        }
        for (i, entry) in self.shown.entries.iter().enumerate() {
            list = list.child(match entry {
                Entry::Compacted { at_ms } => compaction_row(&self.clock(*at_ms)),
                Entry::Ask(ask) => ask_row(i, ask, &self.clock(ask.at_ms)),
            });
        }
        div().size_full().flex().flex_col().child(list)
    }
}

fn note_element(text: &'static str) -> AnyElement {
    div().size_full().p(px(16.)).text_size(tokens::text::META).text_color(crate::settings::color("dim")).child(text).into_any_element()
}

fn compaction_row(time: &str) -> AnyElement {
    let line = || div().flex_1().h(px(1.)).bg(crate::settings::color("raised"));
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(4.))
        .text_size(tokens::text::META)
        .italic()
        .text_color(crate::settings::color("dim"))
        .child(line())
        .child(SharedString::from(if time.is_empty() { "compacted".to_owned() } else { format!("compacted {time}") }))
        .child(line())
        .into_any_element()
}

fn ask_row(i: usize, ask: &Ask, time: &str) -> AnyElement {
    let dim = crate::settings::color("dim");
    let mark = if ask.from_peer {
        div().size(px(7.)).rounded(tokens::radius::PILL).border_1().border_color(dim)
    } else {
        div().size(px(7.)).rounded(tokens::radius::PILL).bg(crate::settings::color("accent"))
    };
    let mut body = div().flex_1().min_w(px(0.)).flex().flex_col().child(
        div()
            .w_full()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(tokens::text::BODY)
            .text_color(if ask.from_peer { dim } else { crate::settings::color("foreground") })
            .child(SharedString::from(ask.text.clone())),
    );
    if ask.from_peer {
        body = body.child(div().text_size(tokens::text::META).text_color(dim).child("From another session"));
    }
    if !ask.made.is_empty() {
        body = body.child(div().flex().flex_row().flex_wrap().gap(px(12.)).mt(px(4.)).children(ask.made.iter().enumerate().map(|(j, m)| made_chip(i, j, m))));
    }
    div()
        .id(("timeline-ask", i))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(9.))
        .px(px(8.))
        .py(px(6.))
        .rounded(tokens::radius::CARD)
        .hover(|s| s.bg(crate::settings::color("hover")))
        .child(div().w(px(38.)).flex_none().pt(px(1.)).text_size(tokens::text::META).text_color(dim).child(SharedString::from(time.to_owned())))
        .child(div().w(px(14.)).flex_none().flex().justify_center().pt(px(5.)).child(mark))
        .child(body)
        .into_any_element()
}

fn made_chip(i: usize, j: usize, m: &Made) -> AnyElement {
    let (word, color) = match m.kind {
        MadeKind::PullRequest => ("PR opened", crate::settings::color("foreground")),
        MadeKind::Issue => ("Filed", crate::settings::color("done")),
    };
    let text = chip_text(word, m);
    let mut chip = div()
        .id(("timeline-made", i * 64 + j))
        .text_size(tokens::text::META)
        .text_color(color)
        .max_w(px(320.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(SharedString::from(text));
    if m.reference.starts_with("https://") {
        let url = m.reference.clone();
        chip = chip.cursor_pointer().on_click(move |_, _, cx| cx.open_url(&url));
    }
    chip.into_any_element()
}

/// "PR opened · Add trailers", or the reference when the call named no title.
fn chip_text(word: &str, m: &Made) -> String {
    let name = m.title.clone().unwrap_or_else(|| short_ref(&m.reference));
    format!("{word} · {name}")
}

/// `repo#12` for a GitHub URL, else the reference as it is.
fn short_ref(reference: &str) -> String {
    let parts: Vec<&str> = reference.trim_start_matches("https://github.com/").split('/').collect();
    match parts.as_slice() {
        [_, repo, "pull" | "issues", n] if reference.starts_with("https://github.com/") => format!("{repo}#{n}"),
        _ => reference.to_owned(),
    }
}

/// `HH:MM` for `ms` since the epoch, `offset_min` minutes from UTC.
fn clock(ms: i64, offset_min: i64) -> String {
    let minutes = (ms.div_euclid(60_000) + offset_min).rem_euclid(24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_shifts_to_local_minutes() {
        // 2026-12-11T14:46:25Z
        let ms = 1_797_000_385_123;
        assert_eq!(clock(ms, 0), "14:46");
        assert_eq!(clock(ms, -6 * 60), "08:46");
        assert_eq!(clock(ms, 10 * 60), "00:46");
        assert_eq!(clock(0, -60), "23:00");
    }

    #[test]
    fn chips_name_a_title_or_a_short_ref() {
        let pr = Made { kind: MadeKind::PullRequest, reference: "https://github.com/o/app/pull/12".into(), title: None };
        assert_eq!(chip_text("PR opened", &pr), "PR opened · app#12");
        let titled = Made { title: Some("Add trailers".into()), ..pr };
        assert_eq!(chip_text("PR opened", &titled), "PR opened · Add trailers");
        let issue = Made { kind: MadeKind::Issue, reference: "CAM-2731".into(), title: None };
        assert_eq!(chip_text("Filed", &issue), "Filed · CAM-2731");
    }

    #[test]
    fn since_takes_a_time_and_counts_later_asks() {
        let ok = since_payload(&[ComponentArgument::Number(1_000.4)]).unwrap();
        assert_eq!(ok.downcast_ref::<Since>(), Some(&Since(1_000)));
        assert!(since_payload(&[ComponentArgument::Number(-1.0)]).is_err());
        assert!(since_payload(&[ComponentArgument::Number(f64::INFINITY)]).is_err());
        assert!(since_payload(&[]).is_err());
        let ask = |at: Option<i64>| Entry::Ask(Ask { at_ms: at, text: "x".into(), from_peer: false, made: Vec::new() });
        let t = Timeline { entries: vec![ask(Some(500)), Entry::Compacted { at_ms: Some(2_000) }, ask(Some(1_000)), ask(Some(1_500)), ask(None)], ..Default::default() };
        assert_eq!(asks_after(&t, 1_000), 1);
        assert_eq!(asks_after(&t, 0), 3);
    }

    #[test]
    fn payload_takes_a_path_and_a_finite_offset() {
        let ok = payload(&[ComponentArgument::String("/x".into()), ComponentArgument::Number(-360.0)]).unwrap();
        assert_eq!(ok.downcast_ref::<Args>().unwrap().offset_min, -360);
        let far = payload(&[ComponentArgument::String("/x".into()), ComponentArgument::Number(1e9)]).unwrap();
        assert_eq!(far.downcast_ref::<Args>().unwrap().offset_min, 14 * 60);
        assert!(payload(&[ComponentArgument::String("/x".into()), ComponentArgument::Number(f64::NAN)]).is_err());
        assert!(payload(&[ComponentArgument::String("/x".into())]).is_err());
    }
}

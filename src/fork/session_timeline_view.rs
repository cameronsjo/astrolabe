//! FORK(session-timeline): the Timeline pane's list, `sessionTimeline(path, offset)` in
//! `herdr-native`. The `astrolabe-timeline` mod draws the pane's header and passes a
//! validated transcript path or source spec (`relay:<id>`, `agy:<uuid>`,
//! `auto:<harness>:<cwd>`); this view reads the source in Rust
//! ([`super::session_timeline::Reader`]), so a transcript of any size never passes
//! through mod JavaScript.
//!
//! The view polls every [`POLL`] on a background thread, and again at once while a
//! long backlog remains. It stops reading while nothing draws it (it parks until
//! `render` wakes it), so a closed pane's retained view costs nothing. New rows
//! scroll into view when the list was at its end.
//!
//! Once the reader has caught up, updates also write a bounded, sanitized digest
//! (`<= DIGEST_BYTES`) atomically to `<app dir>/astrolabe/recaps/<key>.digest.txt`
//! so the mod's Recap button can pipe it to a tool-less `claude -p` over stdin without
//! reading the raw transcript.
//!
//! `.since(atMs)` draws one line in place of the list: how many things were asked after a
//! recap made then. The mod draws the recap itself, on a page of its own.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, ClipboardItem, Context, Entity, ScrollHandle, SharedString, Subscription, Task, WeakEntity, Window, WindowId, div,
    prelude::*, px,
};
use herdr_shell::{
    ArgumentDescriptor, ArgumentSchema, ComponentArgument, ComponentDescriptor, ComponentMaterializer, ComponentPayload,
    ComponentRegistry, ConstructorDescriptor, MaterializeRequest, MethodDescriptor, RegistryError,
};

use super::session_timeline::{
    Ask, DIGEST_BYTES, Entry, Made, MadeKind, Reader, Timeline, build_digest, context_label,
    format_duration, is_safe_session_key, resolve_source, short_model,
};
use super::tokens;

/// The constructor a mod imports from `herdr-native`.
pub const CONSTRUCTOR: &str = "sessionTimeline";
/// The registered component's name.
pub const COMPONENT: &str = "SessionTimeline";

/// How often a shown timeline reads new bytes.
const POLL: Duration = Duration::from_secs(2);
/// How often an unresolved source spec is retried while the view is shown.
const RESOLVE_RETRY: Duration = Duration::from_secs(5);
/// A view nobody drew for this long stops polling until it is drawn again.
const IDLE: Duration = Duration::from_secs(10);
/// Most retained views per window; the least recently drawn goes first.
const MAX_VIEWS: usize = 16;
/// Count lines a view keeps: two panes may show one session with recaps from different times.
const MAX_COUNTS: usize = 4;

/// Per-process monotonic counter so digest temp files never collide or use predictable names.
static DIGEST_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

type ViewKey = (WindowId, String);

thread_local! {
    /// Views by window and resolved source, so a mod re-render keeps the reader's place and state.
    static VIEWS: RefCell<HashMap<ViewKey, Entity<TimelineView>>> = RefCell::default();
    /// One close hook per window, which drops that window's views.
    static CLOSE_HOOKS: RefCell<HashMap<WindowId, Subscription>> = RefCell::default();
}

/// Registers `sessionTimeline(path, offset)` in `herdr-native`'s catalog (`src/browser/element.rs`).
/// Method surface stays strictly `since(atMs)` (enforced by `astrolabe_card` catalog test).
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
                        "Draws one line in place of the list: how many things were asked after `atMs` (ms since the epoch; 0 \
                         counts them all), in the text color and size around it.",
                    ),
            ])
            .with_documentation(
                "An agent session's timeline, drawn by Herdr: `sessionTimeline(path, offset)`. `path` is a transcript path \
                 for Claude Code, Pi, Antigravity, or Codex, or `relay:<session_id>`, `agy:<uuid>`, or `auto:<harness>:<cwd>`; \
                 `offset` is the minutes to add to UTC for shown times (`-new Date().getTimezoneOffset()`). Rows expand on \
                 click to show full prompt, reply summary, touched files, commits, links, and Copy. No raw transcript text \
                 passes through the mod.",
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

/// Row filter pills shown when the timeline has more than 3 entries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Human,
    Output,
    Errors,
}

impl Filter {
    const ALL: [Filter; 4] = [Filter::All, Filter::Human, Filter::Output, Filter::Errors];

    fn label(self) -> &'static str {
        match self {
            Filter::All => "All",
            Filter::Human => "Human",
            Filter::Output => "Output",
            Filter::Errors => "Errors",
        }
    }

    fn matches(self, entry: &Entry) -> bool {
        match self {
            Filter::All => true,
            Filter::Human => matches!(entry, Entry::Ask(a) if !a.from_peer),
            Filter::Output => {
                matches!(entry, Entry::Ask(a) if !a.commits.is_empty() || !a.files_touched.is_empty() || !a.made.is_empty())
            }
            Filter::Errors => matches!(entry, Entry::Ask(a) if a.errors > 0),
        }
    }
}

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
        _ => Err("sessionTimeline(path, offset): path is a transcript path or source spec, offset minutes from UTC".into()),
    }
}

struct Materializer;

impl ComponentMaterializer for Materializer {
    fn materialize(&self, mut request: MaterializeRequest<'_>) -> anyhow::Result<AnyElement> {
        let args = request.payload().downcast_ref::<Args>().ok_or_else(|| anyhow::anyhow!("sessionTimeline: no arguments"))?;
        let (label, offset_min) = (args.path.clone(), args.offset_min);
        let since = request.methods().filter(|m| m.name() == "since").filter_map(|m| m.payload().downcast_ref::<Since>().copied()).last();
        let _ = request.take_style();
        let _ = request.take_children()?;
        if label.trim().is_empty() {
            return Ok(note_element("No transcript for this agent yet."));
        }
        request.with_window_app(|window, cx| {
            let key: ViewKey = (window.window_handle().window_id(), label.clone());
            if let Some(view) = VIEWS.with_borrow(|map| map.get(&key).cloned()) {
                view.update(cx, |v, cx| {
                    if v.offset_min != offset_min {
                        v.offset_min = offset_min;
                        cx.notify();
                    }
                });
                return Ok(list_or_count(view, since, cx));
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
            let view = cx.new(|cx| TimelineView::new(label, offset_min, window, cx));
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
            Ok(list_or_count(view, since, cx))
        })
    }
}

/// The list, or with `since` the line that counts what was asked after it. The line keeps the
/// session read, so a recap asked for from a pane that shows no list still has its digest.
fn list_or_count(view: Entity<TimelineView>, since: Option<Since>, cx: &mut gpui::App) -> AnyElement {
    let Some(Since(at)) = since else {
        return view.into_any_element();
    };
    if let Some(count) = view.read(cx).counts.iter().find(|c| c.read(cx).at == at).cloned() {
        return count.into_any_element();
    }
    let list = view.clone();
    let count = cx.new(|cx| AsksSince { _redraw: cx.observe(&list, |_, _, cx| cx.notify()), list: list.downgrade(), at });
    view.update(cx, |v, _| {
        if v.counts.len() >= MAX_COUNTS {
            v.counts.remove(0);
        }
        v.counts.push(count.clone());
    });
    count.into_any_element()
}

/// "You've asked 6 more things since": how much a recap made at `at` is missing.
struct AsksSince {
    list: WeakEntity<TimelineView>,
    at: i64,
    _redraw: Subscription,
}

impl Render for AsksSince {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.at;
        let words = self.list.update(cx, |v, _| {
            v.keep_reading();
            if v.unresolved || v.error.is_some() {
                "Can't read this session".to_owned()
            } else if !v.caught_up {
                "Reading the session…".to_owned()
            } else {
                since_words(asks_after(&v.shown, at), at)
            }
        });
        div().child(SharedString::from(words.unwrap_or_default()))
    }
}

fn since_words(n: usize, at: i64) -> String {
    let things = if n == 1 { "thing" } else { "things" };
    match (n, at) {
        (0, 0) => "Nothing asked yet".to_owned(),
        (0, _) => "Nothing asked since".to_owned(),
        (_, 0) => format!("{n} {things} asked so far"),
        _ => format!("{n} more {things} asked since"),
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

/// Creates `dir` with `0o700` on Unix, rejecting symlinks and tightening loose modes.
fn ensure_private_dir(dir: &Path) -> bool {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if builder.create(dir).is_err() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(meta) = std::fs::symlink_metadata(dir) else { return false };
        if !meta.file_type().is_dir() {
            return false;
        }
        if meta.permissions().mode() & 0o077 != 0
            && std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).is_err()
        {
            return false;
        }
    }
    true
}

/// Writes the sanitized bounded recap digest atomically.
fn write_digest_file(recaps_dir: &Path, session_key: &str, timeline: &Timeline) {
    if !is_safe_session_key(session_key) {
        return;
    }
    let digest = build_digest(timeline, DIGEST_BYTES);
    if digest.is_empty() {
        return;
    }
    if !ensure_private_dir(recaps_dir) {
        return;
    }
    let target = recaps_dir.join(format!("{session_key}.digest.txt"));
    let seq = DIGEST_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = recaps_dir.join(format!(".tmp-{}-{seq}-{session_key}.digest", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let Ok(mut f) = opts.open(&tmp) else { return };
    use std::io::Write as _;
    let ok = f.write_all(digest.as_bytes()).is_ok(); // no sync: a lost digest is written again
    drop(f);
    if !ok || std::fs::rename(&tmp, &target).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

pub struct TimelineView {
    shown: Timeline,
    error: Option<String>,
    resolving: bool,
    unresolved: bool,
    offset_min: i64,
    expanded: HashSet<usize>,
    filter: Filter,
    copied: Option<usize>,
    scroll: ScrollHandle,
    drawn: Instant,
    parked: bool,
    wake_tx: async_channel::Sender<()>,
    /// The first read of the whole transcript is done, so a count is the real one.
    caught_up: bool,
    counts: Vec<Entity<AsksSince>>,
    _poll: Task<()>,
}

impl TimelineView {
    fn new(label: String, offset_min: i64, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let base_recaps_dir = crate::mods::app_dir().join("astrolabe").join("recaps");
        let (wake_tx, wake_rx) = async_channel::bounded::<()>(1);
        let poll = cx.spawn(async move |weak, cx| {
            let mut active: Option<(Arc<Mutex<Reader>>, String)> = None;
            let mut digest_due = false; // rows read since the digest was last written
            loop {
                let Ok(shown_recently) = weak.update(cx, |v: &mut Self, _cx| {
                    let shown = v.drawn.elapsed() < IDLE;
                    v.parked = !shown;
                    shown
                }) else {
                    break;
                };
                if !shown_recently {
                    if wake_rx.recv().await.is_err() {
                        break;
                    }
                    continue;
                }
                if active.is_none() {
                    let spec = label.clone();
                    let resolved = cx.background_executor().spawn(async move { resolve_source(&spec) }).await;
                    match resolved {
                        Some(source) => {
                            let harness = source.kind;
                            let session_key = source.session_key.clone();
                            // An older digest would pass for this session's state until the reader
                            // catches up; without one, Recap says it is still reading.
                            if is_safe_session_key(&session_key) {
                                let _ = std::fs::remove_file(base_recaps_dir.join(format!("{session_key}.digest.txt")));
                            }
                            let reader = Arc::new(Mutex::new(Reader::for_source(source)));
                            active = Some((reader, session_key));
                            let alive = weak.update(cx, |v, cx| {
                                v.resolving = false;
                                v.unresolved = false;
                                v.shown.facts.harness = Some(harness);
                                cx.notify();
                            });
                            if alive.is_err() {
                                break;
                            }
                        }
                        None => {
                            let alive = weak.update(cx, |v, cx| {
                                let redraw = v.resolving || !v.unresolved;
                                v.resolving = false;
                                v.unresolved = true;
                                if redraw {
                                    cx.notify();
                                }
                            });
                            if alive.is_err() {
                                break;
                            }
                            cx.background_executor().timer(RESOLVE_RETRY).await;
                            continue;
                        }
                    }
                }
                let Some((reader, session_key)) = active.as_ref() else { continue };
                let reader = reader.clone();
                let recaps_dir = base_recaps_dir.clone();
                let session_key = session_key.clone();
                let read = cx
                    .background_executor()
                    .spawn(async move {
                        let mut r = reader.lock().unwrap_or_else(|e| e.into_inner());
                        let polled = r.poll();
                        let changed = matches!(polled, Ok(true));
                        let next = changed.then(|| r.timeline().clone());
                        // Not while a backlog is still being read: a recap of half a session misleads.
                        let due = digest_due || changed;
                        if due && !r.behind() {
                            write_digest_file(&recaps_dir, &session_key, r.timeline());
                        }
                        (polled.err().map(|e| e.to_string()), r.behind(), next, due && r.behind())
                    })
                    .await;
                digest_due = read.3;
                let behind = read.1 && read.0.is_none();
                let whole = !read.1 && read.0.is_none();
                let alive = weak.update(cx, |v, cx| {
                    let mut redraw = v.error != read.0;
                    v.error = read.0;
                    if whole && !v.caught_up {
                        v.caught_up = true;
                        redraw = true;
                    }
                    if let Some(t) = read.2 {
                        let grew = t.entries.len() > v.shown.entries.len();
                        if t.entries.len() < v.shown.entries.len() {
                            v.expanded.clear();
                            v.copied = None;
                        }
                        if grew && v.filter == Filter::All && v.at_end() {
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
        });
        Self {
            shown: Timeline::default(),
            error: None,
            resolving: true,
            unresolved: false,
            offset_min,
            expanded: HashSet::new(),
            filter: Filter::All,
            copied: None,
            scroll: ScrollHandle::new(),
            drawn: Instant::now(),
            parked: false,
            wake_tx,
            caught_up: false,
            counts: Vec::new(),
            _poll: poll,
        }
    }

    /// Something of this session is on screen: the reader goes on, or starts again.
    fn keep_reading(&mut self) {
        self.drawn = Instant::now();
        if self.parked {
            self.parked = false;
            let _ = self.wake_tx.try_send(());
        }
    }

    fn at_end(&self) -> bool {
        let max = self.scroll.max_offset().y;
        max <= px(0.) || -self.scroll.offset().y >= max - px(8.)
    }

    fn clock(&self, ms: Option<i64>) -> String {
        ms.map(|ms| clock(ms, self.offset_min)).unwrap_or_default()
    }

    fn render_facts(&self) -> AnyElement {
        let dim = crate::settings::color("dim");
        let fg = crate::settings::color("foreground");
        let raised = crate::settings::color("raised");
        let border = crate::settings::color("border");
        let facts = &self.shown.facts;

        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(6.))
            .text_size(tokens::text::META)
            .text_color(dim);

        if let Some(harness) = facts.harness {
            row = row.child(
                div()
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(tokens::radius::CONTROL)
                    .bg(raised)
                    .border_1()
                    .border_color(border)
                    .text_size(tokens::text::META)
                    .text_color(fg)
                    .child(harness.label()),
            );
        }

        let mut items: Vec<(String, &'static str)> = Vec::new();
        if let Some(model) = facts.model.as_deref() {
            items.push((short_model(model), ""));
        }
        if facts.started_ms.is_some() {
            items.push((self.clock(facts.started_ms), "Started "));
        }
        if let Some(ctx) = context_label(facts.branch.as_deref(), facts.cwd.as_deref()) {
            items.push((ctx, ""));
        }
        items.push((facts.asks.to_string(), if facts.asks == 1 { " ask" } else { " asks" }));
        if facts.compactions > 0 {
            items.push((facts.compactions.to_string(), if facts.compactions == 1 { " compaction" } else { " compactions" }));
        }
        if facts.commits > 0 {
            items.push((facts.commits.to_string(), if facts.commits == 1 { " commit" } else { " commits" }));
        }
        if facts.files_touched > 0 {
            items.push((facts.files_touched.to_string(), if facts.files_touched == 1 { " file" } else { " files" }));
        }
        if !facts.prs.is_empty() {
            items.push((facts.prs.len().to_string(), if facts.prs.len() == 1 { " PR" } else { " PRs" }));
        }

        for (i, (value, word)) in items.into_iter().enumerate() {
            if i > 0 {
                row = row.child("·");
            }
            let (before, after) = if word == "Started " { (word, "") } else { ("", word) };
            row = row.child(div().flex().flex_row().child(before).child(div().text_color(fg).child(SharedString::from(value))).child(after));
        }
        row.into_any_element()
    }

    fn render_filters(&self, cx: &mut Context<Self>) -> AnyElement {
        let dim = crate::settings::color("dim");
        let fg = crate::settings::color("foreground");
        let raised = crate::settings::color("raised");
        let hover = crate::settings::color("hover");
        let border = crate::settings::color("border");

        let mut bar = div().flex().flex_row().flex_wrap().gap(px(4.)).px(px(8.)).pb(px(6.));
        for f in Filter::ALL {
            let active = self.filter == f;
            let count = if f == Filter::All {
                self.shown.entries.len()
            } else {
                self.shown.entries.iter().filter(|e| f.matches(e)).count()
            };
            let label = if f == Filter::All || count == 0 {
                f.label().to_owned()
            } else {
                format!("{} {count}", f.label())
            };
            let mut pill = div()
                .id(("timeline-filter", f as usize))
                .px(px(8.))
                .py(px(2.))
                .rounded(tokens::radius::PILL)
                .border_1()
                .border_color(if active { border } else { crate::settings::color("background") })
                .text_size(tokens::text::META)
                .text_color(if active { fg } else { dim })
                .cursor_pointer()
                .hover(|s| s.bg(hover).text_color(fg))
                .active(|s| s.bg(tokens::press()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.filter != f {
                        this.filter = f;
                        cx.notify();
                    }
                }))
                .child(SharedString::from(label));
            if active {
                pill = pill.bg(raised);
            }
            bar = bar.child(pill);
        }
        bar.into_any_element()
    }

    fn render_ask(&self, i: usize, ask: &Ask, cx: &mut Context<Self>) -> AnyElement {
        let dim = crate::settings::color("dim");
        let fg = crate::settings::color("foreground");
        let muted = crate::settings::color("muted");
        let raised = crate::settings::color("raised");
        let hover = crate::settings::color("hover");
        let border = crate::settings::color("border");
        let accent = crate::settings::color("accent");
        let blocked = crate::settings::color("blocked");
        let expanded = self.expanded.contains(&i);
        let copied = self.copied == Some(i);
        let time = self.clock(ask.at_ms);

        let mark = if ask.from_peer {
            div().size(px(7.)).rounded(tokens::radius::PILL).border_1().border_color(dim)
        } else {
            div().size(px(7.)).rounded(tokens::radius::PILL).bg(accent)
        };

        let mut body = div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(3.));

        if expanded {
            let full = if ask.full_text.is_empty() { ask.text.clone() } else { ask.full_text.clone() };
            body = body.child(
                div()
                    .w_full()
                    .text_size(tokens::text::BODY)
                    .text_color(if ask.from_peer { muted } else { fg })
                    .child(SharedString::from(full.clone())),
            );
            if ask.from_peer {
                body = body.child(div().text_size(tokens::text::META).text_color(dim).child("From another session"));
            }
            if let Some(reply) = ask.reply_summary.as_deref() {
                body = body.child(
                    div()
                        .mt(px(4.))
                        .p(px(8.))
                        .rounded(tokens::radius::CONTROL)
                        .bg(raised)
                        .border_1()
                        .border_color(border)
                        .text_size(tokens::text::META)
                        .text_color(muted)
                        .child(SharedString::from(without_marks(reply))),
                );
            }
            if !ask.files_touched.is_empty() {
                let mono = SharedString::from(crate::settings::terminal_font());
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(4.))
                        .mt(px(2.))
                        .children(ask.files_touched.iter().map(|file| {
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(tokens::radius::CONTROL)
                                .bg(raised)
                                .text_size(tokens::text::MONO)
                                .font_family(mono.clone())
                                .text_color(dim)
                                .child(SharedString::from(file.clone()))
                        })),
                );
            }
            if !ask.commits.is_empty() {
                let mono = SharedString::from(crate::settings::terminal_font());
                body = body.child(
                    div().flex().flex_col().gap(px(2.)).mt(px(2.)).children(ask.commits.iter().map(|c| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(6.))
                            .text_size(tokens::text::META)
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(tokens::text::MONO)
                                    .font_family(mono.clone())
                                    .text_color(accent)
                                    .child(SharedString::from(c.sha.clone())),
                            )
                            .child(div().flex_1().min_w(px(0.)).truncate().text_color(fg).child(SharedString::from(c.subject.clone())))
                    })),
                );
            }
            if !ask.made.is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(12.))
                        .mt(px(2.))
                        .children(ask.made.iter().enumerate().map(|(j, m)| made_chip(i, j, m))),
                );
            }
            let stats = outcome_stats(ask);
            let copy_text = full;
            let mut footer = div().flex().flex_row().items_center().justify_between().gap(px(8.)).mt(px(4.));
            footer = footer.child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(tokens::text::META)
                    .text_color(if ask.errors > 0 { blocked } else { dim })
                    .child(SharedString::from(stats.unwrap_or_default())),
            );
            footer = footer.child(
                div()
                    .id(("timeline-copy", i))
                    .flex_none()
                    .px(px(8.))
                    .py(px(2.))
                    .rounded(tokens::radius::CONTROL)
                    .border_1()
                    .border_color(border)
                    .bg(raised)
                    .text_size(tokens::text::META)
                    .text_color(fg)
                    .cursor_pointer()
                    .hover(|s| s.bg(hover))
                    .active(|s| s.bg(tokens::press()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        this.copied = Some(i);
                        cx.notify();
                    }))
                    .child(if copied { "Copied" } else { "Copy" }),
            );
            body = body.child(footer);
        } else {
            let preview = collapsed_preview(ask);
            body = body.child(
                div()
                    .w_full()
                    .min_w(px(0.))
                    .max_h(px(38.))
                    .overflow_hidden()
                    .text_size(tokens::text::BODY)
                    .text_color(if ask.from_peer { dim } else { fg })
                    .child(SharedString::from(preview)),
            );
            if ask.from_peer {
                body = body.child(div().text_size(tokens::text::META).text_color(dim).child("From another session"));
            }
            if let Some(sub) = outcome_subtitle(ask) {
                body = body.child(
                    div()
                        .w_full()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(tokens::text::META)
                        .text_color(if ask.errors > 0 { blocked } else { dim })
                        .child(SharedString::from(sub)),
                );
            }
            if !ask.made.is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(12.))
                        .mt(px(2.))
                        .children(ask.made.iter().enumerate().map(|(j, m)| made_chip(i, j, m))),
                );
            }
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
            .when(expanded, |el| el.bg(raised).border_1().border_color(border))
            .cursor_pointer()
            .hover(|s| s.bg(hover))
            .active(|s| s.bg(tokens::press()))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.expanded.remove(&i) {
                    this.expanded.insert(i);
                }
                if this.copied == Some(i) && !this.expanded.contains(&i) {
                    this.copied = None;
                }
                cx.notify();
            }))
            .child(div().w(px(38.)).flex_none().pt(px(1.)).text_size(tokens::text::META).text_color(dim).child(SharedString::from(time)))
            .child(div().w(px(14.)).flex_none().flex().justify_center().pt(px(5.)).child(mark))
            .child(body)
            .into_any_element()
    }
}

impl Render for TimelineView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.keep_reading();
        if self.unresolved {
            return note_element("That isn't a recognized Claude Code, Pi, Antigravity, Codex, or Relay session source.");
        }
        if self.resolving {
            return note_element("Loading transcript…");
        }
        let dim = crate::settings::color("dim");
        let mut list = div()
            .id(("timeline-rows", cx.entity_id()))
            .track_scroll(&self.scroll)
            .size_full()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .px(px(8.))
            .pb(px(8.))
            .overflow_y_scroll();

        list = list.child(self.render_facts());
        if self.shown.entries.len() > 3 {
            list = list.child(self.render_filters(cx));
        }
        if let Some(e) = &self.error {
            list = list.child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(tokens::text::META)
                    .text_color(crate::settings::color("blocked"))
                    .child(SharedString::from(format!("Can't read the transcript: {e}"))),
            );
        }
        if self.shown.entries.is_empty() && self.error.is_none() {
            list = list.child(div().px(px(8.)).py(px(6.)).text_size(tokens::text::META).text_color(dim).child("Nothing asked yet."));
        } else {
            let mut shown_count = 0usize;
            for (i, entry) in self.shown.entries.iter().enumerate() {
                if !self.filter.matches(entry) {
                    continue;
                }
                shown_count += 1;
                list = list.child(match entry {
                    Entry::Compacted { at_ms } => compaction_row(&self.clock(*at_ms)),
                    Entry::Ask(ask) => self.render_ask(i, ask, cx),
                });
            }
            if shown_count == 0 && !self.shown.entries.is_empty() {
                list = list.child(div().px(px(8.)).py(px(6.)).text_size(tokens::text::META).text_color(dim).child("No rows match this filter."));
            }
        }
        div().size_full().flex().flex_col().child(list).into_any_element()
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

fn collapsed_preview(ask: &Ask) -> String {
    let source = if ask.full_text.is_empty() { &ask.text } else { &ask.full_text };
    let mut lines = source.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or(ask.text.as_str());
    let joined = match lines.next() {
        Some(second) => format!("{first} {second}"),
        None => first.to_owned(),
    };
    super::session_timeline::clean(&joined, super::session_timeline::ASK_CHARS)
}

fn outcome_stats(ask: &Ask) -> Option<String> {
    let mut parts = Vec::new();
    if !ask.files_touched.is_empty() {
        let n = ask.files_touched.len();
        parts.push(format!("{n} {}", if n == 1 { "file" } else { "files" }));
    }
    if !ask.commits.is_empty() {
        let n = ask.commits.len();
        parts.push(format!("{n} {}", if n == 1 { "commit" } else { "commits" }));
    }
    if let Some(dur) = ask.duration_ms.and_then(format_duration) {
        parts.push(dur);
    }
    if ask.errors > 0 {
        let n = ask.errors;
        parts.push(format!("{n} {}", if n == 1 { "error" } else { "errors" }));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn outcome_subtitle(ask: &Ask) -> Option<String> {
    outcome_stats(ask).or_else(|| ask.reply_summary.as_deref().map(without_marks))
}

/// One line of a reply with its Markdown marks off: `**`, backticks, a heading's `#`s, and links
/// down to their words, one cut short by the line's limit too. The digest keeps the marks, so a
/// recap can still link.
fn without_marks(line: &str) -> String {
    let heading = line.trim_start_matches('#');
    let line = if heading.starts_with(' ') { heading.trim_start() } else { line };
    let line = line.replace("**", "").replace('`', "");
    let mut out = String::with_capacity(line.len());
    let mut rest = line.as_str();
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let link = after.find("](").filter(|end| !after[..*end].contains('['));
        let Some(end) = link else {
            out.push_str(&rest[..=open]);
            rest = after;
            continue;
        };
        out.push_str(&rest[..open]);
        out.push_str(&after[..end]);
        let target = &after[end + 2..];
        rest = link_end(target).map_or("", |close| &target[close + 1..]);
    }
    out + rest
}

/// Where a link's address closes: the `)` that isn't the pair of one inside the address, else the
/// first one, so a stray `(` never hides the words after the link.
fn link_end(target: &str) -> Option<usize> {
    let mut inner = 0usize;
    for (at, c) in target.char_indices() {
        match c {
            '(' => inner += 1,
            ')' if inner == 0 => return Some(at),
            ')' => inner -= 1,
            _ => {}
        }
    }
    target.find(')')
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
        chip = chip
            .cursor_pointer()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.open_url(&url);
        });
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
    use super::super::session_timeline::CommitRef;

    #[test]
    fn clock_shifts_to_local_minutes() {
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
        let ask = |at: Option<i64>| Entry::Ask(Ask::new(at, "x".into(), "x".into(), false));
        let t = Timeline {
            entries: vec![ask(Some(500)), Entry::Compacted { at_ms: Some(2_000) }, ask(Some(1_000)), ask(Some(1_500)), ask(None)],
            ..Default::default()
        };
        assert_eq!(asks_after(&t, 1_000), 1);
        assert_eq!(asks_after(&t, 0), 3);
        assert_eq!(since_words(0, 5), "Nothing asked since");
        assert_eq!(since_words(1, 5), "1 more thing asked since");
        assert_eq!(since_words(6, 5), "6 more things asked since");
        assert_eq!(since_words(3, 0), "3 things asked so far");
        assert_eq!(since_words(0, 0), "Nothing asked yet");
    }

    #[test]
    fn a_reply_line_shows_words_not_marks() {
        assert_eq!(without_marks("## **Merged** [the fix](https://x.test/1) and `b.rs`"), "Merged the fix and b.rs");
        assert_eq!(without_marks("#123 is merged"), "#123 is merged");
        assert_eq!(without_marks("see [the long one](https://x.te…"), "see the long one");
        assert_eq!(without_marks("a [1] b [é](u) [x"), "a [1] b é [x");
        assert_eq!(without_marks("[docs](https://x.test/a_(b)/guide) next"), "docs next");
        assert_eq!(without_marks("[docs](https://x.test/a(b) failed"), "docs failed");
    }

    #[test]
    fn filters_and_outcome_subtitles() {
        let mut out_ask = Ask::new(Some(1000), "fix".into(), "fix".into(), false);
        out_ask.files_touched = vec!["a.rs".into(), "b.rs".into()];
        out_ask.commits = vec![CommitRef { sha: "abc1234".into(), subject: "fix".into() }];
        out_ask.duration_ms = Some(240_000);
        assert_eq!(outcome_subtitle(&out_ask).as_deref(), Some("2 files · 1 commit · 4m"));
        assert!(Filter::Output.matches(&Entry::Ask(out_ask.clone())));
        assert!(Filter::Human.matches(&Entry::Ask(out_ask.clone())));
        assert!(!Filter::Errors.matches(&Entry::Ask(out_ask)));

        let mut err_ask = Ask::new(Some(2000), "peer".into(), "peer".into(), true);
        err_ask.errors = 1;
        err_ask.reply_summary = Some("Command failed".into());
        assert!(!Filter::Human.matches(&Entry::Ask(err_ask.clone())));
        assert!(Filter::Errors.matches(&Entry::Ask(err_ask.clone())));
        assert_eq!(outcome_subtitle(&err_ask).as_deref(), Some("1 error"));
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

    #[cfg(unix)]
    #[test]
    fn digest_file_is_private_and_overwrites_safely() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("st-digest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dir = base.join("recaps");
        let make_timeline = |msg: &str| Timeline {
            entries: vec![Entry::Ask(Ask::new(Some(1_000), msg.into(), msg.into(), false))],
            ..Default::default()
        };

        write_digest_file(&dir, "relay_test-1", &make_timeline("first prompt"));
        let dir_mode = std::fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);
        let target = dir.join("relay_test-1.digest.txt");
        let file_mode = std::fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        assert!(std::fs::read_to_string(&target).unwrap().contains("first prompt"));
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".tmp-")));

        // Loose existing dir is tightened; overwrite replaces contents and keeps 0o600.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        write_digest_file(&dir, "relay_test-1", &make_timeline("second prompt"));
        assert_eq!(std::fs::symlink_metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::symlink_metadata(&target).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(std::fs::read_to_string(&target).unwrap().contains("second prompt"));

        // Existing symlink at target is replaced atomically without modifying its destination.
        let victim = base.join("victim.txt");
        std::fs::write(&victim, "keep me").unwrap();
        std::fs::remove_file(&target).unwrap();
        std::os::unix::fs::symlink(&victim, &target).unwrap();
        write_digest_file(&dir, "relay_test-1", &make_timeline("third prompt"));
        assert!(std::fs::symlink_metadata(&target).unwrap().file_type().is_file());
        assert_eq!(std::fs::read_to_string(&victim).unwrap(), "keep me");
        assert!(std::fs::read_to_string(&target).unwrap().contains("third prompt"));
        assert!(!std::fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with(".tmp-")));

        let _ = std::fs::remove_dir_all(&base);
    }
}

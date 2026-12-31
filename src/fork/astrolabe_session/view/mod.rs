//! FORK(astrolabe-session): Retained GPUI `Entity<SessionView>` rendering the
//! Astrolabe native session pane (`Chat | Plan | Files`), virtualized timeline
//! (`gpui::list` + `ListState`), stable-prefix memoized Markdown, inline
//! `astrolabe_card::render_card` approvals, and docked composer.
//!
//! This file holds the view's state, its event handling and actions, and `render`.
//! Each part of the pane draws in its own file, as another `impl SessionView` block:
//!
//! - `header.rs`: the view switch, run numbers, and terminal hand-off.
//! - `timeline.rs`: one function per `TimelineRow` kind. A new row kind adds a
//!   `TimelineRow` variant in `store.rs` and a match arm in `render_timeline_row`.
//! - `plan_line.rs`: the plan's steps by name, when the theme names the look.
//! - `bubble.rs`: the bubbles both sides' words sit in.
//! - `message_actions.rs`: the actions under a message (Copy).
//! - `rows.rs`: the step row shared by thinking, activity groups, and tool calls.
//! - `tools.rs`: tool call rows and their diff and output previews.
//! - `tabs.rs`: the Plan and Files tabs.
//! - `composer.rs`: everything below the timeline.
//! - `find.rs`: Find (⌘F) in the messages.
//! - `motion.rs`: new rows arriving and opened steps unfolding.
//! - `quiet.rs`: the Chat view before its first row (empty, connecting, relay down).

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::fork::{text_look::TextLook, tokens};
use gpui::{
    AnyElement, App, ClipboardEntry, Context, ElementId, Entity, FocusHandle, Focusable,
    FontWeight, FollowMode, HighlightStyle, ImageFormat, IntoElement, KeyDownEvent, ListAlignment,
    ListState, ParentElement, Render, SharedString, Styled, Subscription, Window, div, list,
    prelude::*, px,
};
use gpui_base::{
    TextView, TextViewState, TextViewStyle, Theme,
    input::{InputEvent, Textarea, TextareaState},
    text::CodeBlock,
};

use super::client::{ClientEvent, SessionClient};
use super::diff::{DiffLineKind, DiffSummary};
use super::mentions::{
    FileMentionCache, MAX_SCAN_DEPTH, MAX_SCAN_FILES, StagedAttachment, active_mention_token,
    format_prompt_with_attachments, is_image_path, remove_attachment, replace_active_mention,
    scan_files,
};
use super::protocol::{
    EFFORT_LEVELS, SAFE_PERMISSION_MODES, SessionSocketRequest, is_safe_permission_mode,
};
use super::store::{
    BlockKind, ConnectionState, ScrollMode, SessionTab, ThreadStore, TimelineRow, ToolCallNode,
};

mod bubble;
mod composer;
mod drop;
mod find;
mod header;
mod message_actions;
mod menus;
mod motion;
mod notices;
mod plan_line;
mod quiet;
mod rows;
mod tabs;
mod timeline;
mod tools;

/// 16 ms frame-coalescing interval for draining background socket events.
const FRAME_COALESCE_MS: u64 = 16;
/// What the empty composer says; the look has a shorter one.
const HINT: &str = "Message agent… (Enter sends, Shift+Enter newline, Esc interrupts)";

/// Shared syntect code-block highlighter reused across every `TextView` render
/// so `CodeBlock`'s internal highlight cache hits via `Arc::ptr_eq`.
static CODE_BLOCK_HIGHLIGHTER: LazyLock<
    Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>,
> = LazyLock::new(|| Arc::new(herdr_shell::highlight_code_block));

/// Retained GPUI view for a single Astrolabe session pane.
pub struct SessionView {
    store: ThreadStore,
    client: SessionClient,
    focus_handle: FocusHandle,
    list_state: ListState,
    /// The header's width when it last drew, for how many steps it names.
    header_width: Option<f32>,
    /// The text look chosen for agent messages, read once a render.
    text_look: Option<TextLook>,
    /// `custom_look::sizes` as last drawn.
    sizes: (f32, f32),
    rendered_row_count: usize,
    /// New rows and opened steps, for their fade-in.
    motion: motion::ChatMotion,
    find: find::ChatFind,
    composer: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
    /// Memoized `TextViewState` entities for completed Markdown chunks, keyed by
    /// `(block_id, chunk_index, content_hash)` so completed chunks never re-parse.
    /// Bounded to `MAX_MARKDOWN_CACHE` entries via FIFO eviction in `markdown_cache_order`.
    markdown_cache: HashMap<(u64, usize, u64), Entity<TextViewState>>,
    markdown_cache_order: VecDeque<(u64, usize, u64)>,
    /// Selected file path in the Files tab for inline diff preview.
    selected_file: Option<String>,
    /// Monotonic client message id counter for optimistic echo reconciliation.
    next_client_id: u64,
    /// Pending permission mode requested by the user until confirmed or rejected by the relay.
    pending_permission_mode: Option<String>,
    /// Short-lived workspace file cache for composer `@` mentions (populated on a background thread).
    mention_cache: FileMentionCache,
    mention_scan_in_flight: Option<PathBuf>,
    mention_scan_gen: u64,
    mention_matches_cache: Option<(PathBuf, String, u64, Vec<String>)>,
    /// Staged file/image attachments shown in the attachment strip above the composer.
    attachments: Vec<StagedAttachment>,
    /// The block whose text was last copied, so its button reads "Copied".
    copied_block: Option<u64>,
    /// The composer chip whose menu is open.
    open_menu: Option<menus::ChipMenu>,
    /// Whether the open model menu also lists the older models.
    older_models: bool,
    /// Which sent message the composer is showing from history (0 = newest), if any.
    recall_ix: Option<usize>,
    /// Monotonic id counter for staged attachments.
    next_attachment_id: u64,
    /// When the agent became busy, for the status line's timer.
    busy_since: Option<std::time::Instant>,
    /// Repaints once a second while busy so the timer moves; dropped (cancelled) when idle.
    tick_task: Option<gpui::Task<()>>,
    /// The window this view draws in: a terminal handoff opens there (CAM-2824).
    window_handle: gpui::AnyWindowHandle,
    /// The look the theme names, in this session's project color; `None` draws the plain chat.
    look: Option<crate::fork::look::Look>,
    /// Retained foreground event-drain task; cancels deterministically on drop.
    _drain_task: gpui::Task<()>,
}

impl SessionView {
    pub fn new(session_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let store = ThreadStore::new(session_id.clone());
        let client = SessionClient::connect(session_id);
        let focus_handle = cx.focus_handle();

        let list_state = ListState::new(0, ListAlignment::Bottom, px(320.));
        list_state.set_follow_mode(FollowMode::Tail);

        let weak_for_scroll = cx.weak_entity();
        list_state.set_scroll_handler(move |ev, _window, cx| {
            let mode = if ev.is_following_tail {
                ScrollMode::PinnedBottom
            } else {
                ScrollMode::DetachedReading
            };
            let _ = weak_for_scroll.update(cx, |this, cx| {
                if this.store.scroll_mode != mode {
                    this.store.scroll_mode = mode;
                    cx.notify();
                }
            });
        });

        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(true)
                .auto_grow(1, 6)
                .placeholder(HINT)
        });

        let sub = cx.subscribe_in(&composer, window, |this, input, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::Change => {
                    this.store.composer_draft = input.read(cx).value().to_string();
                    if active_mention_token(&this.store.composer_draft).is_some()
                        && let Some(cwd) = this.store.plan.cwd.as_deref()
                    {
                        this.ensure_mention_scan(PathBuf::from(cwd), cx);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { secondary: false, shift: false } => {
                    this.submit_composer(None, window, cx);
                }
                InputEvent::PasteWithoutText => {
                    this.handle_paste_without_text(cx);
                }
                _ => {}
            }
        });

        // Background 16 ms coalescing drain loop on GPUI foreground executor. Not in a test: the client's
        // own thread would wake it at any moment, which GPUI's test scheduler panics on. Tests hand the
        // view its events with `apply_client_batch`.
        let events_rx = client.events.clone();
        let drain_task = if cfg!(test) { gpui::Task::ready(()) } else { cx.spawn_in(window, async move |weak, cx| {
            while let Ok(first) = events_rx.recv().await {
                let mut batch = vec![first];
                // Coalesce bursts arriving within a single 16 ms frame budget.
                cx.background_executor().timer(Duration::from_millis(FRAME_COALESCE_MS)).await;
                while let Ok(more) = events_rx.try_recv() {
                    batch.push(more);
                    if batch.len() >= 256 {
                        break;
                    }
                }
                let alive = weak.update(cx, |this, cx| {
                    this.apply_client_batch(batch, cx);
                });
                if alive.is_err() {
                    break;
                }
            }
        }) };

        Self {
            store,
            client,
            focus_handle,
            list_state,
            header_width: None,
            text_look: None,
            sizes: crate::fork::custom_look::sizes(),
            rendered_row_count: 0,
            motion: motion::ChatMotion::default(),
            find: find::ChatFind::default(),
            composer,
            _subscriptions: vec![sub],
            markdown_cache: HashMap::new(),
            markdown_cache_order: VecDeque::new(),
            selected_file: None,
            next_client_id: 1,
            pending_permission_mode: None,
            mention_cache: FileMentionCache::new(),
            mention_scan_in_flight: None,
            mention_scan_gen: 0,
            mention_matches_cache: None,
            attachments: Vec::new(),
            copied_block: None,
            open_menu: None,
            older_models: false,
            recall_ix: None,
            busy_since: None,
            tick_task: None,
            next_attachment_id: 1,
            window_handle: window.window_handle(),
            look: None,
            _drain_task: drain_task,
        }
    }

    fn apply_client_batch(&mut self, batch: Vec<ClientEvent>, cx: &mut Context<Self>) {
        let prev_perm = self.store.plan.permission_mode.clone();
        let (saw_reseed, clear_pending_perm) =
            apply_ordered_client_events(&mut self.store, batch);
        if clear_pending_perm
            || self.store.plan.permission_mode != prev_perm
            || (self.pending_permission_mode.is_some()
                && self.store.plan.permission_mode == self.pending_permission_mode)
        {
            self.pending_permission_mode = None;
        }
        if saw_reseed {
            self.markdown_cache.clear();
            self.markdown_cache_order.clear();
            self.rendered_row_count = 0;
            self.motion.reset();
            let new_len = self.store.timeline_len();
            self.list_state.reset(new_len);
            self.rendered_row_count = new_len;
            if self.store.scroll_mode == ScrollMode::PinnedBottom && new_len > 0 {
                self.list_state.scroll_to_end();
            }
        } else {
            self.sync_list_state();
        }
        self.find_again(cx);
        self.track_busy(cx);
        if let Some(handoff) = self.store.take_terminal_handoff() {
            // The window is busy drawing or updating this view now: open the terminal after.
            let (window, session) = (self.window_handle, self.store.session_id.clone());
            let view = cx.entity().downgrade();
            cx.defer(move |cx| {
                if let Err(error) = crate::window::fork_session::open_handoff_terminal(window, session, handoff, cx) {
                    tracing::warn!("session handoff: {error}");
                    let _ = view.update(cx, |this, cx| {
                        this.store.terminal_handoff_failed(&error);
                        cx.notify();
                    });
                }
            });
        }
        cx.notify();
    }

    /// Starts the status line's timer when the agent turns busy and stops it when idle.
    fn track_busy(&mut self, cx: &mut Context<Self>) {
        match (self.store.is_busy(), self.busy_since.is_some()) {
            (true, false) => {
                self.busy_since = Some(std::time::Instant::now());
                self.tick_task = Some(cx.spawn(async move |weak, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                        let busy = weak.update(cx, |this, cx| {
                            cx.notify();
                            this.store.is_busy()
                        });
                        if !matches!(busy, Ok(true)) {
                            break;
                        }
                    }
                }));
            }
            (false, true) => {
                self.busy_since = None;
                self.tick_task = None;
            }
            _ => {}
        }
    }

    fn sync_list_state(&mut self) {
        let new_len = self.store.timeline_len();
        if new_len != self.rendered_row_count {
            if new_len > self.rendered_row_count {
                let delta = new_len - self.rendered_row_count;
                // Measured again, not replaced: a reader in one of them keeps their line.
                self.list_state.remeasure_items(self.rendered_row_count.saturating_sub(2)..self.rendered_row_count);
                self.list_state.splice(self.rendered_row_count..self.rendered_row_count, delta);
                let keys: Vec<String> = (self.rendered_row_count..new_len)
                    .filter_map(|ix| self.store.timeline_row(ix).map(|row| row.row_key().to_owned()))
                    .collect();
                self.motion.rows_added(self.rendered_row_count, new_len, keys);
            } else {
                self.list_state.reset(new_len);
                self.motion.reset();
            }
            self.rendered_row_count = new_len;
        } else if new_len > 0 {
            // The last two rows may have changed height: the live one, and the one above a
            // turn-end row (a late tool result lands there after the turn's own end).
            self.list_state.remeasure_items(new_len.saturating_sub(2)..new_len);
        }
        if self.store.scroll_mode == ScrollMode::PinnedBottom && new_len > 0 {
            self.list_state.scroll_to_end();
        }
    }

    fn handle_paste_without_text(&mut self, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        let mut added = false;

        for entry in item.entries() {
            match entry {
                ClipboardEntry::ExternalPaths(ext) => {
                    for path in ext.paths() {
                        if self.attachments.iter().any(|a| a.path == *path) {
                            continue;
                        }
                        let label = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .map(str::to_owned)
                            .unwrap_or_else(|| path.display().to_string());
                        let byte_size = std::fs::metadata(path).ok().map(|m| m.len());
                        let is_image = is_image_path(path);
                        let id = self.next_attachment_id;
                        self.next_attachment_id += 1;
                        self.attachments.push(StagedAttachment {
                            id,
                            label,
                            path: path.clone(),
                            byte_size,
                            is_image,
                        });
                        added = true;
                    }
                }
                ClipboardEntry::Image(img) => {
                    let ext = match img.format {
                        ImageFormat::Jpeg => "jpg",
                        ImageFormat::Gif => "gif",
                        ImageFormat::Webp => "webp",
                        ImageFormat::Svg => "svg",
                        _ => "png",
                    };
                    let ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    let id = self.next_attachment_id;
                    let pid = std::process::id();
                    let file_name = format!("astrolabe-paste-{pid}-{ts}-{id}.{ext}");
                    let path = std::env::temp_dir().join(&file_name);
                    let mut opts = std::fs::OpenOptions::new();
                    opts.write(true).create_new(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt;
                        opts.mode(0o600);
                    }
                    let written = opts
                        .open(&path)
                        .and_then(|mut f| std::io::Write::write_all(&mut f, &img.bytes));
                    if written.is_ok() {
                        self.next_attachment_id += 1;
                        self.attachments.push(StagedAttachment {
                            id,
                            label: file_name,
                            path,
                            byte_size: Some(img.bytes.len() as u64),
                            is_image: true,
                        });
                        added = true;
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }

        if added {
            cx.notify();
        }
    }

    /// Whether a message sent now goes to the agent at work. One being ended reads nothing more.
    fn steers(&self) -> bool {
        self.store.is_busy() && !self.store.stopping().is_some_and(|s| s.ends_agent)
    }

    fn submit_composer(&mut self, explicit_behavior: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.composer.read(cx).value().to_string();
        let text = format_prompt_with_attachments(&raw, &self.attachments);
        if text.is_empty() {
            return;
        }

        let client_id = format!("cli-{}-{}", self.store.session_id, self.next_client_id);
        self.next_client_id += 1;

        let behavior = explicit_behavior
            .map(str::to_owned)
            .or_else(|| self.steers().then(|| "steer".to_owned()));

        let queued = self.client.send(SessionSocketRequest::Send {
            session_id: self.store.session_id.clone(),
            text: text.clone(),
            behavior: behavior.clone(),
            client_id: Some(client_id.clone()),
        });
        if !queued {
            // Keep the text in the composer so nothing typed is lost.
            self.store.record_not_sent();
            self.sync_list_state();
            cx.notify();
            return;
        }
        self.composer.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        self.store.composer_draft.clear();
        self.attachments.clear();
        self.store.record_local_send(client_id, text, behavior);
        self.store.scroll_mode = ScrollMode::PinnedBottom;
        self.list_state.set_follow_mode(FollowMode::Tail);
        self.sync_list_state();
        cx.notify();
    }

    /// The tray's ✕: takes back that one message. The running turn and the other queued
    /// messages are left alone (herdr-app#219).
    fn withdraw_message(&mut self, client_id: &str, cx: &mut Context<Self>) {
        withdraw_one(&self.client, &mut self.store, client_id);
        self.sync_list_state();
        cx.notify();
    }

    fn send_interrupt(&mut self, cx: &mut Context<Self>) {
        if self.store.stopping().is_some() {
            return;
        }
        if self.client.send(SessionSocketRequest::Interrupt {
            session_id: self.store.session_id.clone(),
            cancel_queued: false,
        }) {
            self.store.stop_sent(false);
        } else {
            self.store.record_control_not_sent("Interrupt", false);
            self.sync_list_state();
        }
        cx.notify();
    }

    /// Whether the Stop button shows: the agent is busy, and not just asked to stop.
    fn offers_stop(&self) -> bool {
        self.store.is_busy() && self.store.stopping().is_none_or(|s| s.since.elapsed().as_secs() >= composer::STOP_AGAIN_SECS)
    }

    /// Stop from the keyboard: only while the button shows.
    pub(super) fn press_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.offers_stop() {
            self.send_stop(window, cx);
        }
    }

    fn send_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let back = stop_run(&self.client, &mut self.store);
        if !back.is_empty() {
            let draft = self.composer.read(cx).value().to_string();
            let text = give_back(back, &draft);
            self.composer.update(cx, |input, cx| {
                input.set_value(&text, window, cx);
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
            self.store.composer_draft = text;
        }
        self.sync_list_state();
        cx.notify();
    }

    fn set_effort(&mut self, effort: &str, cx: &mut Context<Self>) {
        if !EFFORT_LEVELS.contains(&effort) {
            return;
        }
        if self.client.send(SessionSocketRequest::SetEffort {
            session_id: self.store.session_id.clone(),
            effort: effort.to_owned(),
        }) {
            self.store.plan.effort = Some(effort.to_owned());
        }
        cx.notify();
    }

    /// The relay takes permission modes for Claude Code sessions only.
    fn can_set_permission_mode(&self) -> bool {
        self.store.plan.harness.as_deref() == Some("claude-code")
    }

    fn set_permission_mode(&mut self, mode: &str, cx: &mut Context<Self>) {
        if !self.can_set_permission_mode() || !is_safe_permission_mode(mode) {
            return;
        }
        if self.client.send(SessionSocketRequest::SetPermissionMode {
            session_id: self.store.session_id.clone(),
            mode: mode.to_owned(),
        }) {
            self.pending_permission_mode = Some(mode.to_owned());
        }
        cx.notify();
    }

    /// Only a model the session listed in its capabilities can be picked.
    fn set_model(&mut self, model: &str, cx: &mut Context<Self>) {
        if !self.store.capabilities.models.iter().any(|m| m == model) {
            return;
        }
        if self.client.send(SessionSocketRequest::SetModel {
            session_id: self.store.session_id.clone(),
            provider: None,
            model: model.to_owned(),
        }) {
            self.store.plan.model = Some(model.to_owned());
        }
        cx.notify();
    }

    fn request_terminal_handoff(&mut self, cx: &mut Context<Self>) {
        if self.client.send(SessionSocketRequest::Handoff {
            session_id: self.store.session_id.clone(),
            target: "terminal".into(),
        }) {
            self.store.terminal_handoff_requested();
        }
        cx.notify();
    }

    fn jump_to_latest(&mut self, cx: &mut Context<Self>) {
        self.store.scroll_mode = ScrollMode::PinnedBottom;
        self.list_state.set_follow_mode(FollowMode::Tail);
        self.list_state.scroll_to_end();
        cx.notify();
    }

    /// Spawns a bounded background `scan_files` for `cwd` if the cache is missing or stale.
    pub(super) fn ensure_mention_scan(&mut self, cwd: PathBuf, cx: &mut Context<Self>) {
        if !self.mention_cache.needs_scan(&cwd) || self.mention_scan_in_flight.as_ref() == Some(&cwd) {
            return;
        }
        self.mention_scan_in_flight = Some(cwd.clone());
        let scan_cwd = cwd.clone();
        cx.spawn(async move |weak, cx| {
            let files = cx
                .background_executor()
                .spawn(async move { scan_files(&scan_cwd, MAX_SCAN_DEPTH, MAX_SCAN_FILES) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.mention_cache.insert_scan(cwd.clone(), files);
                this.mention_scan_gen = this.mention_scan_gen.wrapping_add(1);
                if this.mention_scan_in_flight.as_ref() == Some(&cwd) {
                    this.mention_scan_in_flight = None;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Returns cached fuzzy-ranked `@` mention matches for `(cwd, query)`, recomputing only
    /// when `cwd`, `query`, or the background scan generation changes (never touches disk).
    pub(super) fn cached_mention_matches(&mut self, cwd: &Path, query: &str) -> Vec<String> {
        let scan_gen = self.mention_scan_gen;
        if let Some((cached_cwd, cached_q, cached_gen, matches)) = &self.mention_matches_cache
            && cached_cwd == cwd
            && cached_q == query
            && *cached_gen == scan_gen
        {
            return matches.clone();
        }
        let matches = self.mention_cache.cached_matches(cwd, query);
        self.mention_matches_cache = Some((cwd.to_path_buf(), query.to_owned(), scan_gen, matches.clone()));
        matches
    }
}

/// Maximum number of completed Markdown chunk `TextViewState` entities kept per session.
const MAX_MARKDOWN_CACHE: usize = 256;

/// Free helper so `render_assistant_text` can borrow `self.store.blocks` and `&mut self.markdown_cache`
/// simultaneously without cloning `chunks.completed`.
pub(super) fn cached_markdown_entity(
    cache: &mut HashMap<(u64, usize, u64), Entity<TextViewState>>,
    order: &mut VecDeque<(u64, usize, u64)>,
    key: (u64, usize, u64),
    text: &str,
    cx: &mut Context<SessionView>,
) -> Entity<TextViewState> {
    if let Some(existing) = cache.get(&key) {
        return existing.clone();
    }
    while cache.len() >= MAX_MARKDOWN_CACHE {
        let Some(oldest) = order.pop_front() else {
            break;
        };
        cache.remove(&oldest);
    }
    let text = strip_invisible(text);
    let entity = cx.new(|cx| TextViewState::markdown(&text, cx));
    cache.insert(key, entity.clone());
    order.push_back(key);
    entity
}

impl Focusable for SessionView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SessionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bg = crate::settings::color("background");
        let fg = crate::settings::color("foreground");
        let space = crate::fork::look::space_of(self.window_handle.window_id(), &self.store.session_id);
        let look = crate::fork::look::look(space.as_deref());
        if look.is_some() != self.look.is_some() {
            let hint = if look.is_some() { "Message the agent" } else { HINT };
            self.composer.update(cx, |input, cx| input.set_placeholder_value(hint, cx));
        }
        self.look = look;
        // Under the look the accent is the needs-you gold, so a plain action is filled with the text color.
        let (jump, jump_ink) = if self.look.is_some() { ("solid", "solid_foreground") } else { ("accent", "background") };
        let (jump, jump_ink) = (crate::settings::color(jump), crate::settings::color(jump_ink));

        let text_look = TextLook::current();
        let sizes = crate::fork::custom_look::sizes();
        if text_look != self.text_look || sizes != self.sizes {
            (self.text_look, self.sizes) = (text_look, sizes);
            // Rows off screen keep their old heights until they are measured again.
            self.list_state.remeasure();
        }

        self.find_follows(window);
        let body: AnyElement = match self.store.active_tab {
            SessionTab::Chat if self.store.timeline_len() == 0 => {
                self.render_empty_chat().map_or_else(|| div().into_any_element(), |el| el.into_any_element())
            }
            SessionTab::Chat => {
                let weak = cx.weak_entity();
                let timeline = list(self.list_state.clone(), move |ix, _window, cx| {
                    weak.update(cx, |this, cx| this.render_timeline_row(ix, cx))
                        .unwrap_or_else(|_| div().into_any_element())
                })
                .size_full();

                let detached = self.store.scroll_mode == ScrollMode::DetachedReading && self.store.timeline_len() > 0;

                div()
                    .relative()
                    .flex_1()
                    .w_full()
                    .min_h(px(0.))
                    .overflow_hidden()
                    .child(timeline)
                    .when(detached, |d| {
                        d.child(
                            div()
                                .id("as-jump-latest")
                                .absolute()
                                .bottom(px(10.))
                                .right(px(14.))
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(tokens::radius::PILL)
                                .bg(jump)
                                .text_color(jump_ink)
                                .cursor_pointer()
                                .text_size(tokens::text::META)
                                .font_weight(FontWeight::MEDIUM)
                                .on_click(cx.listener(|this, _, _, cx| this.jump_to_latest(cx)))
                                .child("Jump to latest"),
                        )
                    })
                    .children(self.render_find(cx))
                    .into_any_element()
            }
            SessionTab::Plan => self.render_plan_tab().into_any_element(),
            SessionTab::Files => self.render_files_tab(cx).into_any_element(),
        };

        div()
            .id(ElementId::Name(format!("astrolabe-session-{}", self.store.session_id).into()))
            .track_focus(&self.focus_handle)
            // Esc closes an open chip menu, else Find, wherever focus sits in the pane (a chip click can
            // leave focus on the pane root, outside the composer's own key handler).
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key != "escape" {
                    return;
                }
                if this.open_menu.take().is_some() || (this.finding() && this.close_find(window, cx)) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .text_color(fg)
            .overflow_hidden()
            .child(self.render_header(cx))
            .child(body)
            .child(self.render_composer(cx))
            .relative()
            .on_drop(cx.listener(|this, dropped, window, cx| _ = this.mention_dropped(dropped, window, cx)))
            .child(drop::hint(window, cx))
    }
}

/// Agent text drawn as a single-line label: hidden and bidi characters shown as escapes,
/// as on the approval card, so a label cannot read differently from what it names.
fn vis(text: &str) -> String {
    crate::fork::astrolabe_card::visible(text, false)
}

/// Drops the approval card's hidden characters (bidi controls, zero-width, tag characters,
/// fillers) from agent Markdown before it is parsed, keeping newlines and tabs, so rendered
/// text cannot hide or reorder what the agent wrote.
pub(super) fn strip_invisible(text: &str) -> String {
    text.chars()
        .filter(|&c| c == '\n' || c == '\t' || !crate::fork::astrolabe_card::hidden(c))
        .collect()
}

/// A link in agent Markdown opens only as an http(s) URL with a host, the app's rule for
/// every route out (`herdr-shell` `capability::is_openable_url`). Anything else is ignored.
fn open_link(url: &SharedString, event: &gpui::ClickEvent, _: &mut Window, cx: &mut App) {
    let pressed = match event {
        gpui::ClickEvent::Mouse(click) => matches!(click.up.button, gpui::MouseButton::Left | gpui::MouseButton::Middle),
        gpui::ClickEvent::Keyboard(_) => true,
        gpui::ClickEvent::Touch(click) => !click.long_press,
    };
    if pressed && is_openable_link(url) {
        cx.open_url(url);
    }
}

fn is_openable_link(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|r| r.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '['))
}

/// Takes one queued message back from the client and off the tray.
pub(super) fn withdraw_one(client: &SessionClient, store: &mut ThreadStore, client_id: &str) {
    let unsent = client.withdraw(client_id);
    store.withdraw_queued(client_id, unsent);
}

/// Stops the run and returns the text that never left the app, for the message box. Messages not
/// yet sent are taken back whether or not the Stop itself goes out, so none of them starts
/// the agent again.
pub(super) fn stop_run(client: &SessionClient, store: &mut ThreadStore) -> Vec<String> {
    let unsent: HashSet<String> = store.unechoed().into_iter().filter(|id| client.withdraw(id)).collect();
    let sent = client.send(SessionSocketRequest::Stop { session_id: store.session_id.clone() });
    let back = store.take_back_unsent(&unsent, sent);
    if sent {
        store.stop_sent(true);
    } else {
        store.record_control_not_sent("Stop", !back.is_empty());
    }
    back
}

/// Messages given back, oldest first, then what was already being written.
fn give_back(mut back: Vec<String>, draft: &str) -> String {
    if !draft.trim().is_empty() {
        back.push(draft.to_owned());
    }
    back.join("\n\n")
}

/// Applies a coalesced batch of `ClientEvent`s in strict arrival order by
/// flushing buffered frames before any connection-state transition.
/// Returns `(saw_reseed, clear_pending_permission_mode)`.
fn apply_ordered_client_events(store: &mut ThreadStore, batch: Vec<ClientEvent>) -> (bool, bool) {
    let mut frames = Vec::with_capacity(batch.len());
    let mut saw_reseed = false;
    let mut clear_pending_perm = false;
    for ev in batch {
        match ev {
            ClientEvent::Frame(f) => {
                match &f {
                    super::protocol::SessionSocketFrame::Reseed { reason, .. }
                        if reason != "event_log_disabled" =>
                    {
                        saw_reseed = true;
                    }
                    super::protocol::SessionSocketFrame::Error { op, .. }
                        if op == "set_permission_mode" =>
                    {
                        clear_pending_perm = true;
                    }
                    super::protocol::SessionSocketFrame::Event { event }
                        if matches!(&event.event, super::protocol::RelayEvent::SystemNotice { subtype, message, .. } if subtype == "setting_refused" && message.contains("permission mode")) =>
                    {
                        clear_pending_perm = true;
                    }
                    _ => {}
                }
                frames.push(f);
            }
            ClientEvent::Reconnecting { attempt, error } => {
                if !frames.is_empty() {
                    store.apply_frames(std::mem::take(&mut frames));
                }
                store.stop_lost();
                store.connection = ConnectionState::Reconnecting { attempt, error };
                clear_pending_perm = true;
            }
            ClientEvent::Error(e) => {
                if !frames.is_empty() {
                    store.apply_frames(std::mem::take(&mut frames));
                }
                store.stop_lost();
                store.connection = ConnectionState::Error(e);
                clear_pending_perm = true;
            }
            ClientEvent::Notice(msg) => {
                if !frames.is_empty() {
                    store.apply_frames(std::mem::take(&mut frames));
                }
                // The client's only notice: a Stop it could not deliver.
                store.stop_lost();
                store.push_error_notice(msg);
            }
        }
    }
    if !frames.is_empty() {
        store.apply_frames(frames);
    }
    (saw_reseed, clear_pending_perm)
}

#[cfg(test)]
mod link_tests {
    use super::{
        ClientEvent, ConnectionState, ThreadStore, apply_ordered_client_events, is_openable_link,
        strip_invisible,
    };
    use crate::fork::astrolabe_session::protocol::SessionSocketFrame;

    #[test]
    fn only_http_links_with_a_host_open() {
        assert!(is_openable_link("https://example.com/x"));
        assert!(is_openable_link("HTTP://example.com"));
        assert!(!is_openable_link("file:///etc/passwd"));
        assert!(!is_openable_link("javascript:alert(1)"));
        assert!(!is_openable_link("https:///nohost"));
        assert!(!is_openable_link("x-custom://do"));
    }

    #[test]
    fn markdown_loses_bidi_and_tag_characters() {
        assert_eq!(strip_invisible("a\u{202E}b\u{E0041}c\u{200B}d"), "abcd");
        assert_eq!(strip_invisible("line\n\tcode"), "line\n\tcode");
    }

    /// Nobody knows if a Stop arrived once the connection drops: "Stopping" must not outlive it.
    #[test]
    fn a_lost_connection_ends_the_wait_for_a_stop() {
        for ev in [
            ClientEvent::Reconnecting { attempt: 1, error: None },
            ClientEvent::Error("too old".into()),
            ClientEvent::Notice("Stop was not delivered".into()),
        ] {
            let mut store = ThreadStore::new("s1");
            store.plan.state = "working".into();
            store.stop_sent(true);
            assert!(store.stopping().is_some());
            apply_ordered_client_events(&mut store, vec![ev]);
            assert!(store.stopping().is_none() && store.is_busy());
        }
    }

    #[test]
    fn batch_preserves_connection_state_order() {
        let mut store = ThreadStore::new("s1");
        let (_, clear_perm) = apply_ordered_client_events(
            &mut store,
            vec![
                ClientEvent::Frame(SessionSocketFrame::Live { session_id: "s1".into(), seq: 1 }),
                ClientEvent::Reconnecting { attempt: 1, error: Some("closed".into()) },
            ],
        );
        assert!(clear_perm);
        assert!(matches!(store.connection, ConnectionState::Reconnecting { attempt: 1, .. }));

        let (_, _) = apply_ordered_client_events(
            &mut store,
            vec![
                ClientEvent::Reconnecting { attempt: 2, error: Some("retry".into()) },
                ClientEvent::Frame(SessionSocketFrame::Live { session_id: "s1".into(), seq: 2 }),
            ],
        );
        assert_eq!(store.connection, ConnectionState::Live);
    }

    #[test]
    fn code_block_highlighter_styles_rust_and_aliases() {
        use super::{CODE_BLOCK_HIGHLIGHTER, CodeBlock};

        let rust_block = CodeBlock::from_code("fn main() { let s = \"hi\"; }", Some("rust"));
        let runs = (CODE_BLOCK_HIGHLIGHTER)(&rust_block);
        assert!(runs.iter().any(|(_, style)| style.color.is_some()), "expected colored runs for rust: {runs:?}");

        let ts_block = CodeBlock::from_code("const x = \"hello\";", Some("ts"));
        let ts_runs = (CODE_BLOCK_HIGHLIGHTER)(&ts_block);
        assert!(ts_runs.iter().any(|(_, style)| style.color.is_some()), "expected colored runs for ts: {ts_runs:?}");

        let plain = CodeBlock::from_code("plain text", None::<&str>);
        assert!((CODE_BLOCK_HIGHLIGHTER)(&plain).is_empty());

        let unknown = CodeBlock::from_code("foo bar", Some("no-such-lang-xyz"));
        assert!((CODE_BLOCK_HIGHLIGHTER)(&unknown).is_empty());

        // Oversized blocks (> 64 KiB) bail out without stalling.
        let giant = CodeBlock::from_code("let x = 1;\n".repeat(7000), Some("rust"));
        assert!((CODE_BLOCK_HIGHLIGHTER)(&giant).is_empty());

        // Individual lines > 4096 bytes are skipped while later lines still highlight.
        let long_line = format!("let a = \"{}\";\nfn after() {{}}\n", "x".repeat(4200));
        let mixed = CodeBlock::from_code(long_line, Some("rust"));
        let mixed_runs = (CODE_BLOCK_HIGHLIGHTER)(&mixed);
        assert!(mixed_runs.iter().any(|(r, s)| r.start > 4200 && s.color.is_some()));
    }
}

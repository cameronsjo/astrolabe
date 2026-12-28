//! FORK(find): Find (⌘F) in a Chat: the bar over its top right corner, and going from place to place in the
//! messages, yours and the agent's. It looks and works like the panes' own (`find.js`, `docs/fork/interactions.md`).
//!
//! What is searched is the text as drawn, so a link's address is not found. Markdown is read for that off the
//! main thread, once a piece: a long chat has thousands. What the agent is still writing is found once its
//! paragraph is done.

use crate::fork::look::{icon, Icon};
use super::super::{markdown::MarkdownChunks, store::BlockState};
use super::*;
use gpui::{StyledText, Task};
use gpui_base::{
    input::{Input, InputState},
    text::{RenderedText, fork_find_in, fork_render_markdown},
};
use std::sync::OnceLock;

/// The places looked for, as in the other panes.
const MOST: usize = 1000;
/// The chunk number of a message that is one piece: yours.
const WHOLE: usize = usize::MAX;

/// A piece of a message: its block, its chunk and what it reads, as `markdown_cache` has them: the chunk's hash, or the
/// block's version for one with no hash.
type Key = (u64, usize, u64);

/// A piece's text, and how it is drawn.
struct Piece {
    key: Key,
    text: String,
    drawn: OnceLock<Option<RenderedText>>,
}

impl Piece {
    fn find(&self, words: &str, row: usize, most: usize, out: &mut Vec<Place>) {
        if self.key.1 == WHOLE {
            out.extend(fork_find_in(&self.text, words, most).into_iter().map(|at| Place { key: self.key, row, source: at.clone(), at }));
        } else if let Some(drawn) = self.drawn.get_or_init(|| fork_render_markdown(&self.text, false)) {
            let places = drawn.fork_find(words, most).into_iter();
            out.extend(places.filter_map(|at| Some(Place { key: self.key, row, source: drawn.fork_source_of(&at)?, at })));
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Place {
    key: Key,
    row: usize,
    /// In the text as drawn, and in what it was written as.
    at: Range<usize>,
    source: Range<usize>,
}

#[derive(Default)]
pub(super) struct ChatFind {
    shown: bool,
    input: Option<Entity<InputState>>,
    /// What had the keyboard before the bar.
    before: Option<FocusHandle>,
    words: String,
    pieces: HashMap<Key, Arc<Piece>>,
    /// The rows' pieces as last searched, and for which words.
    asked: Vec<(usize, Key)>,
    /// The search that runs; `again` when the messages changed meanwhile.
    search: Option<Task<()>>,
    again: bool,
    /// The places, once the words were searched.
    places: Option<Vec<Place>>,
    current: usize,
    /// The words changed, so what is found next is gone to.
    eager: bool,
    /// The place to bring on screen when its message is drawn.
    reveal: Option<Place>,
    /// A place was just gone to: only once that is drawn is it known whether the chat left its end.
    went: bool,
}

impl ChatFind {
    fn count(&self) -> usize {
        self.places.as_ref().map_or(0, |places| places.len().min(MOST))
    }

    fn says(&self) -> String {
        match (&self.places, self.count()) {
            (Some(_), 0) => "No matches".into(),
            (Some(places), n) => format!("{} / {n}{}", self.current + 1, if places.len() > MOST { "+" } else { "" }),
            (None, _) => String::new(),
        }
    }

    /// Takes what was found. `top`: the first row on screen; None at the end of the chat.
    fn take(&mut self, places: Vec<Place>, top: Option<usize>) {
        let n = places.len().min(MOST);
        let found = if self.eager {
            // The first on screen or below, else the nearest above: a chat is mostly read at its end.
            top.and_then(|top| places[..n].iter().position(|p| p.row >= top))
        } else {
            let was = self.places.as_ref().and_then(|places| places.get(self.current));
            was.and_then(|was| places[..n].iter().position(|p| (p.key.0, p.key.1, p.at.start) == (was.key.0, was.key.1, was.at.start)).or_else(|| places[..n].iter().position(|p| p.row >= was.row)))
        };
        self.current = found.unwrap_or(n.saturating_sub(1));
        self.places = Some(places);
    }

    /// The marks of one piece, as places in what it was written as.
    fn marks(&self, key: Key) -> Vec<(Range<usize>, gpui::Hsla)> {
        let Some(places) = self.places.as_ref().filter(|_| self.shown) else { return Vec::new() };
        let accent = crate::settings::color("accent");
        let marked = places.iter().take(MOST).enumerate().filter(|(_, p)| p.key == key);
        marked.map(|(i, p)| (p.source.clone(), accent.opacity(if i == self.current { 0.55 } else { 0.22 }))).collect()
    }

    /// Marks the words in an agent's piece, and brings the place gone to on screen when it is in it.
    pub(super) fn in_markdown(&mut self, key: Key, state: &Entity<TextViewState>, view: TextView, cx: &mut App) -> TextView {
        if let Some(place) = self.reveal.take_if(|place| place.key == key) {
            // A big piece is read in the background, and drawn again after.
            let ready = state.update(cx, |state, cx| state.rendered_text().len() >= place.at.end && state.reveal_range(place.at.clone(), cx).is_ok());
            if !ready {
                self.reveal = Some(place);
            }
        }
        self.marks(key).into_iter().fold(view, |view, (at, color)| view.highlight_source_range(at, color))
    }
}

impl SessionView {
    /// Opens Find, or picks its words when it is open. Nothing without messages on screen.
    pub(in crate::fork::astrolabe_session) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.store.active_tab != SessionTab::Chat || self.store.timeline_len() == 0 {
            return;
        }
        let input = self.find.input.clone().unwrap_or_else(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
            let heard = cx.subscribe(&input, |this, input, ev: &InputEvent, cx| match ev {
                InputEvent::Change => {
                    let words = input.read(cx).value().to_string();
                    let words = if words.trim().is_empty() { String::new() } else { words };
                    // Return says so too, with nothing changed.
                    if words != this.find.words {
                        this.find.words = words;
                        this.find.eager = true;
                        this.search(true, cx);
                    }
                }
                InputEvent::PressEnter { shift, .. } => this.find_step(!shift, cx),
                _ => {}
            });
            self._subscriptions.push(heard);
            self.find.input = Some(input.clone());
            input
        });
        if !self.find.shown {
            self.find.shown = true;
            self.find.before = window.focused(cx);
            self.find.eager = true;
            self.search(true, cx);
        }
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        cx.notify();
    }

    /// Whether the bar is on screen: it stays open behind the other tabs, where Escape is not for it.
    pub(super) fn finding(&self) -> bool {
        self.find.shown && self.store.active_tab == SessionTab::Chat && self.store.timeline_len() > 0
    }

    /// Closes it and gives the keyboard back; false when it wasn't open.
    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !std::mem::take(&mut self.find.shown) {
            return false;
        }
        self.find.reveal = None;
        self.find.search = None;
        let back = self.find.before.take().unwrap_or_else(|| self.focus_handle.clone());
        back.focus(window, cx);
        cx.notify();
        true
    }

    /// The messages changed, or may have.
    pub(super) fn find_again(&mut self, cx: &mut Context<Self>) {
        if self.find.shown && !self.find.words.is_empty() {
            self.search(false, cx);
        }
    }

    /// The pieces of every message in order: its row, key and text.
    fn find_pieces(&self) -> impl Iterator<Item = (usize, Key, &str)> {
        (0..self.store.timeline_len()).flat_map(|row| {
            let ix = match self.store.timeline_row(row) {
                Some(TimelineRow::User { block_index, .. } | TimelineRow::AssistantText { block_index, .. }) => *block_index,
                _ => return Vec::new(),
            };
            let Some(block) = self.store.blocks.get(ix) else { return Vec::new() };
            match &block.kind {
                BlockKind::User { text, .. } => vec![(row, (block.id, WHOLE, block.version), text.as_str())],
                BlockKind::AssistantText { chunks, complete, .. } => {
                    let done = chunks.completed.iter().map(|chunk| (row, (block.id, chunk.index, chunk.hash), chunk.text.as_str()));
                    done.chain(last_piece(block, chunks, *complete).map(|(key, text)| (row, key, text))).collect()
                }
                _ => Vec::new(),
            }
        })
    }

    /// Searches off the main thread. `anew`: for other words; else only when there is something new to read.
    fn search(&mut self, anew: bool, cx: &mut Context<Self>) {
        if self.find.words.is_empty() {
            (self.find.search, self.find.places, self.find.again) = (None, None, false);
            cx.notify();
            return;
        }
        if !anew && self.find.search.is_some() {
            self.find.again = true;
            return;
        }
        let rows: Vec<(usize, Key)> = self.find_pieces().map(|(row, key, _)| (row, key)).collect();
        if !anew && rows == self.find.asked {
            return;
        }
        let mut pieces = HashMap::with_capacity(rows.len());
        for (_, key, text) in self.find_pieces() {
            let piece = self.find.pieces.get(&key).cloned();
            pieces.insert(key, piece.unwrap_or_else(|| Arc::new(Piece { key, text: if key.1 == WHOLE { text.to_owned() } else { strip_invisible(text) }, drawn: OnceLock::new() })));
        }
        let jobs: Vec<(usize, Arc<Piece>)> = rows.iter().filter_map(|(row, key)| Some((*row, pieces.get(key)?.clone()))).collect();
        (self.find.pieces, self.find.asked, self.find.again) = (pieces, rows, false);
        if anew {
            self.find.places = None;
        }
        let words = self.find.words.clone();
        self.find.search = Some(cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move {
                let mut places = Vec::new();
                for (row, piece) in jobs {
                    // One more than are gone to, to say there are more.
                    if places.len() > MOST {
                        break;
                    }
                    piece.find(&words, row, MOST + 1 - places.len(), &mut places);
                }
                places
            });
            let found = found.await;
            let _ = this.update(cx, |this, cx| this.found(found, cx));
        }));
        cx.notify();
    }

    fn found(&mut self, places: Vec<Place>, cx: &mut Context<Self>) {
        self.find.search = None;
        let top = Some(self.list_state.logical_scroll_top().item_ix).filter(|top| *top < self.store.timeline_len());
        self.find.take(places, top);
        if std::mem::take(&mut self.find.eager) {
            self.show_place(cx);
        }
        if std::mem::take(&mut self.find.again) {
            self.search(false, cx);
        }
        cx.notify();
    }

    fn find_step(&mut self, on: bool, cx: &mut Context<Self>) {
        let n = self.find.count();
        if n == 0 {
            return;
        }
        self.find.current = (self.find.current + if on { 1 } else { n - 1 }) % n;
        self.show_place(cx);
        cx.notify();
    }

    /// Brings the current place on screen: its message first, then the line, once that is drawn.
    fn show_place(&mut self, cx: &mut Context<Self>) {
        let Some(place) = self.find.places.as_ref().and_then(|places| places.get(self.find.current)).cloned() else { return };
        let view = self.list_state.viewport_bounds();
        // A list at its end gives no bounds, so it scrolls, which is also what lets go of the end.
        if self.list_state.bounds_for_item(place.row).is_none_or(|row| !row.intersects(&view)) {
            self.list_state.scroll_to(gpui::ListOffset { item_ix: place.row, offset_in_item: px(0.) });
        }
        // Else the next word the agent writes would take the chat back to its end.
        self.store.scroll_mode = ScrollMode::DetachedReading;
        (self.find.reveal, self.find.went) = (Some(place), true);
        cx.notify();
    }

    /// Whether the chat follows its end while Find is open: it goes on when the place is its very end.
    pub(super) fn find_follows(&mut self, window: &mut Window) {
        if std::mem::take(&mut self.find.went) {
            window.request_animation_frame();
        } else if self.find.shown && self.find.reveal.is_none() {
            self.store.scroll_mode = if self.list_state.is_following_tail() { ScrollMode::PinnedBottom } else { ScrollMode::DetachedReading };
        }
    }

    /// Marks the words in one of your messages, the same way.
    pub(super) fn find_in_text(&self, block: &BlockState, text: &str, cx: &Context<Self>) -> AnyElement {
        let text = SharedString::from(text.to_owned());
        if !self.find.shown {
            return text.into_any_element();
        }
        let key = (block.id, WHOLE, block.version);
        let marks = self.find.marks(key).into_iter().map(|(at, color)| (at, HighlightStyle { background_color: Some(color), ..Default::default() }));
        let text = StyledText::new(text).with_highlights(marks);
        let Some(place) = self.find.reveal.clone().filter(|place| place.key == key) else { return text.into_any_element() };
        let (layout, this) = (text.layout().clone(), cx.weak_entity());
        div()
            .on_children_prepainted(move |_, window, cx| {
                if let Some(at) = layout.position_for_index(place.at.start) {
                    window.request_autoscroll(gpui::Bounds::new(at, gpui::size(px(1.), layout.line_height())));
                }
                let _ = this.update(cx, |this, _| this.find.reveal = None);
            })
            .child(text)
            .into_any_element()
    }

    pub(super) fn render_find(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let input = self.find.input.as_ref().filter(|_| self.find.shown)?;
        let (dim, fg, hover) = (crate::settings::color("dim"), crate::settings::color("foreground"), crate::settings::color("hover"));
        let off = self.find.count() == 0;
        let key = |id: &'static str, mark: Icon, name: &'static str| {
            div().id(id).group(id).size(px(24.)).flex_none().flex().items_center().justify_center().rounded(tokens::radius::CONTROL).aria_label(name).child(icon(mark, px(14.), dim).when(!off || mark == Icon::Close, |i| i.group_hover(id, move |s| s.text_color(fg))))
        };
        let live = |el: gpui::Stateful<gpui::Div>| el.cursor_pointer().hover(move |s| s.bg(hover)).active(|s| s.bg(tokens::press()));
        let step = |el: gpui::Stateful<gpui::Div>, on: bool, cx: &mut Context<Self>| {
            if off {
                return el.opacity(tokens::state::DISABLED);
            }
            // Going by the arrows leaves the keyboard in the box, so Return goes on from there.
            live(el).on_click(cx.listener(move |this, _, window, cx| {
                this.find_step(on, cx);
                if let Some(input) = this.find.input.clone() {
                    input.update(cx, |input, cx| input.focus(window, cx));
                }
            }))
        };
        Some(
            div().absolute().top(px(8.)).left(px(8.)).right(px(8.)).flex().justify_end().child(
                div()
                    .id("find-bar")
                    .occlude()
                    .w(px(300.))
                    .max_w(gpui::relative(1.))
                    .h(px(36.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .gap(px(4.))
                    .flex()
                    .items_center()
                    .rounded(tokens::radius::CARD)
                    .border_1()
                    .border_color(crate::settings::color("border"))
                    .bg(crate::settings::color("popover"))
                    .shadow_md()
                    .text_size(tokens::text::BODY)
                    .text_color(fg)
                    .child(div().flex_1().min_w(px(0.)).child(Input::new(input)))
                    .child(div().flex_none().text_size(tokens::text::META).text_color(dim).child(SharedString::from(self.find.says())))
                    .child(step(key("find-previous", Icon::ChevronUp, "Previous"), false, cx))
                    .child(step(key("find-next", Icon::ChevronDown, "Next"), true, cx))
                    .child(live(key("find-close", Icon::Close, "Close")).on_click(cx.listener(|this, _, window, cx| {
                        this.close_find(window, cx);
                    }))),
            ),
        )
    }
}

/// What a finished message ends in: its last paragraph has no line after it, so it is in no finished chunk.
pub(super) fn last_piece<'a>(block: &BlockState, chunks: &'a MarkdownChunks, complete: bool) -> Option<(Key, &'a str)> {
    let text = chunks.streaming.as_str();
    (complete && !text.trim().is_empty()).then(|| ((block.id, chunks.completed.len(), block.version), text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fork::astrolabe_session::protocol::SessionSocketFrame;
    use serde_json::{Value, json};

    fn frame(events: &[Value], from: usize) -> SessionSocketFrame {
        let events: Vec<Value> = events
            .iter()
            .enumerate()
            .map(|(i, event)| {
                let mut event = event.clone();
                event["sessionId"] = json!("s");
                json!({ "seq": from + i, "tsMs": 1, "sessionId": "s", "event": event })
            })
            .collect();
        serde_json::from_value(json!({ "frame": "seed", "session_id": "s", "earliest_seq": 1, "latest_seq": from + events.len() - 1, "events": events })).unwrap()
    }

    fn said(id: &str, text: &str) -> [Value; 2] {
        [
            json!({ "type": "turn.delta", "messageId": id, "channel": "text", "text": text, "blockIndex": 0 }),
            json!({ "type": "block.stop", "messageId": id, "blockIndex": 0 }),
        ]
    }

    #[gpui::test]
    fn finds_words_in_the_messages(cx: &mut gpui::TestAppContext) {
        cx.update(gpui_base::init);
        let (view, cx) = cx.add_window_view(|window, cx| SessionView::new("s".into(), window, cx));
        let filler = "Some more lines.\n\n".repeat(60);
        let mut events = vec![json!({ "type": "user.message", "messageId": "u1", "text": format!("Find the CAT.\n{filler}") })];
        events.extend(said("m1", &format!("A **cat** and a [dog](https://cat.example).\n\n{filler}The last cat")));
        events.push(json!({ "type": "user.message", "messageId": "u2", "text": "Thanks" }));
        let feed = |view: &Entity<SessionView>, cx: &mut gpui::VisualTestContext, events: &[Value], from: usize| {
            view.update(cx, |view, cx| view.apply_client_batch(vec![ClientEvent::Frame(frame(events, from))], cx));
        };
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..4 {
                cx.run_until_parked();
                cx.update(|window, cx| {
                    window.simulate_next_frame(cx);
                    window.draw(cx).clear(cx);
                });
            }
        };
        let says = |view: &Entity<SessionView>, cx: &mut gpui::VisualTestContext| view.read_with(cx, |view, _| (view.find.shown, view.find.says()));
        // Nothing to look in: nothing opens.
        view.update_in(cx, |view, window, cx| view.open_find(window, cx));
        assert!(!says(&view, cx).0);

        feed(&view, cx, &events, 1);
        settle(cx);
        assert!(view.read_with(cx, |view, _| view.list_state.is_following_tail()));
        view.update_in(cx, |view, window, cx| view.open_find(window, cx));
        settle(cx);
        // At the end, so the nearest one: the last. A link's address is no place.
        cx.simulate_input("cat");
        settle(cx);
        assert_eq!(says(&view, cx), (true, "3 / 3".into()));
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert_eq!(says(&view, cx).1, "1 / 3");
        assert_eq!(view.read_with(cx, |view, _| view.list_state.logical_scroll_top().item_ix), 0);
        for (key, place) in [("enter", "2 / 3"), ("shift-enter", "1 / 3"), ("shift-enter", "3 / 3")] {
            cx.simulate_keystrokes(key);
            settle(cx);
            assert_eq!(says(&view, cx).1, place, "{key}");
        }
        // Its line is on screen, not just its message's top.
        view.read_with(cx, |view, _| {
            assert!(view.list_state.logical_scroll_top().offset_in_item > px(200.), "{:?}", view.list_state.logical_scroll_top());
            assert!(view.find.reveal.is_none());
        });
        // More arrives: it is counted, and the chat stays where it is.
        let top = view.read_with(cx, |view, _| view.list_state.logical_scroll_top());
        feed(&view, cx, &said("m2", "Another cat."), 5);
        settle(cx);
        assert_eq!(says(&view, cx).1, "3 / 4");
        view.read_with(cx, |view, _| assert_eq!((view.list_state.logical_scroll_top().item_ix, view.list_state.logical_scroll_top().offset_in_item), (top.item_ix, top.offset_in_item)));
        // In a long last message, with the chat following its end: up to its first line, and the end is let go.
        feed(&view, cx, &said("m3", &format!("One zebra.\n\n{filler}The end")), 7);
        view.update(cx, |view, cx| view.jump_to_latest(cx));
        settle(cx);
        cx.simulate_keystrokes("secondary-a");
        cx.simulate_input("zebra");
        settle(cx);
        let line = |view: &SessionView| (view.list_state.is_following_tail(), view.store.scroll_mode, view.list_state.logical_scroll_top().item_ix);
        let last = view.read_with(cx, |view, _| view.store.timeline_len() - 1);
        let at = view.read_with(cx, |view, _| line(view));
        assert_eq!((at.0, at.1), (false, ScrollMode::DetachedReading));
        assert!(at.2 <= last && view.read_with(cx, |view, _| view.list_state.logical_scroll_top().offset_in_item < px(60.)), "{at:?}");
        // Behind another tab it is not on screen, so Escape is not for it.
        view.update(cx, |view, cx| {
            view.store.active_tab = SessionTab::Plan;
            assert!(!view.finding());
            view.store.active_tab = SessionTab::Chat;
            cx.notify();
        });
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(!says(&view, cx).0);
        assert!(view.read_with(cx, |view, _| view.find.marks((0, 0, 0)).is_empty()));
    }
}

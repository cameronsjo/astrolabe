//! FORK(textview-scroll): a mod scrolls a `TextView` to a place in its
//! Markdown and hears where it is scrolled (CAM-3212).
//!
//! Two builder calls on a `TextView`, recorded like `highlight_range` and
//! `on_selection_change` and read here from the node's ops:
//!
//! - `scroll_to_offset(offset, align?, request?)` scrolls so the text at
//!   `offset`, a UTF-16 offset of the Markdown source (the unit
//!   `selection.range` and `highlight_range` use), is on screen. `align` is
//!   `"nearest"` (the default: the least scrolling that shows its line),
//!   `"top"` or `"center"` (the block holding it goes to the top or the
//!   middle; in a block taller than the view, `"top"` puts the line itself
//!   there, unless the block's last screenful already shows it). `"hold"` is
//!   for a text that changed: the block holding `offset` in the new text goes
//!   where the top block was in the old one, scrolled as far into it, in the
//!   frame that first shows the new text. The view carries a request out once: a later frame or render
//!   with the same `(offset, align, request)` leaves the position alone, so a
//!   script that wants the same jump again passes a new `request` number.
//! - `on_scroll_change(handler)` reports `{ offset, at_top, at_end }` when any
//!   of them changes: `offset` is where the top-level block at the top edge
//!   of the view starts, in the same UTF-16 units.
//!
//! Both act on a Markdown `scrollable(true)` view, whose blocks are the rows
//! of a list. A view that does not scroll itself reports nothing, and a
//! request on it waits unspent: it runs if the view becomes scrollable, so a
//! request is carried out only once the list has a laid-out viewport. An
//! HTML view ignores both: its blocks carry no source spans, so there is
//! nothing to map an offset to.
//!
//! An offset past the end of the text waits: it is tried again when the text
//! changes, so a script can ask for the end of a document that is still
//! growing.
//!
//! The upstream seams are the `TextView` arm in `materialize.rs`, which calls
//! [`materialize`] through `fork_text_colors.rs`, and the method names in the script engine's tables; the
//! block math lives in gpui-base's `text/fork_scroll.rs`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ListOffset, Pixels, SharedString, Window, px,
};
use gpui_base::TextViewState;

use crate::{
    HostValue, ShellRuntime,
    script_callback::ScriptCallbackRoute,
    spec::{SpecNode, SpecOp, TextViewFormat, TextViewSpec},
    value::Bridged,
};

/// The `TextView` arm of upstream's `materialize_component`: `draw` is its
/// `materialize_text_view`, called unchanged, and the drawn view is wrapped
/// when the node asks for a scroll or a report.
pub(crate) fn materialize<P>(
    draw: fn(&Rc<ShellRuntime>, TextViewSpec, P, &mut App) -> AnyElement,
    runtime: &Rc<ShellRuntime>,
    node: &SpecNode,
    spec: TextViewSpec,
    parts: P,
    cx: &mut App,
) -> AnyElement {
    let scroll = Scroll::read(runtime, node, &spec);
    scroll.wrap(draw(runtime, spec, parts, cx))
}

/// The method that asks for a scroll.
pub(crate) const SCROLL_TO_OFFSET: &str = "scroll_to_offset";
/// The handler that hears the scroll position.
pub(crate) const ON_SCROLL_CHANGE: &str = "on_scroll_change";
/// FORK(find): the words to look for, and the handler that hears their places.
pub(crate) const FIND_WORDS: &str = "find_words";
pub(crate) const ON_FIND: &str = "on_find";
/// The most places a script hears of.
const FOUND: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Nearest,
    Top,
    Center,
    /// Where the top block was, scrolled as far into it.
    Hold,
}

impl Align {
    fn parse(value: Option<&Bridged>) -> Option<Self> {
        match value {
            None | Some(Bridged::Nil) => Some(Self::Nearest),
            Some(Bridged::Str(name)) => match name.as_str() {
                "nearest" => Some(Self::Nearest),
                "top" => Some(Self::Top),
                "center" => Some(Self::Center),
                "hold" => Some(Self::Hold),
                _ => None,
            },
            Some(_) => None,
        }
    }
}

/// One `scroll_to_offset` call. Two equal requests are the same request.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Request {
    offset: usize,
    align: Align,
    request: f64,
}

impl Request {
    fn parse(args: &[Bridged]) -> Option<Self> {
        let offset = match args.first() {
            Some(Bridged::Number(offset)) if offset.is_finite() && *offset >= 0.0 => {
                *offset as usize
            }
            _ => {
                tracing::warn!("scroll_to_offset(offset, align, request) ignored: bad offset");
                return None;
            }
        };
        let Some(align) = Align::parse(args.get(1)) else {
            tracing::warn!(
                "scroll_to_offset ignored: align must be \"nearest\", \"top\", \"center\" or \"hold\""
            );
            return None;
        };
        let request = match args.get(2) {
            None | Some(Bridged::Nil) => 0.0,
            Some(Bridged::Number(request)) if request.is_finite() => *request,
            Some(_) => {
                tracing::warn!("scroll_to_offset ignored: request must be a number");
                return None;
            }
        };
        Some(Self {
            offset,
            align,
            request,
        })
    }
}

/// What `on_scroll_change` hands a script.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Report {
    offset: usize,
    at_top: bool,
    at_end: bool,
}

impl Report {
    fn value(self) -> HostValue {
        HostValue::Object(vec![
            ("offset".into(), HostValue::Number(self.offset as f64)),
            ("at_top".into(), HostValue::Bool(self.at_top)),
            ("at_end".into(), HostValue::Bool(self.at_end)),
        ])
    }
}

/// The second frame of a `"top"` or `"center"` request: the block was
/// scrolled to the top, and now that it is laid out it can be placed.
#[derive(Clone, Copy)]
struct Placing {
    block: usize,
    align: Align,
    byte: usize,
    /// Frames the block was not laid out yet; given up at [`PLACING_FRAMES`].
    waited: u8,
}

/// How many frames a placement waits for its block to be laid out before it
/// gives up, so a block that never shows does not ask for frames forever.
const PLACING_FRAMES: u8 = 4;

/// Where the list stood when it last reported: the frame after, nothing is
/// computed unless one of these moved. `source` is the parsed text, held so
/// its allocation cannot be freed and reused by a later parse of the same
/// length: equal pointers then mean the same parse.
#[derive(Clone)]
struct Seen {
    item_ix: usize,
    at_top: bool,
    at_end: bool,
    source: SharedString,
}

impl Seen {
    fn same(&self, other: &Self) -> bool {
        self.item_ix == other.item_ix
            && self.at_top == other.at_top
            && self.at_end == other.at_end
            && same_text(&self.source, &other.source)
    }
}

/// The top block each frame laid the list out from, for the tests.
#[cfg(test)]
thread_local! {
    static LAID_FROM: std::cell::RefCell<Vec<usize>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What a view remembers between frames.
#[derive(Default)]
struct Memory {
    /// The view's own keyed state, found once.
    state: Option<Entity<TextViewState>>,
    /// The script's text and the parsed text last found equal.
    matched: Option<(SharedString, SharedString)>,
    applied: Option<Request>,
    /// A request that could not be carried out, and the text it failed on:
    /// it is tried again when the text changes.
    failed: Option<(Request, SharedString)>,
    placing: Option<Placing>,
    /// How far into its top block the view was scrolled when it was last laid
    /// out: a new text can reset the list before a `"hold"` is carried out.
    within: Pixels,
    seen: Option<Seen>,
    reported: Option<Report>,
    /// The words last looked for, and the parsed text they were looked for in.
    found: Option<(SharedString, SharedString)>,
}

/// The identity of a string's allocation: equal for clones of one `SharedString`.
fn identity(text: &SharedString) -> (usize, usize) {
    (text.as_ptr() as usize, text.len())
}

/// Equal texts, by allocation and length first and by content only when
/// those cannot decide.
fn same_text(a: &SharedString, b: &SharedString) -> bool {
    a.len() == b.len() && (a.as_ptr() == b.as_ptr() || a == b)
}

/// The key the wrapper's memory is kept under, inside the view's id.
const MEMORY_KEY: SharedString = SharedString::new_static("fork-text-scroll");

/// The scroll calls on one `TextView` node.
pub(crate) struct Scroll {
    id: SharedString,
    source: SharedString,
    request: Option<Request>,
    on_change: Option<ScriptCallbackRoute>,
    find: Option<SharedString>,
    on_find: Option<ScriptCallbackRoute>,
}

impl Scroll {
    /// Reads the scroll calls off `node`, the `TextView` `spec` describes.
    fn read(runtime: &Rc<ShellRuntime>, node: &SpecNode, spec: &TextViewSpec) -> Self {
        let mut request = None;
        let mut on_change = None;
        let (mut find, mut on_find) = (None, None);
        let ops = node.ops();
        if spec.format != TextViewFormat::Markdown {
            if ops.iter().any(|op| {
                matches!(op, SpecOp::Method(name, _) if *name == SCROLL_TO_OFFSET)
                    || matches!(op, SpecOp::Callback(name, _) if *name == ON_SCROLL_CHANGE)
            }) {
                tracing::debug!("scroll_to_offset and on_scroll_change act on Markdown views only");
            }
            return Self {
                id: spec.id.clone(),
                source: spec.text.clone(),
                request,
                on_change,
                find,
                on_find,
            };
        }
        for op in ops {
            match op {
                SpecOp::Method(name, args) if *name == SCROLL_TO_OFFSET => {
                    request = Request::parse(args);
                }
                SpecOp::Callback(name, callback) if *name == ON_SCROLL_CHANGE => {
                    on_change = Some(ScriptCallbackRoute::new(Rc::downgrade(runtime), *callback));
                }
                SpecOp::Method(name, args) if *name == FIND_WORDS => match args.first() {
                    Some(Bridged::Str(words)) => find = Some(SharedString::from(words.to_string())),
                    _ => tracing::warn!("find_words(words) ignored: words must be text"),
                },
                SpecOp::Callback(name, callback) if *name == ON_FIND => {
                    on_find = Some(ScriptCallbackRoute::new(Rc::downgrade(runtime), *callback));
                }
                _ => {}
            }
        }
        Self {
            id: spec.id.clone(),
            source: spec.text.clone(),
            request,
            on_change,
            find,
            on_find,
        }
    }

    /// `element`, the drawn `TextView`, unchanged when the node made no scroll call.
    fn wrap(self, element: AnyElement) -> AnyElement {
        if self.request.is_none() && self.on_change.is_none() && self.on_find.is_none() {
            return element;
        }
        ScrollingTextView {
            inner: element,
            scroll: self,
        }
        .into_any_element()
    }
}

struct ScrollingTextView {
    inner: AnyElement,
    scroll: Scroll,
}

impl Element for ScrollingTextView {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.scroll.before_layout(window, cx);
        // The view's list lays out in its prepaint, so after this the rows
        // are where this frame shows them.
        self.inner.prepaint(window, cx);
        self.scroll.after_layout(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
    }
}

impl Scroll {
    fn memory(&self, window: &mut Window, cx: &mut App) -> Entity<Memory> {
        window.with_id(ElementId::Name(self.id.clone()), |window| {
            window.use_keyed_state(MEMORY_KEY, cx, |_, _| Memory::default())
        })
    }

    /// Carries out a `"hold"` before the list lays the new text out, so no
    /// frame shows it anywhere else.
    fn before_layout(&self, window: &mut Window, cx: &mut App) {
        let Some(request) = self.request.filter(|request| request.align == Align::Hold) else {
            return;
        };
        let memory = self.memory(window, cx);
        if memory.read(cx).applied == Some(request) {
            return;
        }
        // Before the first layout there is no place to hold.
        let Some(state) = memory.read(cx).state.clone() else {
            return;
        };
        if self.parsed(&state, &memory, cx)
            && let Some(byte) = utf16_to_byte(&self.source, request.offset)
            && let Some(block) = state.read(cx).fork_block_at_source(byte)
            && block < state.read(cx).list_state().item_count()
        {
            memory.update(cx, |memory, _| {
                memory.applied = Some(request);
                memory.failed = None;
                memory.placing = None;
            });
            hold(&state, block, memory.read(cx).within, cx);
        }
    }

    fn after_layout(&self, window: &mut Window, cx: &mut App) {
        let element_id = ElementId::Name(self.id.clone());
        let memory = self.memory(window, cx);
        let state = match memory.read(cx).state.clone() {
            Some(state) => state,
            None => {
                let state = gpui_base::text::fork_text_view_state(&element_id, window, cx);
                memory.update(cx, |memory, _| memory.state = Some(state.clone()));
                state
            }
        };
        // Offsets index the script's text; wait for its parse to land.
        if self.parsed(&state, &memory, cx) {
            #[cfg(test)]
            LAID_FROM.with_borrow_mut(|laid| {
                laid.push(state.read(cx).list_state().logical_scroll_top().item_ix)
            });
            self.carry_out(&state, &memory, window, cx);
            self.report(&state, &memory, window, cx);
            self.find(&state, &memory, window, cx);
        }
        if laid_out(&state, cx) {
            let within = state.read(cx).list_state().logical_scroll_top().offset_in_item;
            if memory.read(cx).within != within {
                memory.update(cx, |memory, _| memory.within = within);
            }
        }
    }

    /// Whether the view's last parse is of this node's text. The answer is
    /// remembered by allocation, so an unchanged text is not compared again.
    fn parsed(&self, state: &Entity<TextViewState>, memory: &Entity<Memory>, cx: &mut App) -> bool {
        let parsed = state.read(cx).fork_parsed_source();
        if let Some((ours, theirs)) = &memory.read(cx).matched
            && identity(ours) == identity(&self.source)
            && identity(theirs) == identity(parsed)
        {
            return true;
        }
        if !same_text(&self.source, parsed) {
            return false;
        }
        let pair = (self.source.clone(), parsed.clone());
        memory.update(cx, |memory, _| memory.matched = Some(pair));
        true
    }

    fn carry_out(
        &self,
        state: &Entity<TextViewState>,
        memory: &Entity<Memory>,
        window: &mut Window,
        cx: &mut App,
    ) {
        // Not laid out as a list (a view that does not scroll itself, or a
        // frame with no height): leave the request and any placement pending.
        if !laid_out(state, cx) {
            return;
        }
        if let Some(request) = self.request
            && memory.read(cx).applied != Some(request)
        {
            // Failed on this text already: wait for the text to change.
            if let Some((failed, text)) = &memory.read(cx).failed
                && *failed == request
                && same_text(text, &self.source)
            {
                return self.place(state, memory, window, cx);
            }
            let target = utf16_to_byte(&self.source, request.offset).and_then(|byte| {
                let block = state.read(cx).fork_block_at_source(byte)?;
                Some((byte, block))
            });
            let Some((byte, block)) = target else {
                tracing::debug!("scroll_to_offset waits: offset past the end of the text");
                let failed = (request, self.source.clone());
                memory.update(cx, |memory, _| memory.failed = Some(failed));
                return self.place(state, memory, window, cx);
            };
            memory.update(cx, |memory, _| {
                memory.applied = Some(request);
                memory.failed = None;
                memory.placing = None;
            });
            match request.align {
                Align::Nearest => reveal(state, byte, block, cx),
                Align::Hold => {
                    hold(state, block, memory.read(cx).within, cx);
                    window.request_animation_frame();
                }
                Align::Top | Align::Center => {
                    state.read(cx).list_state().scroll_to(ListOffset {
                        item_ix: block,
                        offset_in_item: px(0.),
                    });
                    memory.update(cx, |memory, _| {
                        memory.placing = Some(Placing {
                            block,
                            align: request.align,
                            byte,
                            waited: 0,
                        })
                    });
                    window.request_animation_frame();
                }
            }
            return;
        }
        self.place(state, memory, window, cx);
    }

    /// The second frame of a `"top"` or `"center"` request.
    fn place(
        &self,
        state: &Entity<TextViewState>,
        memory: &Entity<Memory>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(placing) = memory.update(cx, |memory, _| memory.placing.take()) else {
            return;
        };
        let list = state.read(cx).list_state().clone();
        let Some(item) = list.bounds_for_item(placing.block) else {
            // Not laid out yet: try again next frame, a few times.
            if placing.waited + 1 < PLACING_FRAMES {
                let placing = Placing {
                    waited: placing.waited + 1,
                    ..placing
                };
                memory.update(cx, |memory, _| memory.placing = Some(placing));
                window.request_animation_frame();
            } else {
                tracing::debug!("scroll_to_offset gave up placing a block never laid out");
                reveal(state, placing.byte, placing.block, cx);
            }
            return;
        };
        let viewport = list.viewport_bounds();
        let mut delta = placement_delta(
            item.top() - viewport.top(),
            item.size.height,
            viewport.size.height,
            placing.align,
        );
        // The reveal below scrolls no further than it must. In a block taller
        // than the view, coming up from the block's end leaves the line at
        // the top edge; going down from its start would leave it at the bottom.
        if placing.align == Align::Top && item.size.height > viewport.size.height {
            let text = state.read(cx).rendered_text();
            if text
                .range_for_source(placing.byte..text.source().len())
                .is_some()
            {
                delta += item.size.height - viewport.size.height;
            }
        }
        list.scroll_by(delta);
        // A block taller than the view may still hide the line asked for.
        reveal(state, placing.byte, placing.block, cx);
        window.request_animation_frame();
    }

    /// FORK(find): tells the script where its words are, once for each words and text.
    fn find(&self, state: &Entity<TextViewState>, memory: &Entity<Memory>, window: &mut Window, cx: &mut App) {
        let (Some(words), Some(route)) = (&self.find, &self.on_find) else {
            return;
        };
        let text = state.read(cx).rendered_text();
        let source = state.read(cx).fork_parsed_source().clone();
        if memory.read(cx).found.as_ref().is_some_and(|(had, at)| had == words && identity(at) == identity(&source)) {
            return;
        }
        let ranges = text.fork_find(words, FOUND + 1);
        // One walk over the source: the places come in its order, but for a footnote's.
        let (mut byte, mut units) = (0, 0);
        let mut place = |to: usize| {
            if to < byte {
                (byte, units) = (0, 0);
            }
            units += source[byte..to].encode_utf16().count();
            byte = to;
            HostValue::Number(units as f64)
        };
        let places = ranges.iter().take(FOUND).filter_map(|range| text.fork_source_of(range)).flat_map(|range| [place(range.start), place(range.end)]).collect();
        let found = HostValue::Object(vec![
            ("words".into(), HostValue::Str(words.to_string())),
            ("places".into(), HostValue::Array(places)),
            ("more".into(), HostValue::Bool(ranges.len() > FOUND)),
        ]);
        memory.update(cx, |memory, _| memory.found = Some((words.clone(), source.clone())));
        let route = route.clone();
        window.defer(cx, move |window, cx| route.emit(found, window, cx));
    }

    fn report(
        &self,
        state: &Entity<TextViewState>,
        memory: &Entity<Memory>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(route) = &self.on_change else {
            return;
        };
        if !laid_out(state, cx) {
            return;
        }
        let view = state.read(cx);
        let list = view.list_state();
        let top = list.logical_scroll_top();
        let seen = Seen {
            item_ix: top.item_ix.min(list.item_count() - 1),
            at_top: top.item_ix == 0 && top.offset_in_item <= px(0.),
            // `None`: the content fits, so the view is at both ends.
            at_end: list.is_scrolled_to_end().unwrap_or(true),
            source: view.fork_parsed_source().clone(),
        };
        // Most frames: the same top row of the same parse.
        if memory.read(cx).seen.as_ref().is_some_and(|last| last.same(&seen)) {
            return;
        }
        let byte = view.fork_block_source_start(seen.item_ix).unwrap_or(0);
        let report = Report {
            offset: byte_to_utf16(&self.source, byte),
            at_top: seen.at_top,
            at_end: seen.at_end,
        };
        let changed = memory.update(cx, |memory, _| {
            memory.seen = Some(seen);
            let changed = memory.reported != Some(report);
            memory.reported = Some(report);
            changed
        });
        if !changed {
            return;
        }
        let route = route.clone();
        window.defer(cx, move |window, cx| route.emit(report.value(), window, cx));
    }
}

/// Whether the view's list has a laid-out viewport with rows: false for a
/// view that does not scroll itself, whose list is never drawn.
fn laid_out(state: &Entity<TextViewState>, cx: &App) -> bool {
    let list = state.read(cx).list_state();
    list.viewport_bounds().size.height > px(0.) && list.item_count() > 0
}

/// Puts `block` at the top edge, scrolled `within` pixels into it.
fn hold(state: &Entity<TextViewState>, block: usize, within: Pixels, cx: &App) {
    state.read(cx).list_state().scroll_to(ListOffset {
        item_ix: block,
        offset_in_item: within,
    });
}

/// Shows the line holding `byte` with the least scrolling, or its whole block
/// when no text is rendered from there on (a heading's `#`, a fence).
fn reveal(state: &Entity<TextViewState>, byte: usize, block: usize, cx: &mut App) {
    state.update(cx, |state, cx| {
        let text = state.rendered_text();
        let end = text.source().len();
        match text.range_for_source(byte..end) {
            Some(range) => {
                if let Err(error) = state.reveal_range(range.start..range.start, cx) {
                    tracing::debug!(?error, "scroll_to_offset could not reveal its line");
                }
            }
            None => state.list_state().scroll_to_reveal_item(block),
        }
    });
}

/// How far to scroll so a block `top` below the view's top edge, `height`
/// tall, sits where `align` puts it in a view `viewport` tall. A block at
/// least as tall as the view goes to the top.
fn placement_delta(top: Pixels, height: Pixels, viewport: Pixels, align: Align) -> Pixels {
    let goal = match align {
        Align::Center if height < viewport => (viewport - height) / 2.,
        _ => px(0.),
    };
    top - goal
}

/// FORK(find): turns ranges of UTF-16 offsets into byte ranges, each from where the last one started:
/// hundreds of places in a long text would otherwise be counted from its start every frame.
#[derive(Default)]
pub(crate) struct Walk {
    byte: usize,
    units: usize,
}

impl Walk {
    /// `convert` does it for a text's own offsets.
    pub(crate) fn bytes(
        &mut self,
        text: &str,
        range: std::ops::Range<usize>,
        convert: fn(&str, std::ops::Range<usize>) -> Option<std::ops::Range<usize>>,
    ) -> Option<std::ops::Range<usize>> {
        if range.start < self.units || range.end < range.start {
            *self = Self::default();
        }
        let units = |at: usize| at.saturating_sub(self.units);
        let found = convert(&text[self.byte..], units(range.start)..units(range.end))?;
        let (start, end) = (self.byte + found.start, self.byte + found.end);
        self.units += text[self.byte..start].encode_utf16().count();
        self.byte = start;
        Some(start..end)
    }
}

/// The UTF-8 offset of the UTF-16 offset `units` in `text`, rounded forward
/// to a character boundary (inside a surrogate pair). `None` past the end.
fn utf16_to_byte(text: &str, units: usize) -> Option<usize> {
    let mut seen = 0;
    for (byte, ch) in text.char_indices() {
        if seen >= units {
            return Some(byte);
        }
        seen += ch.len_utf16();
    }
    (seen >= units).then_some(text.len())
}

/// The UTF-16 offset of the UTF-8 offset `byte` in `text`, which is clamped
/// to the text and rounded back to a character boundary.
fn byte_to_utf16(text: &str, byte: usize) -> usize {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    text[..byte].encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_walk_gives_what_counting_from_the_start_does() {
        let text = "aé😀 b\nü😀c".repeat(3);
        let convert = |text: &str, range: std::ops::Range<usize>| Some(utf16_to_byte(text, range.start)?..utf16_to_byte(text, range.end)?);
        let all = text.encode_utf16().count();
        let mut walk = Walk::default();
        // Forward, back again, inside a pair, past the end and after that.
        for range in [0..1, 1..4, 3..5, 9..12, 2..6, 20..all, all..all, all..all + 9, 5..7] {
            assert_eq!(walk.bytes(&text, range.clone(), convert), convert(&text, range.clone()), "{range:?}");
        }
    }

    #[test]
    fn utf16_offsets_convert_to_bytes_and_back() {
        // "é" is 2 bytes and 1 unit; "😀" is 4 bytes and 2 units.
        let text = "aé😀b";
        assert_eq!(utf16_to_byte(text, 0), Some(0));
        assert_eq!(utf16_to_byte(text, 1), Some(1));
        assert_eq!(utf16_to_byte(text, 2), Some(3));
        // Inside the surrogate pair: forward to the next character.
        assert_eq!(utf16_to_byte(text, 3), Some(7));
        assert_eq!(utf16_to_byte(text, 4), Some(7));
        assert_eq!(utf16_to_byte(text, 5), Some(8));
        assert_eq!(utf16_to_byte(text, 6), None);
        assert_eq!(byte_to_utf16(text, 0), 0);
        assert_eq!(byte_to_utf16(text, 3), 2);
        assert_eq!(
            byte_to_utf16(text, 5),
            2,
            "inside the emoji: back to its start"
        );
        assert_eq!(byte_to_utf16(text, 7), 4);
        assert_eq!(byte_to_utf16(text, 99), 5);
        for units in [0, 1, 2, 4, 5] {
            let byte = utf16_to_byte(text, units).unwrap();
            assert_eq!(byte_to_utf16(text, byte), units);
        }
    }

    #[test]
    fn a_block_is_placed_at_the_top_or_the_middle() {
        let place = |top: f32, height: f32, align| {
            f32::from(placement_delta(px(top), px(height), px(400.), align))
        };
        // Already at the top: nothing to do for "top".
        assert_eq!(place(0., 40., Align::Top), 0.);
        // A clamped scroll left it 120 down: scroll 120 more.
        assert_eq!(place(120., 40., Align::Top), 120.);
        // Centered: its top goes to (400 - 40) / 2 = 180, so scroll back 180.
        assert_eq!(place(0., 40., Align::Center), -180.);
        // Taller than the view: centered means at the top.
        assert_eq!(place(0., 900., Align::Center), 0.);
    }

    #[test]
    fn requests_parse_with_defaults_and_refuse_bad_values() {
        let request = Request::parse(&[Bridged::Number(12.0)]).unwrap();
        assert_eq!(
            (request.offset, request.align, request.request),
            (12, Align::Nearest, 0.0)
        );
        let request = Request::parse(&[
            Bridged::Number(3.0),
            Bridged::Str("center".into()),
            Bridged::Number(7.0),
        ])
        .unwrap();
        assert_eq!(
            (request.offset, request.align, request.request),
            (3, Align::Center, 7.0)
        );
        assert!(Request::parse(&[]).is_none());
        assert!(Request::parse(&[Bridged::Number(-1.0)]).is_none());
        assert!(Request::parse(&[Bridged::Number(1.0), Bridged::Str("bottom".into())]).is_none());
        assert!(
            Request::parse(&[Bridged::Number(1.0), Bridged::Nil, Bridged::Str("x".into())])
                .is_none()
        );
    }

    /// A script view drawn in a real (test) window, with the position the
    /// view last heard rendered as text so the test can read it.
    mod drawn {
        use std::{ops::Deref as _, rc::Rc};

        use gpui::{TestAppContext, VisualTestContext};

        use crate::{ScriptView, ShellRuntime, policy::Policy};

        struct Root(gpui::Entity<ScriptView>);

        impl gpui::Render for Root {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl gpui::IntoElement {
                self.0.clone()
            }
        }

        /// 100 paragraphs of 12 UTF-16 units each (`😀para 000` and a blank
        /// line; the emoji is a surrogate pair, 2 units and 4 bytes), so
        /// paragraph `n` starts at `12 * n`. Space steps through `STEPS`; a
        /// step with `text` sets the text in the same render as its request.
        /// The HTML view and the view that does not scroll report nothing.
        const SOURCE: &str = r#"
import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
const paragraphs = (count, prefix) =>
  Array.from({ length: count }, (_, i) => `${prefix}para ${String(i).padStart(3, "0")}\n\n`).join("");
const STEPS = [
  { offset: 600, align: "top", request: 1 },
  { offset: 600, align: "top", request: 1 },
  { offset: 0, align: "nearest", request: 2 },
  { offset: 602, align: "center", request: 3 },
  { offset: 1199, align: "nearest", request: 4 },
  { offset: 1500, align: "top", request: 5 },
  { offset: 1500, align: "top", request: 5, text: paragraphs(200, "😀") },
  { offset: 600, align: "top", request: 6, text: paragraphs(300, "😀😀😀😀😀😀") },
];
export default class Doc extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    cx.bind_keys([{ keystroke: "space", action: "next", context: "Doc" }]);
    this.text = paragraphs(100, "😀");
    this.heard = "none";
    this.html = "none";
    this.plain = "none";
    this.step = -1;
  }
  render() {
    let view = TextView.markdown("doc", this.text).scrollable(true).size_full()
      .on_scroll_change((p, cx) => { this.heard = `${p.offset}/${p.at_top}/${p.at_end}`; cx.notify(); });
    const target = STEPS[this.step];
    if (target) view = view.scroll_to_offset(target.offset, target.align, target.request);
    const html = TextView.html("html", this.text).scrollable(true).h(40)
      .on_scroll_change((p, cx) => { this.html = `${p.offset}`; cx.notify(); })
      .scroll_to_offset(600, "top", 1);
    const plain = TextView.markdown("plain", "hi")
      .on_scroll_change((p, cx) => { this.plain = `${p.offset}`; cx.notify(); })
      .scroll_to_offset(1, "top", 1);
    return div().id("doc-root").size_full().flex().flex_col()
      .key_context("Doc").tab_index(1).track_focus(this.handle)
      .on_action("next", (_event, cx) => {
        this.step += 1;
        if (STEPS[this.step] && STEPS[this.step].text) this.text = STEPS[this.step].text;
        cx.notify();
      })
      .child(div().child(`heard:${this.heard}`))
      .child(div().child(`html:${this.html}`))
      .child(div().child(`plain:${this.plain}`))
      .child(div().h(200).w(400).child(view))
      .child(div().w(400).child(html))
      .child(div().w(400).child(plain))
      .child(div().child(`found:${this.found}`))
      .child(TextView.markdown("found", "Übung [über](/ü) **&uuml;** ü").find_words("ü")
        .on_find((f, cx) => { this.found = `${f.words}:${f.places.join("-").replace(/(\d+-\d+)-/g, "$1,")}/${f.more}`; cx.notify(); }));
  }
}
"#;

        /// A view whose `scroll_to_offset` is asked for while it does not
        /// scroll itself, and the same request stays once Space makes it
        /// scrollable: its list is laid out a frame later.
        const LATE_SOURCE: &str = r#"
import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
export default class Late extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    cx.bind_keys([{ keystroke: "space", action: "next", context: "Late" }]);
    this.text = Array.from({ length: 100 }, (_, i) => `😀para ${String(i).padStart(3, "0")}\n\n`).join("");
    this.heard = "none";
    this.scrolls = false;
  }
  render() {
    const view = TextView.markdown("doc", this.text).scrollable(this.scrolls).size_full()
      .on_scroll_change((p, cx) => { this.heard = `${p.offset}/${p.at_top}/${p.at_end}`; cx.notify(); })
      .scroll_to_offset(600, "top", 1);
    return div().id("late-root").size_full().flex().flex_col()
      .key_context("Late").tab_index(1).track_focus(this.handle)
      .on_action("next", (_event, cx) => { this.scrolls = true; cx.notify(); })
      .child(div().child(`heard:${this.heard}`))
      .child(div().h(200).w(400).child(view));
  }
}
"#;

        fn mount(cx: &mut TestAppContext) -> (gpui::Entity<ScriptView>, VisualTestContext) {
            mount_source(cx, SOURCE)
        }

        fn mount_source(
            cx: &mut TestAppContext,
            source: &str,
        ) -> (gpui::Entity<ScriptView>, VisualTestContext) {
            cx.update(crate::init);
            let runtime = ShellRuntime::new_isolated().expect("runtime");
            cx.update(|cx| runtime.set_global(cx));
            let view_type = runtime.load_source("doc.js", source).expect("load");
            let for_view = Rc::clone(&runtime);
            let window = cx.add_window(move |window, cx| {
                let view = for_view
                    .instantiate_view_with_policy(&view_type, Rc::new(Policy::new()), window, cx)
                    .expect("instantiate");
                Root(view)
            });
            let mut context = VisualTestContext::from_window(*window.deref(), cx);
            settle(&mut context);
            let handles = runtime.entities().focus_handles();
            context.update(|window, cx| handles[0].focus(window, cx));
            settle(&mut context);
            let view = window
                .root(&mut context)
                .expect("root")
                .read_with(&context, |root, _| root.0.clone());
            (view, context)
        }

        /// Draws until the parse, the scroll, the placement and the report
        /// have all landed.
        fn settle(context: &mut VisualTestContext) {
            for _ in 0..8 {
                context.update(|window, cx| window.draw(cx).clear(cx));
                context.run_until_parked();
            }
        }

        /// The value after `label:` in the view's tree.
        fn label(
            view: &gpui::Entity<ScriptView>,
            context: &mut VisualTestContext,
            label: &str,
        ) -> String {
            let tree =
                context.update(|_, cx| view.read(cx).snapshot().expect("snapshot").debug_tree());
            let label = format!("{label}:");
            let start = tree.find(&label).expect("label") + label.len();
            tree[start..]
                .split(|c: char| c == '"' || c.is_whitespace())
                .next()
                .unwrap_or_default()
                .to_owned()
        }

        fn heard(view: &gpui::Entity<ScriptView>, context: &mut VisualTestContext) -> String {
            label(view, context, "heard")
        }

        /// The UTF-16 offset of the top block the view last reported.
        fn top(view: &gpui::Entity<ScriptView>, context: &mut VisualTestContext) -> usize {
            let heard = heard(view, context);
            heard.split('/').next().unwrap().parse().expect(&heard)
        }

        /// Scrolls the document view with the mouse wheel, `dy` pixels down.
        fn wheel(context: &mut VisualTestContext, dy: f32) {
            context.simulate_event(gpui::ScrollEvent {
                // Inside the document view, below the three labels.
                position: gpui::point(gpui::px(100.), gpui::px(150.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(gpui::px(0.), gpui::px(-dy))),
                ..Default::default()
            });
            settle(context);
        }

        /// The next of the script's `STEPS`.
        fn next(context: &mut VisualTestContext) {
            context.simulate_keystrokes("space");
            settle(context);
        }

        #[gpui::test]
        fn a_view_reports_its_top_and_scrolls_to_an_offset(cx: &mut TestAppContext) {
            let (view, mut context) = mount(cx);
            assert_eq!(heard(&view, &mut context), "0/true/false");
            // In any case, spelled as an entity too, and not in the link's address.
            assert_eq!(label(&view, &mut context, "found"), "ü:0-1,7-8,19-25,28-29/false");

            // Paragraph 50 to the top: the view reports it as its top block.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "600/false/false");

            // Scrolled away by hand, the same request again leaves the
            // position where the hand left it.
            wheel(&mut context, 300.);
            let moved = top(&view, &mut context);
            assert!(moved > 600, "the wheel moved the view down: {moved}");
            next(&mut context);
            assert_eq!(
                top(&view, &mut context),
                moved,
                "the same request did not run again"
            );

            // Back to the start with the least scrolling.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "0/true/false");

            // Centered, from inside paragraph 50's emoji: below the top
            // edge, not at it.
            next(&mut context);
            let centered = top(&view, &mut context);
            assert!(
                centered < 600 && centered > 300,
                "centered top block {centered}"
            );

            // The end of the document.
            next(&mut context);
            let end = heard(&view, &mut context);
            assert!(end.ends_with("/false/true"), "{end}");

            // Past the end of the text: nothing moves...
            next(&mut context);
            assert_eq!(heard(&view, &mut context), end);
            // ...until the text grows to hold it, when the same request runs.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "1500/false/false");

            // The text changes in the render that asks: the offset indexes
            // the new text (paragraphs of 22 units, so 600 is not a block
            // start there), whose parse the view waits for. In the old
            // text it would be paragraph 50's start.
            next(&mut context);
            let top = top(&view, &mut context);
            assert_eq!(top, 22 * (600 / 22), "the new text's block holding 600");

            // The HTML view and the view that does not scroll heard nothing.
            assert_eq!(label(&view, &mut context, "html"), "none");
            assert_eq!(label(&view, &mut context, "plain"), "none");
        }

        /// One code block of 100 lines, far taller than the view. Space asks
        /// for line 50 by `"nearest"`, then for the start, then by `"top"`.
        const TALL_SOURCE: &str = r#"
import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
const LINES = Array.from({ length: 100 }, (_, i) => `line ${i}`);
const TEXT = "```\n" + LINES.join("\n") + "\n```";
const AT = TEXT.indexOf("line 50");
const STEPS = [
  { offset: AT, align: "nearest", request: 1 },
  { offset: 4, align: "nearest", request: 2 },
  { offset: AT, align: "top", request: 3 },
];
export default class Tall extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    cx.bind_keys([{ keystroke: "space", action: "next", context: "Tall" }]);
    this.heard = "none";
    this.step = -1;
  }
  render() {
    let view = TextView.markdown("doc", TEXT).scrollable(true).size_full()
      .on_scroll_change((p, cx) => { this.heard = `${p.offset}/${p.at_top}/${p.at_end}`; cx.notify(); });
    const target = STEPS[this.step];
    if (target) view = view.scroll_to_offset(target.offset, target.align, target.request);
    return div().id("tall-root").size_full().flex().flex_col()
      .key_context("Tall").tab_index(1).track_focus(this.handle)
      .on_action("next", (_event, cx) => { this.step += 1; cx.notify(); })
      .child(div().child(`heard:${this.heard}`))
      .child(div().h(200).w(400).child(view));
  }
}
"#;

        /// How far the view is scrolled, in steps of 20 pixels, by wheeling
        /// it back to its start.
        fn rewind(view: &gpui::Entity<ScriptView>, context: &mut VisualTestContext) -> usize {
            for steps in 0..400 {
                if heard(view, context).contains("/true/") {
                    return steps;
                }
                wheel(context, -20.);
            }
            panic!("the view never came back to its start");
        }

        #[gpui::test]
        fn top_puts_a_line_inside_a_tall_block_at_the_top(cx: &mut TestAppContext) {
            let (view, mut context) = mount_source(cx, TALL_SOURCE);
            assert_eq!(heard(&view, &mut context), "0/true/false");
            // The least scrolling leaves the line at the bottom edge.
            next(&mut context);
            let bottom = rewind(&view, &mut context);
            assert!(bottom > 0, "line 50 starts off screen");
            next(&mut context);
            // The view is 200 pixels tall, so the same line at the top edge is
            // most of that further down.
            next(&mut context);
            let top = rewind(&view, &mut context);
            assert!(top >= bottom + 7, "top {top}, bottom {bottom}");
        }

        /// 60 paragraphs of about six lines each. Space puts three short ones
        /// above them and holds the place the view last reported.
        const HOLD_SOURCE: &str = r#"
import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
const LONG = Array.from({ length: 60 }, (_, i) => `para ${String(i).padStart(2, "0")} ${"word ".repeat(60)}.\n\n`).join("");
const MORE = "One.\n\nTwo.\n\nThree.\n\n";
export default class Held extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    cx.bind_keys([{ keystroke: "space", action: "next", context: "Held" }]);
    this.text = LONG; this.heard = "none"; this.at = 0; this.all = "";
  }
  render() {
    let view = TextView.markdown("doc", this.text).scrollable(true).size_full()
      .on_scroll_change((p, cx) => { this.heard = `${p.offset}/${p.at_top}/${p.at_end}`; this.at = p.offset; this.all += `${p.offset},`; cx.notify(); });
    if (this.hold !== undefined) view = view.scroll_to_offset(this.hold, "hold", 1);
    return div().id("held-root").size_full().flex().flex_col()
      .key_context("Held").tab_index(1).track_focus(this.handle)
      .on_action("next", (_event, cx) => { this.text = MORE + LONG; this.hold = this.at + MORE.length; this.all = ""; cx.notify(); })
      .child(div().child(`heard:${this.heard}`))
      .child(div().child(`all:${this.all}`))
      .child(div().h(200).w(400).child(view));
  }
}
"#;

        /// How many 10-pixel wheel steps down until the top block changes.
        fn left_of_block(view: &gpui::Entity<ScriptView>, context: &mut VisualTestContext) -> usize {
            let from = top(view, context);
            for steps in 0..100 {
                if top(view, context) != from {
                    return steps;
                }
                wheel(context, 10.);
            }
            panic!("the top block never changed");
        }

        #[gpui::test]
        fn hold_keeps_the_place_when_blocks_come_in_above(cx: &mut TestAppContext) {
            // How much of the top block is left at this place, in a view of its own.
            let (view, mut context) = mount_source(cx, HOLD_SOURCE);
            wheel(&mut context, 1330.);
            let at = top(&view, &mut context);
            assert!(at > 0, "the wheel moved the view");
            let left = left_of_block(&view, &mut context);
            assert!(left > 0);

            let (view, mut context) = mount_source(cx, HOLD_SOURCE);
            wheel(&mut context, 1330.);
            assert_eq!(top(&view, &mut context), at);
            super::super::LAID_FROM.take();
            next(&mut context);
            // No frame laid the new text out from its start.
            let laid = super::super::LAID_FROM.take();
            assert!(!laid.is_empty() && !laid.contains(&0), "{laid:?}");
            let held = at + "One.\n\nTwo.\n\nThree.\n\n".len();
            assert_eq!(top(&view, &mut context), held);
            assert_eq!(label(&view, &mut context, "all"), format!("{held},"));
            // Scrolled as far into the block as before.
            assert_eq!(left_of_block(&view, &mut context), left);
        }

        #[gpui::test]
        fn a_request_waits_until_the_view_is_laid_out(cx: &mut TestAppContext) {
            let (view, mut context) = mount_source(cx, LATE_SOURCE);
            // Not scrollable: the request neither runs nor panics, and the
            // view reports nothing.
            assert_eq!(heard(&view, &mut context), "none");
            // Scrollable now, with the same request: it was not spent while
            // the list had no layout, so it runs.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "600/false/false");
        }
    }
}

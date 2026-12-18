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
//!   middle). The view carries a request out once: a later frame or render
//!   with the same `(offset, align, request)` leaves the position alone, so a
//!   script that wants the same jump again passes a new `request` number.
//! - `on_scroll_change(handler)` reports `{ offset, at_top, at_end }` when any
//!   of them changes: `offset` is where the top-level block at the top edge
//!   of the view starts, in the same UTF-16 units.
//!
//! Both act on a `scrollable(true)` view, whose blocks are the rows of a list.
//! A view that does not scroll itself reports nothing; `"nearest"` still
//! reaches an enclosing `gpui::list` through gpui-base's `reveal_range`.
//!
//! The upstream seams are a wrapper around the `TextView` arm in
//! `materialize.rs` and the method names in the script engine's tables; the
//! block math lives in gpui-base's `text/fork_scroll.rs`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, Entity, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ListOffset, Pixels, SharedString, Window, px,
};
use gpui_base::TextViewState;

use crate::{
    HostValue, ShellRuntime, script_callback::ScriptCallbackRoute, spec::SpecNode, spec::SpecOp,
    value::Bridged,
};

/// The method that asks for a scroll.
pub(crate) const SCROLL_TO_OFFSET: &str = "scroll_to_offset";
/// The handler that hears the scroll position.
pub(crate) const ON_SCROLL_CHANGE: &str = "on_scroll_change";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Align {
    Nearest,
    Top,
    Center,
}

impl Align {
    fn parse(value: Option<&Bridged>) -> Option<Self> {
        match value {
            None | Some(Bridged::Nil) => Some(Self::Nearest),
            Some(Bridged::Str(name)) => match name.as_str() {
                "nearest" => Some(Self::Nearest),
                "top" => Some(Self::Top),
                "center" => Some(Self::Center),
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
                "scroll_to_offset ignored: align must be \"nearest\", \"top\" or \"center\""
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
}

/// What a view remembers between frames.
#[derive(Default)]
struct Memory {
    applied: Option<Request>,
    placing: Option<Placing>,
    reported: Option<Report>,
}

/// The scroll calls on one `TextView` node.
pub(crate) struct Scroll {
    id: SharedString,
    source: SharedString,
    request: Option<Request>,
    on_change: Option<ScriptCallbackRoute>,
}

impl Scroll {
    /// Reads the scroll calls off `node`, the `TextView` with `id` and Markdown `source`.
    pub(crate) fn read(
        runtime: &Rc<ShellRuntime>,
        node: &SpecNode,
        id: &SharedString,
        source: &SharedString,
    ) -> Self {
        let mut request = None;
        let mut on_change = None;
        for op in node.ops() {
            match op {
                SpecOp::Method(name, args) if *name == SCROLL_TO_OFFSET => {
                    request = Request::parse(args);
                }
                SpecOp::Callback(name, callback) if *name == ON_SCROLL_CHANGE => {
                    on_change = Some(ScriptCallbackRoute::new(Rc::downgrade(runtime), *callback));
                }
                _ => {}
            }
        }
        Self {
            id: id.clone(),
            source: source.clone(),
            request,
            on_change,
        }
    }

    /// `element`, the drawn `TextView`, unchanged when the node made no scroll call.
    pub(crate) fn wrap(self, element: AnyElement) -> AnyElement {
        if self.request.is_none() && self.on_change.is_none() {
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
    fn after_layout(&self, window: &mut Window, cx: &mut App) {
        let element_id = ElementId::Name(self.id.clone());
        let state = gpui_base::text::fork_text_view_state(&element_id, window, cx);
        let key = SharedString::from(format!("{}/fork-scroll", self.id));
        let memory = window.with_id(element_id, |window| {
            window.use_keyed_state(key, cx, |_, _| Memory::default())
        });
        // Offsets index the script's text; wait for its parse to land.
        if state.read(cx).rendered_text().source() != self.source.as_ref() {
            return;
        }
        self.carry_out(&state, &memory, window, cx);
        self.report(&state, &memory, window, cx);
    }

    fn carry_out(
        &self,
        state: &Entity<TextViewState>,
        memory: &Entity<Memory>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(request) = self.request
            && memory.read(cx).applied != Some(request)
        {
            memory.update(cx, |memory, _| {
                memory.applied = Some(request);
                memory.placing = None;
            });
            let Some(byte) = utf16_to_byte(&self.source, request.offset) else {
                tracing::warn!("scroll_to_offset ignored: offset past the end of the text");
                return;
            };
            let Some(block) = state.read(cx).fork_block_at_source(byte) else {
                return;
            };
            match request.align {
                Align::Nearest => reveal(state, byte, block, cx),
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
                        })
                    });
                    window.request_animation_frame();
                }
            }
            return;
        }
        let Some(placing) = memory.update(cx, |memory, _| memory.placing.take()) else {
            return;
        };
        let list = state.read(cx).list_state().clone();
        if let Some(item) = list.bounds_for_item(placing.block) {
            let viewport = list.viewport_bounds();
            let delta = placement_delta(
                item.top() - viewport.top(),
                item.size.height,
                viewport.size.height,
                placing.align,
            );
            list.scroll_by(delta);
        }
        // A block taller than the view may still hide the line asked for.
        reveal(state, placing.byte, placing.block, cx);
        window.request_animation_frame();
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
        let state = state.read(cx);
        let list = state.list_state();
        // Not laid out as a list: a view that does not scroll itself.
        if list.viewport_bounds().size.height <= px(0.) || list.item_count() == 0 {
            return;
        }
        let top = list.logical_scroll_top();
        let block = top.item_ix.min(list.item_count() - 1);
        let byte = state.fork_block_source_start(block).unwrap_or(0);
        let report = Report {
            offset: byte_to_utf16(&self.source, byte),
            at_top: top.item_ix == 0 && top.offset_in_item <= px(0.),
            // `None`: the content fits, so the view is at both ends.
            at_end: list.is_scrolled_to_end().unwrap_or(true),
        };
        if memory.read(cx).reported == Some(report) {
            return;
        }
        memory.update(cx, |memory, _| memory.reported = Some(report));
        let route = route.clone();
        window.defer(cx, move |window, cx| route.emit(report.value(), window, cx));
    }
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

        /// 100 paragraphs of 12 UTF-16 units each (`é para 000` and a blank
        /// line; the `é` makes bytes and units differ), so paragraph `n`
        /// starts at `12 * n`. Space steps through `STEPS`.
        const SOURCE: &str = r#"
import { View, div } from "gpui-kit";
import { TextView } from "gpui-base";
const STEPS = [
  { offset: 600, align: "top", request: 1 },
  { offset: 600, align: "top", request: 1 },
  { offset: 0, align: "nearest", request: 2 },
  { offset: 600, align: "center", request: 3 },
  { offset: 1199, align: "nearest", request: 4 },
];
export default class Doc extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    cx.bind_keys([{ keystroke: "space", action: "next", context: "Doc" }]);
    this.text = Array.from({ length: 100 }, (_, i) => `é para ${String(i).padStart(3, "0")}\n\n`).join("");
    this.heard = "none";
    this.step = -1;
  }
  render() {
    let view = TextView.markdown("doc", this.text).scrollable(true).size_full()
      .on_scroll_change((p, cx) => { this.heard = `${p.offset}/${p.at_top}/${p.at_end}`; cx.notify(); });
    const target = STEPS[this.step];
    if (target) view = view.scroll_to_offset(target.offset, target.align, target.request);
    return div().id("doc-root").size_full().flex().flex_col()
      .key_context("Doc").tab_index(1).track_focus(this.handle)
      .on_action("next", (_event, cx) => { this.step += 1; cx.notify(); })
      .child(div().child(`heard:${this.heard}`))
      .child(div().h(200).w(400).child(view));
  }
}
"#;

        fn mount(cx: &mut TestAppContext) -> (gpui::Entity<ScriptView>, VisualTestContext) {
            cx.update(crate::init);
            let runtime = ShellRuntime::new_isolated().expect("runtime");
            cx.update(|cx| runtime.set_global(cx));
            let view_type = runtime.load_source("doc.js", SOURCE).expect("load");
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

        fn heard(view: &gpui::Entity<ScriptView>, context: &mut VisualTestContext) -> String {
            let tree =
                context.update(|_, cx| view.read(cx).snapshot().expect("snapshot").debug_tree());
            let start = tree.find("heard:").expect("heard label") + "heard:".len();
            tree[start..]
                .split(|c: char| c == '"' || c.is_whitespace())
                .next()
                .unwrap_or_default()
                .to_owned()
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

            // Paragraph 50 to the top: the view reports it as its top block.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "600/false/false");

            // The same request again leaves the position alone.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "600/false/false");

            // Back to the start with the least scrolling.
            next(&mut context);
            assert_eq!(heard(&view, &mut context), "0/true/false");

            // Centered: paragraph 50 is below the top edge, not at it.
            next(&mut context);
            let centered = heard(&view, &mut context);
            let top: usize = centered.split('/').next().unwrap().parse().unwrap();
            assert!(top < 600 && top > 300, "centered top block {centered}");

            // The end of the document.
            next(&mut context);
            assert!(heard(&view, &mut context).ends_with("/false/true"));
        }
    }
}

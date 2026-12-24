//! FORK(page-track): `page_track(line, ring, ground, face)` on a mod's `TextView` lays a scrolling
//! document along a line: a gutter on the left with one line down it, a ring in `ring` at each title
//! (a level 1 heading) and a tick in `line` at each section (level 2). Titles draw in the font `face`,
//! code sits on `ground`, and a table keeps only thin rules between its rows.
//!
//! The call is read off the node, like `fork_text_scroll.rs`'s. The headings' own padding is set here,
//! so a stop's height comes from its block's top alone. Only the rows in sight are looked at, after the
//! view's list has laid them out. A view that does not scroll itself has no rows, and gets the gutter
//! with nothing in it. The line ends at the last stop.

use std::cell::RefCell;

use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Corners, Edges, Element, ElementId, FontWeight,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, ParentElement as _, Pixels,
    SharedString, StyleRefinement, Styled as _, Window, div, fill, point, px, quad, relative, size,
};
use gpui_base::{TextView, TextViewStyle, Theme, text::fork_text_view_state};

use crate::{spec::{SpecNode, SpecOp}, value::Bridged};

/// The method that lays a view along a line.
pub(crate) const PAGE_TRACK: &str = "page_track";

/// The gutter, and the line in it.
const GUTTER: f32 = 48.;
const LINE_LEFT: f32 = 21.;
const LINE: f32 = 3.;
const RING: f32 = 15.;
const TICK: f32 = 11.;

/// A title's and a section's text size, line height and the room above them.
const TITLE: (f32, f32, f32) = (36., 1.15, 0.);
const SECTION: (f32, f32, f32) = (18., 1.3, 20.);

/// How many rows are looked at, from the end, for the document's last stop.
const LOOK_BACK: usize = 500;

/// From a heading's top to the middle of its first line.
fn middle((size, line, above): (f32, f32, f32)) -> Pixels {
    px(above + size * line / 2.)
}

#[derive(Clone, Debug, PartialEq)]
struct Track {
    line: Hsla,
    ring: Hsla,
    ground: Hsla,
    face: SharedString,
}

impl Track {
    fn read(ops: &[SpecOp]) -> Option<Self> {
        let args = ops.iter().rev().find_map(|op| match op {
            SpecOp::Method(name, args) if *name == PAGE_TRACK => Some(args),
            _ => None,
        })?;
        let color = |ix: usize| args.get(ix).and_then(|v| v.as_color().ok());
        let face = match args.get(3) {
            Some(Bridged::Str(face)) if !face.is_empty() => Some(face.clone()),
            _ => None,
        };
        let (Some(line), Some(ring), Some(ground), Some(face)) = (color(0), color(1), color(2), face) else {
            tracing::warn!("{PAGE_TRACK}(line, ring, ground, face) ignored: needs three colors and a font");
            return None;
        };
        Some(Self { line, ring, ground, face: face.into() })
    }

    fn style(&self, cx: &App) -> TextViewStyle {
        let face = self.face.clone();
        let clear = gpui::transparent_black();
        TextViewStyle::from_theme(&Theme::global(cx))
            .with_code_background(self.ground)
            .with_heading(move |level| {
                let text = |(size, line, above): (f32, f32, f32)| {
                    StyleRefinement::default().text_size(px(size)).line_height(relative(line)).pt(px(above))
                };
                match level {
                    1 => text(TITLE).font_family(face.clone()).font_weight(FontWeight::MEDIUM).pb(px(8.)),
                    2 => text(SECTION).pb(px(6.)),
                    _ => StyleRefinement::default(),
                }
            })
            .with_table(StyleRefinement::default().border_0().rounded(px(0.)).bg(clear))
            .with_table_head(StyleRefinement::default().bg(clear))
            .with_table_cell(StyleRefinement::default().border_color(clear).pl(px(0.)))
    }
}

thread_local! {
    /// The style of the `TextView` being drawn right now, for [`apply`].
    static STYLE: RefCell<Option<TextViewStyle>> = const { RefCell::new(None) };
}

/// Runs `draw`, which draws `node`'s view, and lays what it drew along the line the node asks for.
pub(crate) fn along(node: &SpecNode, id: SharedString, cx: &mut App, draw: impl FnOnce(&mut App) -> AnyElement) -> AnyElement {
    let track = Track::read(node.ops());
    STYLE.set(track.as_ref().map(|track| track.style(cx)));
    let view = draw(cx);
    STYLE.set(None);
    let Some(track) = track else {
        return view;
    };
    TrackedPage { inner: div().size_full().pl(px(GUTTER)).child(view).into_any_element(), id: id.into(), track }.into_any_element()
}

/// Gives `view` the track's text style, when its node asked for one.
pub(crate) fn apply(view: TextView) -> TextView {
    match STYLE.take() {
        Some(style) => view.style(style),
        None => view,
    }
}

/// The level of the heading that starts `block`, a block of Markdown source: `## Two`, or a line
/// underlined with `=` or `-`.
fn heading_level(block: &str) -> Option<u8> {
    let mut lines = block.lines();
    let first = lines.next()?.trim();
    let marks = first.bytes().take_while(|b| *b == b'#').count();
    if (1..=6).contains(&marks) && first[marks..].chars().next().is_none_or(char::is_whitespace) {
        return u8::try_from(marks).ok();
    }
    let under = lines.next()?.trim();
    let all = |c: u8| !under.is_empty() && under.bytes().all(|b| b == c);
    match (first.is_empty(), all(b'='), all(b'-')) {
        (false, true, _) => Some(1),
        (false, _, true) if !first.starts_with(['-', '*', '>', '|']) => Some(2),
        _ => None,
    }
}

/// What the gutter shows this frame, in window coordinates.
#[derive(Clone, Debug, Default, PartialEq)]
struct Marks {
    view: Bounds<Pixels>,
    from: Pixels,
    to: Pixels,
    rings: Vec<Pixels>,
    ticks: Vec<Pixels>,
}

/// The marks for the rows in sight, from row `first`: `rows` gives each one's top, bottom and heading
/// level. The line ends at the document's last stop, row `last`.
fn marks(view: Bounds<Pixels>, first: usize, last: Option<usize>, rows: impl Iterator<Item = (Pixels, Pixels, Option<u8>)>) -> Marks {
    let mut out = Marks { view, from: view.top(), to: view.top(), ..Marks::default() };
    for (n, (top, bottom, level)) in rows.enumerate() {
        let stop = match level {
            Some(1) => Some(top + middle(TITLE)),
            Some(2) => Some(top + middle(SECTION)),
            _ => None,
        };
        // The line starts at the document's first stop, or at its first line.
        if n == 0 && first == 0 {
            out.from = stop.unwrap_or(top);
        }
        match (level, stop) {
            (Some(1), Some(at)) => out.rings.push(at),
            (_, Some(at)) => out.ticks.push(at),
            _ => {}
        }
        match last {
            Some(last) if first + n < last => out.to = bottom.min(view.bottom()),
            Some(last) if first + n == last => out.to = stop.unwrap_or(top),
            _ => {}
        }
    }
    out.from = out.from.max(view.top());
    out
}

struct TrackedPage {
    inner: AnyElement,
    id: ElementId,
    track: Track,
}

impl TrackedPage {
    fn measure(&self, window: &mut Window, cx: &mut App) -> Marks {
        let state = fork_text_view_state(&self.id, window, cx);
        let state = state.read(cx);
        let list = state.list_state();
        let view = list.viewport_bounds();
        let source = state.fork_parsed_source();
        let first = list.logical_scroll_top().item_ix;
        let level = |ix: usize| state.fork_block_source_start(ix).and_then(|at| source.get(at..)).and_then(heading_level);
        let count = list.item_count();
        // Looked for from the end, so past the last section's own rows only; a longer one is let run on.
        let last = (0..count).rev().take(LOOK_BACK).find(|ix| matches!(level(*ix), Some(1 | 2)));
        let last = last.or_else(|| (count > LOOK_BACK).then_some(count));
        let rows = (first..count).map_while(|ix| {
            let row = list.bounds_for_item(ix).filter(|row| row.top() < view.bottom())?;
            Some((row.top(), row.bottom(), level(ix)))
        });
        marks(view, first, last, rows)
    }
}

impl Element for TrackedPage {
    type RequestLayoutState = ();
    type PrepaintState = Marks;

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
    ) -> Marks {
        // The view's list lays its rows out here, so they are measured after.
        self.inner.prepaint(window, cx);
        let marks = self.measure(window, cx);
        #[cfg(test)]
        tests::DRAWN.set(Some(marks.clone()));
        marks
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        marks: &mut Marks,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        let left = bounds.left() + px(LINE_LEFT);
        let center = left + px(LINE / 2.);
        let gutter = Bounds::new(point(bounds.left(), marks.view.top()), size(px(GUTTER), marks.view.size.height));
        let Track { line, ring, .. } = self.track;
        window.with_content_mask(Some(ContentMask { bounds: gutter }), |window| {
            // The line stops at a ring's edge and goes on under it.
            let mut from = marks.from;
            for at in marks.rings.iter().copied() {
                if at - px(RING / 2.) > from {
                    window.paint_quad(fill(Bounds::from_corners(point(left, from), point(left + px(LINE), at - px(RING / 2.))), line));
                }
                from = at + px(RING / 2.);
            }
            if marks.to > from {
                window.paint_quad(fill(Bounds::from_corners(point(left, from), point(left + px(LINE), marks.to)), line));
            }
            for at in marks.ticks.iter().copied() {
                window.paint_quad(fill(Bounds::new(point(center, at - px(LINE / 2.)), size(px(TICK), px(LINE))), line));
            }
            for at in marks.rings.iter().copied() {
                window.paint_quad(quad(
                    Bounds::new(point(center - px(RING / 2.), at - px(RING / 2.)), size(px(RING), px(RING))),
                    Corners::all(px(RING / 2.)),
                    gpui::transparent_black(),
                    Edges::all(px(LINE)),
                    ring,
                    BorderStyle::Solid,
                ));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use gpui::{Context, Render};

    use super::*;
    use crate::ShellRuntime;

    thread_local! {
        /// What the last view drew.
        pub(super) static DRAWN: RefCell<Option<Marks>> = const { RefCell::new(None) };
    }

    struct Root(gpui::AnyView);

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    /// Draws `text` in a view 300 px tall, and gives what its gutter shows.
    fn drawn(cx: &mut gpui::TestAppContext, text: &str, call: &str) -> Option<Marks> {
        cx.update(crate::init);
        let runtime = ShellRuntime::new_isolated().expect("runtime");
        cx.update(|cx| runtime.set_global(cx));
        let source = format!(
            r##"
import {{ View, div }} from "gpui-kit";
import {{ TextView }} from "gpui-base";
export default class Doc extends View {{
  render() {{ return div().h(300).w(400).child(TextView.markdown("doc", {text:?}).scrollable(true).size_full(){call}); }}
}}"##
        );
        let view_type = runtime.load_source("doc.js", &source).expect("load");
        DRAWN.set(None);
        let window = cx.add_window(move |window, cx| {
            Root(runtime.instantiate_view_with_policy(&view_type, Rc::default(), window, cx).expect("instantiate").into())
        });
        let mut context = gpui::VisualTestContext::from_window(*window, cx);
        for _ in 0..2 {
            context.run_until_parked();
            context.update(|window, cx| {
                window.refresh();
                window.draw(cx).clear(cx);
            });
        }
        DRAWN.take()
    }

    const CALL: &str = r##".page_track("#d79aa3", "#ffffff", "#000000", "Bodoni Moda")"##;

    #[gpui::test]
    fn a_drawn_document_has_its_stops_beside_its_headings(cx: &mut gpui::TestAppContext) {
        let marks = drawn(cx, "# Title\n\nWords.\n\n## One\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n## Two\n\nEnd.", CALL).expect("drawn");
        assert_eq!((marks.rings.len(), marks.ticks.len()), (1, 2), "{marks:?}");
        assert_eq!(marks.from, marks.rings[0], "the line starts at the title");
        assert!(marks.rings[0] < marks.ticks[0] && marks.ticks[0] < marks.ticks[1], "{marks:?}");
        assert_eq!(marks.to, marks.ticks[1], "and ends at the last section");
    }

    #[gpui::test]
    fn a_view_that_does_not_ask_has_no_line(cx: &mut gpui::TestAppContext) {
        assert_eq!(drawn(cx, "# Title", ""), None);
    }

    #[test]
    fn headings_are_told_by_their_source() {
        for (block, level) in [
            ("# One", Some(1)), ("## Two\ntext", Some(2)), ("###### Six", Some(6)), ("#", Some(1)),
            ("Title\n===", Some(1)), ("Part\n---", Some(2)),
            ("#hash", None), ("####### Seven", None), ("text\nmore", None), ("- a\n---", None), ("| a |\n---", None), ("", None),
        ] {
            assert_eq!(heading_level(block), level, "{block:?}");
        }
    }

    #[test]
    fn the_line_runs_from_the_first_stop_to_the_last_one() {
        let view = Bounds::new(point(px(48.), px(100.)), size(px(400.), px(300.)));
        let rows = [(px(100.), px(160.), Some(1)), (px(160.), px(200.), None), (px(200.), px(240.), Some(2)), (px(240.), px(600.), None)];
        let at_top = marks(view, 0, Some(9), rows.into_iter());
        assert_eq!((at_top.from, at_top.to), (px(100.) + middle(TITLE), px(400.)));
        assert_eq!((at_top.rings, at_top.ticks), (vec![px(100.) + middle(TITLE)], vec![px(200.) + middle(SECTION)]));
        // The last stop in sight ends the line, and past it there is none.
        assert_eq!(marks(view, 0, Some(2), rows.into_iter()).to, px(200.) + middle(SECTION));
        let past = marks(view, 3, Some(2), [(px(60.), px(260.), None)].into_iter());
        assert_eq!((past.from, past.to), (px(100.), px(100.)));
        // Scrolled: it comes in from above.
        let scrolled = marks(view, 3, Some(9), [(px(60.), px(260.), None)].into_iter());
        assert_eq!((scrolled.from, scrolled.to), (px(100.), px(260.)));
        // No heading first: the line starts with the text.
        assert_eq!(marks(view, 0, Some(9), [(px(110.), px(130.), None)].into_iter()).from, px(110.));
    }

    #[test]
    fn a_bad_call_is_ignored_and_the_last_one_counts() {
        let call = |args: &[&str]| SpecOp::Method(PAGE_TRACK, args.iter().map(|a| Bridged::Str((*a).into())).collect::<Vec<_>>().into());
        assert_eq!(Track::read(&[]), None);
        assert_eq!(Track::read(&[call(&["#112233", "#445566", "#000000"])]), None);
        assert_eq!(Track::read(&[call(&["teal?", "#445566", "#000000", "Face"])]), None);
        let read = Track::read(&[call(&["#112233", "#445566", "#000000", "A"]), call(&["#ff0000", "#445566", "#000000", "B"])]).unwrap();
        assert_eq!((read.line, read.face.as_ref()), (gpui::rgb(0xff0000).into(), "B"));
    }
}

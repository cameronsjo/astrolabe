//! FORK(textview-colors), FORK(word-colors): a mod colors the fenced code and
//! the words in a `TextView`.
//!
//! `code_color(name, color)` on a `TextView` turns on syntax highlighting for
//! its code blocks and gives the parts called `name` that color. The names are
//! the ones `EditorState.new({ syntax })` takes (`keyword`, `string`,
//! `comment`, ...), and a name left out keeps the same default it has there. A
//! view with no `code_color` draws its code plain, as upstream does.
//!
//! The calls are read off the node, like `fork_text_scroll.rs`'s. The view
//! itself is built inside upstream's `materialize_text_view`, whose arguments
//! don't carry the node, so [`materialize`] leaves the colors for [`apply`],
//! the one line in that function, to pick up. Both run on the UI thread within
//! one call.
//!
//! `word_color(kind, color)` colors the words of one part of speech in the
//! running text. [`crate::fork_words`] says which those are; the view asks it
//! paragraph by paragraph as they are drawn, through gpui-base's `fork_ink.rs`.
//! A paragraph not tagged yet is drawn plain, and the view draws again soon
//! after the first of those it waits for is, until all in sight are.
//!
//! FORK(phrase-marks): `mark_phrases(phrases, color)` draws a wavy line under a
//! mod's phrases, which [`crate::fork_phrases`] finds, through the same hook.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use gpui::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, HighlightStyle, Hsla,
    InspectorElementId, IntoElement, LayoutId, Pixels, SharedString, Task, UnderlineStyle, Window,
    px,
};
use gpui_base::{
    TextView,
    text::{CodeBlock, ForkInk, fork_text_view_state, fork_with_ink},
};

use crate::{
    ShellRuntime,
    fork_phrases::{self, Phrases},
    fork_text_style,
    fork_words::{self, Kind, Lookup, Waiting},
    spec::{SpecNode, SpecOp, TextViewSpec},
    syntax::{SyntaxStyles, highlight_code_block_with},
    value::Bridged,
};

/// The method that colors one kind of code.
pub(crate) const CODE_COLOR: &str = "code_color";
/// The method that colors one kind of word.
pub(crate) const WORD_COLOR: &str = "word_color";

/// The method that underlines phrases.
pub(crate) const MARK_PHRASES: &str = "mark_phrases";

/// Name and color, in the order the script gave them.
type Colors = Vec<(String, Hsla)>;
type Highlighter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// How long one draw of a view may spend on code not seen before. gpui-base
/// draws a whole document once to measure it, so this covers all its blocks,
/// on the UI thread. Ordinary code takes about 4 ms a KB; one long identifier
/// can take a grammar 300 ms.
const BUDGET: Duration = Duration::from_millis(400);
/// A block this short that still takes this long is slow by nature: ordinary
/// code its size takes half the time. It is not tried again.
const SLOW: (usize, Duration) = (16 * 1024, Duration::from_millis(150));
/// How many bytes of code and runs a color set keeps: a few hundred KB of
/// ordinary code. A document with more than that is highlighted again, in part,
/// on every parse.
const KEPT_BYTES: usize = 16 * 1024 * 1024;

/// How many color sets keep their highlighter: a light and a dark theme for
/// the few mods that color code, with room to spare.
const KEPT: usize = 8;

thread_local! {
    /// What this draw has left of [`BUDGET`].
    static LEFT: Cell<Duration> = const { Cell::new(BUDGET) };
    /// The colors of the `TextView` being drawn right now.
    static DRAWING: RefCell<Colors> = const { RefCell::new(Vec::new()) };
    /// One highlighter per color set, newest last. A code block keeps its
    /// highlights only while it is handed the same `Arc`, so a fresh one every
    /// frame would highlight every block on every frame.
    static HIGHLIGHTERS: RefCell<Vec<(Colors, Highlighter)>> = const { RefCell::new(Vec::new()) };
}

/// The `TextView` arm of `materialize_component`: keeps `node`'s colors for
/// [`apply`] while [`crate::fork_text_scroll::materialize`] draws the view.
pub(crate) fn materialize<P>(
    draw: fn(&Rc<ShellRuntime>, TextViewSpec, P, &mut App) -> AnyElement,
    runtime: &Rc<ShellRuntime>,
    node: &SpecNode,
    spec: TextViewSpec,
    parts: P,
    cx: &mut App,
) -> AnyElement {
    fork_text_style::hold(node.ops());
    DRAWING.set(read(CODE_COLOR, node.ops()));
    let colors: WordColors = read(WORD_COLOR, node.ops())
        .into_iter()
        .filter_map(|(name, color)| {
            let kind = Kind::parse(&name);
            if kind.is_none() {
                tracing::warn!("{WORD_COLOR} ignored: no kind of word is called {name:?}");
            }
            Some((kind?, color))
        })
        .collect();
    let id = spec.id.clone();
    let view = crate::fork_page_track::along(node, id.clone(), cx, |cx| {
        crate::fork_text_scroll::materialize(draw, runtime, node, spec, parts, cx)
    });
    let marks: Marks = read(MARK_PHRASES, node.ops())
        .into_iter()
        .map(|(list, color)| (fork_phrases::phrases(&list), color))
        .collect();
    if colors.is_empty() && marks.is_empty() {
        return view;
    }
    WordColoredText {
        inner: view,
        id,
        colors: colors.into(),
        marks: marks.into(),
    }
    .into_any_element()
}

/// Hands `view` the highlighter for the colors its node asked for, and the look
/// of its parts.
pub(crate) fn apply(view: TextView, cx: &App) -> TextView {
    let view = fork_text_style::apply(view, cx);
    let colors = DRAWING.take();
    if colors.is_empty() {
        return view;
    }
    LEFT.set(BUDGET);
    view.shared_code_block_highlighter(highlighter(colors))
}

fn read(method: &str, ops: &[SpecOp]) -> Colors {
    let mut colors = Colors::new();
    for op in ops {
        let SpecOp::Method(name, args) = op else {
            continue;
        };
        if *name != method {
            continue;
        }
        match (args.first(), args.get(1).map(Bridged::as_color)) {
            (Some(Bridged::Str(name)), Some(Ok(color))) => {
                colors.retain(|(known, _)| known != name);
                colors.push((name.clone(), color));
            }
            (_, Some(Err(error))) => tracing::warn!("{method} ignored: {error}"),
            _ => tracing::warn!("{method}(name, color) ignored: needs a name and a color"),
        }
    }
    colors
}

fn highlighter(colors: Colors) -> Highlighter {
    HIGHLIGHTERS.with_borrow_mut(|kept| {
        if let Some((_, highlighter)) = kept.iter().find(|(known, _)| *known == colors) {
            return highlighter.clone();
        }
        let styles = SyntaxStyles(colors.iter().cloned().collect());
        let runs = Mutex::new(Runs::default());
        let highlighter: Highlighter = Arc::new(move |block: &CodeBlock| {
            let mut runs = runs.lock().unwrap_or_else(PoisonError::into_inner);
            runs.of(block, &styles)
        });
        if kept.len() == KEPT {
            kept.remove(0);
        }
        kept.push((colors, highlighter.clone()));
        highlighter
    })
}

/// The runs of the blocks highlighted so far, by language and code: a parse
/// makes new blocks of the same text, and an edit parses the whole document.
#[derive(Default)]
struct Runs {
    known: HashMap<(SharedString, SharedString), Vec<(Range<usize>, HighlightStyle)>>,
    bytes: usize,
}

impl Runs {
    fn of(
        &mut self,
        block: &CodeBlock,
        styles: &SyntaxStyles,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let Some(lang) = block.lang() else {
            return Vec::new();
        };
        let key = (lang, block.code());
        if let Some(runs) = self.known.get(&key) {
            return runs.clone();
        }
        let left = LEFT.get();
        if left.is_zero() {
            return Vec::new();
        }
        let started = Instant::now();
        let runs = highlight_code_block_with(block, styles, Some(started + left));
        let took = started.elapsed();
        LEFT.set(left.saturating_sub(took));
        // Cut short by what came before it: the next parse tries again.
        let slow = key.1.len() <= SLOW.0 && took >= SLOW.1;
        if took < left || left >= BUDGET * 3 / 4 || slow {
            let bytes = key.0.len() + key.1.len() + size_of_val(runs.as_slice());
            if bytes > KEPT_BYTES {
                return runs;
            }
            if self.bytes + bytes > KEPT_BYTES {
                *self = Self::default();
            }
            self.bytes += bytes;
            self.known.insert(key, runs.clone());
        }
        runs
    }
}

type WordColors = Vec<(Kind, Hsla)>;
type Marks = Vec<(Rc<Phrases>, Hsla)>;

/// A drawn `TextView` whose words are colored or underlined.
struct WordColoredText {
    inner: AnyElement,
    id: SharedString,
    colors: Rc<[(Kind, Hsla)]>,
    marks: Rc<[(Rc<Phrases>, Hsla)]>,
}

/// The key the redraw is kept under, inside the view's id.
const REDRAW_KEY: SharedString = SharedString::new_static("fork-word-colors");

/// How often a view with plain paragraphs looks for tagged ones. It asks
/// instead of being woken: GPUI's test scheduler fails a test that another
/// thread wakes, and one redraw takes all that is tagged by then.
const CHECK: Duration = Duration::from_millis(40);

impl WordColoredText {
    /// Runs `draw` with the words colored, and draws the view again when
    /// paragraphs it had to leave plain are tagged.
    fn inked<R>(
        &mut self,
        window: &mut Window,
        cx: &mut App,
        draw: impl FnOnce(&mut AnyElement, &mut Window, &mut App) -> R,
    ) -> R {
        let missing: Rc<Cell<Vec<Waiting>>> = Rc::default();
        let ink = underlined(
            self.marks.clone(),
            ink(self.colors.clone(), missing.clone()),
        );
        let drawn = fork_with_ink(ink, || draw(&mut self.inner, window, cx));
        let missing = missing.take();
        if !missing.is_empty() {
            self.redraw_after(missing, window, cx);
        }
        drawn
    }

    fn redraw_after(&self, missing: Vec<Waiting>, window: &mut Window, cx: &mut App) {
        let id = ElementId::Name(self.id.clone());
        let view = fork_text_view_state(&id, window, cx).downgrade();
        let redraw = window.with_id(id, |window| {
            window.use_keyed_state(REDRAW_KEY, cx, |_, _| None::<Task<()>>)
        });
        let task = cx.spawn(async move |cx| {
            loop {
                cx.background_executor().timer(CHECK).await;
                if missing.iter().any(Waiting::is_done) {
                    break;
                }
            }
            let _ = view.update(cx, |_, cx| cx.notify());
        });
        // The last frame's wait goes: this one covers all that is on screen.
        redraw.update(cx, |redraw, _| *redraw = Some(task));
    }
}

/// Colors a paragraph's words, and notes the ones not tagged yet in `missing`.
fn ink(colors: Rc<[(Kind, Hsla)]>, missing: Rc<Cell<Vec<Waiting>>>) -> Rc<ForkInk> {
    if colors.is_empty() {
        return Rc::new(|_| None);
    }
    Rc::new(move |text| match fork_words::look_up(text) {
        Lookup::Tagged(words) => {
            let styles: Vec<_> = words
                .iter()
                .filter_map(|(range, kind)| {
                    let color = colors
                        .iter()
                        .find(|(known, _)| known == kind)
                        .or_else(|| {
                            (*kind == Kind::WeakVerb)
                                .then(|| colors.iter().find(|(known, _)| *known == Kind::Verb))
                                .flatten()
                        })
                        .map(|(_, color)| *color)?;
                    let style = HighlightStyle {
                        color: Some(color),
                        ..Default::default()
                    };
                    Some((range.clone(), style))
                })
                .collect();
            (!styles.is_empty()).then(|| styles.into())
        }
        Lookup::Waiting(waiting) => {
            let mut all = missing.take();
            all.push(waiting);
            missing.set(all);
            None
        }
    })
}

/// `ink` with a wavy line under the phrases of `marks` as well.
fn underlined(marks: Rc<[(Rc<Phrases>, Hsla)]>, ink: Rc<ForkInk>) -> Rc<ForkInk> {
    if marks.is_empty() {
        return ink;
    }
    Rc::new(move |text| {
        let mut all: Vec<_> = ink(text).map(|spans| spans.to_vec()).unwrap_or_default();
        for (phrases, color) in marks.iter() {
            let style = HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.),
                    color: Some(*color),
                    wavy: true,
                }),
                ..Default::default()
            };
            all.extend(phrases.find(text).into_iter().map(|range| (range, style)));
        }
        (!all.is_empty()).then(|| all.into())
    })
}

impl Element for WordColoredText {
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
        // A view that doesn't scroll builds its paragraphs here.
        let layout = self.inked(window, cx, |view, window, cx| {
            view.request_layout(window, cx)
        });
        (layout, ())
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
        // A scrollable view's list builds the paragraphs in sight here.
        self.inked(window, cx, |view, window, cx| {
            view.prepaint(window, cx);
        });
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

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, color: &str) -> SpecOp {
        SpecOp::Method(
            CODE_COLOR,
            vec![Bridged::Str(name.into()), Bridged::Str(color.into())].into(),
        )
    }

    fn hex(rgb: u32) -> Hsla {
        gpui::rgb(rgb).into()
    }

    #[test]
    fn the_last_color_for_a_name_wins_and_bad_calls_are_skipped() {
        let ops = [
            call("keyword", "#ff0000"),
            SpecOp::Method("scrollable", vec![Bridged::Bool(true)].into()),
            call("string", "teal"),
            SpecOp::Method(CODE_COLOR, vec![Bridged::Number(1.0)].into()),
            call("number", "#0000ff"),
            call("keyword", "#00ff00"),
        ];
        assert_eq!(
            read(CODE_COLOR, &ops),
            [
                ("number".to_string(), hex(0x0000ff)),
                ("keyword".to_string(), hex(0x00ff00)),
            ]
        );
    }

    /// A script's `TextView`, drawn: its colors reach the view it draws.
    #[gpui::test]
    fn a_drawn_view_is_handed_its_colors(cx: &mut gpui::TestAppContext) {
        const SOURCE: &str = r##"
import { View } from "gpui-kit";
import { TextView } from "gpui-base";
export default class Doc extends View {
  render() {
    return TextView.markdown("doc", "# A heading\n\nThe **fox** jumps.\n\n```js\nconst a = 1;\n```").scrollable(false)
      .code_color("keyword", "#abcdef").word_color("noun", "#fedcba");
  }
}
"##;
        fork_words::hold();
        LEFT.set(Duration::ZERO);
        let mut context = draw(cx, SOURCE);
        // Only `apply` makes a highlighter, from the colors of the view drawn.
        assert!(!LEFT.get().is_zero(), "each draw has time of its own");
        let made = HIGHLIGHTERS
            .with_borrow(|kept| kept.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>());
        assert_eq!(made, [vec![("keyword".to_string(), hex(0xabcdef))]]);
        let fox = || fork_words::asked("The fox jumps.");
        assert_eq!(fork_words::asked("A heading"), None, "keeps its own look");
        assert_eq!(fork_words::asked("const a = 1;"), None, "is code");
        assert_eq!(fox(), Some(false), "by its rendered text, drawn plain");
        context.run_until_parked();
        assert_eq!(fox(), Some(false), "nothing to draw again for yet");
        fork_words::release();
        assert_eq!(fox(), Some(false), "only drawing picks the words up");
        context.run_until_parked();
        context.executor().advance_clock(CHECK);
        context.run_until_parked();
        assert_eq!(fox(), Some(true), "drawn again with its words");
    }

    /// Mounts the script view of `source` and draws it.
    fn draw(cx: &mut gpui::TestAppContext, source: &str) -> gpui::VisualTestContext {
        cx.update(crate::init);
        let runtime = ShellRuntime::new_isolated().expect("runtime");
        cx.update(|cx| runtime.set_global(cx));
        let view_type = runtime.load_source("doc.js", source).expect("load");
        let window = cx.add_window(move |window, cx| {
            Root(
                runtime
                    .instantiate_view_with_policy(&view_type, Rc::default(), window, cx)
                    .expect("instantiate"),
            )
        });
        let mut context = gpui::VisualTestContext::from_window(*window, cx);
        context.update(|window, cx| window.draw(cx).clear(cx));
        context
    }

    struct Root(gpui::Entity<crate::ScriptView>);

    impl gpui::Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    #[test]
    fn a_phrase_is_underlined_and_its_words_keep_their_colors() {
        let red = hex(0xaa3333);
        let marks: Marks = vec![(fork_phrases::phrases("dog jumps"), red)];
        let colors: WordColors = vec![(Kind::Noun, hex(0xff8d76))];
        let text = SharedString::from("The dog jumps.");
        let line = HighlightStyle {
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                color: Some(red),
                wavy: true,
            }),
            ..Default::default()
        };
        let styles = |colors: WordColors, text: &SharedString| {
            let ink = ink(colors.into(), Rc::default());
            underlined(marks.clone().into(), ink)(text).map(|all| all.to_vec())
        };
        // The phrase stays one span: what touches a link is left out whole.
        assert_eq!(styles(Vec::new(), &text), Some(vec![(4..13, line)]));
        assert_eq!(fork_words::asked(&text), None, "no colors: no tagging");
        let noun = HighlightStyle {
            color: Some(hex(0xff8d76)),
            ..Default::default()
        };
        assert_eq!(
            styles(colors, &text),
            Some(vec![(4..7, noun), (4..13, line)])
        );
        assert_eq!(styles(Vec::new(), &"Nothing here.".into()), None);
    }

    #[gpui::test]
    fn a_view_with_only_phrases_looks_for_them(cx: &mut gpui::TestAppContext) {
        const SOURCE: &str = r##"
import { View } from "gpui-kit";
import { TextView } from "gpui-base";
export default class Doc extends View {
  render() {
    return TextView.markdown("doc", "The fox jumps.").scrollable(false).mark_phrases("fox jumps", "#aa3333");
  }
}
"##;
        draw(cx, SOURCE);
        assert!(fork_phrases::searched("The fox jumps."));
    }

    /// Also after longer than a short block that is slow by nature gets.
    #[test]
    fn a_long_block_cut_short_by_others_is_tried_again() {
        let highlighter = highlighter(vec![("keyword".into(), hex(0x765432))]);
        let lines: String = (1000..1040).map(|n| "a".repeat(n) + "\n").collect();
        assert!(lines.len() > SLOW.0);
        let block = CodeBlock::from_code(lines, Some("cs"));
        for left in [SLOW.1 + Duration::from_millis(1), BUDGET] {
            LEFT.set(left);
            highlighter(&block);
            assert!(
                LEFT.get().is_zero(),
                "it is tried, and takes all it is given"
            );
        }
        LEFT.set(BUDGET);
        highlighter(&block);
        assert_eq!(LEFT.get(), BUDGET, "a whole draw was not enough: not again");
    }

    /// One long identifier takes the C# grammar a third of a second; without
    /// the shared limit these blocks take 40 times that.
    #[test]
    fn slow_blocks_share_one_limit_and_are_not_tried_again() {
        let highlighter = highlighter(vec![("keyword".into(), hex(0x654321))]);
        let slow = |n: usize| CodeBlock::from_code("a".repeat(1000 + n), Some("cs"));
        let had_time = |n: &usize| {
            let had_time = !LEFT.get().is_zero();
            highlighter(&slow(*n));
            had_time
        };
        let tried = (0..40).filter(had_time).count();
        assert!(tried < 20, "{tried} used it up");
        assert!(LEFT.get().is_zero());
        let plain = CodeBlock::from_code("const a = 1;", Some("js"));
        assert!(highlighter(&plain).is_empty(), "nothing left for this one");
        LEFT.set(BUDGET);
        assert!(
            !highlighter(&plain).is_empty(),
            "the next draw has time again"
        );
        let left = LEFT.get();
        highlighter(&slow(0));
        highlighter(&CodeBlock::from_code("const a = 1;", Some("js")));
        assert_eq!(LEFT.get(), left, "the same code in a new parse is known");
    }

    #[test]
    fn known_code_stays_under_its_cap() {
        let mut runs = Runs::default();
        for n in 0..12 {
            LEFT.set(BUDGET);
            let code = format!("{n}\n{}", ("1,".repeat(2000) + "\n").repeat(15));
            runs.of(
                &CodeBlock::from_code(code, Some("json")),
                &SyntaxStyles::default(),
            );
        }
        LEFT.set(BUDGET);
        let kept: usize = runs
            .known
            .iter()
            .map(|((lang, code), runs)| lang.len() + code.len() + size_of_val(runs.as_slice()))
            .sum();
        assert_eq!(runs.bytes, kept);
        assert!(kept > 0 && kept <= KEPT_BYTES, "{kept}");
    }

    #[test]
    fn only_the_kinds_asked_for_are_colored() {
        let missing: Rc<Cell<Vec<Waiting>>> = Rc::default();
        let ink = ink(
            Rc::from([(Kind::Verb, hex(0x00c8f9)), (Kind::Noun, hex(0xff8d76))]),
            missing.clone(),
        );
        let text = SharedString::from("The quick dog quietly jumps.");
        let styles = ink(&text).unwrap();
        let color = |word: &str| {
            styles
                .iter()
                .find(|(range, _)| &text[range.clone()] == word)
                .and_then(|(_, style)| style.color)
        };
        assert_eq!(color("dog"), Some(hex(0xff8d76)));
        assert_eq!(color("jumps"), Some(hex(0x00c8f9)));
        assert_eq!(color("quietly"), None, "adverbs weren't asked for");
        assert!(ink(&"12 + 30".into()).is_none(), "nothing to color");
        assert!(missing.take().is_empty(), "tests tag in place");
    }

    #[test]
    fn weak_and_contracted_verbs_follow_their_options() {
        let verb = hex(0x00c8f9);
        let dim = hex(0x557788);
        let text = SharedString::from("I'm sure it is running.");
        let color_of = |colors: WordColors| {
            let text = text.clone();
            let styles = ink(colors.into(), Rc::default())(&text).unwrap();
            move |word: &str| {
                styles
                    .iter()
                    .find(|(range, _)| &text[range.clone()] == word)
                    .and_then(|(_, style)| style.color)
            }
        };

        let default_verbs = color_of(vec![(Kind::Verb, verb)]);
        assert_eq!(default_verbs("is"), Some(verb), "weak verb falls back to verb");
        assert_eq!(default_verbs("I'm"), None, "contractions stay plain by default");

        let custom = color_of(vec![
            (Kind::Verb, verb),
            (Kind::WeakVerb, dim),
            (Kind::ContractedVerb, verb),
        ]);
        assert_eq!(custom("is"), Some(dim), "explicit weak_verb color overrides fallback");
        assert_eq!(custom("I'm"), Some(verb), "explicit contracted_verb colors whole word");
    }

    #[test]
    fn code_takes_the_colors_given_and_defaults_for_the_rest() {
        let highlighter = highlighter(vec![("keyword".into(), hex(0x123456))]);
        let block = CodeBlock::from_code("const a = 1;", Some("js"));
        let code = block.code();
        let runs = highlighter(&block);
        let color = |word: &str| {
            let (_, style) = runs
                .iter()
                .find(|(range, _)| code[range.clone()].trim() == word)
                .unwrap_or_else(|| panic!("no run for {word}: {runs:?}"));
            style.color
        };
        assert_eq!(color("const"), Some(hex(0x123456)));
        assert_eq!(color("1"), Some(hex(0xd19a66)), "the editor's default");
        let plain = CodeBlock::from_code("const a = 1;", None::<&str>);
        assert!(highlighter(&plain).is_empty(), "no language: plain");
    }

    #[test]
    fn equal_colors_share_one_highlighter_and_old_sets_are_let_go() {
        let set = |n: u32| vec![("keyword".to_string(), hex(n))];
        let first = highlighter(set(1));
        assert!(Arc::ptr_eq(&first, &highlighter(set(1))));
        assert!(!Arc::ptr_eq(&first, &highlighter(set(2))));
        for n in 3..20 {
            highlighter(set(n));
        }
        assert_eq!(HIGHLIGHTERS.with_borrow(Vec::len), KEPT);
        assert!(!Arc::ptr_eq(&first, &highlighter(set(1))));
    }
}

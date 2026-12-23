//! FORK(textview-colors): a mod colors the fenced code in a `TextView`.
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

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use gpui::{AnyElement, App, HighlightStyle, Hsla, SharedString};
use gpui_base::{TextView, text::CodeBlock};

use crate::{
    ShellRuntime,
    spec::{SpecNode, SpecOp, TextViewSpec},
    syntax::{SyntaxStyles, highlight_code_block_with},
    value::Bridged,
};

/// The method that colors one kind of code.
pub(crate) const CODE_COLOR: &str = "code_color";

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
    DRAWING.set(read(node.ops()));
    crate::fork_text_scroll::materialize(draw, runtime, node, spec, parts, cx)
}

/// Hands `view` the highlighter for the colors its node asked for.
pub(crate) fn apply(view: TextView) -> TextView {
    let colors = DRAWING.take();
    if colors.is_empty() {
        return view;
    }
    LEFT.set(BUDGET);
    view.shared_code_block_highlighter(highlighter(colors))
}

fn read(ops: &[SpecOp]) -> Colors {
    let mut colors = Colors::new();
    for op in ops {
        let SpecOp::Method(CODE_COLOR, args) = op else {
            continue;
        };
        match (args.first(), args.get(1).map(Bridged::as_color)) {
            (Some(Bridged::Str(name)), Some(Ok(color))) => {
                colors.retain(|(known, _)| known != name);
                colors.push((name.clone(), color));
            }
            (_, Some(Err(error))) => tracing::warn!("code_color ignored: {error}"),
            _ => tracing::warn!("code_color(name, color) ignored: needs a name and a color"),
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

#[cfg(test)]
mod tests {
    use gpui::{IntoElement, Window};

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
            read(&ops),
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
    return TextView.markdown("doc", "```js\nconst a = 1;\n```").scrollable(false)
      .code_color("keyword", "#abcdef");
  }
}
"##;
        cx.update(crate::init);
        let runtime = ShellRuntime::new_isolated().expect("runtime");
        cx.update(|cx| runtime.set_global(cx));
        let view_type = runtime.load_source("doc.js", SOURCE).expect("load");
        let window = cx.add_window(move |window, cx| {
            Root(
                runtime
                    .instantiate_view_with_policy(&view_type, Rc::default(), window, cx)
                    .expect("instantiate"),
            )
        });
        LEFT.set(Duration::ZERO);
        gpui::VisualTestContext::from_window(*window, cx)
            .update(|window, cx| window.draw(cx).clear(cx));
        // Only `apply` makes a highlighter, from the colors of the view drawn.
        assert!(!LEFT.get().is_zero(), "each draw has time of its own");
        let made = HIGHLIGHTERS
            .with_borrow(|kept| kept.iter().map(|(c, _)| c.clone()).collect::<Vec<_>>());
        assert_eq!(made, [vec![("keyword".to_string(), hex(0xabcdef))]]);
    }

    struct Root(gpui::Entity<crate::ScriptView>);

    impl gpui::Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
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

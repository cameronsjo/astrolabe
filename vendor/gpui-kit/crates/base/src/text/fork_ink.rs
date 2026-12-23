//! FORK(word-colors): a host styles words of the running text while a
//! [`TextView`](super::TextView) draws.
//!
//! The host wraps the view's layout and prepaint in [`fork_with_ink`]. Every
//! paragraph drawn inside asks the ink for styles by its rendered text, so
//! bold or linked words need no source mapping. A scrollable view draws every
//! block once to measure it and then only those in sight. Headings, a table's
//! header row, code, links and marked text keep their own look.
//!
//! The ink is scoped, not a field of upstream's `NodeContext`, so no upstream
//! struct changes. The seams are the calls to [`inked`] in `node.rs`, where a
//! paragraph's highlights are final but for the fade, and the calls to
//! [`without_ink`] around a heading and a header row.

use std::{cell::RefCell, ops::Range, rc::Rc, sync::Arc};

use gpui::{HighlightStyle, SharedString};

use super::inline::{InlineHighlight, combine_highlights};

/// Styles for byte ranges of a paragraph's rendered text, or `None` when there
/// are none (yet). Ranges may overlap: their styles add up.
pub type ForkInk = dyn Fn(&SharedString) -> Option<Arc<[(Range<usize>, HighlightStyle)]>>;

thread_local! {
    static INK: RefCell<Option<Rc<ForkInk>>> = const { RefCell::new(None) };
}

/// Runs `draw` with `ink` styling the paragraphs it draws.
pub fn fork_with_ink<R>(ink: Rc<ForkInk>, draw: impl FnOnce() -> R) -> R {
    scoped(Some(ink), draw)
}

/// Runs `draw` with no ink, for text that keeps its own look.
pub(super) fn without_ink<R>(plain: bool, draw: impl FnOnce() -> R) -> R {
    if plain && INK.with_borrow(Option::is_some) {
        scoped(None, draw)
    } else {
        draw()
    }
}

fn scoped<R>(ink: Option<Rc<ForkInk>>, draw: impl FnOnce() -> R) -> R {
    /// Puts the outer ink back, also when `draw` panics.
    struct Restore(Option<Rc<ForkInk>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            INK.set(self.0.take());
        }
    }
    let _restore = Restore(INK.replace(ink));
    draw()
}

/// `highlights` with the ink's styles added, or as they are when the ink has
/// nothing for `text`, so shared highlights stay shared.
pub(super) fn inked<H>(highlights: H, text: &str) -> H
where
    H: AsRef<[(Range<usize>, InlineHighlight)]> + From<Vec<(Range<usize>, InlineHighlight)>>,
{
    let Some(ink) = INK.with_borrow(Clone::clone) else {
        return highlights;
    };
    let Some(spans) = ink(&SharedString::from(text.to_owned())) else {
        return highlights;
    };
    // In order, like all highlights, so each word needs only the next one.
    let own: Vec<_> = highlights
        .as_ref()
        .iter()
        .filter(|(_, highlight)| {
            highlight.style.color.is_some()
                || highlight.style.background_color.is_some()
                || highlight.code_style.is_some()
        })
        .map(|(range, _)| range.clone())
        .collect();
    let spans: Vec<_> = spans
        .iter()
        .filter(|(range, _)| {
            range.start < range.end
                && text.get(range.clone()).is_some()
                && own
                    .get(own.partition_point(|own| own.end <= range.start))
                    .is_none_or(|own| range.end <= own.start)
        })
        .map(|(range, style)| (range.clone(), InlineHighlight::from(*style)))
        .collect();
    if spans.is_empty() {
        return highlights;
    }
    combine_highlights(highlights.as_ref().iter().cloned(), spans).into()
}

#[cfg(test)]
mod tests {
    use gpui::{FontWeight, Hsla, red};

    use super::*;

    type Highlights = Vec<(Range<usize>, InlineHighlight)>;

    fn colored(color: Hsla) -> HighlightStyle {
        HighlightStyle {
            color: Some(color),
            ..Default::default()
        }
    }

    fn ink(spans: Vec<Range<usize>>) -> Rc<ForkInk> {
        let spans: Arc<[_]> = spans
            .into_iter()
            .map(|range| (range, colored(red())))
            .collect();
        Rc::new(move |_| Some(spans.clone()))
    }

    fn reds(highlights: &Highlights) -> Vec<Range<usize>> {
        highlights
            .iter()
            .filter(|(_, highlight)| highlight.style.color == Some(red()))
            .map(|(range, _)| range.clone())
            .collect()
    }

    #[test]
    fn a_word_takes_its_color_and_keeps_its_weight() {
        let bold = HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..Default::default()
        };
        let drawn = fork_with_ink(ink(vec![0..5, 6..11]), || {
            inked::<Highlights>(vec![(3..8, bold.into())], "quiet words")
        });
        assert_eq!(reds(&drawn), [0..3, 3..5, 6..8, 8..11]);
        assert!(
            drawn
                .iter()
                .filter(|(range, _)| range.start >= 3 && range.end <= 8)
                .all(|(_, highlight)| highlight.style.font_weight == Some(FontWeight::BOLD))
        );
    }

    #[test]
    fn a_word_in_a_link_or_code_keeps_its_own_color() {
        let link = colored(gpui::blue());
        let mut code = InlineHighlight::from(HighlightStyle::default());
        code.code_style = Some(Default::default());
        let drawn = fork_with_ink(ink(vec![0..4, 5..9, 10..14]), || {
            inked::<Highlights>(vec![(5..9, link.into()), (12..14, code)], "word link code")
        });
        assert_eq!(reds(&drawn), [0..4]);
    }

    #[test]
    fn overlapping_styles_add_up_and_each_is_left_out_whole() {
        let line = HighlightStyle {
            underline: Some(gpui::UnderlineStyle::default()),
            ..Default::default()
        };
        let spans: Arc<[_]> = Arc::from([
            (0..4, colored(red())),
            (10..14, colored(red())),
            (0..9, line),
            (10..19, line),
        ]);
        let link = colored(gpui::blue());
        let drawn = fork_with_ink(Rc::new(move |_| Some(spans.clone())), || {
            inked::<Highlights>(vec![(5..9, link.into())], "word link word word")
        });
        assert_eq!(reds(&drawn), [0..4, 10..14]);
        let lines: Vec<_> = drawn
            .iter()
            .filter(|(_, highlight)| highlight.style.underline.is_some())
            .map(|(range, _)| range.clone())
            .collect();
        assert_eq!(
            lines,
            [10..14, 14..19],
            "the one that touches the link has none"
        );
    }

    #[test]
    fn ranges_off_the_text_or_inside_a_character_are_dropped() {
        let drawn = fork_with_ink(ink(vec![0..1, 1..3, 3..9, 4..4]), || {
            inked::<Highlights>(vec![], "é b")
        });
        assert!(reds(&drawn).is_empty());
    }

    #[test]
    fn the_ink_ends_with_its_scope_and_text_can_opt_out() {
        let draw = || reds(&inked::<Highlights>(vec![], "word"));
        fork_with_ink(ink(vec![0..4]), || {
            assert_eq!(draw(), [0..4]);
            assert!(without_ink(true, draw).is_empty());
            assert_eq!(without_ink(false, draw), [0..4]);
            assert_eq!(draw(), [0..4]);
        });
        assert!(draw().is_empty());
    }
}

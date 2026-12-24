//! FORK(textview-style): a mod styles the parts of a `TextView`.
//!
//! The body of a `TextView` takes its size, font and line height from the
//! element around it, and headings, lists and tables follow it. Some parts
//! don't: fenced code keeps the theme's mono size. `text_part(part, property,
//! value)` sets those, once per property.
//!
//! The calls are read off the node and left for [`apply`], as
//! `fork_text_colors.rs` does and for the same reason.

use std::cell::Cell;

use gpui::{App, Pixels, StyleRefinement, Styled};
use gpui_base::{TextView, TextViewStyle, Theme};

use crate::{
    spec::SpecOp,
    value::{Bridged, scaled_px},
};

/// The method that sets one property of one part.
pub(crate) const TEXT_PART: &str = "text_part";

/// The sizes a part can be drawn at, in pixels.
const SIZES: std::ops::RangeInclusive<f64> = 6.0..=96.0;

/// What a node's calls ask for. A part left out keeps its own look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Parts {
    code_size: Option<Pixels>,
}

thread_local! {
    /// The parts of the `TextView` being drawn right now.
    static DRAWING: Cell<Parts> = const { Cell::new(Parts { code_size: None }) };
}

/// Keeps the node's calls for [`apply`], which runs while it is drawn.
pub(crate) fn hold(ops: &[SpecOp]) {
    DRAWING.set(read(ops));
}

/// Styles `view` the way its node asked for.
pub(crate) fn apply(view: TextView, cx: &App) -> TextView {
    let parts = DRAWING.take();
    let track = crate::fork_page_track::style(); // FORK(page-track)
    if parts == Parts::default() && track.is_none() {
        return view;
    }
    let style = track.unwrap_or_else(|| TextViewStyle::from_theme(&Theme::global(cx)));
    view.style(styled(style, parts))
}

fn styled(style: TextViewStyle, parts: Parts) -> TextViewStyle {
    let Some(size) = parts.code_size else {
        return style;
    };
    let block = style.code_block().clone().text_size(size);
    style.with_code_block(block)
}

fn read(ops: &[SpecOp]) -> Parts {
    let mut parts = Parts::default();
    for op in ops {
        let SpecOp::Method(TEXT_PART, args) = op else {
            continue;
        };
        match args.as_ref() {
            [
                Bridged::Str(part),
                Bridged::Str(property),
                Bridged::Number(size),
            ] if part == "code" && property == "size" && SIZES.contains(size) => {
                parts.code_size = Some(scaled_px(*size as f32));
            }
            args => tracing::warn!("{TEXT_PART} ignored: no part takes {args:?}"),
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(args: Vec<Bridged>) -> SpecOp {
        SpecOp::Method(TEXT_PART, args.into())
    }

    fn code(size: f64) -> SpecOp {
        call(vec![
            Bridged::Str("code".into()),
            Bridged::Str("size".into()),
            Bridged::Number(size),
        ])
    }

    #[test]
    fn the_last_size_wins_and_bad_calls_are_skipped() {
        assert_eq!(read(&[]), Parts::default());
        let ops = [
            code(20.),
            code(16.),
            code(0.),
            code(f64::NAN),
            code(500.),
            call(vec![Bridged::Str("code".into())]),
            call(vec![
                Bridged::Str("footer".into()),
                Bridged::Str("size".into()),
                Bridged::Number(20.),
            ]),
        ];
        assert_eq!(read(&ops).code_size, Some(scaled_px(16.)));
    }

    #[test]
    fn code_takes_the_size_and_keeps_the_rest_of_its_look() {
        let plain = TextViewStyle::default();
        assert!(styled(plain.clone(), Parts::default()) == plain);
        let size = scaled_px(18.);
        let style = styled(
            plain.clone(),
            Parts {
                code_size: Some(size),
            },
        );
        let expected = StyleRefinement::default().text_size(size);
        assert_eq!(style.code_block(), &expected);
        assert_eq!(style.paragraph_gap(), plain.paragraph_gap());
    }
}

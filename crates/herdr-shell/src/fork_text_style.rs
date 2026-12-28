//! FORK(textview-style): a mod styles the parts of a `TextView`.
//!
//! The body of a `TextView` takes its size, font and line height from the
//! element around it, and headings, lists and tables follow it. The rest is
//! gpui-base's [`TextViewStyle`], which a mod can't reach. `text_part(part,
//! property, value)` sets one thing in it:
//!
//! - `code` `size`: fenced code, which otherwise keeps the theme's mono size.
//! - `paragraph` `gap`: the gap below a paragraph, in rems.
//! - `heading` `color`; `heading1` to `heading6` `size`, and `line`, the color
//!   of a line under it.
//! - `table` `lines`: no box and no column lines, with the header row told by a
//!   line of this color.
//! - `list` `color`: the bullets and numbers, bold.
//! - `quote` `fill` and `bar`: its background, and the bar at its left.
//!
//! A native view gets the same look from [`text_view_style`].
//!
//! The calls are read off the node and left for [`apply`], as
//! `fork_text_colors.rs` does and for the same reason.

use std::cell::RefCell;

use gpui::{App, FontWeight, Hsla, Pixels, StyleRefinement, Styled, px, rems, transparent_black};
use gpui_base::{TextView, TextViewStyle, Theme};

use crate::{
    spec::SpecOp,
    value::{Bridged, scaled_px},
};

/// The method that sets one property of one part.
pub(crate) const TEXT_PART: &str = "text_part";

/// The sizes a part can be drawn at, in pixels.
const SIZES: std::ops::RangeInclusive<f64> = 6.0..=96.0;
/// The gaps between paragraphs, in rems.
const GAPS: std::ops::RangeInclusive<f64> = 0.0..=8.0;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Heading {
    size: Option<Pixels>,
    line: Option<Hsla>,
}

/// What a node's calls ask for. A part left out keeps its own look.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Parts {
    code_size: Option<Pixels>,
    paragraph_gap: Option<f32>,
    heading_color: Option<Hsla>,
    headings: [Heading; 6],
    table_lines: Option<Hsla>,
    list_color: Option<Hsla>,
    quote_fill: Option<Hsla>,
    quote_bar: Option<Hsla>,
}

thread_local! {
    /// The parts of the `TextView` being drawn right now.
    static DRAWING: RefCell<Parts> = RefCell::default();
}

/// What one property is set to.
#[derive(Clone, Copy, Debug)]
pub enum PartValue {
    Number(f64),
    Color(Hsla),
}

/// The theme's text style with `calls` applied, each a part, a property and its
/// value as `text_part` takes them. One no part takes is skipped.
pub fn text_view_style<'a>(
    calls: impl IntoIterator<Item = (&'a str, &'a str, PartValue)>,
    cx: &App,
) -> TextViewStyle {
    let mut parts = Parts::default();
    for (part, property, value) in calls {
        let _ = set(&mut parts, part, property, value);
    }
    styled(TextViewStyle::from_theme(&Theme::global(cx)), parts)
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

fn styled(mut style: TextViewStyle, parts: Parts) -> TextViewStyle {
    let plain = StyleRefinement::default;
    if let Some(size) = parts.code_size {
        let block = style.code_block().clone().text_size(size); // FORK(page-track)
        style = style.with_code_block(block);
    }
    if let Some(gap) = parts.paragraph_gap {
        style = style.with_paragraph_gap(rems(gap));
    }
    if parts.heading_color.is_some() || parts.headings != Parts::default().headings {
        let under = style.clone(); // FORK(page-track): what is set here goes over the track's look
        style = style.with_heading(move |level| {
            let heading = parts.headings[usize::from(level.clamp(1, 6)) - 1];
            let mut look = under.heading(level);
            if let Some(color) = parts.heading_color {
                look = look.text_color(color);
            }
            if let Some(size) = heading.size {
                look = look.text_size(size);
            }
            if let Some(color) = heading.line {
                look = look.border_b_1().border_color(color);
            }
            look
        });
    }
    if let Some(line) = parts.table_lines {
        let clear = transparent_black();
        let (table, head, cell) = (
            style.table().clone(),
            style.table_head().clone(),
            style.table_cell().clone(),
        );
        style = style
            .with_table(table.border_0().bg(clear))
            .with_table_head(
                head.bg(clear)
                    .border_color(line)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .with_table_cell(cell.border_color(clear));
    }
    if let Some(color) = parts.list_color {
        style = style.with_list_style(plain().text_color(color).font_weight(FontWeight::BOLD));
    }
    if parts.quote_fill.is_some() || parts.quote_bar.is_some() {
        let mut look = plain();
        if let Some(fill) = parts.quote_fill {
            let (y, right, corner) = (scaled_px(8.), scaled_px(12.), scaled_px(6.));
            look = look.bg(fill).py(y).pr(right).rounded_r(corner);
        }
        if let Some(bar) = parts.quote_bar {
            look = look.border_l(px(3.)).border_color(bar);
        }
        style = style.with_blockquote_style(look);
    }
    style
}

fn read(ops: &[SpecOp]) -> Parts {
    let mut parts = Parts::default();
    for op in ops {
        let SpecOp::Method(TEXT_PART, args) = op else {
            continue;
        };
        let done = match args.as_ref() {
            [Bridged::Str(part), Bridged::Str(property), value] => match value {
                Bridged::Number(n) => Some(PartValue::Number(*n)),
                value => value.as_color().ok().map(PartValue::Color),
            }
            .and_then(|value| set(&mut parts, part, property, value)),
            _ => None,
        };
        if done.is_none() {
            tracing::warn!("{TEXT_PART} ignored: no part takes {args:?}");
        }
    }
    parts
}

/// Sets what one call asks for, or `None` when no part takes it.
fn set(parts: &mut Parts, part: &str, property: &str, value: PartValue) -> Option<()> {
    let number = |range: std::ops::RangeInclusive<f64>| match value {
        PartValue::Number(n) if range.contains(&n) => Some(n as f32),
        _ => None,
    };
    let size = || number(SIZES).map(|n| scaled_px(n * crate::fork_custom_look::text_scale()));
    let color = || match value {
        PartValue::Color(color) => Some(color),
        PartValue::Number(_) => None,
    };
    match (part, property) {
        ("code", "size") => parts.code_size = Some(size()?),
        ("paragraph", "gap") => parts.paragraph_gap = Some(number(GAPS)?),
        ("heading", "color") => parts.heading_color = Some(color()?),
        ("table", "lines") => parts.table_lines = Some(color()?),
        ("list", "color") => parts.list_color = Some(color()?),
        ("quote", "fill") => parts.quote_fill = Some(color()?),
        ("quote", "bar") => parts.quote_bar = Some(color()?),
        (part, property) => {
            let level: usize = part.strip_prefix("heading")?.parse().ok()?;
            let heading = parts.headings.get_mut(level.checked_sub(1)?)?;
            match property {
                "size" => heading.size = Some(size()?),
                "line" => heading.line = Some(color()?),
                _ => return None,
            }
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(part: &str, property: &str, value: Bridged) -> SpecOp {
        let args = vec![
            Bridged::Str(part.into()),
            Bridged::Str(property.into()),
            value,
        ];
        SpecOp::Method(TEXT_PART, args.into())
    }

    fn number(part: &str, property: &str, value: f64) -> SpecOp {
        call(part, property, Bridged::Number(value))
    }

    fn color(part: &str, property: &str) -> SpecOp {
        call(part, property, Bridged::Str("#112233".into()))
    }

    fn style(ops: &[SpecOp]) -> TextViewStyle {
        styled(TextViewStyle::default(), read(ops))
    }

    #[test]
    fn the_last_value_wins_and_bad_calls_are_skipped() {
        assert_eq!(read(&[]), Parts::default());
        let ops = [
            number("code", "size", 20.),
            number("code", "size", 16.),
            number("code", "size", 0.),
            number("code", "size", f64::NAN),
            number("code", "size", 500.),
            number("footer", "size", 20.),
            number("heading0", "size", 20.),
            number("heading7", "size", 20.),
            number("heading", "size", 20.),
            number("paragraph", "gap", -1.),
            call("heading", "color", Bridged::Str("teal".into())),
            SpecOp::Method(TEXT_PART, vec![Bridged::Str("code".into())].into()),
        ];
        let expected = Parts {
            code_size: Some(scaled_px(16.)),
            ..Parts::default()
        };
        assert_eq!(read(&ops), expected);
    }

    #[test]
    fn a_part_takes_its_look_and_the_others_keep_theirs() {
        let plain = TextViewStyle::default();
        assert!(style(&[]) == plain);
        let hex: Hsla = gpui::rgb(0x112233).into();

        let code = style(&[number("code", "size", 18.)]);
        let expected = StyleRefinement::default().text_size(scaled_px(18.));
        assert_eq!(code.code_block(), &expected);
        assert!(code.with_code_block(StyleRefinement::default()) == plain);

        let headings = style(&[
            color("heading", "color"),
            number("heading1", "size", 30.),
            color("heading2", "line"),
        ]);
        assert_eq!(
            headings.heading(1).text.font_size,
            Some(scaled_px(30.).into())
        );
        assert_eq!(headings.heading(2).text.font_size, None);
        assert_eq!(headings.heading(6).text.color, Some(hex));
        let line = |level| headings.heading(level).border_widths.bottom;
        assert_eq!((line(1), line(2).is_some()), (None, true));

        let table = style(&[color("table", "lines")]);
        assert_eq!(table.table_head().border_color, Some(hex));
        assert_eq!(table.table_cell().border_color, Some(transparent_black()));

        let rest = style(&[
            number("paragraph", "gap", 1.5),
            color("list", "color"),
            color("quote", "bar"),
        ]);
        assert_eq!(rest.paragraph_gap(), rems(1.5));
        assert_eq!(rest.list_style().text.color, Some(hex));
        assert_eq!(rest.blockquote_style().border_color, Some(hex));
        assert!(rest.blockquote_style().background.is_none());
    }

    /// FORK(page-track): a track's style comes first, and the parts set go over it.
    #[test]
    fn parts_go_over_the_style_they_start_from() {
        let plain = StyleRefinement::default;
        let track = TextViewStyle::default()
            .with_code_block(plain().rounded(px(8.)))
            .with_heading(move |_| plain().font_family("Marcellus").pt(px(28.)))
            .with_table_cell(plain().pl(px(0.)));
        let ops = [
            number("code", "size", 18.),
            color("heading", "color"),
            color("table", "lines"),
        ];
        let over = styled(track, read(&ops));
        assert_eq!(
            over.code_block(),
            &plain().rounded(px(8.)).text_size(scaled_px(18.))
        );
        let hex: Hsla = gpui::rgb(0x112233).into();
        let title = plain().font_family("Marcellus").pt(px(28.));
        assert_eq!(over.heading(1), title.text_color(hex));
        let cell = plain().pl(px(0.)).border_color(transparent_black());
        assert_eq!(over.table_cell(), &cell);
    }

    /// The style is made again for every frame, and a view lays its text out
    /// again when it differs.
    #[test]
    fn the_same_calls_make_an_equal_style() {
        let ops = [number("heading1", "size", 30.), color("table", "lines")];
        assert!(style(&ops) == style(&ops));
        assert!(style(&ops) != style(&ops[..1]));
    }
}

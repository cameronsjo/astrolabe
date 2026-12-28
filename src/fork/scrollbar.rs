//! FORK(scrollbar): the bar in the app's lists: thin, round, and clear of the rows. gpui-base's own
//! is square and reaches 10 px in from the edge, over the end of a row that keeps the 8 px margin.

use gpui::px;
use gpui_base::{ScrollbarStyles, ScrollbarThumbStyle, ScrollbarTheme, Theme};

/// The margin a list keeps beside its rows (px): the bar and its inset stay inside it.
const MARGIN: f32 = 8.;
/// Width and inset (px), at rest and under the pointer.
const REST: (f32, f32) = (4., 2.);
const HELD: (f32, f32) = (6., 1.);

const _: () = assert!(REST.0 + REST.1 <= MARGIN && HELD.0 + HELD.1 <= MARGIN);

/// Gives every list's scrollbar its shape. Its color stays gpui-base's.
pub fn style(theme: &mut Theme) {
    let shape = |(width, inset): (f32, f32)| move |thumb: ScrollbarThumbStyle| thumb.width(px(width)).inset(px(inset)).radius(px(width / 2.));
    let bar = std::mem::take(&mut theme.scrollbar);
    theme.scrollbar = ScrollbarTheme::new()
        .with_mode(bar.mode())
        .with_motion(bar.motion())
        .with_styles(ScrollbarStyles::default().thumb(shape(REST)).thumb_hover(shape(HELD)).thumb_active(shape(HELD)));
}

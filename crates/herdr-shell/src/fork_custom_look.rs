//! FORK(custom-look): the sizes and the title font a person picked in Settings, applied to every
//! mod as its boxes are drawn. A mod keeps writing the designed sizes (`text_size(13)`,
//! `font_family(HEADLINE.face)`), so none has to know about the settings, and a change shows on the
//! next draw. The app sets the look from settings.json (`src/fork/custom_look.rs`).

use std::cell::RefCell;

use gpui::{AbsoluteLength, DefiniteLength, Length, SharedString, StyleRefinement, px};

/// The font name a mod asks for to get the title font, whichever that is now (`parts.js` `HEADLINE.face`).
pub const TITLE_FACE: &str = "Astrolabe Title";

/// The title font until another is picked.
pub const DEFAULT_TITLE_FONT: &str = "Marcellus";

#[derive(Clone, Debug, PartialEq)]
pub struct CustomLook {
    pub title_font: SharedString,
    /// Titles, times their designed size. They don't follow `text_scale`.
    pub title_scale: f32,
    /// All other text, times its designed size.
    pub text_scale: f32,
    /// Corners, times their designed radius: 0 is square.
    pub corners: f32,
}

impl Default for CustomLook {
    fn default() -> Self {
        Self { title_font: DEFAULT_TITLE_FONT.into(), title_scale: 1., text_scale: 1., corners: 1. }
    }
}

thread_local! {
    /// Drawing is on one thread, and each test gets its own.
    static LOOK: RefCell<CustomLook> = RefCell::default();
}

/// Sets the look; true when it changed, and what is on screen should be drawn again.
pub fn set(look: CustomLook) -> bool {
    LOOK.with_borrow_mut(|now| {
        let changed = *now != look;
        *now = look;
        changed
    })
}

/// How much larger than designed text other than titles is.
pub fn text_scale() -> f32 {
    LOOK.with_borrow(|look| look.text_scale)
}

/// How much larger than designed titles are.
pub fn title_scale() -> f32 {
    LOOK.with_borrow(|look| look.title_scale)
}

/// A radius up to this (at zoom 1) belongs to a small mark, which keeps its shape.
const MARK: f32 = 3.;
/// A radius from this up is a pill's, which stays one.
const PILL: f32 = 100.;

/// The radius to draw a panel, card or button with that was designed with `radius`, at zoom 1.
pub fn corner(radius: f32) -> f32 {
    if radius <= MARK || radius >= PILL { radius } else { radius * LOOK.with_borrow(|look| look.corners) }
}

/// The family to draw `face` with: the picked title font for [`TITLE_FACE`], else `face` itself.
pub(crate) fn family(face: SharedString) -> SharedString {
    if face == TITLE_FACE { LOOK.with_borrow(|look| look.title_font.clone()) } else { face }
}

/// A box's style as the script wrote it, with the look applied. Lengths in rem are left alone: the
/// window's rem follows the text scale already.
pub(crate) fn finish(mut style: StyleRefinement) -> StyleRefinement {
    let title = style.text.font_family.as_ref().is_some_and(|face| face == TITLE_FACE);
    LOOK.with_borrow(|look| {
        if title {
            style.text.font_family = Some(look.title_font.clone());
        }
        let scale = if title { look.title_scale } else { look.text_scale };
        if scale != 1. {
            if let Some(AbsoluteLength::Pixels(size)) = &mut style.text.font_size {
                *size *= scale;
            }
            if let Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(line))) = &mut style.text.line_height {
                *line *= scale;
            }
        }
    });
    shape(&mut style);
    style
}

/// Gives a box's corners the picked shape. A box as round as its size allows is a circle or a pill
/// (an avatar, a switch, a dot), and stays one.
fn shape(style: &mut StyleRefinement) {
    if LOOK.with_borrow(|look| look.corners == 1.) {
        return;
    }
    let side = |length: &Option<Length>| match length {
        Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(side)))) => f32::from(*side),
        _ => f32::INFINITY,
    };
    let short = side(&style.size.width).min(side(&style.size.height));
    let zoom = crate::value::pixel_scale();
    let radii = &mut style.corner_radii;
    for radius in [&mut radii.top_left, &mut radii.top_right, &mut radii.bottom_right, &mut radii.bottom_left] {
        if let Some(AbsoluteLength::Pixels(radius)) = radius && f32::from(*radius) * 2. < short {
            *radius = px(corner(f32::from(*radius) / zoom) * zoom);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Styled as _, relative, rems};

    fn plain() -> StyleRefinement {
        StyleRefinement::default()
    }

    #[test]
    fn the_default_look_only_names_the_title_font() {
        let text = || plain().text_size(px(13.)).line_height(px(18.));
        assert_eq!(finish(text()), text());
        assert_eq!(finish(text().font_family(TITLE_FACE)), text().font_family(DEFAULT_TITLE_FONT));
        assert_eq!(finish(plain().font_family("Geist")), plain().font_family("Geist"));
    }

    #[test]
    fn corners_change_on_boxes_and_not_on_marks_pills_and_circles() {
        for (corners, control, card) in [(0., 0., 0.), (2., 12., 18.)] {
            set(CustomLook { corners, ..CustomLook::default() });
            assert_eq!(finish(plain().h(px(28.)).rounded(px(6.))), plain().h(px(28.)).rounded(px(control)));
            assert_eq!(finish(plain().rounded_t(px(9.))), plain().rounded_t(px(card)));
            for same in [plain().size(px(8.)).rounded(px(2.)), plain().rounded(px(999.)), plain().size(px(28.)).rounded(px(14.)), plain().h(px(20.)).rounded(px(10.))] {
                assert_eq!(finish(same.clone()), same);
            }
        }
    }

    #[test]
    fn text_and_titles_grow_by_their_own_scale() {
        let look = CustomLook { title_font: "Didot".into(), title_scale: 0.5, text_scale: 1.25, corners: 1. };
        assert!(set(look.clone()));
        assert!(!set(look), "the same look again changes nothing");
        assert_eq!(finish(plain().text_size(px(12.)).line_height(px(16.)).p(px(4.))), plain().text_size(px(15.)).line_height(px(20.)).p(px(4.)));
        // A multiple of the text size, and a size in rem, follow by themselves.
        let own = || plain().text_size(rems(1.)).line_height(relative(1.4));
        assert_eq!(finish(own()), own());
        assert_eq!(finish(plain().font_family(TITLE_FACE).text_size(px(42.))), plain().font_family("Didot").text_size(px(21.)));
        assert_eq!((family(TITLE_FACE.into()), family("Geist".into())), ("Didot".into(), "Geist".into()));
    }
}

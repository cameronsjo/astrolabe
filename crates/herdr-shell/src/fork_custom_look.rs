//! FORK(custom-look): the sizes and the title font a person picked in Settings, applied to every
//! mod as its boxes are drawn. A mod keeps writing the designed sizes (`text_size(13)`,
//! `font_family(HEADLINE.face)`), so none has to know about the settings, and a change shows on the
//! next draw. The app sets the look from settings.json (`src/fork/custom_look.rs`).

use std::cell::RefCell;

use gpui::{AbsoluteLength, DefiniteLength, SharedString, StyleRefinement};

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
}

impl Default for CustomLook {
    fn default() -> Self {
        Self { title_font: DEFAULT_TITLE_FONT.into(), title_scale: 1., text_scale: 1. }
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
    style
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Styled as _, px, relative, rems};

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
    fn text_and_titles_grow_by_their_own_scale() {
        let look = CustomLook { title_font: "Didot".into(), title_scale: 0.5, text_scale: 1.25 };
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

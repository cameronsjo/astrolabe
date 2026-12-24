//! FORK(ui-fonts): the interface font, Geist, ships in every weight and slant
//! the app draws with. A text system never makes a bold of its own: a family
//! with one face draws that face for every weight, so headings and bold words
//! looked like body text while only Regular was bundled.

#[cfg(target_os = "linux")]
mod tests {
    use gpui::{Font, FontStyle, FontWeight, TextSystem, font};
    use std::{borrow::Cow, collections::HashSet, sync::Arc};

    #[test]
    fn every_weight_and_slant_of_the_interface_font_has_its_own_face() {
        let system = TextSystem::new(Arc::new(gpui_wgpu::CosmicTextSystem::new_without_system_fonts(crate::settings::DEFAULT_FONT)));
        system.add_fonts(crate::settings::BUNDLED_FONTS.iter().map(|f| Cow::Borrowed(*f)).collect()).unwrap();
        let faces = [
            (FontWeight::NORMAL, FontStyle::Normal),
            (FontWeight::MEDIUM, FontStyle::Normal),
            (FontWeight::SEMIBOLD, FontStyle::Normal),
            (FontWeight::BOLD, FontStyle::Normal),
            (FontWeight::NORMAL, FontStyle::Italic),
            (FontWeight::SEMIBOLD, FontStyle::Italic),
            (FontWeight::BOLD, FontStyle::Italic),
        ];
        let ids: HashSet<_> = faces.iter().map(|&(weight, style)| system.resolve_font(&Font { weight, style, ..font("Geist") })).collect();
        assert_eq!(ids.len(), faces.len());
    }
}

//! FORK(astrolabe-parts): `focus_outline`, the line around the focused pane on the Astrolabe
//! layout. It is the theme's `accent`, as upstream draws it, unless the theme names a color of its
//! own for what needs you (`needs`, parts.js): the accent is that color there, so the line takes
//! `ring`. A theme or a setting can name `focus_outline` itself.

use super::Theme;

pub(super) const KEY: &str = "focus_outline";

/// Adds [`KEY`] to a resolved theme that doesn't name it.
pub(super) fn add_focus_outline(theme: &mut Theme) {
    if theme.contains_key(KEY) {
        return;
    }
    let from = if theme.contains_key("needs") { "ring" } else { "accent" };
    if let Some(color) = theme.get(from).cloned() {
        theme.insert(KEY.to_owned(), color);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{THEMES, parse_theme_file, resolve};
    use super::KEY;

    #[test]
    fn the_focused_pane_keeps_the_accent_unless_the_theme_names_needs() {
        for (name, text) in THEMES {
            let (palette, colors) = parse_theme_file(name, text).unwrap();
            let theme = resolve(&palette, &colors);
            let from = if name.starts_with("astrolabe-") { "ring" } else { "accent" };
            assert_eq!(theme[KEY], theme[from], "{name}");
        }
    }

    #[test]
    fn a_color_set_by_hand_wins() {
        let (palette, mut colors) = parse_theme_file(THEMES[0].0, THEMES[0].1).unwrap();
        colors.insert("accent".into(), "#123456".into());
        assert_eq!(resolve(&palette, &colors)[KEY], "#123456");
        colors.insert(KEY.into(), "#abcdef".into());
        assert_eq!(resolve(&palette, &colors)[KEY], "#abcdef");
    }
}

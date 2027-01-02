//! FORK(artificer): the fork's default theme pair (`artificer-dark` /
//! `artificer-light`) is two shipped theme files, not presets, so a theme
//! name has to resolve even before `themes/` is written (a fresh app home,
//! unit tests). [`theme_text`] reads the file and falls back to the copy
//! embedded in [`super::THEMES`].

/// The text of theme `name`: the file at `path`, or, when that can't be read,
/// the embedded copy of a shipped theme. A file that exists always wins, so
/// a person's edits to a shipped theme still show.
pub(super) fn theme_text(path: &std::path::Path, name: &str) -> std::io::Result<String> {
    std::fs::read_to_string(path).or_else(|e| {
        super::THEMES
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, t)| t.to_string())
            .ok_or(e)
    })
}

/// Earlier shipped texts of the Artificer themes. An installed copy that still
/// equals one of these was never edited, so [`super::install_theme`] replaces
/// it with the current text (CAM-2392 raised text contrast to 4.5:1).
const PREVIOUS: &[(&str, &str)] = &[
    ("artificer-dark", include_str!("artificer_previous/artificer-dark.v1.json")),
    ("artificer-light", include_str!("artificer_previous/artificer-light.v1.json")),
    // CAM-2798: `dim` became a warm grey (light #5b5141, dark #b3ada3), so secondary text no
    // longer reads as a link.
    ("artificer-dark", include_str!("artificer_previous/artificer-dark.v2.json")),
    ("artificer-light", include_str!("artificer_previous/artificer-light.v2.json")),
    // Artificer 2.0: the light page became champagne and its gold became brass.
    ("artificer-light", include_str!("artificer_previous/artificer-light.v3.json")),
    // FORK(astrolabe-home): the pair gained the home view's sky and dial colors.
    ("astrolabe-dark", include_str!("astrolabe_previous/astrolabe-dark.v1.json")),
    ("astrolabe-light", include_str!("astrolabe_previous/astrolabe-light.v1.json")),
    // FORK(astrolabe-cost): the Usage pane's dial went, and its three colors with it.
    ("astrolabe-dark", include_str!("astrolabe_previous/astrolabe-dark.v2.json")),
    ("astrolabe-light", include_str!("astrolabe_previous/astrolabe-light.v2.json")),
    // FORK(astrolabe-home): the light sky became one plain color, with no fade.
    ("astrolabe-light", include_str!("astrolabe_previous/astrolabe-light.v3.json")),
];

/// Whether `installed` is an unedited earlier shipped copy of theme `name`.
pub(super) fn was_shipped(name: &str, installed: &str) -> bool {
    PREVIOUS.iter().any(|(n, t)| *n == name && *t == installed)
}

#[cfg(test)]
mod tests {
    use super::super::{DEFAULT_DARK, DEFAULT_LIGHT, THEMES, is_light, parse_theme_file};
    use super::{PREVIOUS, theme_text, was_shipped};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("herdr-fork-artificer-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn default_themes_resolve_without_their_files() {
        let dir = temp_dir("missing");
        for name in [DEFAULT_DARK, DEFAULT_LIGHT] {
            let text = theme_text(&dir.join(format!("{name}.json")), name)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(
                text,
                THEMES.iter().find(|(n, _)| *n == name).unwrap().1,
                "{name}"
            );
            let (palette, _) = parse_theme_file(name, &text).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(
                is_light(palette.background),
                name == DEFAULT_LIGHT,
                "{name}"
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_theme_file_on_disk_wins_over_the_embedded_copy() {
        let dir = temp_dir("present");
        let path = dir.join(format!("{DEFAULT_DARK}.json"));
        std::fs::write(&path, "edited").unwrap();
        assert_eq!(theme_text(&path, DEFAULT_DARK).unwrap(), "edited");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unknown_missing_theme_is_an_error() {
        let dir = temp_dir("unknown");
        assert!(theme_text(&dir.join("no-such-theme.json"), "no-such-theme").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unedited_old_artificer_copy_is_upgraded_and_an_edited_one_kept() {
        let dir = temp_dir("upgrade");
        for (name, old) in PREVIOUS {
            let current = THEMES.iter().find(|(n, _)| n == name).unwrap().1;
            assert_ne!(old, &current, "{name}: previous text equals current");
            assert!(was_shipped(name, old));
            let path = dir.join(format!("{name}.json"));
            std::fs::write(&path, old).unwrap();
            super::super::install_theme(&path, name, current);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), current, "{name}");
            std::fs::write(&path, "edited").unwrap();
            super::super::install_theme(&path, name, current);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "edited", "{name}");
        }
        assert!(!was_shipped("atom-one-dark", PREVIOUS[0].1));
        std::fs::remove_dir_all(dir).unwrap();
    }
}

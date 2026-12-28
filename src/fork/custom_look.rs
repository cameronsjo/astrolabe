//! FORK(custom-look): the look a person tunes in Settings and upstream has no setting for, read from
//! `settings.json`'s optional `"look"` object, so upstream's `Settings` / `Person` structs stay
//! untouched. Mods get it from the shell as they draw (`herdr_shell::fork_custom_look`); the fork's
//! native views read it through [`tokens`](super::tokens) and [`look`](super::look).

use std::{cell::Cell, ops::RangeInclusive};

pub use herdr_shell::fork_custom_look::corner;
use gpui_base::ReduceMotionPreference;
use herdr_shell::fork_custom_look::{CustomLook, DEFAULT_TITLE_FONT};
use serde_json::Value;

/// A title's designed size (`parts.js` `HEADLINE.size`), which `title_size` is given against.
const TITLE_SIZE: f64 = 42.;
/// The chat's designed text size.
const CHAT_TEXT_SIZE: f64 = 15.;

/// What Settings offers. A value outside is taken as the nearest one inside.
const TITLE_SIZES: RangeInclusive<f64> = 28.0..=60.0;
const TEXT_SIZES: RangeInclusive<f64> = 85.0..=130.0;
const CHAT_TEXT_SIZES: RangeInclusive<f64> = 12.0..=22.0;
const TERMINAL_MARGINS: RangeInclusive<f64> = 0.0..=32.0;

/// The shared value mods read (`tokens.js` `tall`): how tall a row is, times its designed height.
const ROWS_KEY: &str = "look.rows";
/// The same for corners, for a mod that draws them as a path (`corner`).
const CORNERS_KEY: &str = "look.corners";

thread_local! {
    static CHAT: Cell<f32> = const { Cell::new(CHAT_TEXT_SIZE as f32) };
    static SPACE: Cell<Space> = const { Cell::new(Space { rows: 1., plain: false, terminal_margin: None, reduce_motion: None }) };
}

/// The size of running text in a chat, px.
pub fn chat_text_size() -> f32 {
    CHAT.get()
}

/// The space around a terminal's text (sides, then top and bottom), px at zoom 1. A margin picked
/// in Settings replaces the layout's at the sides, and the top and bottom move by as much.
pub fn terminal_padding(layout: [f32; 2]) -> [f32; 2] {
    let [side, top] = layout;
    SPACE.get().terminal_margin.map_or(layout, |margin| [margin, (top + margin - side).max(0.)])
}

/// With a plain background picked, a theme's sky is the color of its panes and its stars are clear.
pub fn sky(theme: &mut std::collections::BTreeMap<String, String>) {
    if SPACE.get().plain && theme.contains_key("sky1") {
        let flat = theme.get("surface").or_else(|| theme.get("background")).cloned().unwrap_or_default();
        for (key, color) in [("sky1", flat.clone()), ("sky2", flat), ("star", "#00000000".to_owned())] {
            theme.insert(key.to_owned(), color);
        }
    }
}

/// Whether to reduce motion, if Settings says so either way.
pub fn reduce_motion() -> Option<bool> {
    SPACE.get().reduce_motion
}

/// The sizes a native view's rows are as tall as. When this changes, a list has to measure again.
pub fn sizes() -> (f32, f32) {
    (chat_text_size(), herdr_shell::fork_custom_look::text_scale())
}

/// The theme's sizes that something drawn natively takes when it has none of its own: code, a code
/// block's label, and text with no size.
pub fn style(theme: &mut gpui_base::Theme) {
    let (designed, scale) = (gpui_base::TypographyTokens::default(), herdr_shell::fork_custom_look::text_scale());
    let sizes = &mut theme.tokens.typography;
    sizes.mono_md.size = designed.mono_md.size * scale;
    sizes.xs.size = designed.xs.size * scale;
    sizes.md.size = designed.md.size * scale;
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Space {
    rows: f32,
    /// Home and Usage without the night sky.
    plain: bool,
    terminal_margin: Option<f32>,
    reduce_motion: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
struct Look {
    shell: CustomLook,
    space: Space,
    chat_text_size: f32,
}

/// Reads the section. A value of the wrong kind counts as not set, so one mistake costs one setting.
fn parse(settings: &Value) -> Look {
    let section = &settings["look"];
    let number = |key: &str, range: RangeInclusive<f64>, default: f64| {
        section[key].as_f64().map_or(default, |n| n.clamp(*range.start(), *range.end()))
    };
    let title_font = section["title_font"].as_str().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(DEFAULT_TITLE_FONT);
    Look {
        shell: CustomLook {
            title_font: title_font.to_owned().into(),
            title_scale: (number("title_size", TITLE_SIZES, TITLE_SIZE) / TITLE_SIZE) as f32,
            text_scale: (number("text_size", TEXT_SIZES, 100.) / 100.) as f32,
            corners: match section["corners"].as_str() {
                Some("square") => 0.,
                Some("round") => 2.,
                _ => 1.,
            },
        },
        space: Space {
            rows: match section["rows"].as_str() {
                Some("compact") => 0.8,
                Some("roomy") => 1.25,
                _ => 1.,
            },
            plain: section["background"].as_str() == Some("plain"),
            terminal_margin: section["terminal_margin"].as_f64().map(|n| n.clamp(*TERMINAL_MARGINS.start(), *TERMINAL_MARGINS.end()) as f32),
            reduce_motion: match section["motion"].as_str() {
                Some("reduced") => Some(true),
                Some("full") => Some(false),
                _ => None,
            },
        },
        chat_text_size: number("chat_text_size", CHAT_TEXT_SIZES, CHAT_TEXT_SIZE) as f32,
    }
}

fn set(look: Look) -> bool {
    let chat = CHAT.replace(look.chat_text_size) != look.chat_text_size;
    let was = SPACE.replace(look.space);
    herdr_shell::fork_custom_look::set(look.shell) || chat || was != look.space
}

/// Takes the look from settings.json as it is now; true when it changed. The window calls this
/// wherever it applies the other settings. A file that is broken or can't be read keeps the look.
pub fn apply(cx: &mut gpui::App) -> bool {
    let settings = match std::fs::read_to_string(crate::settings::path()) {
        Ok(text) => serde_json::from_str::<Value>(&text).ok(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Value::Null),
        Err(_) => None,
    };
    let Some(look) = settings.map(|settings| parse(&settings)) else { return false };
    // Said each time: shared values outlive the app, so the last ones can be from before an edit.
    // The same value again does nothing.
    crate::mods::set_shared(ROWS_KEY.into(), look.space.rows.into());
    crate::mods::set_shared(CORNERS_KEY.into(), look.shell.corners.into());
    let motion = look.space.reduce_motion;
    let moved = reduce_motion() != motion;
    let changed = set(look);
    if moved {
        // The kit's own transitions, then what the fork and its mods draw.
        gpui_base::set_reduce_motion_preference(match motion {
            Some(true) => ReduceMotionPreference::Reduce,
            Some(false) => ReduceMotionPreference::Allow,
            None => ReduceMotionPreference::System,
        }, cx);
        super::a11y::motion_changed();
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_set_is_the_designed_look() {
        let designed = Look { shell: CustomLook::default(), space: Space { rows: 1., plain: false, terminal_margin: None, reduce_motion: None }, chat_text_size: 15. };
        for settings in [json!(null), json!({}), json!({"look": null}), json!({"look": []}), json!({"look": {"title_font": " ", "text_size": "big", "title_size": null, "rows": 3, "corners": "oval", "motion": true, "terminal_margin": "wide"}})] {
            assert_eq!(parse(&settings), designed, "{settings}");
        }
    }

    #[test]
    fn values_are_read_and_kept_in_range() {
        let look = parse(&json!({"look": {"title_font": "Didot", "title_size": 21, "text_size": 115, "chat_text_size": 99}}));
        assert_eq!(look.shell, CustomLook { title_font: "Didot".into(), title_scale: 28. / 42., text_scale: 1.15, corners: 1. });
        assert_eq!(look.chat_text_size, 22.);
    }

    #[test]
    fn spacing_is_read_and_reaches_terminals() {
        let look = parse(&json!({"look": {"rows": "roomy", "corners": "square", "motion": "reduced", "terminal_margin": 12}}));
        assert_eq!(look.shell.corners, 0.);
        assert_eq!(terminal_padding([6., 18.]), [6., 18.], "a layout's own, until one is picked");
        assert!(set(look));
        assert_eq!(SPACE.get().rows, 1.25);
        assert_eq!(terminal_padding([6., 18.]), [12., 24.]);
        assert!(super::super::a11y::reduce_motion());
        assert!(set(parse(&json!({"look": {"motion": "full", "terminal_margin": 0}}))));
        assert_eq!(terminal_padding([10., 6.]), [0., 0.], "never less than none");
        assert!(!super::super::a11y::reduce_motion());
        assert_eq!(SPACE.get().rows, 1.);
    }

    /// The designed sizes here are the ones the mods draw with.
    #[test]
    fn the_title_size_is_the_mods_headline() {
        let parts = include_str!("../../defaults/mods/astrolabe-agents/parts.js");
        let face = herdr_shell::fork_custom_look::TITLE_FACE;
        assert!(parts.contains(&format!("export const HEADLINE = {{ face: \"{face}\", size: {TITLE_SIZE},")));
    }

    #[test]
    fn a_plain_background_takes_the_sky_away_where_there_is_one() {
        let theme = |colors: &[(&str, &str)]| colors.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<std::collections::BTreeMap<_, _>>();
        let night = theme(&[("surface", "#272838"), ("sky1", "#211f32"), ("sky2", "#34304a"), ("star", "#e9e4f5")]);
        let plain = |of: &std::collections::BTreeMap<String, String>| { let mut t = of.clone(); sky(&mut t); t };
        assert_eq!(plain(&night), night);
        set(parse(&json!({"look": {"background": "plain"}})));
        assert_eq!(plain(&night), theme(&[("surface", "#272838"), ("sky1", "#272838"), ("sky2", "#272838"), ("star", "#00000000")]));
        let none = theme(&[("surface", "#ffffff")]);
        assert_eq!(plain(&none), none);
    }

    #[test]
    fn a_change_is_told_once() {
        let look = parse(&json!({"look": {"chat_text_size": 18}}));
        assert!(set(look.clone()));
        assert!(!set(look));
        assert_eq!(chat_text_size(), 18.);
        assert_eq!(crate::fork::look::said_line(), gpui::px(28.));
    }
}

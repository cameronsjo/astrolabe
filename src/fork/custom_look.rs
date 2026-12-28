//! FORK(custom-look): the look a person tunes in Settings and upstream has no setting for, read from
//! `settings.json`'s optional `"look"` object, so upstream's `Settings` / `Person` structs stay
//! untouched. Mods get it from the shell as they draw (`herdr_shell::fork_custom_look`); the fork's
//! native views read it through [`tokens`](super::tokens) and [`look`](super::look).

use std::{cell::Cell, ops::RangeInclusive};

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

thread_local! {
    static CHAT: Cell<f32> = const { Cell::new(CHAT_TEXT_SIZE as f32) };
}

/// The size of running text in a chat, px.
pub fn chat_text_size() -> f32 {
    CHAT.get()
}

/// The sizes a native view's rows are as tall as. When this changes, a list has to measure again.
pub fn sizes() -> (f32, f32) {
    (chat_text_size(), herdr_shell::fork_custom_look::text_scale())
}

/// The sizes gpui-base's own parts fall back to (a menu, a code block, an editor given no size).
pub fn style(theme: &mut gpui_base::Theme) {
    let (now, designed) = (&mut theme.tokens.typography, gpui_base::TypographyTokens::default());
    for (now, designed) in [
        (&mut now.xs, designed.xs), (&mut now.sm, designed.sm), (&mut now.md, designed.md),
        (&mut now.lg, designed.lg), (&mut now.xl, designed.xl), (&mut now.mono_md, designed.mono_md),
    ] {
        now.size = designed.size * herdr_shell::fork_custom_look::text_scale();
        now.line_height = designed.line_height * herdr_shell::fork_custom_look::text_scale();
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Look {
    shell: CustomLook,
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
        },
        chat_text_size: number("chat_text_size", CHAT_TEXT_SIZES, CHAT_TEXT_SIZE) as f32,
    }
}

fn set(look: Look) -> bool {
    let chat = CHAT.replace(look.chat_text_size) != look.chat_text_size;
    herdr_shell::fork_custom_look::set(look.shell) || chat
}

/// Takes the look from settings.json as it is now; true when it changed. The window calls this
/// wherever it applies the other settings. A file that is broken or can't be read keeps the look.
pub fn apply() -> bool {
    match std::fs::read_to_string(crate::settings::path()) {
        Ok(text) => serde_json::from_str::<Value>(&text).is_ok_and(|settings| set(parse(&settings))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => set(parse(&Value::Null)),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn nothing_set_is_the_designed_look() {
        let designed = Look { shell: CustomLook::default(), chat_text_size: 15. };
        for settings in [json!(null), json!({}), json!({"look": null}), json!({"look": []}), json!({"look": {"title_font": " ", "text_size": "big", "title_size": null}})] {
            assert_eq!(parse(&settings), designed, "{settings}");
        }
    }

    #[test]
    fn values_are_read_and_kept_in_range() {
        let look = parse(&json!({"look": {"title_font": "Didot", "title_size": 21, "text_size": 115, "chat_text_size": 99}}));
        assert_eq!(look.shell, CustomLook { title_font: "Didot".into(), title_scale: 28. / 42., text_scale: 1.15 });
        assert_eq!(look.chat_text_size, 22.);
    }

    /// The designed sizes here are the ones the mods draw with.
    #[test]
    fn the_title_size_is_the_mods_headline() {
        let parts = include_str!("../../defaults/mods/astrolabe-agents/parts.js");
        let face = herdr_shell::fork_custom_look::TITLE_FACE;
        assert!(parts.contains(&format!("export const HEADLINE = {{ face: \"{face}\", size: {TITLE_SIZE},")));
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

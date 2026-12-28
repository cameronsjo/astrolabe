//! FORK(astrolabe-tokens): the Astrolabe design tokens for the fork's native
//! (GPUI) views: the approval card and modal, the session chat and timeline.
//! The same numbers as `tokens.js`, which every astrolabe mod carries, so a
//! native view and a mod beside it read as one app. A test below holds this
//! file to `defaults/mods/astrolabe-asks/tokens.js`; change both together.

// The whole set mirrors `tokens.js` (a test holds them equal), so a value
// with no native user yet still belongs here.
#![allow(dead_code)]

use gpui::{AnimationExt as _, Pixels, Styled as _, prelude::FluentBuilder as _, px};

/// A designed text size. Where it is drawn it grows with the text size picked in Settings
/// (`custom_look.rs`), as text in the mods does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSize(f32);

impl From<TextSize> for f32 {
    fn from(size: TextSize) -> Self {
        size.0 * herdr_shell::fork_custom_look::text_scale()
    }
}

impl From<TextSize> for gpui::AbsoluteLength {
    fn from(size: TextSize) -> Self {
        px(size.into()).into()
    }
}

/// A designed corner radius, drawn as square or as round as Settings says, as the mods' are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radius(pub(super) f32);

impl From<Radius> for f32 {
    fn from(radius: Radius) -> Self {
        herdr_shell::fork_custom_look::corner(radius.0)
    }
}

impl From<Radius> for gpui::AbsoluteLength {
    fn from(radius: Radius) -> Self {
        px(radius.into()).into()
    }
}

/// Text sizes. Four, held strictly; `META` (12) is the floor.
pub mod text {
    use super::TextSize;
    /// A panel or pane heading, weight 600.
    pub const TITLE: TextSize = TextSize(18.);
    /// Rows, labels and running text.
    pub const BODY: TextSize = TextSize(13.);
    /// Secondary lines, counts, chips, buttons, key hints.
    pub const META: TextSize = TextSize(12.);
    /// Code, paths, hashes (with the terminal font).
    pub const MONO: TextSize = TextSize(12.);
}

/// Corner radii: small colored marks, controls (buttons, inputs, badges),
/// cards (rows, panels, popups) and pills (chips, counts, dots).
pub mod radius {
    use super::Radius;
    pub const MARK: Radius = Radius(2.);
    pub const CONTROL: Radius = Radius(6.);
    pub const CARD: Radius = Radius(9.);
    pub const PILL: Radius = Radius(999.);
}

/// Motion durations (ms): a small change in place, something opening, a
/// bigger move. Ease out; nothing used many times a minute moves.
pub mod motion {
    pub const QUICK_MS: u64 = 120;
    pub const BASE_MS: u64 = 180;
    pub const SLOW_MS: u64 = 240;
}

/// How far a new element rises as it fades in (`tokens.js` `RISE_PX`).
pub const RISE_PX: Pixels = px(4.);

/// The mods' "ease-out" (`herdr-shell` `ease_out_cubic`), so a native fade
/// and a mod's fade decelerate alike.
pub fn ease_out(delta: f32) -> f32 {
    1. - (1. - delta).powi(3)
}

/// A new element fades in and rises [`RISE_PX`] over `motion::BASE_MS`, as
/// `tokens.js` `rise` does; with Reduce motion on it only fades. The element
/// must be `relative()`. The animation runs once per `id`, from the first
/// frame that draws it.
pub fn arrive<E>(el: E, id: impl Into<gpui::ElementId>) -> gpui::AnimationElement<E>
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    let calm = crate::fork::a11y::calm();
    el.with_animation(
        id,
        gpui::Animation::new(std::time::Duration::from_millis(motion::BASE_MS)).with_easing(ease_out),
        move |el, delta| {
            let el = el.opacity(delta);
            if calm { el } else { el.top(RISE_PX * (1. - delta)) }
        },
    )
}

/// An opened section's body fades in over `motion::QUICK_MS`. Opacity only:
/// a body's height isn't known before it draws.
pub fn unfold<E>(el: E, id: impl Into<gpui::ElementId>) -> gpui::AnimationElement<E>
where
    E: gpui::IntoElement + gpui::Styled + 'static,
{
    el.with_animation(
        id,
        gpui::Animation::new(std::time::Duration::from_millis(motion::QUICK_MS)).with_easing(ease_out),
        |el, delta| el.opacity(delta),
    )
}

/// The working spinner the sidebar draws (`workspace-chrome/spinner.svg`,
/// one turn per 900 ms), so "working" looks the same in the chat. It turns
/// in the scene without re-rendering the view.
pub fn spinner(size: Pixels, color: gpui::Hsla) -> gpui::Svg {
    let svg = gpui::svg()
        .data(include_bytes!("../../defaults/mods/workspace-chrome/spinner.svg"))
        .flex_none()
        .size(size)
        .text_color(color);
    // Reduce Motion: the spinner holds still (GPUI's own flag is never set from macOS).
    if crate::fork::a11y::calm() {
        return svg;
    }
    svg.with_timed_transformation(gpui::TimedTransformation::rotation(
        std::time::Duration::from_millis(SPIN_MS),
        gpui::Transformation::default(),
    ))
}

/// One spinner turn, as the sidebar's `spin(900)`.
pub const SPIN_MS: u64 = 900;

/// A pane with nothing to show, as `tokens.js` `quiet` draws it: one centered
/// line (with a small `blocked` dot for an error) and a dim hint under it.
pub fn quiet(title: impl Into<gpui::SharedString>, hint: Option<gpui::SharedString>, error: bool) -> gpui::Div {
    use gpui::{ParentElement as _, div};
    let line = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(text::BODY)
        .text_color(crate::settings::color("foreground"))
        .when(error, |el| el.child(div().size(px(6.)).flex_none().rounded(radius::PILL).bg(crate::settings::color("blocked"))))
        .child(div().child(title.into()));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .items_center()
        .justify_center()
        .gap(px(8.))
        .p(px(24.))
        .child(line)
        .when_some(hint, |el, hint| {
            el.child(div().max_w(px(420.)).text_size(text::META).text_color(crate::settings::color("dim")).text_center().child(hint))
        })
}

/// The fill a quiet control sinks to while pressed (`tokens.js` `PRESS`).
pub fn press() -> gpui::Hsla {
    gpui::rgba(0x0000_0033).into()
}

/// How filled buttons answer: dimmed on hover, more while pressed, and a
/// disabled control drawn faint (`tokens.js` `STATE`).
pub mod state {
    pub const HOVER: f32 = 0.9;
    pub const PRESS: f32 = 0.75;
    pub const DISABLED: f32 = 0.45;
}

#[cfg(test)]
mod tests {
    use super::*;

    const JS: &str = include_str!("../../defaults/mods/astrolabe-asks/tokens.js");

    /// The `key: number` pairs of `export const NAME = Object.freeze({ ... })`.
    fn table(name: &str) -> Vec<(String, f32)> {
        let start = JS.find(&format!("export const {name} = Object.freeze({{")).unwrap_or_else(|| panic!("tokens.js has no {name}"));
        let body = &JS[start..];
        let body = &body[body.find('{').unwrap() + 1..body.find('}').unwrap()];
        body.split(',')
            .filter_map(|pair| {
                let (k, v) = pair.split_once(':')?;
                Some((k.trim().to_owned(), v.trim().parse().ok()?))
            })
            .collect()
    }

    fn get(name: &str, key: &str) -> f32 {
        table(name).into_iter().find(|(k, _)| k == key).unwrap_or_else(|| panic!("tokens.js {name} has no {key}")).1
    }

    #[test]
    fn native_tokens_match_the_mods_tokens() {
        assert_eq!(text::TITLE, TextSize(get("TEXT", "title")));
        assert_eq!(text::BODY, TextSize(get("TEXT", "body")));
        assert_eq!(text::META, TextSize(get("TEXT", "meta")));
        assert_eq!(text::MONO, TextSize(get("TEXT", "mono")));
        assert_eq!(radius::MARK, Radius(get("RADIUS", "mark")));
        assert_eq!(radius::CONTROL, Radius(get("RADIUS", "control")));
        assert_eq!(radius::CARD, Radius(get("RADIUS", "card")));
        assert_eq!(radius::PILL, Radius(get("RADIUS", "pill")));
        assert_eq!(motion::QUICK_MS as f32, get("MOTION", "quick"));
        assert_eq!(motion::BASE_MS as f32, get("MOTION", "base"));
        assert_eq!(motion::SLOW_MS as f32, get("MOTION", "slow"));
        assert_eq!(state::HOVER, get("STATE", "hover"));
        assert_eq!(state::PRESS, get("STATE", "press"));
        assert_eq!(state::DISABLED, get("STATE", "disabled"));
        assert!(JS.contains("export const PRESS = \"#00000033\";"), "tokens.js PRESS changed: change press() too");
        assert!(JS.contains(&format!("export const RISE_PX = {};", f32::from(RISE_PX))), "tokens.js RISE_PX changed: change RISE_PX too");
    }

    /// The native views on the tokens draw no text size or corner radius of their own,
    /// and every hover in the session chat has a press state.
    #[test]
    fn migrated_native_views_use_only_the_tokens() {
        for (name, src) in [
            ("astrolabe_card.rs", include_str!("astrolabe_card.rs")),
            ("astrolabe_modal.rs", include_str!("astrolabe_modal.rs")),
            ("session_timeline_view.rs", include_str!("session_timeline_view.rs")),
            ("astrolabe_session/mod.rs", include_str!("astrolabe_session/mod.rs")),
            ("astrolabe_session/view/composer.rs", include_str!("astrolabe_session/view/composer.rs")),
            ("astrolabe_session/view/header.rs", include_str!("astrolabe_session/view/header.rs")),
            ("astrolabe_session/view/message_actions.rs", include_str!("astrolabe_session/view/message_actions.rs")),
            ("astrolabe_session/view/mod.rs", include_str!("astrolabe_session/view/mod.rs")),
            ("astrolabe_session/view/rows.rs", include_str!("astrolabe_session/view/rows.rs")),
            ("astrolabe_session/view/tabs.rs", include_str!("astrolabe_session/view/tabs.rs")),
            ("astrolabe_session/view/timeline.rs", include_str!("astrolabe_session/view/timeline.rs")),
            ("astrolabe_session/view/tools.rs", include_str!("astrolabe_session/view/tools.rs")),
            ("astrolabe_session/view/plan_line.rs", include_str!("astrolabe_session/view/plan_line.rs")),
            ("astrolabe_session/view/bubble.rs", include_str!("astrolabe_session/view/bubble.rs")),
            ("astrolabe_session/view/menus.rs", include_str!("astrolabe_session/view/menus.rs")),
            ("astrolabe_session/view/notices.rs", include_str!("astrolabe_session/view/notices.rs")),
            ("look.rs", include_str!("look.rs")),
        ] {
            let lines: Vec<&str> = src.lines().collect();
            for (i, line) in lines.iter().enumerate() {
                // The chat's controls also sink when pressed, as the mods' do (`tokens.js` `sink`).
                if name.starts_with("astrolabe_session/") && line.contains(".hover(") {
                    let next = lines.get(i + 1).copied().unwrap_or("");
                    assert!(line.contains(".active(") || next.trim_start().starts_with(".active("), "{name}:{}: a hover with no press state", i + 1);
                }
                for bad in ["text_size(px(", "rounded(px(", "text_xs()", "text_sm()", "text_base()", "text_lg()"] {
                    assert!(!line.contains(bad), "{name}:{}: {bad} (use tokens::text or tokens::radius)", i + 1);
                }
            }
        }
    }
}

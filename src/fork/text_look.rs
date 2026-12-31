//! FORK(text-look): the text look a mod chose for chat.
//!
//! The Doc pane's Aa menu works its look out (`defaults/mods/astrolabe-doc/look.js`
//! `chatText`) and leaves it under [`KEY`] when chat follows it: a size, a font,
//! a line height and `text_part` calls. This reads it for a view the app draws
//! itself, with nothing here to know about styles. Colors are theme names, so
//! the look keeps up with the theme.

use gpui::{App, Div, Hsla, Pixels, SharedString, Styled, relative};
use gpui_base::TextViewStyle;
use herdr_shell::fork_text_style::{PartValue, text_view_style};
use serde_json::Value;

/// The shared value the look is kept under; null or absent leaves chat alone.
pub const KEY: &str = "astrolabe.chat.text";

#[derive(Clone, Debug, PartialEq)]
pub struct TextLook {
    size: f32,
    family: Option<SharedString>,
    line: Option<f32>,
    parts: Vec<(String, String, Part)>,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Number(f64),
    Color(String),
}

impl TextLook {
    /// The look chosen now.
    pub fn current() -> Option<Self> {
        Self::parse(&crate::mods::shared(KEY)?)
    }

    /// A look with no usable size is none; anything else odd in it is left out.
    fn parse(value: &Value) -> Option<Self> {
        let within = |v: &Value, min: f64, max: f64| v.as_f64().filter(|n| (min..=max).contains(n));
        let part = |call: &Value| {
            let value = match &call[2] {
                Value::String(color) => Part::Color(color.clone()),
                number => Part::Number(number.as_f64()?),
            };
            Some((call[0].as_str()?.to_owned(), call[1].as_str()?.to_owned(), value))
        };
        Some(Self {
            size: within(&value["size"], 6., 96.)? as f32,
            family: value["family"].as_str().map(|f| f.to_owned().into()),
            line: within(&value["line"], 1., 3.).map(|n| n as f32),
            parts: value["parts"].as_array().into_iter().flatten().filter_map(part).collect(),
        })
    }

    /// The box around the text: its size, font and line height.
    pub fn frame(&self, mut el: Div) -> Div {
        el = el.text_size(crate::settings::z(self.size * herdr_shell::fork_custom_look::text_scale()));
        if let Some(family) = &self.family {
            el = el.font_family(family.clone());
        }
        if let Some(line) = self.line {
            el = el.line_height(relative(line));
        }
        el
    }

    /// The style of the text's parts, in the theme's colors.
    pub fn style(&self, cx: &App) -> TextViewStyle {
        let calls = self.parts.iter().filter_map(|(part, property, value)| {
            let value = match value {
                Part::Number(n) => PartValue::Number(*n),
                Part::Color(name) => PartValue::Color(color(name)?),
            };
            Some((part.as_str(), property.as_str(), value))
        });
        text_view_style(calls, cx)
    }

    /// The space between two blocks of a message, `standard` when nothing is
    /// chosen. Chat draws each block as its own text, so the look's paragraph
    /// gap never applies between them; this changes by the same share.
    pub fn block_gap(style: &TextViewStyle, standard: Pixels) -> Pixels {
        standard * (style.paragraph_gap().0 / TextViewStyle::default().paragraph_gap().0)
    }
}

/// A theme color. `tint` marks headings and bullets: a theme that keeps its
/// accent for "needs you" names a hue for the rest (`look.js` `tint`).
fn color(name: &str) -> Option<Hsla> {
    match name {
        "tint" => crate::settings::try_color("hue2").or_else(|| crate::settings::try_color("accent")),
        name => crate::settings::try_color(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::px;
    use serde_json::json;

    #[test]
    fn a_look_is_read_and_odd_values_are_left_out() {
        for none in [json!(null), json!("big"), json!({}), json!({"size": 0}), json!({"size": "14"}), json!({"size": 1e9})] {
            assert_eq!(TextLook::parse(&none), None, "{none}");
        }
        let look = TextLook::parse(&json!({
            "size": 14, "family": null, "line": 900,
            "parts": [["code", "size", 14], ["heading", "color", "tint"], ["code"], "x", ["quote", "bar", null]],
        }));
        let parts = vec![
            ("code".into(), "size".into(), Part::Number(14.)),
            ("heading".into(), "color".into(), Part::Color("tint".into())),
        ];
        assert_eq!(look, Some(TextLook { size: 14., family: None, line: None, parts }));
    }

    /// What `look.js` sends reaches the text; a color the theme lacks is left out.
    #[gpui::test]
    fn a_look_styles_the_text(cx: &mut gpui::TestAppContext) {
        cx.update(herdr_shell::init);
        let look = TextLook::parse(&json!({
            "size": 14, "parts": [["heading", "color", "tint"], ["list", "color", "no-such-color"], ["code", "size", 14]],
        }))
        .unwrap();
        cx.update(|cx| {
            let style = look.style(cx);
            assert_eq!(style.heading(1).text.color, color("tint"));
            assert!(color("tint").is_some());
            assert_eq!(style.list_style().text.color, None);
            assert!(style.code_block().text.font_size.is_some());
            assert_eq!(TextLook::block_gap(&style, px(4.)), px(4.));
            let loose = TextLook::parse(&json!({"size": 26, "parts": [["paragraph", "gap", 1.5]]})).unwrap();
            assert_eq!(TextLook::block_gap(&loose.style(cx), px(4.)), px(8.));
        });
    }
}

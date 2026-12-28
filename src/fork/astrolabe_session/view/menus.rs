//! FORK(astrolabe-session): The message box's menus: model, effort and permission mode. Each opens above its word.

use crate::fork::look::{icon, Icon};
use super::super::models::{self, ModelChoice};
use super::*;
use gpui::{Anchor, anchored, deferred};

const MENU_WIDTH: f32 = 300.;

/// A composer chip whose choices open as a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ChipMenu {
    Model,
    Effort,
    Mode,
}

/// A line of a menu. `off` says why it can't be picked now.
struct Choice {
    value: String,
    name: String,
    about: Option<String>,
    on: bool,
    off: bool,
}

impl SessionView {
    /// The model's name for its chip, from what the session says it runs.
    pub(super) fn model_label(&self) -> String {
        let name = models::current_name(&self.store.capabilities.model_info, self.store.plan.model.as_deref());
        name.map_or_else(|| "Model".into(), |name| vis(&name))
    }

    /// A chip that opens `menu`, and the menu above it while it is open.
    pub(super) fn with_menu(&self, menu: ChipMenu, chip: gpui::Stateful<gpui::Div>, cx: &mut Context<Self>) -> gpui::Div {
        let open = self.open_menu == Some(menu);
        let chip = chip
            .when(open, |d| d.bg(crate::settings::color("hover")).text_color(crate::settings::color("foreground")))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_menu = Some(menu);
                this.older_models = false;
                cx.notify();
            }));
        // Drawn last and outside the box, which cuts off what doesn't fit in it.
        let panel = open.then(|| {
            let at = anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.)).child(self.render_menu(menu, cx));
            div().absolute().top(px(-14.)).right_0().size_0().child(deferred(at).with_priority(1))
        });
        div().relative().min_w(px(0.)).flex().child(chip).children(panel)
    }

    fn render_menu(&self, menu: ChipMenu, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let dim = crate::settings::color("dim");
        let (choices, older, note) = self.menu_choices(menu);
        let mut list = div()
            .id(ElementId::Name(format!("as-menu-{menu:?}").into()))
            .occlude()
            .w(px(MENU_WIDTH))
            .max_h(px(440.))
            .overflow_y_scroll()
            .p(px(5.))
            .rounded(tokens::radius::CARD)
            .bg(crate::settings::color("raised"))
            .border_1()
            .border_color(crate::settings::color("border"))
            .shadow_lg()
            .flex()
            .flex_col()
            // A press anywhere else only closes it, its own chip included.
            .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                this.open_menu = None;
                window.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }));
        if let Some(note) = note {
            list = list.child(div().px(px(10.)).py(px(6.)).text_size(tokens::text::META).text_color(dim).child(note));
        }
        for (i, choice) in choices.into_iter().enumerate() {
            list = list.child(self.menu_line(menu, i, choice, cx));
        }
        if !older.is_empty() {
            let names = older.iter().take(3).map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ");
            let about = if older.len() > 3 { format!("{names} and {} more", older.len() - 3) } else { names };
            if self.older_models {
                for (i, choice) in older.into_iter().enumerate() {
                    list = list.child(self.menu_line(menu, 100 + i, choice, cx));
                }
            } else {
                let on = older.iter().any(|c| c.on);
                let line = menu_row("as-menu-older".into(), "Older models".into(), Some(about), Some(if on { Icon::Check } else { Icon::ChevronRight }), false);
                list = list.child(line.on_click(cx.listener(|this, _, _, cx| {
                    this.older_models = true;
                    cx.notify();
                })));
            }
        }
        list
    }

    fn menu_line(&self, menu: ChipMenu, i: usize, choice: Choice, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let Choice { value, name, about, on, off } = choice;
        let line = menu_row(ElementId::Name(format!("as-menu-{menu:?}-{i}").into()), name, about, on.then_some(Icon::Check), off);
        if off {
            return line;
        }
        line.on_click(cx.listener(move |this, _, _, cx| {
            this.open_menu = None;
            match menu {
                ChipMenu::Model => this.set_model(&value, cx),
                ChipMenu::Effort => this.set_effort(&value, cx),
                ChipMenu::Mode => this.set_permission_mode(&value, cx),
            }
            cx.notify();
        }))
    }

    /// A menu's lines, the older models when it has any, and a note when there is nothing to pick.
    fn menu_choices(&self, menu: ChipMenu) -> (Vec<Choice>, Vec<Choice>, Option<&'static str>) {
        let plan = &self.store.plan;
        let caps = &self.store.capabilities;
        match menu {
            ChipMenu::Model => {
                let (main, older) = models::choices(&caps.models, &caps.model_info, plan.model.as_deref());
                let line = |c: ModelChoice| Choice { name: vis(&c.name), about: c.about.map(|a| vis(&a)), value: c.value, on: c.on, off: false };
                let note = caps.models.is_empty().then_some("This session lists no other models.");
                (main.into_iter().map(line).collect(), older.into_iter().map(line).collect(), note)
            }
            ChipMenu::Effort => {
                let current = plan.effort.as_deref().unwrap_or_default();
                let line = |e: &str| Choice { value: e.to_owned(), name: effort_chip_label(Some(e)), about: None, on: e == current, off: false };
                (EFFORT_LEVELS.iter().map(|e| line(e)).collect(), Vec::new(), None)
            }
            ChipMenu::Mode if !self.can_set_permission_mode() => (Vec::new(), Vec::new(), Some("Only Claude Code sessions can change this here.")),
            ChipMenu::Mode => {
                let current = self.pending_permission_mode.as_deref().or(plan.permission_mode.as_deref()).unwrap_or("manual");
                let auto = models::takes_auto(&caps.model_info, plan.model.as_deref());
                let line = |mode: &str| {
                    let off = mode == "auto" && !auto;
                    let about = if off { format!("Not with {}", self.model_label()) } else { mode_about(mode).to_owned() };
                    Choice { value: mode.to_owned(), name: mode_chip_label(mode), about: Some(about), on: mode == current, off }
                };
                (SAFE_PERMISSION_MODES.iter().map(|m| line(m)).collect(), Vec::new(), None)
            }
        }
    }
}

/// A name, what it means under it, and a tick when it is the one in use.
fn menu_row(id: ElementId, name: String, about: Option<String>, mark: Option<Icon>, off: bool) -> gpui::Stateful<gpui::Div> {
    let fg = crate::settings::color("foreground");
    let dim = crate::settings::color("dim");
    div()
        .id(id)
        .flex_none()
        .px(px(10.))
        .py(px(6.))
        .flex()
        .flex_row()
        .gap(px(8.))
        .rounded(tokens::radius::CONTROL)
        .when(off, |d| d.opacity(tokens::state::DISABLED))
        .when(!off, |d| d.cursor_pointer().hover(|h| h.bg(crate::settings::color("hover"))).active(|s| s.bg(tokens::press())))
        .child(
            div()
                .flex_1()
                .min_w(px(0.))
                .child(div().truncate().text_size(tokens::text::BODY).text_color(fg).child(name))
                .when_some(about, |d, about| d.child(div().text_size(tokens::text::META).text_color(dim).child(about))),
        )
        .child(div().flex_none().w(px(14.)).pt(px(3.)).children(mark.map(|m| icon(m, px(14.), if m == Icon::Check { fg } else { dim }))))
}

/// "Medium effort", or "Effort" while it isn't known; `xhigh` reads "Extra high effort".
pub(super) fn effort_chip_label(effort: Option<&str>) -> String {
    // Nobody said which: it isn't shown as a fact.
    let Some(effort) = effort else { return "Effort".into() };
    let word = match effort {
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        other => return format!("{} effort", vis(other)),
    };
    format!("{word} effort")
}

/// The permission mode in plain words. A mode the pane can't set keeps its own name behind
/// "Mode:", so it can never read as one of the others.
pub(super) fn mode_chip_label(mode: &str) -> String {
    match mode {
        "manual" => "Ask first".into(),
        "acceptEdits" => "Accept edits".into(),
        "auto" => "Auto".into(),
        "plan" => "Plan only".into(),
        other => format!("Mode: {}", vis(other)),
    }
}

fn mode_about(mode: &str) -> &'static str {
    match mode {
        "manual" => "Asks before edits and commands",
        "acceptEdits" => "Edits files freely, asks before other commands",
        "auto" => "Runs on its own. A safety check blocks risky steps",
        "plan" => "Reads and plans, changes nothing",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chips_use_plain_words() {
        assert_eq!(effort_chip_label(None), "Effort");
        assert_eq!(effort_chip_label(Some("xhigh")), "Extra high effort");
        for mode in SAFE_PERMISSION_MODES {
            assert!(!mode_chip_label(mode).starts_with("Mode:") && !mode_about(mode).is_empty(), "{mode}");
        }
        assert_eq!(mode_chip_label("bypassPermissions"), "Mode: bypassPermissions");
        assert_ne!(mode_chip_label("Ask first"), mode_chip_label("manual"));
    }

    #[test]
    fn agent_text_in_chips_shows_hidden_characters() {
        assert!(!effort_chip_label(Some("hi\u{202e}gh")).contains('\u{202e}'));
        assert!(!mode_chip_label("au\u{202e}to").contains('\u{202e}'));
    }
}

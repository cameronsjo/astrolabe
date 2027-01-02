//! FORK(astrolabe-session): Plan and Files tabs.

use super::*;
use crate::fork::astrolabe_session::store::PlanState;
use super::tools::render_diff_preview;
use crate::fork::look::{icon, Icon, StepAt};

/// The Plan tab's facts: a name and what it is, drawn on one line. What the agent reported is shown
/// like its other labels (`vis`), so a hidden character can't make a folder or a mode read as another.
fn session_facts(plan: &PlanState) -> [(&'static str, String); 8] {
    let reported = |v: &Option<String>, none: &str| v.as_deref().map_or_else(|| none.to_owned(), vis);
    [
        ("State", vis(&plan.state)),
        ("Harness", reported(&plan.harness, "—")),
        ("Model", reported(&plan.model, "—")),
        ("Effort", reported(&plan.effort, "—")),
        ("Permissions", reported(&plan.permission_mode, "manual")),
        ("CWD", reported(&plan.cwd, "—")),
        ("Tokens", format!("in {} · out {} · cache {}", plan.input_tokens, plan.output_tokens, plan.cache_read_tokens)),
        ("Cost", plan.cost_usd.map(|c| format!("${c:.4}")).unwrap_or_else(|| "—".into())),
    ]
}

impl SessionView {
    // --- Plan & Files tabs ---

    pub(super) fn render_plan_tab(&self) -> gpui::Stateful<gpui::Div> {
        let fg = crate::settings::color("foreground");
        let dim = crate::settings::color("dim");
        let surface = crate::settings::color("surface");
        let border = crate::settings::color("border");
        let done = crate::settings::color("done");
        let accent = crate::settings::color("accent");

        let plan = &self.store.plan;
        let facts = session_facts(plan);

        let mut root = div()
            .id("as-plan-scroll")
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .overflow_y_scroll();

        let mut facts_box = div()
            .w_full()
            .p(px(10.))
            .rounded(tokens::radius::CARD)
            .bg(surface)
            .border_1()
            .border_color(border)
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(div().text_size(tokens::text::META).font_weight(FontWeight::SEMIBOLD).text_color(fg).child("Session Facts"));

        for (k, v) in facts {
            facts_box = facts_box.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.))
                    .text_size(tokens::text::META)
                    .child(div().w(px(96.)).flex_none().text_color(dim).child(k))
                    .child(div().flex_1().min_w(px(0.)).truncate().text_color(fg).child(SharedString::from(v))),
            );
        }
        root = root.child(facts_box);

        let mut todo_box = div()
            .w_full()
            .p(px(10.))
            .rounded(tokens::radius::CARD)
            .bg(surface)
            .border_1()
            .border_color(border)
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(div().text_size(tokens::text::META).font_weight(FontWeight::SEMIBOLD).text_color(fg).child(SharedString::from(format!("Todos ({})", plan.todos.len()))));

        if plan.todos.is_empty() {
            todo_box = todo_box.child(div().text_size(tokens::text::META).text_color(dim).child("No active plan items yet."));
        } else {
            for item in &plan.todos {
                let dot = || div().size(px(7.)).rounded_full();
                let mark = match super::plan_line::step_at(&item.status) {
                    StepAt::Done => icon(Icon::Check, px(12.), done).into_any_element(),
                    StepAt::Now => dot().bg(accent).into_any_element(),
                    StepAt::Todo => dot().border_1().border_color(dim).into_any_element(),
                };
                todo_box = todo_box.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .text_size(tokens::text::META)
                        .child(div().flex_none().w(px(12.)).flex().justify_center().child(mark))
                        .child(div().flex_1().text_color(fg).child(SharedString::from(strip_invisible(&item.content)))),
                );
            }
        }
        root.child(todo_box)
    }

    pub(super) fn render_files_tab(&self, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let fg = crate::settings::color("foreground");
        let dim = crate::settings::color("dim");
        let surface = crate::settings::color("surface");
        let raised = crate::settings::color("raised");
        let border = crate::settings::color("border");

        let mut root = div()
            .id("as-files-scroll")
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .overflow_y_scroll();

        if self.store.files.entries.is_empty() {
            return root.child(div().text_size(tokens::text::META).text_color(dim).child("No files read or edited in this session yet."));
        }

        for entry in self.store.files.entries.values() {
            let selected = self.selected_file.as_deref() == Some(entry.path.as_str());
            let path_for_click = entry.path.clone();
            let stats = if entry.edited {
                format!("+{} / -{} ({} edits)", entry.added, entry.removed, entry.edit_count)
            } else {
                format!("read {}x", entry.read_count)
            };

            let mut row = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.))
                .px(px(10.))
                .py(px(6.))
                .rounded(tokens::radius::CONTROL)
                .bg(if selected { raised } else { surface })
                .border_1()
                .border_color(border)
                .child(
                    div()
                        .id(ElementId::Name(format!("as-file-{}", entry.path).into()))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.selected_file.as_deref() == Some(path_for_click.as_str()) {
                                this.selected_file = None;
                            } else {
                                this.selected_file = Some(path_for_click.clone());
                            }
                            cx.notify();
                        }))
                        .child(div().flex_1().min_w(px(0.)).truncate().text_size(tokens::text::META).text_color(fg).child(SharedString::from(vis(&entry.path))))
                        .child(div().flex_none().text_size(tokens::text::META).text_color(dim).child(SharedString::from(stats))),
                );

            if selected {
                if let Some(diff) = &entry.latest_diff {
                    row = row.child(render_diff_preview(diff, false));
                }
            }
            root = root.child(row);
        }
        root
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_plan_tab_shows_hidden_characters_in_what_the_agent_reported() {
        let odd = || Some("a\u{202e}b".to_owned());
        let plan = PlanState { state: "a\u{202e}b".into(), harness: odd(), model: odd(), effort: odd(), permission_mode: odd(), cwd: odd(), ..Default::default() };
        let facts = session_facts(&plan);
        assert!(facts.iter().all(|(_, v)| !v.contains('\u{202e}')), "{facts:?}");
        assert_eq!(facts.iter().filter(|(_, v)| v == "a\\u{202e}b").count(), 6);
        assert_eq!(session_facts(&PlanState { cwd: Some("/tmp/app".into()), ..Default::default() })[5], ("CWD", "/tmp/app".into()));
    }
}

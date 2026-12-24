//! FORK(astrolabe-session): Session pane header: view switch, run numbers, terminal hand-off. The pane
//! header above it already names the session, so this row does not.

use super::*;

impl SessionView {
    pub(super) fn render_header(&self, cx: &mut Context<Self>) -> gpui::Div {
        // The pane header already names the session, so this row holds only the view switch,
        // the run's numbers, and the way out to a terminal. The switch is the sidebar's pill
        // (`astrolabe-agents` Projects / State) so the two read as one app.
        let fg = crate::settings::color("foreground");
        let dim = crate::settings::color("dim");
        let hover = crate::settings::color("hover");
        let selected = crate::settings::color("selected");
        let border = crate::settings::color("border");

        let metrics_text = header_metrics(self.store.plan.context_pct, self.store.plan.cost_usd);
        let files_count = self.store.files.entries.len();

        let tab_btn = |tab: SessionTab, label: SharedString, cx: &mut Context<Self>| {
            let active = self.store.active_tab == tab;
            div()
                .id(ElementId::Name(format!("as-tab-{tab:?}").into()))
                .px(px(8.))
                .h(px(20.))
                .flex()
                .items_center()
                .rounded(tokens::radius::CONTROL)
                .cursor_pointer()
                .text_size(tokens::text::META)
                .when(active, |d| d.bg(selected).text_color(fg))
                .when(!active, |d| d.text_color(dim).hover(|h| h.text_color(fg)).active(|s| s.opacity(tokens::state::PRESS)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.active_tab = tab;
                    cx.notify();
                }))
                .child(label)
        };

        let look = self.look;
        // The run's numbers move beside the composer's own words, and the plan takes their place.
        let steps = look.and_then(|look| self.render_header_steps(look));
        let measure = self.header_measure(cx);
        div()
            .flex()
            .flex_row()
            .items_center()
            .w_full()
            .h(px(if look.is_some() { 46. } else { 40. }))
            .when(look.is_some(), |d| d.relative().border_b_1().border_color(border).child(measure))
            .px(px(12.))
            .gap(px(10.))
            .flex_none()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_none()
                    .rounded(tokens::radius::CONTROL)
                    .when(look.is_none(), |d| d.bg(hover))
                    .p(px(2.))
                    .gap(px(2.))
                    .child(tab_btn(SessionTab::Chat, "Chat".into(), cx))
                    .child(tab_btn(SessionTab::Plan, "Plan".into(), cx))
                    .child(tab_btn(SessionTab::Files, files_tab_label(files_count), cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .truncate()
                    .text_size(tokens::text::META)
                    .text_color(dim)
                    .when(look.is_none(), |d| d.child(SharedString::from(metrics_text)))
                    .when_some(steps, |d, steps| d.child(steps.w_full().justify_end())),
            )
            .child(
                div()
                    .id("as-flip-terminal")
                    .flex_none()
                    .px(px(8.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .rounded(tokens::radius::CONTROL)
                    .border_1()
                    .border_color(border)
                    .cursor_pointer()
                    .text_size(tokens::text::META)
                    .text_color(dim)
                    .hover(|h| h.bg(hover).text_color(fg))
                    .active(|s| s.bg(tokens::press()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_terminal_handoff(cx);
                    }))
                    .child("Open in terminal"),
            )
    }
}

/// Header numbers in words: "41% context · $1.24".
pub(super) fn header_metrics(context_pct: Option<f32>, cost_usd: Option<f64>) -> String {
    let mut parts = Vec::new();
    if let Some(pct) = context_pct {
        parts.push(format!("{pct:.0}% context"));
    }
    if let Some(cost) = cost_usd {
        parts.push(format!("${cost:.2}"));
    }
    parts.join(" · ")
}

/// "Files", or "Files 3" once the session has touched files.
fn files_tab_label(count: usize) -> SharedString {
    if count == 0 { "Files".into() } else { format!("Files {count}").into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn metrics_read_in_words() {
        assert_eq!(header_metrics(Some(41.4), Some(1.2399)), "41% context · $1.24");
        assert_eq!(header_metrics(None, Some(0.5)), "$0.50");
        assert_eq!(header_metrics(None, None), "");
    }

    #[test]
    fn files_tab_counts_only_when_files_exist() {
        assert_eq!(files_tab_label(0).as_ref(), "Files");
        assert_eq!(files_tab_label(3).as_ref(), "Files 3");
    }
}

//! FORK(astrolabe-session): Step rows shared by thinking, activity groups, and tool calls.
//! They copy the sidebar's agent rows (`astrolabe-agents`): chevron, icon, name, and a
//! status mark at the end (green dot done, the sidebar's spinner working, red dot failed).

use super::*;

/// Where a step stands, for its end-of-row mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum StepState {
    Working,
    Done,
    Failed,
    /// No mark (a finished thought).
    Quiet,
}

impl StepState {
    pub(super) fn of(complete: bool, is_error: bool) -> Self {
        if is_error {
            Self::Failed
        } else if complete {
            Self::Done
        } else {
            Self::Working
        }
    }

    /// A tool its turn ended without an answer from wears no mark: it is not done, nor did it fail.
    pub(super) fn of_tool(node: &ToolCallNode) -> Self {
        if node.cut_off { Self::Quiet } else { Self::of(node.complete, node.is_error) }
    }
}

/// The icon of a tool this view has no verb for.
const UNKNOWN_TOOL: &str = "◆";

/// The clickable head of a step: chevron, icon, label, any trailing children, then the mark.
pub(super) fn step_row(id: ElementId, open: bool, icon: &'static str, label: SharedString, state: StepState) -> gpui::Stateful<gpui::Div> {
    let fg = crate::settings::color("foreground");
    let dim = crate::settings::color("dim");
    let hover = crate::settings::color("hover");
    let label_color = if state == StepState::Failed { crate::settings::color("blocked") } else { fg };
    if crate::fork::look::on() {
        // The track's tick is the row's mark: words only, and a chevron under the pointer.
        let group: SharedString = format!("step-{id}").into();
        return div()
            .id(id)
            .group(group.clone())
            .relative()
            .h(px(26.))
            .mx(px(-8.))
            .pl(px(8.))
            .pr(px(24.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.))
            .rounded(tokens::radius::CONTROL)
            .cursor_pointer()
            .hover(|h| h.bg(hover))
            .active(|s| s.bg(tokens::press()))
            .child(
                div()
                    .absolute()
                    .right(px(8.))
                    .opacity(if open { 1. } else { 0. })
                    .group_hover(group, |s| s.opacity(1.))
                    .text_size(tokens::text::META)
                    .text_color(dim)
                    .child(if open { "⌄" } else { "›" }),
            )
            // Only an unknown tool keeps its mark, so its name never reads as one of the verbs.
            .when(icon == UNKNOWN_TOOL, |d| d.child(div().flex_none().text_size(tokens::text::META).text_color(dim).child(icon)))
            .child(div().min_w(px(0.)).truncate().text_size(tokens::text::BODY).font_weight(FontWeight::MEDIUM).text_color(label_color).child(label));
    }

    div()
        .id(id)
        .w_full()
        .h(px(26.))
        .px(px(8.))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(9.))
        .rounded(tokens::radius::CONTROL)
        .cursor_pointer()
        .hover(|h| h.bg(hover))
        .active(|s| s.bg(tokens::press()))
        .child(div().flex_none().w(px(12.)).text_size(tokens::text::META).text_color(dim).child(if open { "⌄" } else { "›" }))
        .child(div().flex_none().w(px(14.)).text_size(tokens::text::META).text_color(dim).child(icon))
        .child(div().flex_1().min_w(px(0.)).truncate().text_size(tokens::text::META).text_color(label_color).child(label))
}

/// What a step touched, in quieter words beside its name (the look only).
pub(super) fn step_detail(text: String) -> gpui::Div {
    div().flex_1().min_w(px(0.)).truncate().text_size(tokens::text::BODY).text_color(crate::settings::color("dim")).child(SharedString::from(text))
}

/// The end-of-row mark, added after any trailing children.
pub(super) fn step_mark(state: StepState) -> gpui::Div {
    let size = px(7.);
    match state {
        // On the track a step that went well needs no mark of its own.
        StepState::Done if crate::fork::look::on() => div().flex_none(),
        StepState::Done => div().flex_none().size(size).rounded_full().bg(crate::settings::color("done")),
        StepState::Failed => div().flex_none().size(size).rounded_full().bg(crate::settings::color("blocked")),
        // The sidebar's spinner, so "working" looks the same in both places.
        StepState::Working => div().flex_none().child(tokens::spinner(px(12.), crate::settings::color("working"))),
        StepState::Quiet => div().flex_none(),
    }
}

/// Body under an open step, indented to line up with the label.
pub(super) fn step_body() -> gpui::Div {
    let body = div().w_full().flex().flex_col().gap(px(4.)).pb(px(4.));
    if crate::fork::look::on() { body.pt(px(2.)).pb(px(6.)) } else { body.pl(px(42.)).pr(px(8.)) }
}

/// "Read 4 files, searched 2 times" for a group of read-only tools.
pub(super) fn activity_summary<'a>(names: impl IntoIterator<Item = &'a str>) -> String {
    // (count, singular, plural) per kind, in first-seen order.
    let mut kinds: Vec<(&'static str, usize)> = Vec::new();
    let mut other = 0usize;
    for name in names {
        let kind = match name {
            "Read" => "read",
            "Grep" | "Glob" => "search",
            "LS" => "list",
            "WebFetch" => "fetch",
            "WebSearch" => "web",
            _ => {
                other += 1;
                continue;
            }
        };
        match kinds.iter_mut().find(|(k, _)| *k == kind) {
            Some((_, n)) => *n += 1,
            None => kinds.push((kind, 1)),
        }
    }
    let mut parts: Vec<String> = kinds
        .into_iter()
        .map(|(kind, n)| {
            let (one, many) = match kind {
                "read" => ("read 1 file", "files"),
                "search" => ("searched once", "times"),
                "list" => ("listed 1 folder", "folders"),
                "fetch" => ("fetched 1 page", "pages"),
                _ => ("searched the web once", "times"),
            };
            if n == 1 {
                one.to_owned()
            } else {
                let verb = match kind {
                    "read" => "read",
                    "search" => "searched",
                    "list" => "listed",
                    "fetch" => "fetched",
                    _ => "searched the web",
                };
                format!("{verb} {n} {many}")
            }
        })
        .collect();
    if other > 0 {
        parts.push(if other == 1 { "1 other step".into() } else { format!("{other} other steps") });
    }
    let mut text = parts.join(", ");
    if let Some(first) = text.get(..1) {
        text = first.to_uppercase() + &text[1..];
    }
    if text.is_empty() { "No steps".into() } else { text }
}

/// Icon and plain-verb title for one tool call: "Edited rows.js", "Ran cargo test".
/// Unknown tools keep their own name, drawn through `vis`.
pub(super) fn tool_title(name: &str, target: &str) -> (&'static str, String) {
    let target = vis(target);
    let short = short_path(&target);
    let (icon, verb) = match name {
        "Read" => ("≡", "Read"),
        "Grep" | "Glob" => ("⌕", "Searched"),
        "LS" => ("≡", "Listed"),
        "Edit" | "MultiEdit" | "NotebookEdit" => ("✎", "Edited"),
        "Write" => ("✎", "Wrote"),
        "Bash" => ("$", "Ran"),
        "WebFetch" => ("↗", "Fetched"),
        "WebSearch" => ("⌕", "Searched the web for"),
        "Task" | "Agent" => ("◇", "Agent:"),
        "TodoWrite" => ("☰", "Updated the plan"),
        _ => {
            let name = vis(name);
            // "name · target", so an unknown tool can never read as one of the verbs above.
            return (UNKNOWN_TOOL, if target.is_empty() { name } else { format!("{name} · {target}") });
        }
    };
    let shown = match name {
        "Read" | "LS" | "Edit" | "MultiEdit" | "NotebookEdit" | "Write" => short,
        "TodoWrite" => String::new(),
        _ => target,
    };
    (icon, if shown.is_empty() { verb.trim_end_matches(':').to_owned() } else { format!("{verb} {shown}") })
}

/// The last two parts of a relative path, so a row names the file, not the folder tree.
/// An absolute path or one that climbs out (`..`) stays whole: it says where the file lands.
fn short_path(path: &str) -> String {
    if path.starts_with('/') || path.starts_with('~') || path.split('/').any(|p| p == "..") {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.trim_end_matches('/').rsplit('/').take(2).collect();
    if parts.len() < 2 || path.matches('/').count() <= 1 {
        return path.to_owned();
    }
    format!("{}/{}", parts[1], parts[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn activity_reads_as_plain_counts() {
        assert_eq!(activity_summary(["Read", "Grep", "Read", "Read", "Glob", "Read"]), "Read 4 files, searched 2 times");
        assert_eq!(activity_summary(["Read"]), "Read 1 file");
        assert_eq!(activity_summary(["Grep"]), "Searched once");
        assert_eq!(activity_summary(["WebFetch", "WebFetch", "Mystery"]), "Fetched 2 pages, 1 other step");
        assert_eq!(activity_summary([]), "No steps");
    }

    #[test]
    fn tool_titles_use_plain_verbs() {
        assert_eq!(tool_title("Edit", "src/fork/astrolabe/rows.js"), ("✎", "Edited astrolabe/rows.js".to_owned()));
        assert_eq!(tool_title("Bash", "cargo test asks_render"), ("$", "Ran cargo test asks_render".to_owned()));
        assert_eq!(tool_title("Read", "a.rs"), ("≡", "Read a.rs".to_owned()));
        assert_eq!(tool_title("TodoWrite", ""), ("☰", "Updated the plan".to_owned()));
        assert_eq!(tool_title("Task", ""), ("◇", "Agent".to_owned()));
        assert_eq!(tool_title("mcp__x__y", "q"), ("◆", "mcp__x__y · q".to_owned()));
        assert_eq!(tool_title("Ran", "cargo test"), ("◆", "Ran · cargo test".to_owned()));
    }

    #[test]
    fn tool_titles_show_hidden_characters() {
        assert!(!tool_title("Bash", "rm \u{202e}x").1.contains('\u{202e}'));
        assert!(!tool_title("ev\u{202e}il", "").1.contains('\u{202e}'));
    }

    #[test]
    fn short_path_keeps_the_last_two_parts() {
        assert_eq!(short_path("a/b/c/d.rs"), "c/d.rs");
        assert_eq!(short_path("/etc/app/src/main.rs"), "/etc/app/src/main.rs");
        assert_eq!(short_path("../../other/src/main.rs"), "../../other/src/main.rs");
        assert_eq!(short_path("b/c.rs"), "b/c.rs");
        assert_eq!(short_path("c.rs"), "c.rs");
    }
}

//! FORK(astrolabe-chat): the plan's steps by name, when the theme names the look (`fork::look`): a
//! line of them in the header, and the next one under the conversation.

use super::*;
use crate::fork::look::{self, Look, StepAt};

/// How many steps of the plan the header has room for, at most.
const HEADER_STEPS: usize = 5;
/// What a named step needs, and what the rest of the header takes.
const STEP_ROOM: f32 = 76.;
const HEADER_REST: f32 = 300.;

impl SessionView {
    /// What comes next in the plan, under the last row.
    pub(super) fn render_next_step(&self) -> Option<gpui::Div> {
        let name = self.next_step()?;
        let line = div().w_full().h(px(30.)).flex().flex_row().items_center().gap(px(10.)).text_size(tokens::text::BODY);
        Some(
            line.child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Next"))
                .child(div().flex_1().min_w(px(0.)).truncate().text_color(crate::settings::color("dim")).child(SharedString::from(name))),
        )
    }

    /// The first step of the plan not started yet, in words.
    fn next_step(&self) -> Option<String> {
        self.store.plan.todos.iter().find(|t| step_at(&t.status) == StepAt::Todo).map(|t| short(&t.content))
    }

    /// The plan as the header's line of steps, as many as the pane has room to name.
    pub(super) fn render_header_steps(&self, look: Look) -> Option<gpui::Div> {
        let todos = &self.store.plan.todos;
        let room = header_room(self.header_width.unwrap_or(0.));
        if todos.is_empty() || room < 2 {
            return None;
        }
        let at: Vec<StepAt> = todos.iter().map(|t| step_at(&t.status)).collect();
        let shown = look::window_of(&at, room);
        let steps: Vec<(String, StepAt)> = todos[shown].iter().map(|t| (short(&t.content), step_at(&t.status))).collect();
        Some(look::step_line(look, &steps, self.store.waiting_on_approval()))
    }

    /// Measures the header, and draws it again when it has room for more or fewer steps than it drew.
    pub(super) fn header_measure(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.weak_entity();
        let drawn = self.header_width;
        gpui::canvas(
            move |bounds, window, _| {
                let width = f32::from(bounds.size.width);
                if drawn.is_some_and(|drawn| header_room(drawn) == header_room(width)) {
                    return;
                }
                window.on_next_frame(move |_, cx| {
                    let _ = view.update(cx, |this, cx| {
                        this.header_width = Some(width);
                        cx.notify();
                    });
                });
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size_full()
    }
}

/// The start of a step's words: enough for any line it is cut to.
fn short(text: &str) -> String {
    let start: String = text.chars().take(80).collect();
    vis(&if start.len() < text.len() { start + "…" } else { start })
}

/// How many steps a pane `width` wide can name; none before it has been measured.
fn header_room(width: f32) -> usize {
    (((width - HEADER_REST) / STEP_ROOM).max(0.) as usize).min(HEADER_STEPS)
}

/// A plan's status words: Claude Code's, and Codex's `inProgress`, which the relay passes on as sent.
pub(super) fn step_at(status: &str) -> StepAt {
    match status {
        "completed" | "done" | "cancelled" => StepAt::Done,
        "in_progress" | "inProgress" => StepAt::Now,
        _ => StepAt::Todo,
    }
}

/// What a look-up looked at: a file's name, or the pattern, question or address itself.
fn looked_at(tool: &ToolCallNode) -> Option<&str> {
    let input = |key: &str| tool.input.get(key).and_then(serde_json::Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    ["pattern", "query", "url"].into_iter().find_map(input).or_else(|| {
        let path = input("file_path").or_else(|| input("path"))?;
        path.trim_end_matches('/').rsplit('/').next().filter(|name| !name.is_empty())
    })
}

/// What a group of look-ups names, for the line beside "Read 3 files": at most three, then how many more.
pub(super) fn named(nodes: &[&ToolCallNode]) -> String {
    listed(nodes.iter().filter_map(|node| looked_at(node)))
}

fn listed<'a>(all: impl Iterator<Item = &'a str>) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut names: Vec<&str> = all.filter(|name| seen.insert(*name)).collect();
    let more = names.len().saturating_sub(3);
    names.truncate(3);
    let shown = names.iter().map(|name| short(name)).collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{shown} and {more} more") } else { shown }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_once_and_counted_past_three() {
        assert_eq!(listed(["a", "b", "a"].into_iter()), "a, b");
        assert_eq!(listed(["a", "b", "c", "d", "e"].into_iter()), "a, b, c and 2 more");
        assert_eq!(listed([].into_iter()), "");
        assert!(!listed(["a\u{202e}b"].into_iter()).contains('\u{202e}'));
    }

    #[test]
    fn a_look_up_is_named_by_its_file_or_by_its_words() {
        let long = format!("/{}/retry.rs", "deep/".repeat(40));
        for (input, name) in [
            (serde_json::json!({"file_path": long}), Some("retry.rs")),
            (serde_json::json!({"path": "src/fork/"}), Some("fork")),
            (serde_json::json!({"pattern": "a/b", "path": "src"}), Some("a/b")),
            (serde_json::json!({"query": "TCP/IP retries"}), Some("TCP/IP retries")),
            (serde_json::json!({"path": "/"}), None),
            (serde_json::json!({}), None),
        ] {
            let tool = ToolCallNode::new("t".into(), "Read".into(), input.clone());
            assert_eq!(looked_at(&tool), name, "{input}");
        }
    }

    #[test]
    fn a_step_going_on_is_never_what_comes_next() {
        assert_eq!(["in_progress", "inProgress"].map(step_at), [StepAt::Now; 2]);
        assert_eq!(["completed", "done", "cancelled"].map(step_at), [StepAt::Done; 3]);
        assert_eq!(["pending", ""].map(step_at), [StepAt::Todo; 2]);
    }

    #[test]
    fn a_narrow_pane_names_fewer_steps() {
        assert_eq!([header_room(0.), header_room(280.), header_room(460.), header_room(900.)], [0, 0, 2, 5]);
    }
}

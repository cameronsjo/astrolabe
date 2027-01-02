//! Claude Code's plan from its task tools (`TaskCreate`, `TaskUpdate`, `TaskList`).
//!
//! `TodoWrite` sends the whole list in one call ([`crate::adapters::parse_todo_items`]). The
//! task tools change one step at a time and name it by an id that only the tool's result has,
//! so the list is kept here and sent whole as a `todo.update` after each change.
//!
//! Claude Code keeps the list for the session's life and across `--resume`, so a new child, or a
//! transcript read from the middle, starts from the plan last logged
//! ([`crate::event_log::EventLog::last_plan`]).

use astrolabe_protocol::TodoItem;
use serde_json::Value;
use std::collections::HashMap;

#[derive(Debug, Default)]
pub struct ClaudeTasks {
    steps: Vec<TodoItem>,
    /// Task tool calls waiting for their result, by tool use id: the tool and its input.
    calls: HashMap<String, (String, Value)>,
}

impl ClaudeTasks {
    /// Starts from `plan`, unless a step has no id: `TodoWrite` made that one, and no task tool
    /// can name its steps.
    pub fn new(plan: Vec<TodoItem>) -> Self {
        let steps = if plan.iter().all(|s| s.id.is_some()) { plan } else { Vec::new() };
        Self { steps, calls: HashMap::new() }
    }

    /// Reads a stream frame or a transcript line. Returns the whole plan when it changed.
    ///
    /// Only a call whose result says it worked counts. Claude Code sends a subagent's results
    /// without the structured part, so its changes show with the main agent's next `TaskList`.
    pub fn observe(&mut self, frame: &Value) -> Option<Vec<TodoItem>> {
        let typ = frame.get("type")?.as_str()?;
        // `/clear`: a new conversation, whose task ids start again at 1. Said even with no step
        // here, since the plan on screen may be `TodoWrite`'s.
        if typ == "conversation_reset" {
            *self = Self::default();
            return Some(Vec::new());
        }
        let blocks = frame.pointer("/message/content")?.as_array()?;
        match typ {
            "assistant" => {
                for block in blocks {
                    let name = text(block, "name").unwrap_or_default();
                    if matches!(name.as_str(), "TaskCreate" | "TaskUpdate" | "TaskList")
                        && let Some(id) = text(block, "id")
                    {
                        let input = block.get("input").cloned().unwrap_or_default();
                        self.calls.insert(id, (name, input));
                    }
                }
                None
            }
            "user" => {
                // One structured result a frame, so one call.
                let call = blocks.iter().find_map(|b| self.calls.remove(b.get("tool_use_id")?.as_str()?));
                let (name, input) = call?;
                // The stream's name for it, then the transcript's.
                let result = frame.get("tool_use_result").or_else(|| frame.get("toolUseResult"))?;
                let before = self.steps.clone();
                match name.as_str() {
                    "TaskCreate" => self.create(&input, result.get("task")?)?,
                    "TaskUpdate" => self.update(&input, result)?,
                    _ => self.replace(result.get("tasks")?.as_array()?),
                }
                (self.steps != before).then(|| self.steps.clone())
            }
            _ => None,
        }
    }

    fn create(&mut self, input: &Value, task: &Value) -> Option<()> {
        let step = TodoItem {
            id: Some(text(task, "id")?),
            content: text(task, "subject")?,
            status: "pending".into(),
            active_form: active_form(input),
        };
        // Known already when a transcript is read again from its start.
        match self.steps.iter_mut().find(|s| s.id == step.id) {
            Some(known) => *known = step,
            None => self.steps.push(step),
        }
        Some(())
    }

    fn update(&mut self, input: &Value, result: &Value) -> Option<()> {
        if result.get("success")?.as_bool() != Some(true) {
            return None;
        }
        let id = text(result, "taskId")?;
        let at = self.steps.iter().position(|s| s.id.as_ref() == Some(&id))?;
        // The result leaves the change out when the step had that status already, as after a
        // subagent set it.
        let status = result
            .pointer("/statusChange/to")
            .and_then(Value::as_str)
            .map(String::from)
            .or_else(|| text(input, "status"));
        if status.as_deref() == Some("deleted") {
            self.steps.remove(at);
            return Some(());
        }
        let step = &mut self.steps[at];
        if let Some(status) = status {
            step.status = status;
        }
        if let Some(subject) = text(input, "subject") {
            step.content = subject;
        }
        if let Some(active) = active_form(input) {
            step.active_form = Some(active);
        }
        Some(())
    }

    /// `TaskList` gives every task, but not what each says while it runs.
    fn replace(&mut self, tasks: &[Value]) {
        let known = std::mem::take(&mut self.steps);
        self.steps = tasks
            .iter()
            .filter_map(|task| {
                let id = text(task, "id")?;
                let active_form = known
                    .iter()
                    .find(|s| s.id.as_ref() == Some(&id))
                    .and_then(|s| s.active_form.clone());
                Some(TodoItem {
                    id: Some(id),
                    content: text(task, "subject")?,
                    status: text(task, "status")?,
                    active_form,
                })
            })
            .collect();
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v.get(key)?.as_str().filter(|s| !s.is_empty()).map(String::from)
}

/// The input is what the model wrote: Claude Code accepts both spellings.
fn active_form(input: &Value) -> Option<String> {
    text(input, "activeForm").or_else(|| text(input, "active_form"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One call and its result; `plan` is `id:content:status` for each step, when it changed.
    fn run(tasks: &mut ClaudeTasks, name: &str, input: Value, result: Value) -> Option<Vec<String>> {
        let call = json!({ "type": "assistant", "message": { "content": [
            { "type": "text", "text": "on it" },
            { "type": "tool_use", "id": "tu", "name": name, "input": input }] } });
        assert_eq!(tasks.observe(&call), None, "a call alone changes nothing");
        let answer = json!({ "type": "user", "tool_use_result": result, "message": { "content": [
            { "type": "tool_result", "tool_use_id": "tu", "content": "ok" }] } });
        let plan = tasks.observe(&answer)?;
        Some(plan.iter().map(|s| format!("{}:{}:{}", s.id.as_deref().unwrap(), s.content, s.status)).collect())
    }

    fn create(tasks: &mut ClaudeTasks, id: &str, subject: &str) -> Option<Vec<String>> {
        run(tasks, "TaskCreate", json!({ "subject": subject, "active_form": format!("{subject}…") }),
            json!({ "task": { "id": id, "subject": subject } }))
    }

    fn update(tasks: &mut ClaudeTasks, input: Value, to: &str) -> Option<Vec<String>> {
        let id = input["taskId"].clone();
        run(tasks, "TaskUpdate", input, json!({ "success": true, "taskId": id, "updatedFields": ["status"],
            "statusChange": { "from": "pending", "to": to } }))
    }

    #[test]
    fn each_change_gives_the_whole_plan() {
        let mut t = ClaudeTasks::default();
        assert_eq!(create(&mut t, "1", "Test").unwrap(), ["1:Test:pending"]);
        assert_eq!(create(&mut t, "2", "Ship").unwrap(), ["1:Test:pending", "2:Ship:pending"]);
        assert_eq!(
            update(&mut t, json!({ "taskId": "1", "subject": "Test it", "activeForm": "Testing" }), "in_progress").unwrap(),
            ["1:Test it:in_progress", "2:Ship:pending"]
        );
        assert_eq!(t.steps[0].active_form.as_deref(), Some("Testing"));
        assert_eq!(update(&mut t, json!({ "taskId": "2" }), "deleted").unwrap(), ["1:Test it:in_progress"]);

        // The list is the truth, a subagent's step included; what was known of a step stays.
        let listed = json!({ "tasks": [
            { "id": "1", "subject": "Test it", "status": "completed", "blockedBy": [] },
            { "id": "3", "subject": "Sub", "status": "pending", "blockedBy": [] }] });
        assert_eq!(
            run(&mut t, "TaskList", json!({}), listed.clone()).unwrap(),
            ["1:Test it:completed", "3:Sub:pending"]
        );
        assert_eq!(t.steps[0].active_form.as_deref(), Some("Testing"));
        assert_eq!(run(&mut t, "TaskList", json!({}), listed), None, "nothing changed");

        // A subagent set the status first, so the result names no change.
        let same = json!({ "success": true, "taskId": "3", "updatedFields": [] });
        assert_eq!(
            run(&mut t, "TaskUpdate", json!({ "taskId": "3", "status": "completed" }), same).unwrap(),
            ["1:Test it:completed", "3:Sub:completed"]
        );
    }

    #[test]
    fn clear_empties_the_plan_and_starts_the_ids_again() {
        let mut t = ClaudeTasks::default();
        create(&mut t, "1", "Old 1");
        create(&mut t, "2", "Old 2");
        update(&mut t, json!({ "taskId": "1" }), "deleted");
        assert_eq!(t.observe(&json!({ "type": "conversation_reset", "trigger": "clear" })), Some(vec![]));
        assert_eq!(create(&mut t, "1", "New 1").unwrap(), ["1:New 1:pending"]);
        assert_eq!(create(&mut t, "2", "New 2").unwrap(), ["1:New 1:pending", "2:New 2:pending"]);
    }

    #[test]
    fn what_did_not_work_or_is_not_a_task_call_changes_nothing() {
        let mut t = ClaudeTasks::default();
        create(&mut t, "1", "Test");
        let missing = json!({ "success": false, "taskId": "1", "updatedFields": [], "error": "Task not found" });
        assert_eq!(run(&mut t, "TaskUpdate", json!({ "taskId": "1", "status": "completed" }), missing), None);
        assert_eq!(update(&mut t, json!({ "taskId": "9" }), "completed"), None, "a step it never saw");
        // A tool error's result is text; a subagent's is null.
        for result in [json!("Error: No such tool available: TaskCreate."), Value::Null] {
            assert_eq!(run(&mut t, "TaskCreate", json!({ "subject": "No" }), result), None);
        }
        let other = json!({ "tasks": [{ "id": "7", "subject": "Not ours", "status": "pending" }] });
        assert_eq!(run(&mut t, "mcp__x__TaskList", json!({}), other), None);
        assert_eq!(t.steps.len(), 1);
    }

    #[test]
    fn a_plan_todo_write_made_is_not_carried_on() {
        let step = |id: Option<&str>| TodoItem {
            id: id.map(String::from),
            content: "Old".into(),
            status: "pending".into(),
            active_form: None,
        };
        let mut t = ClaudeTasks::new(vec![step(Some("4"))]);
        assert_eq!(create(&mut t, "5", "Next").unwrap(), ["4:Old:pending", "5:Next:pending"]);
        let mut t = ClaudeTasks::new(vec![step(None)]);
        assert_eq!(create(&mut t, "1", "Next").unwrap(), ["1:Next:pending"]);
    }
}

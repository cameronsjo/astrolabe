//! FORK(attention): the window's part of the attention queue
//! (`crate::fork::attention`, cameronsjo/herdr-app#16). `src/window.rs`
//! carries only one-line `FORK(attention)` call sites.

use super::*;
use crate::fork::attention;

/// FORK(row-picks): a dismissal, for its undo: the agent's turn, the labels it changed as they were, and what it wrote.
pub(super) struct Dismissed {
    turn: u64,
    was: serde_json::Map<String, Value>,
    wrote: Value,
}

/// A label's text; one that isn't there is as good as empty.
fn label<'a>(rec: &'a Value, key: &str) -> &'a str {
    rec.get("labels").and_then(|l| l.get(key)).and_then(Value::as_str).unwrap_or_default()
}

impl AppWindow {
    /// Every tick: removes the attention label from agents that work again,
    /// and reads working agents' screens for the stall check. Also publishes
    /// macOS Reduce motion for mods (`crate::fork::a11y`).
    pub(super) fn fork_attention_tick(&mut self, cx: &mut Context<Self>) {
        // FORK(reduce-motion): rides this tick so window.rs needs no new seam.
        crate::fork::a11y::publish_reduce_motion();
        let now = model::now_ms();
        for (addr, text) in attention::queue(|q| q.labels_to_clear(&self.live, now)) {
            let core = self.core.clone();
            cx.spawn(async move |_, cx| {
                // Clears whatever label the core holds when this lands:
                // `terminal.label` has no compare-and-clear, so a label set
                // since `text` goes too (limit noted in attention's tests).
                let params = json!({ "terminal": addr, "labels": { (attention::LABEL): "" } });
                let Err(e) = cx.background_executor().spawn(async move { core.call("terminal.label", params) }).await else { return };
                tracing::warn!("attention label for {addr}: {e:#}");
                attention::queue(|q| q.cleared_failed(&addr, &text, model::now_ms()));
            })
            .detach();
        }
        let limit = attention::stall_limit_ms(now);
        for addr in attention::queue(|q| q.screens_to_read(&self.live, now, limit)) {
            let core = self.core.clone();
            cx.spawn(async move |this, cx| {
                // `lines: 0`: the screen alone, no history.
                let params = json!({ "terminal": addr, "lines": 0 });
                let read = cx.background_executor().spawn(async move { core.call("terminal.read", params) }).await;
                let text = read.ok().and_then(|v| v.get("text").and_then(Value::as_str).map(str::to_owned));
                let now = model::now_ms();
                // A stall that starts or ends changes what the mods show.
                if attention::queue(|q| q.saw_screen(&addr, text.as_deref(), now, attention::stall_limit_ms(now))) {
                    let _ = this.update(cx, |this, cx| this.publish(cx));
                }
            })
            .detach();
        }
    }

    /// The attention queue's facts on one entry of the mods' `agents()`:
    /// `reason` (why it needs you), `attention` (the label's text) and
    /// `stalled`, and `dismissed` (an error the person put away).
    pub(super) fn fork_agent_fields(&self, agent: Option<&mut Value>, addr: &str) {
        let (Some(agent), Some(rec)) = (agent, self.live.get(addr)) else { return };
        let now = model::now_ms();
        agent["reason"] = attention::reason(rec).map_or(Value::Null, Value::from);
        agent["attention"] = attention::attention(rec).map_or(Value::Null, Value::from);
        agent["dismissed"] = Value::Bool(attention::dismissed(rec));
        agent["stalled"] = Value::Bool(rec.get("status").and_then(Value::as_str) == Some("working") && attention::queue(|q| q.stalled(addr, now, attention::stall_limit_ms(now))));
    }

    /// `agent.dismiss`: puts away an agent's error (until an error in a later
    /// turn) or takes off its attention label, and marks its turn seen, so it
    /// leaves Needs you for Idle. Approvals and questions are refused: they
    /// are answered in the agent. The row changes when the core echoes the
    /// labels; a failed write opens an error toast (the command has already
    /// answered ok by then).
    /// FORK(row-picks): `terminal` may name several, with commas between, and `undo` brings each one's note or error back.
    pub(super) fn fork_dismiss(&mut self, a: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let undo = a.get("undo").and_then(Value::as_bool) == Some(true);
        for t in Self::arg(a, "terminal").unwrap_or_default().split(',').map(str::to_owned) {
            if undo { self.fork_undismiss(t, window, cx) } else { self.fork_dismiss_one(t, window, cx) }
        }
    }

    /// Writes back the labels a dismissal changed, while the agent is still in that turn.
    fn fork_undismiss(&mut self, t: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dismissed { turn, was, wrote }) = self.fork.dismissals.remove(&t) else { return };
        let Some(rec) = self.live.get(&t).filter(|rec| rec.get("turn").and_then(Value::as_u64) == Some(turn)) else { return };
        // A label written since says something newer, so it stays.
        let mine = was.iter().filter(|(k, v)| [v.as_str(), wrote[*k].as_str()].contains(&Some(label(rec, k))));
        let labels: serde_json::Map<_, _> = mine.map(|(k, v)| (k.clone(), v.clone())).collect();
        if !labels.is_empty() {
            self.fork_write_dismissal(t, Value::Object(labels), window, cx);
        }
    }

    fn fork_dismiss_one(&mut self, t: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rec) = self.live.get(&t) else { return self.fail(format!("no running terminal {t:?}")) };
        let turn = rec.get("turn").and_then(Value::as_u64);
        let mut labels = match attention::dismissal(rec) {
            // An attention label left under the error would show it blocked again once the error ends.
            Some(attention::Dismissal::Error(turn)) if attention::attention(rec).is_some() => json!({ (attention::DISMISSED): turn.to_string(), (attention::LABEL): "" }),
            Some(attention::Dismissal::Error(turn)) => json!({ (attention::DISMISSED): turn.to_string() }),
            Some(attention::Dismissal::Attention) => json!({ (attention::LABEL): "" }),
            None if turn.is_none() && rec.get("status").and_then(Value::as_str) == Some("error") => {
                return self.fail(format!("agent.dismiss: the core did not say terminal {t}'s turn: this core is too old to dismiss an error"));
            }
            None => return self.fail(format!("agent.dismiss: terminal {t} has no error or note to dismiss (approvals and questions are answered in the agent)")),
        };
        if let Some(turn) = turn {
            labels["herdr.seen"] = json!(turn.to_string());
        }
        if let Some(turn) = turn {
            let was = labels.as_object().into_iter().flatten().map(|(k, _)| (k.clone(), json!(label(rec, k)))).collect();
            self.fork.dismissals.insert(t.clone(), Dismissed { turn, was, wrote: labels.clone() });
        }
        self.fork_write_dismissal(t, labels, window, cx);
    }

    fn fork_write_dismissal(&mut self, t: String, labels: Value, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let params = json!({ "terminal": t, "labels": labels });
        cx.spawn_in(window, async move |this, cx| {
            let Err(e) = cx.background_executor().spawn(async move { core.call("terminal.label", params) }).await else { return };
            tracing::warn!("dismiss labels for {t}: {e:#}");
            let _ = this.update_in(cx, |this, window, cx| this.command_error("agent.dismiss", &format!("could not label terminal {t}: {e:#}"), window, cx));
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};

    #[test]
    fn several_are_dismissed_and_brought_back() {
        crate::window::fork_mods::tests::in_own_process("window::fork_attention::tests", "dismiss_and_undo");
    }

    #[gpui::test]
    fn dismiss_and_undo(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("dismiss_and_undo") {
            return;
        }
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", json!({ "id": "context", "type": "block", "content": { "tab": "active" } }));
        let calls: Arc<Mutex<Vec<Value>>> = Arc::default();
        let log = calls.clone();
        let core = crate::hc::scripted(move |method, params| {
            if method == "terminal.label" {
                log.lock().unwrap().push(params.clone());
            }
            Ok(json!({}))
        });
        view.update(cx, |this, _| {
            this.core = core;
            this.live.insert("a".into(), json!({ "state": "live", "status": "error", "turn": 4, "labels": { "herdr.seen": "3" } }));
            this.live.insert("b".into(), json!({ "state": "live", "status": "idle", "turn": 2, "labels": { "herdr.attention": "look" } }));
            this.live.insert("c".into(), json!({ "state": "live", "status": "error", "turn": 1, "labels": {} }));
        });
        let run = |cx: &mut gpui::VisualTestContext, args: Value| {
            let out = view.update_in(cx, |this, window, cx| this.run_as("agent.dismiss", args, true, window, cx));
            assert!(out.get("error").is_none(), "{out}");
            cx.run_until_parked();
            let mut said = std::mem::take(&mut *calls.lock().unwrap());
            said.sort_by_key(|p| p["terminal"].as_str().map(str::to_owned));
            said
        };
        assert_eq!(run(cx, json!({ "terminal": "a,b,c" })), [
            json!({ "terminal": "a", "labels": { "herdr.dismissed": "4", "herdr.seen": "4" } }),
            json!({ "terminal": "b", "labels": { "herdr.attention": "", "herdr.seen": "2" } }),
            json!({ "terminal": "c", "labels": { "herdr.dismissed": "1", "herdr.seen": "1" } }),
        ]);
        // One that has worked since keeps what its new turn says. Undo works once.
        view.update(cx, |this, _| { this.live.insert("c".into(), json!({ "state": "live", "status": "error", "turn": 2, "labels": {} })); });
        let undo = json!({ "terminal": "a,b,c", "undo": true });
        assert_eq!(run(cx, undo.clone()), [
            json!({ "terminal": "a", "labels": { "herdr.dismissed": "", "herdr.seen": "3" } }),
            json!({ "terminal": "b", "labels": { "herdr.attention": "look", "herdr.seen": "" } }),
        ]);
        assert!(run(cx, undo.clone()).is_empty());
        // Nor is a note written since put back to the old one.
        run(cx, json!({ "terminal": "b" }));
        view.update(cx, |this, _| { this.live.insert("b".into(), json!({ "state": "live", "status": "idle", "turn": 2, "labels": { "herdr.attention": "newer", "herdr.seen": "2" } })); });
        assert_eq!(run(cx, undo), [json!({ "terminal": "b", "labels": { "herdr.seen": "" } })]);
    }
}

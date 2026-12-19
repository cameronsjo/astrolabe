//! FORK(attention): the window's part of the attention queue
//! (`crate::fork::attention`, cameronsjo/herdr-app#16). `src/window.rs`
//! carries only one-line `FORK(attention)` call sites.

use super::*;
use crate::fork::attention;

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
    pub(super) fn fork_dismiss(&mut self, a: &Value, window: &mut Window, cx: &mut Context<Self>) {
        let t = Self::arg(a, "terminal").unwrap_or_default().to_owned();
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

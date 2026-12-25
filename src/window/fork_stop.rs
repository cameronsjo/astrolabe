//! FORK(astrolabe-actions): runs `pane.stop` (⌘. on macOS), which stops what the
//! focused pane is doing. A mod gets `stop:<ms>` from `nextCommand()`, and its
//! `actions.js` ends whatever shows a Stop button; a Chat presses its own Stop.
//! A terminal is left alone: Ctrl+C is its Stop.

use super::*;

impl AppWindow {
    pub(super) fn fork_stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.stop_slot() else { return };
        let Some(copy) = self.copies.get(&slot) else { return };
        if copy.inst.name == "astrolabe-session" {
            if let Some(session) = copy.inst.props.get("session").and_then(Value::as_str).map(|s| s.trim().to_owned()) {
                crate::fork::astrolabe_session::press_stop(window.window_handle().window_id(), &session, window, cx);
            }
            return;
        }
        // When it was pressed, so a mod that reads it late doesn't stop a newer run.
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        mods::send_command_to(copy.id, &format!("stop:{now}"));
    }

    /// The open dialog or popup, else the mod with the keyboard, else the focused pane.
    fn stop_slot(&self) -> Option<String> {
        if let Some(top) = self.overlays.iter().rev().find(|o| o.kind.modal_keys()) {
            return Some(top.slot.clone());
        }
        self.focused_block.clone().or_else(|| self.focused_pane.clone()).or_else(|| self.model.focused_pane())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn stop_reaches_the_focused_pane_alone() {
        crate::window::fork_mods::tests::in_own_process("window::fork_stop::tests", "stop_slots");
    }

    #[gpui::test]
    fn stop_slots(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("stop_slots") {
            return;
        }
        // Every copy starts a run on the real actions.js as it opens, and says how it stands.
        let probe = r#"import { View, div } from "gpui-kit";
import { props, setShared } from "herdr";
import { action } from "./actions.js";
export default class Probe extends View {
  init(_, cx) {
    const job = action({ id: "job", label: "Go", doing: "Going", limit: 600000, stopped: "Nothing changed.",
      run: async (go) => { for (;;) { await go.cx.sleep(20); go.check(); } } });
    job.start(cx);
    cx.spawn(async (cx) => { for (;;) { setShared(`probe.${props().n}`, job.state); await cx.sleep(20); } });
  }
  render() { return div(); }
}
"#;
        let folder = crate::mods::app_dir().join("mods/probe");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("actions.js"), include_str!("../../defaults/mods/astrolabe-guide/actions.js")).unwrap();
        std::fs::write(folder.join("tokens.js"), include_str!("../../defaults/mods/astrolabe-guide/tokens.js")).unwrap();
        let layout = json!({ "id": "context", "type": "block", "content": { "tab": "active" } });
        let (view, cx) = crate::window::tests::open_window(cx, "probe", probe, layout);
        let settle = |cx: &mut gpui::VisualTestContext| {
            for _ in 0..5 {
                cx.executor().advance_clock(std::time::Duration::from_millis(25));
                cx.run_until_parked();
            }
            ["a", "b", "c"].map(|n| crate::mods::shared(&format!("probe.{n}")).unwrap_or_default())
        };
        let stop = |cx: &mut gpui::VisualTestContext| {
            view.update_in(cx, |this, window, cx| this.run("pane.stop", json!({}), window, cx));
            settle(cx)
        };
        view.update_in(cx, |this, window, cx| {
            let mut tab = super::Tab::new("t1", "", "pt", "");
            tab.root = super::Node::block("pt", super::Content::Mod { name: "elsewhere".into(), props: json!({}) });
            this.model.add_space("s1", "one", "", tab);
            this.documents.entry(String::new()).or_default().available = true;
            this.sync(window, cx);
            for n in ["a", "b"] {
                this.run("pane.split", json!({ "direction": "right", "mod": "probe", "props": { "n": n } }), window, cx);
            }
        });
        let (going, stopped) = (json!("working"), json!("stopped"));
        assert_eq!(settle(cx), [going.clone(), going.clone(), json!(null)]);
        assert_eq!(stop(cx), [going.clone(), stopped.clone(), json!(null)]);

        // A pane with nothing to tell, as a terminal is.
        view.update_in(cx, |this, window, cx| this.run("pane.focus", json!({ "pane": "pt" }), window, cx));
        assert_eq!(stop(cx), [going.clone(), stopped.clone(), json!(null)]);

        // An open dialog hears it, not the pane behind it.
        view.update_in(cx, |this, window, cx| {
            this.run("pane.go", json!({ "direction": "right" }), window, cx);
            this.open_overlay("o1".into(), json!({ "mod": "probe", "kind": "dialog", "props": { "n": "c" } }), window, cx);
        });
        assert_eq!(settle(cx), [going.clone(), stopped.clone(), going.clone()]);
        assert_eq!(stop(cx), [going, stopped.clone(), stopped]);
    }
}

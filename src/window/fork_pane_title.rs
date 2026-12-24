//! FORK(mod-pane-title): window-side helper and isolated end-to-end test for
//! mod manifest `"title"` fallback and per-copy runtime `setPaneTitle`.

use super::*;

impl AppWindow {
    pub(super) fn fork_mod_pane_title(&self, pane_id: &str, mod_name: &str) -> String {
        let copy = self.copies.get(pane_id).map(|c| c.id);
        let dir = self.folders.get(mod_name).map(|f| f.dir.as_path());
        crate::fork::mod_pane_title::resolve(copy, dir, mod_name)
    }
}

#[cfg(test)]
mod tests {
    use crate::window::fork_mods::tests::{in_own_process, running_alone};
    use serde_json::{Value, json};

    fn pane_entry(pane_id: &str) -> Value {
        let panes = crate::mods::snapshot_panes();
        panes
            .as_array()
            .and_then(|list| list.iter().find(|p| p.get("pane").and_then(Value::as_str) == Some(pane_id)).cloned())
            .unwrap_or_else(|| panic!("missing pane {pane_id} in {panes}"))
    }

    #[test]
    fn mod_pane_manifest_and_runtime_title_end_to_end() {
        in_own_process("window::fork_pane_title::tests", "pane_titles");
    }

    #[gpui::test]
    fn pane_titles(cx: &mut gpui::TestAppContext) {
        if !running_alone("pane_titles") {
            return;
        }
        let layout = json!({ "id": "root", "type": "block", "content": { "tab": "active" } });
        let mod_js = r#"
import { View, div } from "gpui-kit";
import { nextCommand, setPaneTitle } from "herdr";
export default class Chat extends View {
  init(_props, cx) {
    cx.spawn(async () => {
      for (;;) {
        const cmd = await nextCommand();
        if (cmd === "clear") setPaneTitle(null);
        else if (cmd === "blank") setPaneTitle("   ");
        else if (cmd.startsWith("title:")) setPaneTitle(cmd.slice(6));
      }
    });
  }
  render() { return div().child("chat"); }
}
"#;
        let (view, cx) = crate::window::tests::open_window(cx, "my-chat-mod", mod_js, layout);
        let mods_dir = crate::mods::app_dir().join("mods");

        // Write a manifest title for my-chat-mod, a blank title for blank-mod, and none for plain-mod.
        std::fs::write(mods_dir.join("my-chat-mod/mod.json"), r#"{"place":"none","title":"Teams"}"#).unwrap();
        std::fs::create_dir_all(mods_dir.join("blank-mod")).unwrap();
        std::fs::write(mods_dir.join("blank-mod/mod.json"), r#"{"place":"none","title":"   "}"#).unwrap();
        std::fs::write(mods_dir.join("blank-mod/main.js"), mod_js).unwrap();
        std::fs::create_dir_all(mods_dir.join("plain-mod")).unwrap();
        std::fs::write(mods_dir.join("plain-mod/mod.json"), r#"{"place":"none"}"#).unwrap();
        std::fs::write(mods_dir.join("plain-mod/main.js"), mod_js).unwrap();

        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.files_changed(
                    vec![
                        "mods/my-chat-mod/mod.json".into(),
                        "mods/blank-mod/mod.json".into(),
                        "mods/plain-mod/mod.json".into(),
                    ],
                    window,
                    cx,
                );
                this.documents.entry(String::new()).or_default().available = true;
                this.model.spaces.push(crate::model::Space {
                    id: "sp1".into(),
                    name: "Work".into(),
                    folder: String::new(),
                    machine: None,
                    tabs: vec![],
                    active: None,
                    rest: Default::default(),
                });
                this.model.active = Some("sp1".into());
                let p_a = crate::layout::Node::block("pA", crate::layout::Content::Mod { name: "my-chat-mod".into(), props: Value::Null });
                let tab = crate::model::Tab::with_pane("tb1", "Tab", p_a);
                this.model.add_tab("sp1", tab);
                this.model.split_with("pA", crate::layout::Axis::Row, crate::layout::Node::block("pB", crate::layout::Content::Mod { name: "my-chat-mod".into(), props: Value::Null }));
                this.model.split_with("pB", crate::layout::Axis::Row, crate::layout::Node::block("pBlank", crate::layout::Content::Mod { name: "blank-mod".into(), props: Value::Null }));
                this.model.split_with("pBlank", crate::layout::Axis::Row, crate::layout::Node::block("pPlain", crate::layout::Content::Mod { name: "plain-mod".into(), props: Value::Null }));
                this.sync(window, cx);
            });
        });
        cx.run_until_parked();

        // Manifest title shows for my-chat-mod; blank and missing titles fall back to folder name.
        assert_eq!(pane_entry("pA")["title"], json!("Teams"));
        assert_eq!(pane_entry("pB")["title"], json!("Teams"));
        assert_eq!(pane_entry("pBlank")["title"], json!("blank-mod"));
        assert_eq!(pane_entry("pPlain")["title"], json!("plain-mod"));

        // Send a runtime title ONLY to copy pA.
        let copy_a = view.read_with(cx, |this, _| this.copies["pA"].id);
        assert!(crate::mods::send_command_to(copy_a, "title:Conv 1"));
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["title"], json!("Conv 1"));
        assert_eq!(pane_entry("pB")["title"], json!("Teams"), "copy B must stay unaffected");

        // Explicit pane.rename sets `name` without losing `title`.
        cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                let r = this.run_as("pane.rename", json!({ "pane": "pA", "name": "Renamed" }), false, window, cx);
                assert!(r.get("error").is_none(), "pane.rename failed: {r}");
            });
        });
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["name"], json!("Renamed"));
        assert_eq!(pane_entry("pA")["title"], json!("Conv 1"));

        // Clearing runtime title with null restores manifest title.
        assert!(crate::mods::send_command_to(copy_a, "clear"));
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["title"], json!("Teams"));

        // Setting then clearing with whitespace-only string also restores manifest title.
        assert!(crate::mods::send_command_to(copy_a, "title:Conv 2"));
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["title"], json!("Conv 2"));
        assert!(crate::mods::send_command_to(copy_a, "blank"));
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["title"], json!("Teams"));

        // Removing the copy clears its runtime title cleanly.
        assert!(crate::mods::send_command_to(copy_a, "title:Temp"));
        cx.run_until_parked();
        assert_eq!(pane_entry("pA")["title"], json!("Temp"));
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.remove_copy("pA", window, cx));
        });
        assert_eq!(crate::fork::mod_pane_title::runtime_title(copy_a), None);

        // Editing mod.json title updates panes() without changing JS.
        std::fs::write(mods_dir.join("my-chat-mod/mod.json"), r#"{"place":"none","title":"Chat"}"#).unwrap();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.files_changed(vec!["mods/my-chat-mod/mod.json".into()], window, cx));
        });
        cx.run_until_parked();
        assert_eq!(pane_entry("pB")["title"], json!("Chat"));

        // Removing mod.json title falls back to folder name.
        std::fs::write(mods_dir.join("my-chat-mod/mod.json"), r#"{"place":"none"}"#).unwrap();
        cx.update(|window, cx| {
            view.update(cx, |this, cx| this.files_changed(vec!["mods/my-chat-mod/mod.json".into()], window, cx));
        });
        cx.run_until_parked();
        assert_eq!(pane_entry("pB")["title"], json!("my-chat-mod"));
    }
}

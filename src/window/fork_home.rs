//! FORK(astrolabe-home): Home is a tab of the astrolabe layout (`defaults/mods/astrolabe-tabs/screens.js`),
//! drawn over the space's shown tab. The close keys mean what the person sees, so they close Home.

use super::*;

impl AppWindow {
    /// What `tab.close` or `pane.close` from its key or menu item runs while Home is in front: the
    /// tab and pane behind Home are out of sight, and closing either ends what runs in it. One that
    /// names its tab or pane keeps its meaning.
    pub(super) fn home_key(&self, name: &str, args: &Value) -> Option<&'static str> {
        let unnamed = match crate::keys::current(name).as_str() {
            "tab.close" => Self::arg(args, "id").is_none(),
            "pane.close" => Self::arg(args, "pane").is_none(),
            _ => false,
        };
        (unnamed && self.home_in_front()).then_some("astrolabe-projects.home_close")
    }

    fn home_in_front(&self) -> bool {
        let shown = self.shown_chrome().find("work-main").and_then(Node::active_child);
        shown.is_some_and(|n| n.id == "first-open" && matches!(n.content(), Some(Content::Mod { name, props }) if name == "astrolabe-asks" && props["part"] == "home"))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_close_keys_close_home_while_it_is_in_front() {
        crate::window::fork_mods::tests::in_own_process("window::fork_home::tests", "close_keys");
    }

    #[gpui::test]
    fn close_keys(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("close_keys") {
            return;
        }
        let layout = json!({ "id": "work-main", "type": "stack", "active": "first-open", "children": [
            { "id": "main", "type": "block", "content": { "tab": "active" } },
            { "id": "first-open", "type": "block", "content": { "mod": "astrolabe-asks", "props": { "part": "home" } } }
        ] });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", layout);
        view.update_in(cx, |this, window, cx| {
            for key in ["tab.close", "pane.close"] {
                assert_eq!(this.page_key(key, &json!({})), "astrolabe-projects.home_close");
            }
            // A tab's own menu names it, and other keys are not Home's.
            assert_eq!(this.page_key("tab.close", &json!({ "id": "t1" })), "tab.close");
            assert_eq!(this.page_key("pane.close", &json!({ "pane": "p1" })), "pane.close");
            assert_eq!(this.page_key("tab.next", &json!({})), "tab.next");
            this.run("layout.select", json!({ "stack": "work-main", "child": "main" }), window, cx);
            for key in ["tab.close", "pane.close"] {
                assert_eq!(this.page_key(key, &json!({})), key);
            }
        });
    }
}

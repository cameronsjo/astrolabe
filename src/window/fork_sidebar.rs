//! FORK(sidebar-strip): the sidebar key and the View menu's Toggle Sidebar do what the sidebar's own button
//! does on the astrolabe layout: fold it to the strip of marks (`defaults/mods/astrolabe-agents/strip.js`)
//! or open it, in place of hiding it.

use super::*;

impl AppWindow {
    /// What `layout.toggle` of the sidebar runs from its key or menu item while the shown layout's
    /// sidebar is `astrolabe-agents`. A hidden sidebar (an agent or `herdr-app command` can hide it) draws
    /// no mod to fold it, so there the key keeps its meaning and shows it again.
    pub(super) fn fold_key(&self, name: &str, args: &Value) -> Option<&'static str> {
        let current = crate::keys::current(name);
        let toggles = current == "layout.toggle:sidebar" || (current == "layout.toggle" && Self::arg(args, "id") == Some("sidebar"));
        let sidebar = toggles.then(|| self.shown_chrome().find("sidebar")).flatten()?;
        (!sidebar.hidden && draws_agents(sidebar)).then_some("astrolabe-agents.fold")
    }
}

fn draws_agents(node: &Node) -> bool {
    !node.hidden && (matches!(node.content(), Some(Content::Mod { name, .. }) if name == "astrolabe-agents") || node.children().iter().any(draws_agents))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_sidebar_key_folds_the_astrolabe_sidebar() {
        crate::window::fork_mods::tests::in_own_process("window::fork_sidebar::tests", "sidebar_key");
    }

    #[gpui::test]
    fn sidebar_key(cx: &mut gpui::TestAppContext) {
        if !crate::window::fork_mods::tests::running_alone("sidebar_key") {
            return;
        }
        let layout = json!({ "id": "root", "type": "row", "children": [
            { "id": "sidebar", "type": "column", "size": { "px": 268 }, "children": [
                { "id": "lists", "type": "column", "children": [{ "id": "agents", "type": "block", "content": { "mod": "astrolabe-agents" } }] }
            ] },
            { "id": "main", "type": "block", "content": { "tab": "active" } }
        ] });
        let (view, cx) = crate::window::tests::open_window(cx, "unused", "", layout);
        view.update_in(cx, |this, window, cx| {
            // The key's own spelling, the menu's, and a binding that names its arguments.
            assert_eq!(this.page_key("layout.toggle:sidebar", &json!(null)), "astrolabe-agents.fold");
            assert_eq!(this.page_key("layout.toggle", &json!({ "id": "sidebar" })), "astrolabe-agents.fold");
            // Any other node, and any other command, keeps its meaning.
            assert_eq!(this.page_key("layout.toggle:main", &json!(null)), "layout.toggle:main");
            assert_eq!(this.page_key("layout.hide:sidebar", &json!(null)), "layout.hide:sidebar");
            // Hidden, the key shows it again.
            this.run("layout.hide", json!({ "id": "sidebar" }), window, cx);
            assert_eq!(this.page_key("layout.toggle:sidebar", &json!(null)), "layout.toggle:sidebar");
            this.run_key("layout.toggle:sidebar", json!(null), window, cx);
            assert!(!this.shown_chrome().find("sidebar").unwrap().hidden);
            // A sidebar that isn't astrolabe-agents hides, as before.
            this.run("layout.hide", json!({ "id": "agents" }), window, cx);
            assert_eq!(this.page_key("layout.toggle:sidebar", &json!(null)), "layout.toggle:sidebar");
        });
    }
}

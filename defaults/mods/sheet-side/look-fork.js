// FORK(astrolabe-head): on a theme with the Astrolabe look, the app's mark stands before the search
// field and opens Home, as astrolabe-agents draws it where it holds the field (a windowed Mac).
// Reached from main.js by marked seams; null on every other theme, and on
// a layout without the Astrolabe menus, which has no Home: both keep upstream's row.

import { div, image, svg } from "gpui-kit";
import { layout, run, shared } from "herdr";
import { look } from "astrolabe/parts.js";
import { RADIUS, dim, dimMore, liftText, sink } from "astrolabe/tokens.js";

export function homeMark(t) {
  if (!look(t) || layout()?.terminal_menu !== "astrolabe-menu") return null;
  return div().id("sheet-logo").size(32).flex_none().mr(5).rounded(RADIUS.control).cursor_pointer().hover(dim).active(dimMore).tooltip("Home")
    .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).on_click(() => run("astrolabe-projects.home"))
    .child(image("mods/astrolabe-agents/logo.svg").w(32).h(32));
}

// The footer's Settings button, with the sidebar's own buttons before it on the look: there the agents
// list has no header to hold its Projects / State picker (astrolabe-agents main.js). FORK(pane-rows): one opens
// or folds every tab's panes, and by state one shows or hides the project names. "astrolabe.sidebar" says which are on.
export function withView(t, settings) {
  if (!homeMark(t)) return settings;
  const now = shared("astrolabe.sidebar") ?? {};
  const button = (id, icon, says, command, on = false) => div().id(id).size(24).flex_none().flex().items_center().justify_center().rounded(RADIUS.control)
    .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.selected)).cursor_pointer().hover(liftText(t)).active(sink).tooltip(says).accessibility_label(says)
    .on_click(() => run(command, {}))
    .child(svg(`mods/workspace-chrome/${icon}.svg`).size(15).flex_none());
  return div().flex().flex_none().items_center().gap(2)
    .child(button("sheet-panes", "panel-right", now.panes ? "Fold every tab's panes" : "Show every tab's panes", "astrolabe-agents.panes", now.panes === true))
    .when(now.view === "state", (el) => el.child(button("sheet-names", "folder", now.names ? "Hide project names" : "Show project names", "astrolabe-agents.names", now.names === true)))
    .child(button("sheet-view", "layers", "Group agents by project or by state", "astrolabe-agents.view"))
    .child(settings);
}

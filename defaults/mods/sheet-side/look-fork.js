// FORK(astrolabe-head): on a theme with the Astrolabe look, the app's mark stands before the search
// field and opens Home, as astrolabe-agents draws it where it holds the field (a windowed Mac).
// Reached from main.js by marked seams; null on every other theme, and on
// a layout without the Astrolabe menus, which has no Home: both keep upstream's row.

import { div, image, svg } from "gpui-kit";
import { layout, run } from "herdr";
import { look } from "astrolabe/parts.js";
import { RADIUS, dim, dimMore, liftText, sink } from "astrolabe/tokens.js";

export function homeMark(t) {
  if (!look(t) || layout()?.terminal_menu !== "astrolabe-menu") return null;
  return div().id("sheet-logo").size(32).flex_none().mr(5).rounded(RADIUS.control).cursor_pointer().hover(dim).active(dimMore).tooltip("Home")
    .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).on_click(() => run("astrolabe-projects.home"))
    .child(image("mods/astrolabe-agents/logo.svg").w(32).h(32));
}

// The footer's Settings button, with the sidebar's view button before it on the look: there the agents
// list has no header to hold its Projects / State picker (astrolabe-agents main.js).
export function withView(t, settings) {
  if (!homeMark(t)) return settings;
  return div().flex().flex_none().items_center().gap(4)
    .child(div().id("sheet-view").size(26).flex_none().flex().items_center().justify_center().rounded(RADIUS.control)
      .text_color(t.dim).cursor_pointer().hover(liftText(t)).active(sink).tooltip("Group agents by project or by state")
      .on_click(() => run("astrolabe-agents.view", {}))
      .child(svg("mods/workspace-chrome/layers.svg").size(15).flex_none()))
    .child(settings);
}

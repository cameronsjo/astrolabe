// FORK(astrolabe-head): on a theme with the Astrolabe look, the app's mark stands before the search
// field and opens Home, as astrolabe-agents draws it where it holds the field (a windowed Mac).
// Reached from main.js by marked seams; null on every other theme, and on
// a layout without the Astrolabe menus, which has no Home: both keep upstream's row.

import { div, image } from "gpui-kit";
import { layout, run } from "herdr";
import { look } from "./parts.js";
import { RADIUS, dim, dimMore } from "./tokens.js";

export function homeMark(t) {
  if (!look(t) || layout()?.terminal_menu !== "astrolabe-menu") return null;
  return div().id("sheet-logo").size(32).flex_none().mr(5).rounded(RADIUS.control).cursor_pointer().hover(dim).active(dimMore).tooltip("Home")
    .on_mouse_down("left", (_e, cx) => cx.stop_propagation()).on_click(() => run("astrolabe-projects.home"))
    .child(image("mods/astrolabe-agents/logo.svg").w(32).h(32));
}

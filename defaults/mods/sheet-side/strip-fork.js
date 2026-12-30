// FORK(sidebar-strip): sheet-side's two parts of the collapsed sidebar on the Astrolabe layout, reached
// from main.js by marked seams. Any other layout keeps upstream's rail.

import { div, svg } from "gpui-kit";
import { layout, run, updates } from "herdr";
import { hasStrip, named } from "astrolabe/card.js";
import { settingsTip } from "./build-fork.js";
import { RADIUS, liftText, sink } from "astrolabe/tokens.js";

// What the sidebar button does: astrolabe-agents folds this layout's sidebar, for ⌘B too, so the two agree.
export const foldFor = (toggle) => () => (hasStrip(layout()) ? run("astrolabe-agents.fold", {}) : toggle());

// The strip's foot: Settings alone, where the machines are too, with main.js's dot for a waiting update.
// Null on another layout.
export function stripFoot(t) {
  if (!hasStrip(layout())) return null;
  const { app, mode } = updates();
  const waits = Boolean(app.ready || (app.available && !(mode === "auto" && app.downloading)));
  const tip = settingsTip(); // "Settings", or which build runs
  return div().size_full().flex().items_center().justify_center().child(named(t, "sheet-settings",
    div().id("sheet-settings").relative().size(32).flex_none().flex().items_center().justify_center().rounded(RADIUS.control)
      .text_color(t.dim).cursor_pointer().hover(liftText(t)).active(sink).accessibility_label("Settings").on_click(() => run("app.settings"))
      .child(svg("mods/workspace-chrome/settings.svg").size(16).flex_none())
      .when(waits, (el) => el.child(div().absolute().top(4).right(4).size(6).rounded(RADIUS.pill).bg(t.accent))),
    "Settings", tip === "Settings" ? "" : tip));
}

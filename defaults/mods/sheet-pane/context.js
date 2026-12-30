// FORK(astrolabe-cost): the pane header's context chip (CAM-2386), reached from sheet-pane/main.js
// by one marked seam. A terminal pane whose harness reports its context window past 80% (the
// `context_pct` label, cost.js) shows "Context 86%"; below that, or with no report, nothing. A
// click opens the Cost pane. It only warns: nothing here stops or slows the agent.

import { div } from "gpui-kit";
import { run, terminals } from "herdr";
import { contextChip } from "astrolabe/cost.js";

export function contextBadge(t, p) {
  if (!p?.terminal) return null;
  const text = contextChip(terminals().find((x) => x.address === p.terminal));
  if (!text) return null;
  return div().id(`ph-context-${p.pane}`).flex_none().px(8).h(18).flex().items_center().rounded(4)
    .bg(t.blocked).text_size(11).font_semibold().text_color(t.accent_foreground ?? t.background)
    .cursor_pointer().tooltip("Context window nearly full: open Usage")
    .on_click((_e, cx) => { cx.stop_propagation(); run("astrolabe-cost.open"); })
    .child(text);
}

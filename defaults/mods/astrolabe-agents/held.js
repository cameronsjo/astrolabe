// FORK(held-close): a line at the foot of the sidebar while closed spaces or tabs are held
// (shared "fork.held", published by src/window/fork_held.rs): "2 closed · 1 agent · Bring back".
// Bring back runs held.reopen: the newest comes back, or the person gets a list when several are
// held. It is drawn as the update line is (update.js), under it, so the foot's lines read as one.

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { TEXT, RADIUS, tall, lift, sink, dim, dimMore } from "astrolabe/tokens.js";

// The line's words, or null when nothing is held. sheet-side held-fork.js holds a copy (mods can't
// import across folders); scripts/fork/held-close.test.ts pins the two equal.
export function heldLabel(held) {
  const count = Number(held?.count) || 0;
  if (!count) return null;
  const agents = Number(held?.agents) || 0;
  return agents ? `${count} closed · ${agents} agent${agents === 1 ? "" : "s"}` : `${count} closed`;
}

// The line, in the update line's place and size (8 px margin, 8 px padding, 28 px tall).
export function heldLine(t, label, act) {
  return h_flex().id("held-line").mx(8).mb(4).px(8).h(tall(28)).flex_none().rounded(RADIUS.card).items_center().gap(4)
    .text_size(TEXT.meta).text_color(t.dim)
    .child(div().min_w(0).truncate().child(label))
    .child(div().flex_none().child("·"))
    .child(div().id("held-line-reopen").flex_none().font_medium().text_color(t.foreground).cursor_pointer()
      .tooltip("Bring back what you closed")
      .hover(dim).active(dimMore)
      .on_click(act)
      .child("Bring back"));
}

// The rail's form: the count alone, its tooltip the line.
export function heldDot(t, label, act) {
  const count = /^(\d+) closed/.exec(label)?.[1] ?? "";
  return h_flex().id("held-dot").h(tall(28)).flex_none().items_center().justify_center().cursor_pointer()
    .tooltip(`${label} · Bring back`)
    .hover(lift(t)).active(sink)
    .on_click(act)
    .text_size(TEXT.meta).text_color(t.dim)
    .child(count);
}

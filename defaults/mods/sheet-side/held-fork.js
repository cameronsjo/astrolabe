// FORK(held-close): the footer's "n closed" chip while closed spaces or tabs are held
// (shared "fork.held", published by src/window/fork_held.rs). A click reopens the
// newest, or lists them when several are held (held.reopen). main.js reaches this
// from one line marked FORK(held-close). On a layout whose sidebar is astrolabe-agents
// (astrolabe), that sidebar's foot says it in its Held line (astrolabe-agents/held.js), so
// this footer shows nothing there.

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { run, shared, layout } from "herdr";
import { TEXT, RADIUS, liftText, sink } from "astrolabe/tokens.js";

// The chip's words, or null when nothing is held. A copy of astrolabe-agents/held.js
// heldLabel (mods can't import across folders); scripts/fork/held-close.test.ts pins them equal.
export function heldLabel(held) {
  const count = Number(held?.count) || 0;
  if (!count) return null;
  const agents = Number(held?.agents) || 0;
  return agents ? `${count} closed · ${agents} agent${agents === 1 ? "" : "s"}` : `${count} closed`;
}

// The layout has an astrolabe-agents block, whose foot draws the Held line.
export function agentsFoot(node) {
  if (!node || typeof node !== "object") return false;
  if (node.content?.mod === "astrolabe-agents") return true;
  return (Array.isArray(node.children) ? node.children : []).some(agentsFoot);
}

export function heldChip(t, narrow) {
  const held = shared("fork.held");
  const label = heldLabel(held);
  if (!label || agentsFoot(layout())) return null;
  return h_flex().id("sheet-held").h(22).flex_none().px(narrow ? 4 : 7).items_center().rounded(RADIUS.control)
    .text_size(TEXT.meta).text_color(t.muted).cursor_pointer().tooltip("Bring back what you closed")
    .hover(liftText(t)).active(sink)
    .on_click(() => run("held.reopen"))
    .child(div().child(narrow ? String(held.count) : label));
}

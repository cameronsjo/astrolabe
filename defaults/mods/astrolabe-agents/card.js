// FORK(sidebar-strip): the name card beside a mark on the collapsed sidebar: a bold name and one quiet
// line under it. The strip is drawn by three mods and a mod can't import another's file, so each keeps a
// byte-for-byte copy (canonical: astrolabe-agents; scripts/fork/sidebar-strip.test.ts holds them equal).

import { div } from "gpui-kit";
import { HoverCard } from "gpui-base";
import { TEXT, RADIUS } from "./tokens.js";

// A card opens after a short rest, so passing over the strip on the way to a tab opens none.
const OPEN_MS = 200;
const CLOSE_MS = 80;

// Whether a layout is one whose collapsed sidebar is the strip: its sidebar shows
// astrolabe-agents. src/window/fork_sidebar.rs asks the same for the sidebar key.
export function hasStrip(node, inside = false) {
  if (!node) return false;
  const within = inside || node.id === "sidebar";
  if (within && (node.hidden === true || node.content?.mod === "astrolabe-agents")) return node.hidden !== true;
  return (node.children ?? []).some((child) => hasStrip(child, within));
}

// `trigger` with its card. id: the card's own. name, line: its two lines; no line draws the name alone.
export function named(t, id, trigger, name, line = "") {
  return HoverCard.new(`card-${id}`).anchor("left_center").open_delay(OPEN_MS).close_delay(CLOSE_MS)
    .trigger(trigger)
    // The padding is the gap to the strip: the card starts at the mark's edge.
    .content(div().pl(12).child(
      div().flex().flex_col().max_w(320).px(12).py(8).gap(2).rounded(RADIUS.card).bg(t.raised).border_1().border_color(t.border).shadow_lg()
        .child(div().truncate().text_size(TEXT.body).font_semibold().text_color(t.foreground).child(name))
        .when(Boolean(line), (el) => el.child(div().text_size(TEXT.meta).text_color(t.muted).child(line)))));
}

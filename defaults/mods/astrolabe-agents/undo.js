// FORK(undo-line): a line at the foot of the sidebar for the last thing taken away, after its notice
// has gone: "Removed lab · Undo", for 10 minutes. A mod offers one in shared UNDO_KEY (undoRecord); a newer
// one takes its place. A closed tab or space has its own line (held.js).

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { TEXT, RADIUS, tall, dim, dimMore } from "astrolabe/tokens.js";

export const UNDO_KEY = "astrolabe.undo";
const UNDO_FOR = 600_000;
// Shared state is any mod's to write: only an undo runs from this line.
const UNDOES = /^(astrolabe-projects\.restore|astrolabe-agents\.(?:unmove|unjoin|chat-back)):./;

export function undoRecord(label, action, now = Date.now()) {
  return { label, action, until: now + UNDO_FOR };
}

// The record when it can still be undone, else null.
export function undoState(record, now) {
  if (!record || typeof record.label !== "string" || !record.label || typeof record.action !== "string") return null;
  return UNDOES.test(record.action) && Number(record.until) > now ? record : null;
}

// The line, in the Held line's place and size.
export function undoLine(t, { label }, act) {
  return h_flex().id("undo-line").mx(8).mb(4).px(8).h(tall(28)).flex_none().rounded(RADIUS.card).items_center().gap(4)
    .text_size(TEXT.meta).text_color(t.dim)
    .child(div().min_w(0).truncate().child(label))
    .child(div().flex_none().child("·"))
    .child(div().id("undo-line-act").flex_none().font_medium().text_color(t.foreground).cursor_pointer()
      .hover(dim).active(dimMore)
      .on_click(act)
      .child("Undo"));
}

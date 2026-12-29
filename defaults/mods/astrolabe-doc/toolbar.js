// FORK(astrolabe-toolbar): the two rows at the top of a pane, the same in every one. The first says
// what is open; the second holds how you see it on the left and what you can do on the right
// (docs/fork/interactions.md, "Toolbars"). On the astrolabe layout these are the pane's header: the
// app draws none of its own over them (OWN_HEAD in src/window/fork_browser.rs) and puts the grip
// and the button that fills the tab at the end of the first row, where headRow keeps room for them.
// The Doc, Diff and Queue panes each hold the same bytes (astrolabe-parts.test.ts checks).

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { reach } from "./actions.js";
import { TEXT, RADIUS, STATE, dim, dimMore, lift, liftText, sink } from "./tokens.js";

/** The room the window's button and grip take at the end of the first row, px (src/window/fork_fill.rs). */
const CORNER = 92;

/** The first row, 36 px like the web pane's. Things in it center, but a topTab stands on its lower edge. */
export const headRow = (t, id) => h_flex().id(id).h(36).flex_none().pl(8).pr(CORNER).gap(4).items_center().bg(t.chrome ?? t.surface).text_size(TEXT.meta).font_medium();

/** The second row, 40 px, over a hairline. */
export const toolRow = (t, id) => h_flex().id(id).h(40).flex_none().px(8).gap(8).items_center().border_b(1).border_color(t.border).text_size(TEXT.meta).font_medium();

/** An open thing's tab in the first row: the one on screen opens into the row under it. */
export const topTab = (t, id, on) => h_flex().id(id).h(30).max_w(200).flex_none().pr(4).gap(2).items_center().rounded_t(RADIUS.card)
  .text_color(on ? t.foreground : t.dim).when(on, (el) => el.bg(t.background)).when(!on, (el) => el.hover(lift(t)).active(sink));

/** What a pane with no tabs is: its name, which one, and where that is. The two share the room, so a
 *  long title can't push `where` out of sight. `tip`: all of it, when `where` is cut short. */
export const paneName = (t, name, which, where = null, tip = where) => [div().flex_none().px(4).text_size(TEXT.body).font_semibold().child(name),
  div().id("pane-which").min_w(0).flex_shrink(1).max_w(where ? 480 : 960).truncate().font_normal().text_color(where ? t.foreground : t.dim).tooltip(which).child(which),
  ...(where ? [div().id("pane-where").min_w(0).flex_shrink(1).px(4).truncate().font_normal().text_color(t.dim).tooltip(tip).child(where)] : [])];

/** One choice of a few, side by side.
 *    In a pane too narrow for the row these give way and scroll, so what you can do stays in reach.
 *    items: [{ id, label, on, press(cx), tip?, off? }]. off: why it can't be picked now. */
export function segments(t, id, items) {
  const one = ({ id, label, on, press, tip, off }) => {
    const el = h_flex().id(id).h(24).flex_none().px(8).items_center().rounded(RADIUS.control).when(Boolean(off || tip), (x) => x.tooltip(off || tip));
    if (off) return el.text_color(t.dim).opacity(STATE.disabled).child(label);
    if (on) return reach(el.bg(t.selected).text_color(t.foreground), t, id, label, true);
    return reach(el.cursor_pointer().text_color(t.muted).hover(liftText(t)).active(sink).on_click((_e, cx) => { press(cx); cx.notify(); }), t, id, label, true);
  };
  return h_flex().id(id).min_w(0).overflow_x_scroll().p(2).rounded(RADIUS.card).bg(t.chrome ?? t.surface).children(items.map(one));
}

/** The one thing a pane is for, light and solid at the right end of the second row. One a pane. */
export const mainButton = (t, id, label, press) => reach(h_flex().id(id).h(24).flex_none().px(8).items_center().rounded(RADIUS.control).bg(t.solid ?? t.foreground).text_color(t.solid_foreground ?? t.background)
  .cursor_pointer().hover(dim).active(dimMore).on_click((_e, cx) => press(cx)), t, id, label, true, true);

/** A quiet button in the second row that is on or off, or opens a menu. */
export const toolButton = (t, id, on) => h_flex().id(id).h(28).min_w(28).flex_none().px(8).gap(4).items_center().justify_center().rounded(RADIUS.control).cursor_pointer()
  .text_color(on ? t.foreground : t.muted).when(on, (el) => el.bg(t.selected)).hover(lift(t)).active(sink);

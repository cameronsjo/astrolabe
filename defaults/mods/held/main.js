// FORK(held-close): the list of closed spaces and tabs still held
// (src/fork/held_close.rs). held.reopen opens it when the person has several held;
// Enter or a click reopens one (its tab tree and terminals, same addresses), Esc
// leaves. Held items end on their own at their deadline; there is no "end now" here.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { run, props, closeOverlay, theme, shared, checking } from "herdr";

const ICONS = "mods/workspace-chrome";

// The held list, newest first, as the window publishes it (shared "fork.held").
export function heldItems() {
  const items = shared("fork.held")?.items;
  return Array.isArray(items) ? items : [];
}

// "4 min left" / "under a minute left".
export function left(deadline, now = Date.now()) {
  const s = Math.max(0, Math.round((Number(deadline) - now) / 1000));
  if (s < 60) return "under a minute left";
  return `${Math.ceil(s / 60)} min left`;
}

export function detail(it) {
  const what = it.kind === "tab" ? `tab in ${it.space || "a space"}` : "space";
  const agents = it.agents ? `, ${it.agents} agent${it.agents === 1 ? "" : "s"}` : "";
  return `${what} · ${it.running} running${agents}`;
}

export default class Held extends View {
  init(_props, cx) {
    this.at = 0;
    this.handle = cx.focus_handle();
    this.handle.focus();
    if (!checking()) {
      cx.timer.after(200, () => this.handle.focus());
      cx.timer.every(15000, (cx) => cx.notify()); // the "min left" counts down
    }
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  reopen(it) {
    if (it) run("held.reopen", { id: it.id });
    this.dismiss();
  }

  render() {
    const t = theme();
    const rows = heldItems();
    this.at = Math.max(0, Math.min(this.at, rows.length - 1));
    const row = (it, i) => {
      const on = i === this.at;
      return h_flex().id(`held-${i}`).px(10).h(48).flex_none().rounded(9).gap(12).items_center().cursor_pointer()
        .when(on, (el) => el.bg(t.selected))
        .when(!on, (el) => el.hover((st) => st.bg(t.hover)))
        .on_click(() => this.reopen(it))
        .child(svg(`${ICONS}/archive.svg`).size(15).flex_none().text_color(t.muted))
        .child(v_flex().flex_1().min_w(0).gap(2)
          .child(div().truncate().text_size(13).font_semibold().text_color(t.foreground).child(it.name || it.id))
          .child(div().truncate().text_size(11.5).text_color(t.dim).child(detail(it))))
        .child(div().flex_none().text_size(11).text_color(t.dim).child(left(it.deadline_ms)));
    };
    return v_flex().id("held").track_focus(this.handle).size_full().min_h(0).bg(t.popover).text_size(13)
      .on_key_down((e, cx) => {
        const k = e.key;
        const n = Math.max(1, rows.length);
        if (k === "escape") return this.dismiss();
        if (k === "enter") return this.reopen(rows[this.at]);
        if (k === "down") this.at = (this.at + 1) % n;
        else if (k === "up") this.at = (this.at + n - 1) % n;
        else return;
        cx.stop_propagation();
        cx.notify();
      })
      .child(h_flex().px(18).pt(16).pb(12).items_center().gap(10)
        .child(div().text_size(15).font_semibold().text_color(t.foreground).child("Reopen closed"))
        .child(div().flex_1())
        .child(div().text_size(11).text_color(t.dim).child("↵ reopen · esc")))
      .child(div().h(1).flex_none().bg(t.border))
      .child(rows.length
        ? v_flex().flex_1().min_h(0).p(8).gap(2).overflow_y_scrollbar().children(rows.map(row))
        : v_flex().flex_1().items_center().justify_center().child(div().text_size(12.5).text_color(t.dim).child("Nothing held")));
  }
}

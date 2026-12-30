// FORK(browser): the browser bar's zoom menu, a popup opened with props { browser }: how large the
// page is drawn, and the size of screen it lays out for (Fit, Phone, Tablet). It stays open while
// the person tries them. ↑/↓ pick the row, ←/→ change it, 0 or Enter puts zoom back to 100%, Esc closes.
// The tips name those keys and not ⌘+ and ⌘−: the menu has the keyboard, so those size the whole app here.

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { browsers, closeOverlay, props, run, theme } from "herdr";
import { TEXT, RADIUS, STATE, liftText, sink } from "astrolabe/tokens.js";

export const SIZES = [["fit", "Fit"], ["phone", "Phone"], ["tablet", "Tablet"]];
const LEAST = 25, MOST = 500; // src/browser/emulate.rs

/** The size after (`by` 1) or before (-1) the page's; a size of its own goes to Fit. */
export function sizeBy(viewport, by) {
  const at = SIZES.findIndex(([id]) => id === (viewport ? viewport.preset : "fit"));
  return at < 0 ? "fit" : SIZES[Math.min(SIZES.length - 1, Math.max(0, at + by))][0];
}

export default class ZoomMenu extends View {
  init(_props, cx) {
    this.at = 0;
    this.handle = cx.focus_handle();
    this.handle.focus();
  }

  /** The menu's page, or undefined once it closed. */
  page() {
    return browsers().find((b) => b.browser === props()?.browser);
  }

  send(command, args) {
    const b = this.page();
    if (b) run(command, { browser: b.browser, ...args });
  }

  zoom(step) {
    this.send("browser.zoom", { step });
  }

  size(preset) {
    this.send("browser.viewport", { preset });
  }

  key(e, cx) {
    if (e.modifiers?.platform || e.modifiers?.control || e.modifiers?.alt) return;
    const by = e.key === "right" ? 1 : e.key === "left" ? -1 : 0;
    if (e.key === "escape") {
      cx.stop_propagation();
      return closeOverlay(props()?.overlay);
    }
    if (e.key === "down" || e.key === "up") this.at = 1 - this.at;
    else if (by && this.at === 0) this.zoom(by > 0 ? "in" : "out");
    else if (by) this.size(sizeBy(this.page()?.viewport, by));
    else if (e.key === "0" || (e.key === "enter" && this.at === 0)) this.zoom("reset");
    else return;
    cx.stop_propagation();
    cx.notify();
  }

  part(t, id, { on = false, off = false, tip, press, child }) {
    return h_flex().id(id).h(24).min_w(24).px(8).flex_none().items_center().justify_center().rounded(RADIUS.control)
      .text_color(on ? t.foreground : t.muted)
      .when(on, (el) => el.bg(t.selected))
      .when(Boolean(tip), (el) => el.tooltip(tip))
      .when(off, (el) => el.opacity(STATE.disabled))
      .when(!on && !off, (el) => el.cursor_pointer().hover(liftText(t)).active(sink).on_click((_e, cx) => { press(); cx.notify(); }))
      .child(child);
  }

  row(t, i, label, parts) {
    return h_flex().id(`bz-${i}`).h(36).pl(12).pr(4).gap(12).items_center().rounded(RADIUS.control)
      .when(this.at === i, (el) => el.bg(t.hover))
      .child(div().flex_1().min_w(0).text_color(t.foreground).child(label))
      .child(h_flex().flex_none().p(2).rounded(RADIUS.card).bg(t.chrome ?? t.surface).children(parts));
  }

  render(_cx) {
    const t = theme();
    const b = this.page();
    const zoom = b?.zoom ?? 100;
    const now = b?.viewport ? b.viewport.preset : "fit";
    const icon = (name) => svg(`mods/pane/${name}.svg`).size(14);
    return v_flex().id("bz").track_focus(this.handle).on_key_down((e, cx) => this.key(e, cx))
      .w_full().p(8).gap(2).bg(t.popover).text_size(TEXT.meta)
      .child(this.row(t, 0, "Zoom", [
        this.part(t, "bz-out", { off: !b || zoom <= LEAST, tip: "Zoom out (←)", press: () => this.zoom("out"), child: icon("zoom-out") }),
        // Wide enough for 500%, so the buttons hold still under the pointer.
        this.part(t, "bz-reset", { off: !b, tip: "Back to 100% (0)", press: () => this.zoom("reset"), child: div().w(36).text_center().child(`${zoom}%`) }),
        this.part(t, "bz-in", { off: !b || zoom >= MOST, tip: "Zoom in (→)", press: () => this.zoom("in"), child: icon("zoom-in") }),
      ]))
      .child(this.row(t, 1, "Page size", SIZES.map(([id, label]) =>
        this.part(t, `bz-${id}`, { on: Boolean(b) && id === now, off: !b, press: () => this.size(id), child: label }))));
  }
}

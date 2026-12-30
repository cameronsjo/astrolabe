// FORK(browser-profiles): the browser bar's profile menu, a popup opened with props { browser }.
// A row shows the page's address as that profile, in place (the app offers Undo); "New tab" keeps
// this page and opens the other account beside it. "New profile…" takes a name and the page moves
// into it. The app owns the list (shared "browser.profiles") and refuses what it can't do in a toast.
// ↑/↓ move, Enter picks, Shift+Enter is the row's New tab, Esc closes (or puts the name field away).

import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { browsers, closeOverlay, props, run, shared, theme } from "herdr";
import { badge, profilesOf } from "astrolabe/badge.js";
import { TEXT, RADIUS, lift, liftText, sink } from "astrolabe/tokens.js";

export const NAME_MAX = 24; // profiles.rs NAME_MAX

/** The menu's profiles, Personal first: what a row passes as `profile`, and whether the page is in it. */
export function rows(state, current) {
  return [{ id: "person", name: "Personal" }, ...profilesOf(state).list]
    .map((p) => ({ ...p, personal: p.id === "person", on: p.id === (current ?? "person") }));
}

export default class ProfileMenu extends View {
  init(_props, cx) {
    this.at = 0;
    this.adding = false;
    this.name = InputState.new({ placeholder: "Name, such as Travel" });
    this.name.on("submit", () => this.add());
    this.name.on("change", (_e, cx) => cx.notify());
    this.handle = cx.focus_handle();
    this.handle.focus();
  }

  /** The menu's page, or undefined once it closed. */
  page() {
    return browsers().find((b) => b.browser === props()?.browser);
  }

  rows() {
    return rows(shared("browser.profiles"), this.page()?.profile_id);
  }

  send(command, args) {
    const p = props() ?? {};
    closeOverlay(p.overlay);
    if (typeof p.browser === "string") run(command, { browser: p.browser, ...args });
  }

  pick(row) {
    if (row.on && this.page()) return closeOverlay(props()?.overlay);
    this.send("browser.switch_profile", { profile: row.id });
  }

  /** Opens `row`'s account beside this page. */
  beside(row) {
    this.send("browser.switch_profile", { profile: row.id, beside: true });
  }

  /** The listed profile the typed name is, if any: Add goes there and makes nothing. */
  known() {
    const typed = this.name.value().trim().toLowerCase();
    return this.rows().find((r) => r.name.toLowerCase() === typed || (r.personal && typed === r.id));
  }

  /** Too long is refused, never cut: a cut name could be another profile's. */
  tooLong() {
    return Array.from(this.name.value().trim()).length > NAME_MAX;
  }

  add() {
    const name = this.name.value().trim();
    if (name && !this.tooLong()) this.send("browser.new_profile", { name });
  }

  manage() {
    closeOverlay(props()?.overlay);
    run("app.settings", { section: "browser" });
  }

  startAdding(cx) {
    this.adding = true;
    cx.notify();
    // Once the field is drawn.
    cx.timer.after(0, () => { if (this.adding) this.name.focus(); });
  }

  key(e, cx) {
    if (e.key === "escape") {
      cx.stop_propagation();
      if (!this.adding) return closeOverlay(props()?.overlay);
      this.adding = false;
      this.handle.focus();
      return cx.notify();
    }
    if (this.adding) return;
    const all = this.rows();
    const steps = all.length + 2; // the profiles, then New profile and Manage profiles
    if (e.key === "down") this.at = (this.at + 1) % steps;
    else if (e.key === "up") this.at = (this.at + steps - 1) % steps;
    else if (e.key === "enter") {
      if (this.at < all.length) return e.modifiers?.shift ? this.beside(all[this.at]) : this.pick(all[this.at]);
      return this.at === all.length ? this.startAdding(cx) : this.manage();
    } else return;
    cx.notify();
  }

  row(t, row, i) {
    return h_flex().id(`bp-${i}`).flex_none().h(34).pl(12).pr(4).gap(8).items_center().rounded(RADIUS.control)
      .text_color(t.foreground).cursor_pointer()
      .when(!this.adding && this.at === i, (el) => el.bg(t.selected))
      .hover(lift(t)).active(sink)
      .on_click(() => this.pick(row))
      .child(badge(t, row.name, row.personal))
      .child(div().flex_1().min_w(0).truncate().child(row.name))
      .when(row.on, (el) => el.child(div().flex_none().text_color(t.muted).child("✓")))
      .child(div().id(`bp-new-${i}`).flex_none().h(26).px(8).flex().items_center().rounded(RADIUS.control)
        .text_size(TEXT.meta).text_color(t.dim).tooltip(`Keep this page and open it as ${row.name} beside it`)
        .hover(liftText(t)).active(sink)
        .on_click((_e, cx) => { cx.stop_propagation(); this.beside(row); })
        .child("New tab"));
  }

  line(t, id, i, label, click) {
    return div().id(id).flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.control)
      .text_color(t.foreground).cursor_pointer()
      .when(!this.adding && this.at === i, (el) => el.bg(t.selected))
      .hover(lift(t)).active(sink)
      .on_click(click)
      .child(label);
  }

  field(t) {
    const long = this.tooLong();
    const ready = Boolean(this.name.value().trim()) && !long;
    const known = this.known();
    return v_flex().flex_none()
      .child(h_flex().gap(8).px(8).py(4).items_center()
        .child(div().id("bp-name").flex_1().min_w(0).h(28).px(8).flex().items_center().rounded(RADIUS.control)
          .bg(t.background).border_1().border_color(t.accent)
          .child(Input.new(this.name).w_full().h_full().text_size(TEXT.meta).text_color(t.foreground)))
        .child(div().id("bp-add").flex_none().h(28).px(12).flex().items_center().rounded(RADIUS.control)
          .border_1().border_color(t.border).font_medium().text_color(ready ? t.foreground : t.dim)
          .when(ready, (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => this.add()))
          .child("Add")))
      .child(div().px(12).pb(4).text_color(t.dim).child(long ? `At most ${NAME_MAX} characters.` : known ? `Opens ${known.name}, which you already have.` : "Starts signed out everywhere."));
  }

  render(cx) {
    const t = theme();
    const all = this.rows();
    return v_flex().id("bp").track_focus(this.handle).on_key_down((e, cx) => this.key(e, cx))
      .w_full().min_h(0).p(8).bg(t.popover).text_size(TEXT.meta)
      .child(div().flex_none().px(12).pb(4).font_medium().text_color(t.dim).child("Open this page as"))
      .child(v_flex().id("bp-list").min_h(0).overflow_y_scroll().children(all.map((r, i) => this.row(t, r, i))))
      .child(div().flex_none().my(4).h(1).bg(t.border))
      .child(this.adding ? this.field(t) : this.line(t, "bp-add-open", all.length, "New profile…", (_e, cx) => this.startAdding(cx)))
      .child(this.line(t, "bp-manage", all.length + 1, "Manage profiles", () => this.manage()));
  }
}

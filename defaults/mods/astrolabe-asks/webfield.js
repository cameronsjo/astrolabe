// FORK(web-links): the address and search field on Home, so a page can be opened from the first
// screen. Its rules are the browser bar's (address.js): text that is no address and no plain words
// (a pasted key or code) is held, and goes to the search engine only on a click on Search.

import { div } from "gpui-kit";
import { Input, InputState, h_flex, v_flex } from "gpui-base";
import { run, window } from "herdr";
import { TEXT, RADIUS, lift, sink } from "./tokens.js";
import { decide } from "./address.js";

export class WebField {
  // Made in init: state can't be made during render.
  constructor() {
    this.input = InputState.new({ placeholder: "Search or enter an address" });
    this.held = null; // { text, search }: what was typed, not sent anywhere, and its search address
    this.input.on("submit", (_e, cx) => { this.enter(); cx.notify(); });
    this.input.on("change", (_e, cx) => { if (this.held && this.input.value() !== this.held.text) { this.held = null; cx.notify(); } });
  }

  enter() {
    const text = this.input.value();
    const d = decide(text, "");
    if (d.leave) return;
    if (d.held) this.held = { text, search: d.held };
    else this.open(d.open ?? d.search);
  }

  // A tab of the space in use, and Home lets go so that it shows.
  open(url) {
    this.held = null;
    this.input.set_value("");
    run("browser.open", { url, place: "tab" });
    run("astrolabe-projects.main", {});
  }

  // The field, or null where the app has no browser pane: every macOS build has one, no other does.
  draw(t) {
    if (window()?.platform !== "macos" && window()?.platform !== "linux") return null; // temporary: the linux pictures
    return v_flex().id("home-web").w_full().min_w(0).gap(4)
      .child(Input.new(this.input).w_full().min_w(0).h(32).px(12).rounded(RADIUS.control).border(1).border_color(t.input ?? t.border)
        .focus((s) => s.border_color(t.ring ?? t.accent)).bg(t.background).text_size(TEXT.body).text_color(t.foreground))
      .when(Boolean(this.held), (el) => el.child(h_flex().id("home-web-held").gap(8).items_center().text_size(TEXT.meta).text_color(t.dim)
        .child(div().min_w(0).truncate().child("Not searched. It could be a password or a code."))
        .child(div().id("home-web-search").flex_none().px(8).py(4).rounded(RADIUS.control).border_1().border_color(t.input ?? t.border).text_color(t.foreground).cursor_pointer()
          .hover(lift(t)).active(sink).on_click((_e, cx) => { cx.stop_propagation(); if (this.held) this.open(this.held.search); cx.notify(); }).child("Search"))));
  }
}

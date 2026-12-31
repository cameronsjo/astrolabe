// FORK(filter): type to filter a pane's list: the box over the rows, what matches, and the keys that go on
// working on the rows while it has the keyboard. The rules are in docs/fork/interactions.md § Filter. Every mod
// that uses it keeps a byte-for-byte copy (scripts/fork/astrolabe-filter.test.ts holds the copies equal).
//
//   init(p, cx) { this.filter = new Filter({ mod: "files", list: this.list, can: () => this.drawn, back: () => this.list.handle.focus() });
//                 commands(cx, (text, cx) => this.filter.hear(text, cx) || this.list.hear(text, cx)); }
//   in render:  this.filter.keep(folder); this.filter.settle(ids) before the rows, the ids as they will be drawn;
//               this.filter.bar(t, shown, all) over them; this.filter.area(el) around the pane.
//
// mod:     the mod's own name.
// can():   whether the list is on screen now.
// top():   scrolls the rows to the first, which new words pick.
// finds(): whether ⌘F is the filter's now. Left out, it always is; a pane that also finds words says when.
// typed(cx): the words changed, for a pane that looks for its rows itself.
//
// The app sends a letter typed on the pane as "filter-<code point>:<when>" (src/window/fork_filter.rs), and ⌘F
// as "find:<when>". From the second letter on, the box itself has the keyboard.

import { div, svg } from "gpui-kit";
import { Input, InputState, h_flex } from "gpui-base";
import { focused, panes } from "herdr";
import { RADIUS, TEXT, liftText, sink } from "./tokens.js";

const SOON = 400; // a key read later than this was for something else
const TRIES = 8; // Return waits this many times 50 ms for the rows of the words just typed

// Whether the list is in the focused pane of a tab, not in a side panel. A box that goes away while someone types in
// it hands the keyboard to the focused pane: beside a panel that can be a terminal, where an agent may be asking.
const inTab = (mod) => { const at = focused()?.pane; return Boolean(at) && panes().find((p) => p.pane === at)?.mod === mod; };

export class Filter {
  constructor(on) {
    this.on = on;
    this.shown = false;
    this.input = null; // made by the first key: only init() or an event may
    this.words = ""; // small letters; "" shows every row
    this.source = undefined;
    this.led = undefined; // the words the rows drawn are for
    this.lead = null; // the row they picked
  }

  // Takes what the app sent for the filter; false when it was something else.
  hear(text, cx) {
    // Return on the heels of a letter, before the box had the keyboard.
    const [, pressed] = /^row-open:(\d+)$/.exec(text) ?? [];
    if (pressed && this.shown && this.words !== this.led) {
      if (Date.now() - Number(pressed) <= SOON) this.key("open", cx);
      return true;
    }
    const [, key, code, when] = /^(filter-([0-9a-f]+)|find):(\d+)$/.exec(text) ?? [];
    if (!key || (key === "find" && this.on.finds && !this.on.finds())) return false;
    if (Date.now() - Number(when) <= SOON && this.on.can() && inTab(this.on.mod)) this.open(code ? String.fromCodePoint(parseInt(code, 16)) : "", cx);
    return true;
  }

  // Shows the box with `letter` typed in it; with none, picks the words already there.
  open(letter, cx) {
    if (!this.input) {
      this.input = InputState.new({ placeholder: "Filter" });
      this.input.on("change", (_e, cx) => this.look(cx));
      this.input.on("submit", (_e, cx) => this.key("open", cx));
    }
    if (!this.shown) this.input.set_value(letter);
    else if (letter) this.input.set_value(this.input.value() + letter);
    this.shown = true;
    this.look(cx);
    const pane = focused()?.pane;
    // Once the box is drawn: until then it can't hold the keyboard.
    cx.timer.after(20, () => {
      if (!this.shown || focused()?.pane !== pane) return; // gone meanwhile, or the person is in another pane
      const end = this.input.value().length;
      this.input.focus();
      this.input.set_selected_range({ start: letter ? end : 0, end });
    });
  }

  look(cx) {
    const words = this.input.value().trim().toLowerCase();
    if (words !== this.words) {
      this.words = words;
      this.led = undefined;
      this.on.list.opened = 0; // a Return after typing is a new one
      this.on.list.letGo(cx);
      this.on.typed?.(cx);
    }
    cx.notify();
  }

  close(cx) {
    if (!this.shown) return;
    this.drop();
    this.on.back(cx);
    cx.notify();
  }
  drop() { this.shown = false; this.words = ""; this.led = undefined; this.lead = null; }

  // First in every render. source: what the rows belong to; in another one the filter is off.
  keep(source) {
    if (source !== this.source) this.drop();
    this.source = source;
  }

  has(text) { return text.toLowerCase().includes(this.words); }

  // Before the rows are drawn: new words pick the first row, so Return opens it, and so do more rows for the same
  // words while nobody has moved off that one. words: those the ids are for, when they are looked for in the background.
  settle(ids, words = this.words) {
    const { list } = this.on, first = ids[0] ?? null;
    if (!words || words !== this.words || (words === this.led && (list.at !== this.lead || first === this.lead))) return;
    this.led = words;
    this.lead = list.at = first;
    list.shown = true;
    this.on.top();
  }

  // A key for the rows, as rowkeys.js hears it. Return waits for the rows of the words in the box: those on
  // screen may still be the last ones'.
  key(name, cx, tries = TRIES) {
    const { words } = this;
    if (name === "open" && words && words !== this.led) {
      if (tries) cx.timer.after(50, (cx) => { if (this.words === words) this.key(name, cx, tries - 1); });
    } else this.on.list.hear(`row-${name}:${Date.now()}`, cx);
  }

  // Text with the words in it marked. Its end gives way when it doesn't fit.
  text(t, text) {
    const small = text.toLowerCase(), at = this.words !== "" && small.length === text.length ? small.indexOf(this.words) : -1;
    if (at < 0) return div().min_w(0).truncate().child(text);
    const end = at + this.words.length;
    return div().flex().min_w(0).overflow_hidden().whitespace_nowrap()
      .children([text.slice(0, at)].filter(Boolean).map((part) => div().flex_none().child(part)))
      .child(div().flex_none().bg(`${t.accent}38`).child(text.slice(at, end)))
      .children([text.slice(end)].filter(Boolean).map((part) => div().min_w(0).truncate().child(part)));
  }

  // The box, over the rows. It is there while shown; `said` takes the place of the count.
  bar(t, shown, all, said = null) {
    return h_flex().id("filter-bar").h(36).flex_none().pl(8).pr(4).gap(4).items_center().border_b(1).border_color(t.border).bg(t.surface ?? t.background).text_size(TEXT.body).text_color(t.foreground)
      .on_key_down((e, cx) => {
        if (e.key !== "up" && e.key !== "down") return;
        cx.stop_propagation();
        this.key(e.modifiers?.shift ? `grow-${e.key}` : e.key, cx);
      })
      .child(Input.new(this.input).flex_1().min_w(0).text_size(TEXT.body).text_color(t.foreground))
      .child(div().id("filter-count").flex_none().text_size(TEXT.meta).text_color(t.dim).child(said ?? (this.words ? `${shown} of ${all}` : "")))
      .child(h_flex().id("filter-close").size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).tooltip("Clear (Esc)").text_color(t.dim).cursor_pointer().hover(liftText(t)).active(sink)
        .on_click((_e, cx) => this.close(cx)).child(svg("mods/workspace-chrome/x.svg").size(12)));
  }

  // In place of the rows when none match.
  none(t, what) { return div().id("filter-none").p(8).text_color(t.dim).child(`Nothing here has “${this.words}” in its ${what}.`); }

  // What holds the pane. Escape in it lets go of the rows picked, then brings every row back.
  area(el) {
    return el.on_key_down((e, cx) => {
      if (e.key !== "escape") return;
      const picked = this.on.list.letGo(cx);
      if (!picked && !this.shown) return;
      cx.stop_propagation();
      if (!picked) this.close(cx);
    });
  }
}

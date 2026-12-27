// FORK(text-menu): the rows of a pane: the right-click menu and the keys that work on them. One list of
// items per row makes both, so a key does exactly what its item says. The rules are in
// docs/fork/interactions.md § Right-click menus. Every mod that uses it keeps a byte-for-byte copy
// (scripts/fork/astrolabe-rowkeys.test.ts holds the copies equal).
//
//   init(p, cx) { this.list = rows(cx, (id) => [open(cx => ...), LINE, copy("Copy path", path)]);
//                 commands(cx, (text, cx) => this.list.hear(text, cx)); }
//   in render:  this.list.start(folder); ... this.list.row(t, "file-a", el) ... this.list.area(el)
//
// start() runs in every render, before anything that may leave the rows out, or the keys act on rows nobody
// sees. A pane has one of these; two lists in it share it, each with its own ids ("ask-1", "parked-1").
//
// Keys, while the pane has the keyboard and no text box does: ↑ and ↓ move over the rows in the order they
// were drawn, Return opens one, ⌘C and ⌥⌘C copy it, and ⌃Return opens its menu. The app sends them here
// (src/window/fork_rows.rs) as "row-down:<when>".

import { div } from "gpui-kit";
import { copyId, run } from "herdr";
import { rowSpot } from "herdr-native";
import { RADIUS } from "./tokens.js";

const SOON = 400; // a key read later than this was for something else
const HOLD = 700; // Return held down opens once: longer than a keyboard waits before it repeats

// The items. `run(cx)` does it. `off`: it can't work right now, so it is dim.
export const LINE = null;
export const item = (label, run, { off = false, ends = false } = {}) => ({ label, run, off, ends });
export const open = (run, label = "Open") => ({ label, run, key: "open" });
// `long`: the longer form, on ⌥⌘C. Text off a disk or an agent can hold control characters, and pasted into
// a terminal a newline is Return: `lines` keeps newlines for text that has them on purpose. `exact`: a path
// with one of them would be another file's without it, and one with a mark that turns the text around reads as
// another's, so neither can be copied.
export const copy = (label, text, { long = false, lines = false, exact = false } = {}) => ({
  label, key: long ? "long" : "copy", off: !text || (exact && /[\p{Cc}\u202a-\u202e\u2066-\u2069]/u.test(text)),
  run: (cx) => cx.write_to_clipboard(String(text).replace(lines ? /[^\P{Cc}\n\t]/gu : /\p{Cc}/gu, "")),
});

// No line first, last or twice in a row, whatever was left out around it.
export function tidy(items) {
  const kept = items.filter((x) => x !== undefined && x !== false);
  return kept.filter((x, i) => x !== LINE || (kept[i - 1] && kept.slice(i + 1).some(Boolean)));
}

let tokens = 0;

class Rows {
  constructor(cx, items, moved) {
    this.items = items;
    this.moved = moved;
    this.ids = []; // as drawn
    this.source = undefined; // what they are rows of
    this.at = null; // the row the keys and the menu are on
    this.shown = false; // its outline: once a key or a right press picked it, not a click
    this.menu = null;
    this.opened = 0;
    this.handle = cx.focus_handle(); // only init() or an event may make one
  }

  // First in every render. source: what the rows belong to, as text (a folder, a pull request). In a new one
  // a row of the same name is another row, so nothing is picked and an open menu does nothing.
  start(source = "") {
    this.ids = [];
    if (source !== this.source) { this.at = this.menu = null; this.shown = false; }
    this.source = source;
  }

  // A row: it hears a right press, and has the outline when the keys are on it. keys: false for a row beside
  // the ones the keys go over (a diff's files beside its lines): it has the menu alone. out: how far the outline
  // stands off a row whose words start at its very edge.
  row(t, id, el, { keys = true, out = 0 } = {}) {
    if (keys && !this.ids.includes(id)) this.ids.push(id);
    return el.relative()
      .on_mouse_down("left", () => this.pressed(id))
      // The press goes on to the pane, which takes the keyboard: Return after Escape must not reach a terminal.
      .on_mouse_down("right", (_e, cx) => this.press(id, cx))
      .children(this.mark(t, id, out));
  }

  // A virtual list builds a row while it lays out, where no row can hear a press. After start() it says every
  // id it holds, its on_item_click runs pressed(id), its on_item_secondary_click press(id, cx), and each row
  // it builds takes mark(t, id) as children, in a `.relative()` box. mark(t, id, null): a row with an outline of
  // its own gets the place its menu opens at, and no second one.
  hold(ids) { this.ids = ids; }
  pressed(id) { this.at = id; this.shown = false; }
  press(id, cx) { if (tidy(this.items(id) ?? []).length) { this.pick(id, cx); this.show(false); } }
  mark(t, id, out = 0) {
    if (this.at !== id) return [];
    return [div().absolute().top(0).bottom(0).left(-(out ?? 0)).right(-(out ?? 0)).rounded(RADIUS.control).when(this.shown && out !== null, (box) => box.border(1).border_color(t.muted ?? t.dim)).child(rowSpot(String(copyId())).absolute().inset_0())];
  }

  // What holds the rows. A press in it takes the keyboard from a text box elsewhere in the pane.
  area(el) {
    return el.track_focus(this.handle);
  }

  pick(id, cx) {
    this.at = id;
    this.shown = true;
    cx.notify();
  }

  show(row) {
    const items = tidy(this.items(this.at) ?? []);
    if (!items.length) return;
    this.menu = { token: ++tokens, items };
    run("pane.menu", { copy: copyId(), token: tokens, row, items: items.map((x) => (x === LINE ? null : { label: x.label, key: x.key, off: Boolean(x.off), ends: Boolean(x.ends) })) });
  }

  // Takes what the app sent for the rows; false when it was something else.
  hear(text, cx) {
    const [, key, digits] = /^row-(up|down|open|menu|copy|long|pick):(\d+)$/.exec(text) ?? [];
    if (!key) return false;
    if (key === "pick") {
      const menu = this.menu, ix = Number(digits.slice(-2));
      if (!menu || digits.slice(0, -2) !== String(menu.token)) return true;
      this.menu = null;
      this.act(menu.items[ix], cx);
      return true;
    }
    if (Date.now() - Number(digits) > SOON || !this.ids.length) return true;
    const from = this.ids.indexOf(this.at), last = this.opened;
    this.opened = 0; // another key: Return was let go
    if (key === "up" || key === "down") {
      const by = key === "down" ? 1 : -1, n = this.ids.length;
      const next = from < 0 ? (by > 0 ? 0 : n - 1) : (from + by + n) % n;
      this.pick(this.ids[next], cx);
      this.moved?.(this.at, next, cx);
      return true;
    }
    if (from < 0) return true; // nothing is picked, or its row has gone
    if (key === "menu") { this.pick(this.at, cx); this.moved?.(this.at, from, cx); cx.timer.after(20, () => this.show(true)); return true; } // once its place is drawn
    if (key === "open") {
      this.opened = Date.now();
      if (this.opened - last < HOLD) return true;
    }
    this.act(tidy(this.items(this.at) ?? []).find((x) => x?.key === key), cx);
    return true;
  }

  act(x, cx) {
    if (x && !x.off) x.run(cx);
    cx.notify();
  }
}

// items(id): the row's items in order, LINE between groups, asked for when they are needed. An item left out is
// undefined or false. moved(id, place, cx): the keys went to that row, for a list that scrolls to it.
export const rows = (cx, items, { moved = null } = {}) => new Rows(cx, items, moved);

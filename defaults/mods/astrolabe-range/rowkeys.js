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
//
// Several rows at once, for a list with a `group`: ⌘-click takes a row in or out, ⇧-click and ⇧↑ ⇧↓ take all
// between, ⌘A takes the list, Escape lets go (rowfilter.js, or the pane itself, asks letGo()). A row's click goes
// through click(id, go), and its drag through drag(id, el, path, on). The menu and the keys are then `group`'s.

import { div } from "gpui-kit";
import { copyId, run } from "herdr";
import { rowSpot } from "herdr-native";
import { RADIUS, sink } from "./tokens.js";

const SOON = 400; // a key read later than this was for something else
const DRAGGED = 50; // every picked row holds all their paths, so more than this many can't be dragged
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

// Several paths, one to a line. One that can't be copied exactly would be missed in a long list, so then none is.
export const copyPaths = (label, paths, { long = false } = {}) => ({ ...copy(label, paths.join("\n"), { long, lines: true }), off: paths.some((path) => copy("", path, { exact: true }).off) });

// No line first, last or twice in a row, whatever was left out around it.
export function tidy(items) {
  const kept = items.filter((x) => x !== undefined && x !== false);
  return kept.filter((x, i) => x !== LINE || (kept[i - 1] && kept.slice(i + 1).some(Boolean)));
}

let tokens = 0;

class Rows {
  constructor(cx, items, { moved = null, group = null, kin = () => "", refuse = null, focus = null } = {}) {
    Object.assign(this, { items, moved, group, kin, refuse });
    this.ids = []; // as drawn
    this.drawn = new Set(); // with the rows the keys don't go over
    this.picked = new Set();
    this.from = null; // where ⇧ takes rows from
    this.taking = []; // the picked ones as last drawn, for a drag
    this.lone = null; // the row a click or an arrow chose: ⌘-click takes it in with the next
    this.source = undefined; // what they are rows of
    this.at = null; // the row the keys and the menu are on
    this.shown = false; // its outline: once a key or a right press picked it, not a click
    this.menu = null;
    this.opened = 0;
    this.handle = cx.focus_handle(); // only init() or an event may make one
    this.focus = focus ?? (() => this.handle.focus());
  }

  // First in every render. source: what the rows belong to, as text (a folder, a pull request). In a new one
  // a row of the same name is another row, so nothing is picked and an open menu does nothing.
  start(source = "") {
    if (source !== this.source) { this.at = this.menu = this.from = this.lone = null; this.shown = false; this.picked.clear(); }
    this.taking = this.picks().filter((id) => this.kin(id) !== null); // one may be for picking no more
    if (this.order().length) this.picked = new Set(this.taking); // one no longer drawn is let go: nobody sees it
    this.ids = [];
    this.drawn = new Set();
    this.source = source;
  }

  // The row the keys are on and an open menu's, when it is one of these: its id now names another.
  gone(those) { if (this.at !== null && those(this.at)) { this.at = this.lone = this.menu = null; this.shown = false; } }

  // A row: it hears a right press, and has the outline when the keys are on it. keys: false for a row beside
  // the ones the keys go over (a diff's files beside its lines): it has the menu alone. out: how far the outline
  // stands off a row whose words start at its very edge; what is in such a row is added after this, over its fill.
  row(t, id, el, { keys = true, out = 0 } = {}) {
    if (keys && !this.drawn.has(id)) this.ids.push(id);
    this.drawn.add(id);
    return el.relative()
      .when(this.picked.has(id) && out > 0, (box) => box.child(div().absolute().top(0).bottom(0).left(-out).right(-out).rounded(RADIUS.control).bg(t.selected)))
      .when(this.picked.has(id) && !out, (box) => box.bg(t.selected).hover((s) => s.bg(t.selected)).active(sink))
      .on_mouse_down("left", (e) => { if (!this.taker(e)) this.pressed(id); })
      // The press goes on to the pane, which takes the keyboard: Return after Escape must not reach a terminal.
      .on_mouse_down("right", (_e, cx) => this.press(id, cx))
      .children(this.mark(t, id, out));
  }

  // A virtual list builds a row while it lays out, where no row can hear a press. After start() it says every
  // id it holds, its on_item_click runs pressed(id), its on_item_secondary_click press(id, cx), and each row
  // it builds takes mark(t, id) as children, in a `.relative()` box. mark(t, id, null): a row with an outline of
  // its own gets the place its menu opens at, and no second one.
  hold(ids) { this.ids = ids; }
  pressed(id) { this.at = this.lone = id; this.shown = false; }
  press(id, cx) {
    if (!this.itemsOf(id).length) return;
    if (!this.picked.has(id)) { this.picked.clear(); this.lone = id; }
    this.pick(id, cx);
    this.show(false);
  }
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

  // The picked rows on screen, in its order.
  order() { return this.drawn.size ? [...this.drawn] : this.ids; }
  picks() { return this.picked.size ? this.order().filter((id) => this.picked.has(id)) : []; }
  // What is done with a row is done with all the picked ones, when it is one of them.
  itemsOf(id) {
    const all = this.picked.has(id) ? this.picks() : [];
    return tidy((all.length > 1 ? this.group(all) : this.items(id)) ?? []);
  }
  // The rows a drag of this one takes; none when that is too many.
  drag(id, el, path, on = null) {
    const ids = this.dragged(id);
    return ids.length ? el.drag_paths(ids.map(path), { on }) : el; // it takes no empty list
  }
  dragged(id) { return !this.picked.has(id) || !this.taking.includes(id) ? [id] : this.taking.length > DRAGGED ? [] : this.taking; }

  // What a click asks for with the keys held: "between", "one" or nothing.
  taker(e) {
    const held = e?.modifiers;
    return !this.group || !held ? null : held.shift ? "between" : held.platform || held.control ? "one" : null;
  }

  // A row's on_click: go(e, cx) is what a plain one does, which lets go of the picked rows.
  click(id, go = null) {
    return (e, cx) => {
      const how = this.taker(e);
      if (!how) {
        this.letGo(cx);
        this.lone = id;
        return go?.(e, cx);
      }
      const kin = this.kin(id);
      if (kin === null) return void this.refuse?.(id, cx);
      if (how === "between") this.reach(id);
      else {
        // The first one picked takes the row chosen before it along.
        if (!this.picks().length) this.picked = new Set(this.order().includes(this.lone) ? [this.lone, id] : [id]);
        else if (this.picked.delete(id)) return this.left(id, cx);
        else this.picked.add(id);
        for (const other of this.picked) if (this.kin(other) !== kin) this.picked.delete(other);
        this.from = id;
      }
      this.pick(id, cx);
    };
  }

  // A row was taken out: the keys go to the nearest one still picked, or they would work on this one.
  left(id, cx) {
    const all = this.order(), far = (x) => Math.abs(all.indexOf(x) - all.indexOf(id));
    this.lone = null;
    this.from = this.picks().sort((a, b) => far(a) - far(b))[0] ?? id;
    this.pick(this.from, cx);
  }

  // Takes the rows from where the last one was picked to this one, those of its own list.
  reach(id) {
    const all = this.order(), kin = this.kin(id), start = this.picks().length ? this.from : this.at;
    this.from = all.includes(start) && this.kin(start) === kin ? start : id;
    const [a, b] = [all.indexOf(this.from), all.indexOf(id)].sort((x, y) => x - y);
    this.picked = new Set(all.slice(a, b + 1).filter((x) => this.kin(x) === kin));
  }

  // Lets go of the picked rows; false when there are none.
  letGo(cx) {
    if (!this.picked.size) return false;
    this.picked.clear();
    this.lone = null;
    cx.notify();
    return true;
  }

  // ⇧↑ and ⇧↓, and ⌘A.
  take(key, cx) {
    const all = this.order(), at = all.indexOf(this.at);
    if (key === "all") {
      const first = at < 0 ? all.find((id) => this.kin(id) !== null) : this.at, kin = first === undefined ? undefined : this.kin(first);
      if (kin === undefined) return;
      if (kin === null) return this.refuse?.(this.at, cx);
      this.picked = new Set(all.filter((id) => this.kin(id) === kin));
      if (at < 0) this.at = this.picks()[0];
      this.from = this.at;
      this.pick(this.at, cx);
    } else {
      const next = at < 0 ? (key === "grow-down" ? 0 : all.length - 1) : at + (key === "grow-down" ? 1 : -1), id = all[next];
      // From a row the keys go over beside these ones (a diff's line) there is nothing to grow.
      if (id === undefined || (at < 0 && !this.ids.includes(id)) || this.kin(id) === null || (at >= 0 && this.kin(this.at) !== this.kin(id))) return;
      this.reach(id);
      this.pick(id, cx);
      this.moved?.(id, next, cx);
    }
    this.focus(); // Escape comes to the pane
  }

  show(row) {
    const items = this.itemsOf(this.at);
    if (!items.length) return;
    this.menu = { token: ++tokens, items };
    run("pane.menu", { copy: copyId(), token: tokens, row, items: items.map((x) => (x === LINE ? null : { label: x.label, key: x.key, off: Boolean(x.off), ends: Boolean(x.ends) })) });
  }

  // Takes what the app sent for the rows; false when it was something else.
  hear(text, cx) {
    const [, key, digits] = /^row-(up|down|grow-up|grow-down|all|open|menu|copy|long|pick):(\d+)$/.exec(text) ?? [];
    if (!key) return false;
    if (key === "pick") {
      const menu = this.menu, ix = Number(digits.slice(-2));
      if (!menu || digits.slice(0, -2) !== String(menu.token)) return true;
      this.menu = null;
      this.act(menu.items[ix], cx);
      return true;
    }
    if (Date.now() - Number(digits) > SOON || !this.ids.length) return true;
    if (key === "all" || key.startsWith("grow-")) {
      if (this.group) this.take(key, cx);
      return true;
    }
    const from = this.ids.indexOf(this.at), last = this.opened;
    this.opened = 0; // another key: Return was let go
    if (key === "up" || key === "down") {
      const by = key === "down" ? 1 : -1, n = this.ids.length;
      const next = from < 0 ? (by > 0 ? 0 : n - 1) : (from + by + n) % n;
      this.picked.clear();
      this.lone = this.ids[next];
      this.pick(this.lone, cx);
      this.moved?.(this.at, next, cx);
      return true;
    }
    // The keys are on no row, or its row has gone. A picked one takes them beside the ones they go over, too.
    if (from < 0 && !(this.picked.has(this.at) && this.drawn.has(this.at))) return true;
    if (key === "menu") { this.pick(this.at, cx); this.moved?.(this.at, from, cx); cx.timer.after(20, () => this.show(true)); return true; } // once its place is drawn
    if (key === "open") {
      this.opened = Date.now();
      if (this.opened - last < HOLD) return true;
    }
    const its = (items) => items.find((x) => x?.key === key);
    // Return on one of several opens that one, unless they have an item for it.
    this.act(its(this.itemsOf(this.at)) ?? (key === "open" ? its(tidy(this.items(this.at) ?? [])) : undefined), cx);
    return true;
  }

  act(x, cx) {
    if (x && !x.off) x.run(cx);
    cx.notify();
  }
}

// items(id): the row's items in order, LINE between groups, asked for when they are needed. An item left out is
// undefined or false. moved(id, place, cx): the keys went to that row, for a list that scrolls to it.
// group(ids): the items for several rows, only what works for each of them, with their number in the words.
// kin(id): the list a row is in, for a pane with more than one; rows are picked within one. null: never with
// others, and refuse(id, cx) says so; one picked before that is let go. focus(): gives the pane the keyboard, where area() isn't used.
export const rows = (cx, items, more) => new Rows(cx, items, more);

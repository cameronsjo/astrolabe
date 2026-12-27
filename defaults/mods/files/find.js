// FORK(find): Find (⌘F) in a pane that shows text: the bar at its top right, the places the words are at, and
// going from one to the next. The rules are in docs/fork/interactions.md § Find. Every mod that uses it keeps
// a byte-for-byte copy (scripts/fork/astrolabe-find.test.ts holds the copies equal).
//
//   init(p, cx) { this.find = new Find({ can: () => this.file !== null, back: () => this.handle.focus() });
//                 commands(cx, (text, cx) => this.find.hear(text, cx)); }
//   in render:  this.find.area(el, t, cx) around the text, last, so the bar lies over it; this.find.mark(TextView.markdown(...), t, file) on it
//
// can():  whether there is text to search now.
// code(): the open EditorState when the text is in an editor, else null: it looks and marks by itself.
// go(offset, cx), top(): for a pane that scrolls its TextView itself: go there, and the offset it is scrolled to.
// lines(): for a pane that draws its own lines, { of, lines }: what they are of, and the same array for as long
//   as they are the same. pieces(line, t) then says how to draw one, and an offset is its line times WIDE plus
//   the column: that is what go() gets and top() answers. parts is the most pieces a line is in: each is drawn
//   up to a pixel wider than its letters, so the lines need that much more room.
// back(cx): gives the keyboard to the pane when the bar closes. An editor gets it by itself.
//
// The app sends "find:<when>" to a pane that has this file (src/window/fork_find.rs). Return goes to the next
// place, ⇧Return to the one before, Escape closes.

import { div, svg } from "gpui-kit";
import { Input, InputState, h_flex } from "gpui-base";
import { RADIUS, STATE, TEXT, liftText, sink } from "./tokens.js";

const SOON = 400; // a key read later than this was for something else
const DRAWN = 60; // the places marked on each side of the current one
const MOST = 1000; // the places looked for, as a TextView does
const SLICE = 50_000; // the characters readied at a time
export const WIDE = 2 ** 20;
const NONE = Object.freeze({ places: [], more: false });

// Takes an editor's marks away; its file may be closed by now.
function forget(editor) { try { editor?.find(""); } catch { /* released */ } }

// A letter case that makes no difference, at the same columns: "İ" is two letters when small, so such a line keeps its capitals but A to Z.
function plain(text) {
  const small = text.toLowerCase();
  return (small.length === text.length ? small : text.replace(/[A-Z]+/g, (s) => s.toLowerCase())).replace(/\s/g, " ");
}

function placesIn(lines, words) {
  const places = [];
  if (words) for (let n = 0; n < lines.length; n++) {
    for (let i = lines[n].indexOf(words); i >= 0; i = lines[n].indexOf(words, i + words.length)) {
      if (places.length === MOST * 2) return { places, more: true };
      places.push(n * WIDE + i, n * WIDE + i + words.length);
    }
  }
  return { places, more: false };
}

export class Find {
  constructor(on) {
    this.on = on;
    this.shown = false;
    this.input = null; // made on the first ⌘F: only init() or an event may
    this.words = "";
    this.found = NONE; // { places: [start, end, start, end...], more }
    this.at = -1; // which place
    this.from = 0; // the offset the next search starts at
    this.eager = false; // the words changed, so what is found next is gone to
    this.jump = null; this.jumps = 0; this.scrolled = 0; this.key = undefined; // for a pane with no go() of its own
    this.told = null; // from an editor: [which place, how many]; null once its text has changed
    this.asked = null; // that editor
    this.again = false; // another file: a TextView tells the same words of the same text once, so it is asked for none first
  }

  // Takes what the app sent for Find; false when it was something else.
  hear(text, cx) {
    const when = /^find:(\d+)$/.exec(text)?.[1];
    if (!when) return false;
    if (Date.now() - Number(when) <= SOON && this.on.can()) this.open(cx);
    return true;
  }

  open(cx) {
    if (!this.input) {
      this.input = InputState.new({ placeholder: "Find" });
      this.input.on("change", (_e, cx) => this.typed(cx));
      this.input.on("submit", (e, cx) => this.step(e?.shift ? -1 : 1, cx));
    }
    if (!this.shown) {
      this.shown = true;
      if (this.on.lines) this.key = this.on.lines().of; // so this place holds
      this.from = this.on.top ? this.on.top() : this.scrolled;
      if (this.words) this.look(cx);
    }
    cx.notify();
    // Once the box is drawn: until then it can't hold the keyboard.
    cx.timer.after(20, () => {
      if (!this.shown) return;
      this.input.focus();
      this.input.set_selected_range({ start: 0, end: this.input.value().length });
    });
  }

  close(cx) {
    if (!this.shown) return;
    this.shown = false; this.jump = null;
    const editor = this.editor();
    forget(this.asked);
    this.asked = null;
    if (editor) editor.focus(); else if (this.on.back) this.on.back(cx); else this.input.blur();
    cx.notify();
  }

  editor() { return this.on.code?.() ?? null; }

  typed(cx) {
    this.words = this.input.value().trim() ? this.input.value() : "";
    this.look(cx);
  }

  // Looks for the words from where the pane is. A TextView answers later, in heard(), unless it has already.
  look(cx) {
    const editor = this.editor();
    this.eager = true;
    if (this.on.lines) this.lines(cx);
    else if (editor) { this.asked = editor; this.told = editor.find(this.words); }
    else if (!this.words) { this.found = NONE; this.at = -1; }
    else if (this.answered === this.words) this.heard({ words: this.words, ...this.found }, cx);
    cx.notify();
  }

  heard({ words, places, more }, cx) {
    if (this.again) { if (!words) { this.again = false; cx.notify(); } return; }
    this.answered = words;
    if (words !== this.words) return;
    this.take(places, more);
    if (this.eager && this.shown) this.show(cx);
    this.eager = false;
    cx.notify();
  }

  take(places, more) {
    this.found = { places, more };
    this.at = this.count() ? Math.max(0, places.findIndex((p, i) => i % 2 === 0 && p >= this.from) / 2) : -1;
  }

  // Looks in the pane's own lines, when they or the words are others than last time. New lines are readied a
  // slice at a time: a big file takes longer than a draw or a key may.
  lines(cx) {
    const { of, lines } = this.on.lines();
    if (of !== this.key) { this.key = of; this.from = 0; }
    if (lines !== this.read) {
      this.read = lines; this.small = null; this.answered = undefined; this.found = NONE; this.at = -1; this.parts = 0;
      cx.spawn(async (cx) => {
        const small = [];
        let some = 0;
        await cx.sleep(0); // after this draw
        for (const line of lines) {
          small.push(plain(line));
          if ((some += line.length) < SLICE) continue;
          some = 0;
          await cx.sleep(0);
          if (this.read !== lines) return;
        }
        if (this.read !== lines) return;
        this.small = small;
        this.search(cx);
      });
    } else if (this.small) this.search(cx);
  }

  search(cx) {
    if (this.answered !== this.words) {
      this.answered = this.words;
      const { places, more } = placesIn(this.small, plain(this.words));
      this.take(places, more);
      this.parts = 0;
      for (let i = 0, first = 0; i < places.length; i += 2) {
        if (Math.floor(places[i] / WIDE) !== Math.floor(places[first] / WIDE)) first = i;
        this.parts = Math.max(this.parts, i - first + 3);
      }
    }
    if (this.eager && this.shown) this.show(cx);
    this.eager = false;
    cx.notify();
  }

  // A line's text as it is drawn: [part, its color or null], in order; null when nothing in it is marked.
  pieces(line, t) {
    if (!this.shown || !this.words || this.answered !== this.words) return null;
    const { places } = this.found, text = this.on.lines().lines[line], out = [];
    let i = 0, end = places.length, at = 0; // the first place in this line or after it
    while (i < end) { const half = (i + end) >> 2 << 1; if (places[half] < line * WIDE) i = half + 2; else end = half; }
    for (; places[i] < (line + 1) * WIDE; i += 2) {
      const from = places[i] - line * WIDE, to = places[i + 1] - line * WIDE;
      if (from > at) out.push([text.slice(at, from), null]);
      out.push([text.slice(from, to), t.accent + (i / 2 === this.at ? "8c" : "38")]);
      at = to;
    }
    if (out.length && at < text.length) out.push([text.slice(at), null]);
    return out.length ? out : null;
  }

  // The editor's text changed: its count is only right again at the next Return, which goes on from there.
  changed() { this.told = null; }

  // Which place it is at, and how many there are; null when that isn't known yet.
  now() { return this.editor() ? this.told : this.answered === this.words ? [this.at + 1, this.count()] : null; }
  count() { return this.found.places.length / 2; }

  step(by, cx) {
    const editor = this.editor();
    if (editor) { this.asked = editor; this.told = editor.find(this.words, by); cx.notify(); return; }
    const n = this.count();
    if (!n) return;
    this.at = (this.at + by + n) % n;
    this.from = this.found.places[this.at * 2];
    this.show(cx);
    cx.notify();
  }

  // Brings the current place on screen.
  show(cx) {
    if (this.at < 0) return;
    const start = this.found.places[this.at * 2];
    if (this.on.go) { this.on.go(start, cx); return; }
    const jump = this.jump = { offset: start, request: ++this.jumps };
    // Asked once: a view drawn anew later would go there again.
    cx.timer.after(1000, () => { if (this.jump === jump) this.jump = null; });
  }

  // On the TextView in every render. key: what its text is of; in another file the old places are nothing.
  mark(view, t, key = "") {
    if (key !== this.key) { this.key = key; this.jump = null; this.from = this.scrolled = 0; this.found = NONE; this.at = -1; this.again = Boolean(this.answered); this.answered = undefined; }
    if (!this.on.top) view = view.on_scroll_change((at) => { this.scrolled = at.offset; });
    if (!this.shown) return view;
    view = view.find_words(this.again ? "" : this.words).on_find((found, cx) => this.heard(found, cx));
    if (this.words && this.answered === this.words) {
      const { places } = this.found;
      for (let i = Math.max(0, this.at - DRAWN); i < Math.min(this.count(), this.at + DRAWN); i++) view = view.highlight_range(places[i * 2], places[i * 2 + 1], t.accent + (i === this.at ? "8c" : "38"));
    }
    return this.jump ? view.scroll_to_offset(this.jump.offset, "center", this.jump.request) : view;
  }

  // What holds the text, with the bar over its top right corner. Escape in it closes the bar.
  area(el, t, cx) {
    if (!this.shown || !this.on.can()) return el;
    if (this.on.lines && this.on.lines().lines !== this.read) this.lines(cx);
    const editor = this.editor(), before = this.asked;
    if (editor !== before) { // another file or view, with the bar still open
      this.asked = editor; this.told = null;
      // After this draw: an editor refuses a change in one.
      cx.spawn(async (cx) => {
        await cx.sleep(0);
        forget(before);
        if (editor && this.shown && this.editor() === editor) this.look(cx);
      });
    }
    return el.relative().child(this.bar(t)).on_key_down((e, cx) => {
      if (e.key !== "escape") return;
      cx.stop_propagation();
      this.close(cx);
    });
  }

  says() {
    const [at, count] = (this.words && this.now()) || [];
    if (at === undefined) return "";
    return count ? `${at} / ${count}${!this.editor() && this.found.more ? "+" : ""}` : "No matches";
  }

  bar(t) {
    const off = !this.words || this.now()?.[1] === 0;
    const key = (id, glyph, tip, run, dim = false) => h_flex().id(id).size(24).flex_none().items_center().justify_center().rounded(RADIUS.control).tooltip(tip).text_color(t.dim)
      .when(dim, (el) => el.opacity(STATE.disabled))
      .when(!dim, (el) => el.cursor_pointer().hover(liftText(t)).active(sink).on_click((_e, cx) => run(cx)))
      .child(glyph);
    // Going by the arrows leaves the keyboard in the box, so Return goes on from there.
    const go = (by) => (cx) => { this.step(by, cx); this.input.focus(); };
    return div().absolute().top(8).left(8).right(8).flex().justify_end().child(
      h_flex().id("find-bar").w(300).max_w("100%").h(36).pl(8).pr(4).gap(4).items_center().rounded(RADIUS.card).border(1).border_color(t.border).bg(t.popover ?? t.surface).shadow_md()
        .text_size(TEXT.body).text_color(t.foreground).occlude()
        .child(Input.new(this.input).flex_1().min_w(0).text_size(TEXT.body).text_color(t.foreground))
        .child(div().id("find-count").flex_none().text_size(TEXT.meta).text_color(t.dim).child(this.says()))
        .child(key("find-previous", "↑", "Previous (⇧Return)", go(-1), off))
        .child(key("find-next", "↓", "Next (Return)", go(1), off))
        .child(key("find-close", svg("mods/workspace-chrome/x.svg").size(12), "Close (Esc)", (cx) => this.close(cx))));
  }
}

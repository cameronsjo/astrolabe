// FORK(astrolabe-doc): what changed in a doc since the person last read it (CAM-3217). The new words
// are tinted in Read, and a strip counts the changes, steps through them, lists old text over new
// and marks the doc read. The rules are in changed.js.
//
// The first open of a doc is what the person read. After that only Mark read moves it (and their
// own edits, which are never marked), so changes pile up over restarts. The file on disk is never
// touched: the text read is kept in the app's own file.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { appHome, readTextFile, writeTextFile } from "herdr";
import { samePlace } from "./fold.js";
import { foldSame, lineChanges } from "./plan.js";
import { changeLines } from "./versions.js";
import { DOC_CHARS, ROWS_MAX, STEPPED, TINT, asRead, changedIn, docsText, inFolded, parseDocs, print, readDocsFile, withDoc, withOwnEdit } from "./changed.js";
import { TEXT, RADIUS, liftText, sink } from "./tokens.js";

// The list of changes (changeLines' answer): removed lines in red over added ones in green, the
// unchanged ones folded. `rest` says where to read what didn't fit.
export function changeRows(t, { lines, more }, rest) {
  const quietLine = (id, text) => div().id(id).flex_none().px(8).py(4).text_size(TEXT.meta).text_color(t.dim).child(text);
  const out = lines.map((l) => (l.kind === "fold" ? quietLine(l.id, `${l.count} line${l.count === 1 ? "" : "s"} unchanged`)
    : div().id(l.id).flex_none().px(8).py(2).rounded(RADIUS.mark).text_color(l.kind === "same" ? t.muted : t.foreground)
      .when(l.kind === "removed", (el) => el.bg(t.ansi1 + "22").text_color(t.ansi1).line_through()).when(l.kind === "added", (el) => el.bg(t.ansi2 + "22"))
      .child(l.text.trim() ? l.text : " ")));
  if (more) out.push(quietLine("doc-change-more", `More changed than fits here: ${rest}`));
  return out;
}

export class Marks {
  // `view` is the Doc pane and `file` the doc it shows. One of these lives as long as the doc is shown.
  constructor(view, file) {
    Object.assign(this, { view, file, key: `${view.on ?? ""}:${file}` });
    this.read = null; // what was last read, { text } or { print }; null until it is known
    this.asking = null; // the look at the kept texts, made once
    this.owning = null; // the person's own edit being taken as read
    this.diff = null; // changedIn's answer, and `of`, the drawn text it is about
    this.at = -1; // the change stepped to
    this.showing = false; this.lines = null; // the list of changes
    this.runs = 0;
  }

  // The pane drew a text: looks again at what changed. The compare runs after the text is on
  // screen, in a step of its own: a step the app cuts off for its length costs the marks, never the
  // reload.
  drew(cx) {
    const run = ++this.runs;
    cx.spawn(async (cx) => {
      await cx.sleep(0);
      await this.owning;
      const { text, whole, previewed } = this.view;
      if (run !== this.runs || typeof text !== "string" || previewed !== text || (this.diff?.of === whole && this.diff.text === text)) return;
      await (this.asking ??= this.recall(text));
      if (run !== this.runs) return; // another text, or Mark read, came meanwhile
      this.compare(text, whole);
      cx.notify();
    });
  }

  // What was last read of this doc. A doc never opened before counts as read now.
  async recall(text) {
    try {
      const had = parseDocs(await readTextFile(readDocsFile(appHome()))).find((d) => d.key === this.key);
      if (this.read) return; // Mark read came first
      this.read = had ? (typeof had.text === "string" ? { text: had.text } : { print: had.print }) : asRead(text);
      if (!had) await this.keep();
    } catch { this.read ??= asRead(text); } // unreadable: this pane still marks what changes from here on
  }

  // Writes down what was read. A file another pane wrote meanwhile is read again; if it can't be
  // kept, the marks only don't outlive the pane.
  async keep() {
    const file = readDocsFile(appHome());
    for (let tries = 0; tries < 3; tries++) {
      try {
        const now = await readTextFile(file), next = docsText(withDoc(parseDocs(now), this.key, this.read));
        if (next !== now) await writeTextFile(file, next, now);
        return;
      } catch { /* changed since it was read, or can't be written: again */ }
    }
  }

  compare(text, whole) {
    const step = this.diff?.text === text ? this.at : -1; // a theme's new drawings move nothing
    let diff;
    if (this.read.text === undefined || text.length > DOC_CHARS) {
      const same = this.read.text === undefined ? this.read.print === print(text) : this.read.text === text;
      diff = { places: [], ranges: [], rewritten: false, tooBig: !same };
    } else if (this.read.text === text) diff = { places: [], ranges: [], rewritten: false, tooBig: false };
    else {
      diff = changedIn(this.view.drawnFrom(this.read.text).text, whole);
      // Read shows front matter as chips, not as text.
      if (!diff.tooBig && !diff.places.length) diff.front = JSON.stringify(this.view.drawnFrom(this.read.text).props) !== JSON.stringify(this.view.props ?? []);
    }
    this.diff = { ...diff, of: whole, text };
    this.at = step < this.diff.places.length ? step : -1;
    this.lines = null;
    if (!this.any() || diff.tooBig) this.showing = false;
  }

  any() { const d = this.diff; return Boolean(d) && (d.tooBig || d.places.length > 0 || Boolean(d.front)); }
  // Marks belong to one text and to Read: not to an edit being typed, nor to a text still being compared.
  current() { return this.any() && this.view.shownMode() === "Read" && this.diff.of === this.view.whole && this.diff.text === this.view.text; }
  listing() { return this.showing && this.current(); }

  markRead(cx) {
    const text = this.view.text;
    if (typeof text !== "string") return;
    this.runs++;
    this.read = asRead(text);
    this.compare(text, this.view.whole);
    cx.spawn(() => this.keep());
    cx.notify();
  }

  // The person's own edit reached the disk: it is read already.
  async own(was, now) {
    if (!this.read || typeof was !== "string") return;
    this.read = this.read.text === undefined ? (this.read.print === print(was) ? asRead(now) : this.read) : asRead(withOwnEdit(this.read.text, was, now));
    await this.keep();
  }

  // The same after a save, in a step of its own; the next compare waits for it.
  saved(was, now, cx) {
    const prior = this.owning;
    this.owning = new Promise((done) => cx.spawn(async (cx) => {
      await prior;
      await cx.sleep(0);
      try { await this.own(was, now); } finally { done(); }
    }));
  }

  step(by, cx) {
    const { places } = this.diff, n = places.length;
    if (!n) return;
    this.at = this.at < 0 ? (by > 0 ? 0 : n - 1) : (this.at + by + n) % n;
    const { folded } = this.view;
    this.view.jumpTo(folded ? samePlace(null, folded, places[this.at]) : places[this.at], "center", cx);
  }

  toggle(cx) {
    this.showing = !this.showing;
    if (this.showing) this.list();
    cx.notify();
  }

  // The doc's own lines, not Read's drawing of them: front matter and links as written.
  list() { this.lines ??= changeLines(foldSame(lineChanges(this.read.text, this.diff.text).rows), ROWS_MAX); return this.lines; }

  // ---- drawing ----

  mark(text, t) {
    if (!this.current()) return text;
    const { folded, whole } = this.view;
    this.drawn = this.drawn?.diff === this.diff && this.drawn.folded === folded ? this.drawn
      : { diff: this.diff, folded, ranges: folded ? inFolded(this.diff.ranges, whole, folded) : this.diff.ranges };
    for (const r of this.drawn.ranges) text = text.highlight_range(r.start, r.end, t.done + (r.place === this.at ? STEPPED : TINT));
    return text;
  }

  strip(t) {
    if (!this.current()) return null;
    const { places, rewritten, tooBig, front } = this.diff, narrow = this.view.layout === "narrow";
    const n = places.length;
    const title = tooBig ? "Changed" : rewritten ? "Mostly rewritten" : front ? "1 change" : `${n} change${n === 1 ? "" : "s"}`;
    const detail = tooBig ? "since you last read, too long to mark" : front ? "in its front matter" : this.at >= 0 && !this.showing ? `${this.at + 1} of ${n}` : "since you last read";
    const act = (id, text, tip, go) => div().id(id).flex_none().px(narrow ? 4 : 8).py(2).rounded(RADIUS.control).font_medium().text_color(t.accent).cursor_pointer()
      .when(Boolean(tip), (el) => el.tooltip(tip)).hover(liftText(t)).active(sink).on_click((_e, cx) => go(cx)).child(text);
    const stepping = n > 0 && !rewritten && !this.showing;
    return h_flex().id("doc-marks").h(32).flex_none().px(narrow ? 12 : 16).gap(narrow ? 4 : 8).items_center().text_size(TEXT.meta).bg(t.done + "1f")
      .child(div().size(6).flex_none().rounded(RADIUS.pill).bg(t.done))
      .child(div().id("doc-marks-count").flex_none().font_medium().text_color(t.foreground).tooltip(detail).child(narrow && stepping && this.at >= 0 ? detail : title))
      .child(div().flex_1().min_w(0).truncate().text_color(t.muted).child(narrow ? "" : detail))
      .when(stepping, (el) => el.child(act("doc-marks-prev", "↑", "Previous change", (cx) => this.step(-1, cx))).child(act("doc-marks-next", "↓", "Next change", (cx) => this.step(1, cx))))
      .when(!tooBig, (el) => el.child(act("doc-marks-show", this.showing ? "Show doc" : "Show changes", null, (cx) => this.toggle(cx))))
      .child(act("doc-marks-read", "Mark read", "Count what is here now as read", (cx) => this.markRead(cx)));
  }

  // The list of changes in place of the doc, or null while Read shows.
  changes(t) {
    if (!this.listing()) return null;
    return v_flex().id("doc-changes").flex_1().min_w(0).min_h(0).px({ narrow: 16, medium: 24, wide: 32 }[this.view.layout]).py(16).gap(2).text_size(TEXT.body).overflow_y_scrollbar()
      .children(changeRows(t, this.list(), "read the doc for the rest."));
  }
}

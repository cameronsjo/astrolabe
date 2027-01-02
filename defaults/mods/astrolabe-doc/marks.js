// FORK(astrolabe-doc): what changed in a doc since the person last read it (CAM-3217). The new words
// are tinted in Read, and a strip counts the changes, steps through them, lists old text over new
// and marks the doc read. The rules are in changed.js.
//
// The first open of a doc is what the person read. After that only Mark read moves it (and their
// own edits, which are never marked), so changes pile up over restarts. The file on disk is never
// touched: the text read is kept in the app's own file.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { appHome, readTextFile, setShared, shared, writeTextFile } from "herdr";
import { samePlace } from "./fold.js";
import { foldSame, lineChanges } from "./plan.js";
import { changeLines } from "./versions.js";
import { DOC_CHARS, ROWS_MAX, STEPPED, TINT, asRead, changedIn, docsText, inDiagrams, inFolded, parseDocs, placeInDiagrams, print, readDocsFile, unread, withDoc, withOwnEdit } from "./changed.js";
import { look } from "astrolabe/parts.js"; // FORK(astrolabe-parts)
import { TEXT, RADIUS, liftText, sink } from "astrolabe/tokens.js";

// The list of changes (changeLines' answer): removed lines in red over added ones in green, the
// unchanged ones folded. `rest` says where to read what didn't fit. `act(n)`, when given, is what can
// be done with change `n` (from 0), drawn under it; a change cut short by the end of the list has none.
export function changeRows(t, { lines, more }, rest, act = null) {
  const quietLine = (id, text) => div().id(id).flex_none().px(8).py(4).text_size(TEXT.meta).text_color(t.dim).child(text);
  const changed = (l) => l?.kind === "removed" || l?.kind === "added";
  let n = 0;
  const row = (l) => (l.kind === "fold" ? quietLine(l.id, `${l.count} line${l.count === 1 ? "" : "s"} unchanged`)
    : div().id(l.id).flex_none().px(8).py(2).rounded(RADIUS.mark).text_color(l.kind === "same" ? t.muted : t.foreground)
      .when(l.kind === "removed", (el) => el.bg(t.ansi1 + "22").text_color(t.ansi1).line_through()).when(l.kind === "added", (el) => el.bg(t.ansi2 + "22"))
      .child(l.text.trim() ? l.text : " "));
  const out = lines.flatMap((l, i) => (act && changed(l) && !changed(lines[i + 1]) && !(more && i === lines.length - 1) ? [row(l), act(n++)] : [row(l)]));
  if (more) out.push(quietLine("doc-change-more", `More changed than fits here: ${rest}`));
  return out;
}

// Bumped when any pane writes down what was read, so the others look again.
const READ_KEY = "astrolabe.doc.read";
const sameRead = (a, b) => a?.text === b?.text && a?.print === b?.print;
// What the file holds for a doc, or this pane's own copy of the same text where the file has room
// only for its print.
const readOf = (had, mine) => (had.text !== undefined ? { text: had.text } : mine?.text !== undefined && had.print === print(mine.text) ? mine : { print: had.print });

// Which of the pane's other tabs changed since they were last read: each gets a dot. They are read
// one after another in steps of their own, and nothing is written.
export class OtherTabs {
  constructor(view) { this.view = view; this.changed = new Set(); this.runs = 0; this.turns = 0; this.asked = new Map(); this.last = new Map(); }

  // `files` are the tabs that can have marks, `cut` the text the pane would show of a file and
  // `says` what it draws of that text. A newer look takes over, so each answer counts at once and
  // the file asked longest ago goes first: on a slow machine every tab still gets its turn.
  look(files, cut, says, cx) {
    const run = ++this.runs, { on } = this.view;
    for (const file of this.last.keys()) if (!this.view.tabs.includes(file)) { this.last.delete(file); this.asked.delete(file); this.changed.delete(file); }
    cx.spawn(async (cx) => {
      await cx.sleep(500); // the person's own save of the doc they just left is written down as read first
      const turn = (f) => this.asked.get(f) ?? 0;
      for (const file of [...files].sort((a, b) => turn(a) - turn(b))) {
        if (run !== this.runs) return;
        this.asked.set(file, ++this.turns);
        let is;
        try {
          const key = `${on ?? ""}:${file}`, known = parseDocs(await readTextFile(readDocsFile(appHome()))).some((d) => d.key === key);
          const text = known ? await readTextFile(file, { on }) : null;
          // What was read is asked again: it may have been marked read meanwhile.
          const docs = known ? parseDocs(await readTextFile(readDocsFile(appHome()))) : [], had = docs.find((d) => d.key === key), was = had?.text ?? had?.print;
          const last = this.last.get(file);
          if (last && last.was === was && last.text === text) is = last.is; // both as they were: no need to draw them again
          else {
            // Kept before the compare too: a doc too slow to draw is cut off once, not at every look.
            this.last.set(file, { was, text, is: this.changed.has(file) });
            is = typeof text === "string" && !text.includes("\0") && unread(docs, key, cut(text), says);
            this.last.set(file, { was, text, is });
          }
        } catch { continue; } // not reached: as it was
        if (is === this.changed.has(file)) continue;
        if (is) this.changed.add(file); else this.changed.delete(file);
        cx.notify();
      }
    });
  }

  has(file) { return file !== this.view.file && file !== this.view.journal && this.changed.has(file); }
  any() { return [...this.changed].some((f) => this.has(f) && this.view.tabs.includes(f)); }
  dot(t, id, says = "Changed since you last read it") { return div().id(id).size(6).flex_none().rounded(RADIUS.pill).bg(t.done).tooltip(says); }
}

export class Marks {
  // `view` is the Doc pane and `file` the doc it shows. One of these lives as long as the doc is shown.
  constructor(view, file) {
    Object.assign(this, { view, file, key: `${view.on ?? ""}:${file}` });
    this.read = null; // what was last read, { text } or { print }; null until it is known
    this.opened = false; // the kept texts say this doc was opened just now
    this.edits = []; // the person's own saves, [was, now], still to be taken as read
    this.diff = null; // changedIn's answer; `of`, the text it is about; `text`, that doc; `read`, what it was compared with
    this.at = -1; // the change stepped to
    this.showing = false; this.lines = null; // the list of changes
    this.runs = 0; this.seen = null;
  }

  // The pane drew a text: looks again at what changed. The compare runs after the text is on
  // screen, in a step of its own: a step the app cuts off for its length costs the marks, never the
  // reload. Nothing here waits on a step that may never end.
  drew(cx) {
    const run = ++this.runs;
    cx.spawn(async (cx) => {
      await cx.sleep(0);
      let owned = false;
      for (let edit; (edit = this.edits.shift());) { await this.own(...edit); owned = true; }
      if (run !== this.runs) { if (owned) this.drew(cx); return; } // the newer look may not have known of the edit
      if (this.view.marks !== this) return; // another doc is shown by now, and the text is its text
      const { text, plain, previewed } = this.view;
      if (typeof text !== "string" || previewed !== text) return;
      this.seen = shared(READ_KEY) ?? null;
      await this.recall(text);
      if (run !== this.runs || (this.diff?.of === plain && this.diff.text === text && sameRead(this.diff.read, this.read))) return;
      await cx.sleep(0);
      if (run !== this.runs) return;
      this.compare(text, plain);
      cx.notify();
    });
  }

  // Another pane may have marked this doc read, or saved an edit of it.
  again(cx) { if (this.read && (shared(READ_KEY) ?? null) !== this.seen) this.drew(cx); }

  // What was last read of this doc, as any pane last wrote it. A doc never opened before counts as
  // read now.
  async recall(text) {
    let docs;
    try { docs = parseDocs(await readTextFile(readDocsFile(appHome()))); }
    catch { this.read ??= asRead(text); return; } // unreadable: this pane still marks what changes from here on
    const had = docs.find((d) => d.key === this.key);
    if (had) { const read = readOf(had, this.read); if (!sameRead(read, this.read)) this.read = read; }
    // Written down when it is new, and once each time it is opened: the docs opened last are kept longest.
    if (!had || (!this.opened && docs.at(-1) !== had)) await this.keep((read) => read ?? this.read ?? asRead(text));
    this.opened = true;
  }

  // Writes down what was read: `next` makes it from what the file holds for this doc now. A file
  // another pane wrote meanwhile is read again; if it can't be kept, the marks only don't outlive
  // the pane.
  async keep(next) {
    const file = readDocsFile(appHome()), mine = this.read;
    for (let tries = 0; tries < 3; tries++) {
      try {
        const now = await readTextFile(file), docs = parseDocs(now), had = docs.find((d) => d.key === this.key);
        this.read = next(had ? readOf(had, mine) : mine);
        const json = docsText(withDoc(docs, this.key, this.read));
        if (json !== now) await writeTextFile(file, json, now);
        if (!had || !sameRead(had, this.read)) setShared(READ_KEY, this.seen = `${this.key}#${Math.random()}`);
        return;
      } catch { /* changed since it was read, or can't be written: again */ }
    }
    this.read = next(mine);
  }

  compare(text, plain) {
    const step = this.diff?.text === text ? this.at : -1;
    const none = { places: [], ranges: [], rewritten: false, tooBig: false }, { read } = this;
    let diff = none;
    if (read.text === undefined) diff = { ...none, tooBig: read.print !== print(text) };
    else if (text.length > DOC_CHARS) diff = { ...none, tooBig: read.text !== text };
    else if (read.text !== text) {
      const was = this.view.drawnFrom(read.text);
      diff = changedIn(was.plain, plain);
      // Read shows front matter as chips, not as text.
      if (!diff.tooBig && !diff.places.length) diff.front = JSON.stringify(was.props) !== JSON.stringify(this.view.props ?? []);
    }
    this.diff = { ...diff, of: plain, text, read };
    this.at = step < diff.places.length ? step : -1;
    this.lines = null;
    if (!this.any() || diff.tooBig) this.showing = false;
  }

  any() { const d = this.diff; return Boolean(d) && (d.tooBig || d.places.length > 0 || Boolean(d.front)); }
  // Marks belong to one text and to Read: not to an edit being typed, nor to a text still being compared.
  current() { return this.any() && this.view.shownMode() === "Read" && this.diff.of === this.view.plain && this.diff.text === this.view.text; }
  listing() { return this.showing && this.current(); }

  // The text the marks are about, not one that arrived under the button.
  markRead(cx) { if (this.diff) this.takeAsRead(this.diff.text, cx); }

  // Counts `read` as the text last read. The marks go on from what is on screen now.
  takeAsRead(read, cx) {
    const { text, of } = this.diff, now = asRead(read);
    this.runs++;
    this.read = now;
    this.view.others?.changed.delete(this.file);
    this.compare(text, of);
    cx.spawn(async (cx) => { await this.keep(() => now); this.drew(cx); });
    cx.notify();
  }

  // The person's own edit reached the disk: it is read already, whoever read the rest.
  async own(was, now) {
    if (!this.read || typeof was !== "string") return;
    await this.keep((read) => (read.text === undefined ? (read.print === print(was) ? asRead(now) : read) : asRead(withOwnEdit(read.text, was, now))));
  }
  // The same after a save; the look that follows it (drew) does the work.
  saved(was, now) { this.edits.push([was, now]); }
  // The pane is closing.
  async close(was, now) { if (now !== undefined) this.saved(was, now); for (let edit; (edit = this.edits.shift());) await this.own(...edit); }

  // The doc is at another path now (a journal that moved): what was read of it goes along.
  moved(file, cx) {
    const { read } = this;
    this.file = file; this.key = `${this.view.on ?? ""}:${file}`;
    if (read) cx.spawn(async (cx) => { await this.keep(() => read); this.drew(cx); });
  }

  step(by, cx) {
    const { places } = this.diff, n = places.length;
    if (!n) return;
    this.at = this.at < 0 ? (by > 0 ? 0 : n - 1) : (this.at + by + n) % n;
    const { folded, swaps } = this.view, place = placeInDiagrams(places[this.at], swaps);
    this.view.jumpTo(folded ? samePlace(null, folded, place) : place, "center", cx);
  }

  toggle(cx) {
    this.showing = !this.showing;
    if (this.showing) this.list();
    cx.notify();
  }

  // The doc's own lines, not Read's drawing of them: front matter and links as written.
  list() { this.lines ??= changeLines(foldSame(lineChanges(this.diff.read.text, this.diff.text).rows), ROWS_MAX); return this.lines; }

  // ---- drawing ----

  mark(text, t) {
    if (!this.current()) return text;
    const { folded, whole, swaps } = this.view;
    if (this.drawn?.diff !== this.diff || this.drawn.whole !== whole || this.drawn.folded !== folded) {
      const ranges = inDiagrams(this.diff.ranges, swaps);
      this.drawn = { diff: this.diff, whole, folded, ranges: folded ? inFolded(ranges, whole, folded) : ranges };
    }
    for (const r of this.drawn.ranges) text = text.highlight_range(r.start, r.end, t.done + (r.place === this.at ? STEPPED : TINT));
    return text;
  }

  strip(t) {
    if (!this.current()) return null;
    const { places, rewritten, tooBig, front } = this.diff, narrow = this.view.layout === "narrow";
    const n = places.length;
    const title = tooBig ? "Changed" : rewritten ? "Mostly rewritten" : front ? "1 change" : `${n} change${n === 1 ? "" : "s"}`;
    const detail = tooBig ? "since you last read, too long to mark" : front ? "in its front matter" : this.at >= 0 && !this.showing ? `${this.at + 1} of ${n}` : "since you last read";
    const act = (id, text, tip, go) => div().id(id).flex_none().px(narrow ? 4 : 8).py(2).rounded(RADIUS.control).font_medium().text_color(look(t) ? t.foreground : t.accent).cursor_pointer()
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
    return v_flex().id("doc-changes").flex_1().min_w(0).min_h(0).px({ narrow: 16, medium: 24, wide: 32 }[this.view.layout]).py(16).gap(2).text_size(this.view.look().size).overflow_y_scrollbar()
      .children(changeRows(t, this.list(), "read the doc for the rest.", this.view.draft?.acts(t) ?? null));
  }
}

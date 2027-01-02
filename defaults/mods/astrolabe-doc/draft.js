// FORK(astrolabe-doc): Review, the view a person reads their own draft back in
// (docs/fork/draft-review.md). It points out worn phrases and long sentences, pins notes to the
// words they are about and saves them where the draft's agent finds them, lets each change since the
// last read be kept or put back, and reads the draft aloud. The rules are in proof.js.
//
// The notes are a plan's (review.js): kept while they are unsent, shared by two panes on one draft.
// Unlike a plan the text moves under them, so each finds its words again after a change.
import { div } from "gpui-kit";
import { v_flex, h_flex } from "gpui-base";
import { agents, home, window as appWindow, writeTextFile } from "herdr";
import { action, failure, reach } from "astrolabe/actions.js";
import { agentOf, sendRefusal, upFrom } from "./doc.js";
import { NOTES_MAX, NOTE_MAX, visible } from "./plan.js";
import { LONG_WORDS, notesFile, notesMessage, notesText, pointedOut, spoken, withChange } from "./proof.js";
import { Review } from "./review.js";
import { TEXT, RADIUS, lift, liftText, sink } from "astrolabe/tokens.js";

// The nearest notes/inbox from the draft's folder up, stopping at the top of its project or vault.
const FIND_INBOX = 'for d in "$@"; do if [ -d "$d/notes/inbox" ]; then printf "%s" "$d"; exit 0; fi; if [ -e "$d/.git" ] || [ -d "$d/.obsidian" ]; then exit 0; fi; done';
const NAMES_MAX = 9; // notes files saved in one minute
// Reading aloud stops for a moment before the ten minutes one action may take, and goes on.
const BREATH_MS = 8 * 60000;
const HIDDEN_KEY = "draft-hidden"; // what isn't pointed out, for every draft

export class Draft extends Review {
  constructor(view, file) {
    super(view, { dir: "", id: "" }, file);
    this.state = "open"; this.kind = "draft"; this.sha = "";
    this.at = -1; // the place stepped to
    this.over = null; this.found = null; // the drawn text the notes stand in, and what is pointed out in it
    this.saying = null; this.heard = null; // the paragraph being read aloud, and the one Stop left off at
    let hidden = [];
    try { hidden = JSON.parse(localStorage.getItem(HIDDEN_KEY) ?? "[]"); } catch { /* all shown */ }
    this.hidden = new Set(Array.isArray(hidden) ? hidden : []);
    this.save = action({ id: "doc-notes-save", label: "Save notes", doing: "Saving", limit: 30000, stopped: "Nothing was saved.", failed: "Your notes weren't saved. They are still here.", run: (go, tell) => this.saveNotes(go, tell) });
    this.voice = action({ id: "doc-aloud", label: "Read aloud", doing: "Reading", limit: 600000, stopped: "Press Read aloud to go on from there.", failed: "The Mac's voice didn't start.", run: (go, from) => this.speak(go, from) });
    this.restore();
    if (this.pin) this.pin.raw = this.pin.text; // where it was may be elsewhere by now
  }

  start() { /* nothing raised it, so there is no state to ask for */ }
  stop() { this.keep(); this.voice.drop(); }
  draftKey() { return `draft:${this.file}`; }

  // ---- the text moves ----

  // The pane drew a text: each note, and the words picked for the next one, find their place in it.
  follow() {
    const text = this.view.view;
    if (typeof text !== "string" || text === this.over) return;
    this.over = text; this.found = null; this.at = -1;
    const place = (n) => {
      if (!n?.raw) return n;
      const near = n.range?.start ?? 0;
      let at = -1;
      for (let i = text.indexOf(n.raw); i >= 0; i = text.indexOf(n.raw, i + 1)) if (at < 0 || Math.abs(i - near) < Math.abs(at - near)) at = i;
      const { range: _range, gone: _gone, ...rest } = n;
      return at < 0 ? { ...rest, gone: "changed" } : { ...rest, range: { start: at, end: at + n.raw.length } };
    };
    this.notes = this.notes.map(place);
    this.pin = place(this.pin);
  }

  selected(s) {
    super.selected(s);
    if (s?.text && this.pin?.range) this.pin.raw = this.view.view.slice(this.pin.range.start, this.pin.range.end);
  }
  typed() {
    const note = super.typed();
    return note?.quote && this.pin.raw ? { ...note, raw: this.pin.raw } : note;
  }
  // The words kept with an unsent note may have moved while the pane was closed.
  gather() { const moved = super.gather(); if (moved && this.over !== null) { this.over = null; this.follow(); } return moved; }

  tooMuch(notes) {
    if (notes.some((n) => Array.from(n.text).length > NOTE_MAX)) return super.tooMuch(notes);
    return notes.length > NOTES_MAX ? `One file holds up to ${NOTES_MAX} notes. Save these first.` : null;
  }
  jumpTo(note, cx) { this.view.hideChanges(); this.view.jumpTo(note.range.start, "center", cx); }

  // ---- what is pointed out ----

  points() {
    if (!this.found) { const found = pointedOut(this.view.view ?? ""); this.found = found ?? { phrases: [], long: [] }; this.unchecked = !found; }
    return this.found;
  }
  shows(kind) { return !this.hidden.has(kind); }
  toggle(kind) {
    if (!this.hidden.delete(kind)) this.hidden.add(kind);
    this.at = -1;
    try { localStorage.setItem(HIDDEN_KEY, JSON.stringify([...this.hidden])); } catch { /* until the pane closes */ }
  }
  places() {
    const found = this.points();
    return ["phrases", "long"].filter((k) => this.shows(k)).flatMap((k) => found[k]).sort((a, b) => a.start - b.start || b.end - a.end);
  }
  step(by, cx) {
    const n = this.places().length;
    if (!n) return;
    this.at = this.at < 0 ? (by > 0 ? 0 : n - 1) : (this.at + by + n) % n;
    this.view.hideChanges();
    this.view.jumpTo(this.places()[this.at].start, "center", cx);
  }

  mark(text, t) {
    if (this.shows("long")) for (const r of this.points().long) text = text.highlight_range(r.start, r.end, t.ansi5 + "26");
    const at = this.at >= 0 ? this.places()[this.at] : null;
    if (at) text = text.highlight_range(at.start, at.end, t.ansi5 + "59");
    if (this.saying) text = text.highlight_range(this.saying.start, this.saying.end, t.foreground + "1f");
    return super.mark(text, t);
  }

  // ---- keep or put back ----

  // What can be done with change `n` in the list of changes.
  acts(t) {
    const { diff } = this.view.marks;
    if (diff?.read?.text === undefined || this.view.truncated || this.view.dirty) return null;
    const small = (id, label, press) => reach(h_flex().id(id).h(24).px(8).flex_none().items_center().rounded(RADIUS.control).bg(t.raised).text_color(t.foreground)
      .cursor_pointer().hover(lift(t)).active(sink).on_click((_e, cx) => press(cx)), t, id, label, true);
    return (n) => h_flex().id(`doc-change-acts-${n}`).flex_none().gap(8).px(8).pt(4).pb(12).text_size(TEXT.meta).font_medium()
      .child(small(`doc-change-keep-${n}`, "Keep", (cx) => this.keepChange(n, cx)))
      .child(small(`doc-change-back-${n}`, "Put back", (cx) => this.putBack(n, cx)));
  }

  // Counts the change as read; the draft isn't touched.
  keepChange(n, cx) {
    const { marks } = this.view, { read, text } = marks.diff, next = withChange(read.text, text, n, "read");
    if (next === null) return;
    marks.takeAsRead(next, cx);
    this.said("Kept.", (cx) => { if (this.view.marks === marks && marks.diff?.text === text) marks.takeAsRead(read.text, cx); else this.said("The draft changed since, so this can't be undone."); });
    cx.notify();
  }

  // Writes the old words back into the draft, only if it still holds what the list shows.
  putBack(n, cx) {
    const { read, text } = this.view.marks.diff, next = withChange(read.text, text, n, "now");
    if (next === null || this.busy) return;
    this.write(next, text, cx, () => this.said("Put back.", (cx) => this.write(text, next, cx, () => { this.view.status = null; })));
  }

  write(next, was, cx, then) {
    this.busy = true;
    cx.spawn(async (cx) => {
      try { await writeTextFile(this.file, next, was); then(); this.view.load(cx); }
      catch { this.view.status = { level: "error", text: "Not changed: the draft was saved by something else meanwhile. Look at the list again." }; }
      finally { this.busy = false; cx.notify(); }
    });
  }

  said(text, undo = null) { this.view.status = { level: "info", text, ...(undo ? { again: undo, label: "Undo" } : {}) }; }

  // ---- notes ----

  async saveNotes(go, tell) {
    if (this.gather()) throw failure("These notes changed in the other pane on this draft. Read them, then save again.");
    const notes = this.all(), typed = this.input.value(), why = this.tooMuch(notes);
    if (!notes.length) return;
    if (why) throw failure(why);
    const ups = upFrom(this.file, home()), r = await go.exec("sh", ["-c", FIND_INBOX, "doc", ...ups]);
    // A folder this pane named itself, or the draft's own.
    const folder = ups.includes(r.stdout) ? r.stdout : ups[0], date = new Date(), text = notesText(this.file, this.view.text, notes, date);
    go.commit(); // from here it is one write
    let file = null;
    for (let i = 0; i < NAMES_MAX && !file; i++) {
      const name = notesFile(folder, this.file, date, i);
      try { await writeTextFile(name, text, null); file = name; } catch (e) { if (i === NAMES_MAX - 1) throw e; }
    }
    for (const n of notes) this.dropped.add(JSON.stringify([n.quote ?? "", n.text]));
    this.notes = []; this.pin = null; this.view.selection = null;
    if (this.input.value() === typed) this.input.set_value(""); // words typed meanwhile stay
    this.keep();
    const count = notes.length;
    this.said(`Saved ${count} note${count === 1 ? "" : "s"} in ${file.slice(folder.length + 1)}.`);
    if (tell) this.view.deliver(notesMessage(this.file, file, count), go.cx);
  }

  // ---- read aloud ----

  // From the words picked, else where Stop left off, else the top of what is on screen.
  aloud(cx) { this.voice.start(cx, this.pin?.range?.start ?? this.heard ?? this.view.top?.offset ?? 0); }

  async speak(go, from) {
    const began = Date.now();
    let text = this.view.view, list = spoken(text), i = list.findIndex((p) => p.end > from);
    try {
      for (; i >= 0 && i < list.length; i++) {
        go.check();
        if (this.view.view !== text) { // the draft changed: go on at the same words
          const { say, start } = list[i];
          text = this.view.view; list = spoken(text);
          const same = list.findIndex((p) => p.say === say);
          i = same >= 0 ? same : list.findIndex((p) => p.end > start);
          if (i < 0) break;
        }
        this.heard = list[i].start;
        if (Date.now() - began > BREATH_MS) { const at = this.heard; go.cx.timer.after(50, (cx) => { if (this.view.draft === this) this.voice.start(cx, at); }); return; }
        this.saying = list[i];
        if (!this.view.listsChanges()) this.view.jumpTo(this.saying.start, "center", go.cx);
        go.cx.notify();
        await go.must("say", ["-f", "-"], { stdin: visible(list[i].say) }, "The Mac's voice didn't start.");
      }
      this.heard = null;
    } finally { this.saying = null; go.cx.notify(); }
  }

  // ---- drawing ----

  strip(t) {
    const narrow = this.view.layout === "narrow", found = this.points(), n = this.places().length;
    const kind = (key, name, short, color, tip) => {
      const on = this.shows(key), id = `doc-draft-${key}`, label = h_flex().gap(6).items_center().child(div().size(6).flex_none().rounded(RADIUS.pill).bg(on ? color : t.dim)).child(`${narrow ? short : name} ${found[key].length}`);
      return reach(h_flex().id(id).h(24).flex_none().px(8).items_center().rounded(RADIUS.control).cursor_pointer().tooltip(`${tip}. Press to ${on ? "hide" : "show"} them`)
        .text_color(on ? t.foreground : t.muted).when(on, (el) => el.bg(t.selected)).hover(liftText(t)).active(sink).on_click((_e, cx) => { this.toggle(key); cx.notify(); }), t, id, label, true);
    };
    const act = (id, text, tip, go) => div().id(id).flex_none().px(narrow ? 4 : 8).py(2).rounded(RADIUS.control).text_color(t.foreground).cursor_pointer()
      .tooltip(tip).hover(liftText(t)).active(sink).on_click((_e, cx) => go(cx)).child(text);
    const row = h_flex().id("doc-draft").h(36).flex_none().px(narrow ? 8 : 12).gap(narrow ? 2 : 4).items_center().text_size(TEXT.meta).font_medium().border_b(1).border_color(t.border);
    if (this.unchecked) row.child(div().px(8).font_normal().text_color(t.dim).child("Too long to check"));
    else row.child(kind("phrases", "Stock phrases", "Stock", t.ansi1, "Wording readers have seen too often"))
      .child(kind("long", "Long sentences", "Long", t.ansi5, `Sentences of more than ${LONG_WORDS} words`));
    return row
      .when(n > 0, (el) => el.child(act("doc-draft-prev", "↑", "The one before", (cx) => this.step(-1, cx))).child(act("doc-draft-next", "↓", "The next one", (cx) => this.step(1, cx))))
      .when(this.at >= 0 && !narrow, (el) => el.child(div().flex_none().font_normal().text_color(t.dim).child(`${this.at + 1} of ${n}`)))
      .child(div().flex_1())
      .when(appWindow()?.platform === "macos", (el) => el.child(this.voice.button(t, { small: true, press: (cx) => this.aloud(cx) })));
  }

  // The notes, the box, and the buttons that save them.
  foot(t) {
    const narrow = this.view.layout === "narrow", n = this.all().length, off = !n && !this.save.busy();
    const agent = agentOf(agents(), this.view.agent), refusal = sendRefusal(agent), tell = Boolean(agent) && !refusal;
    const count = n ? `${n} note${n === 1 ? "" : "s"}` : "notes";
    const buttons = h_flex().gap(8).items_center()
      .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(agent && refusal ? refusal : ""))
      .when(tell && !this.save.busy(), (el) => el.child(this.view.button(t, "doc-notes-only", `Save ${count}`, false, !off, (cx) => this.save.start(cx, false))))
      .child(this.save.button(t, { primary: true, label: tell ? `Save and tell ${agent.name}` : `Save ${count}`, off, press: (cx) => this.save.start(cx, tell) }));
    const says = this.save.line(t) ?? this.voice.line(t);
    return v_flex().id("doc-draft-foot").flex_none().gap(8).border_t(1).border_color(t.border)
      .when(narrow, (b) => b.pt(12).px(12).pb(12)).when(!narrow, (b) => b.pt(12).mx(32).mb(16))
      .when(says !== null, (el) => el.child(says))
      .when(this.notes.length > 0, (el) => el.child(this.noteList(t, true)))
      .children(this.noteBox(t, "draft"))
      .child(buttons);
  }
}

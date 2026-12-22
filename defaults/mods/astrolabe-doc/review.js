// FORK(astrolabe-doc): the Doc pane on a review item (CAM-3220, docs/fork/review-items.md): the
// strip that says where the item stands, notes pinned to quotes, and one answer that carries them.
//
// The pane draws the text `reviewFile` read and answers with the hash of those same bytes, so an
// answer never lands on text the person didn't see. The text is read once and then holds still: a
// file that changes under it makes the item `superseded`, and the strip says so.
import { div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { reviewItems, reviewFile, reviewAnswer, terminals } from "herdr";
import { answerFields, canAnswer, reviewStrip, isWaiting, visible, NOTES_MAX, NOTE_MAX } from "./plan.js";
import { TEXT, RADIUS, STATE, brighten, liftText, sink, dim, dimMore } from "./tokens.js";

// How often the item's state is read: as often as Needs you reads it.
const POLL_MS = 4000;
// Nothing more happens to an item in one of these.
const OVER = new Set(["delivered", "closed", "gone"]);

// Two notes with the same words on the same quote are one.
const noteKey = (n) => JSON.stringify([n.quote ?? "", n.text]);

export class Review {
  // `view` is the Doc pane, `item` reviewItemOf's { dir, id }, `file` the tab that shows it.
  constructor(view, item, file) {
    Object.assign(this, { view, dir: item.dir, id: item.id, file });
    this.state = null; this.kind = "plan"; this.raisedMs = null; // unread until the first poll
    this.text = null; this.sha = null; this.cut = false;
    this.notes = []; this.pin = null; this.wrote = ""; this.saved = new Set(); this.dropped = new Set(); this.sent = 0; this.busy = false; this.reads = 0;
    this.input = InputState.new({ placeholder: "Add a note" });
    this.input.on("submit", (_e, cx) => this.add(cx));
    this.input.on("change", (_e, cx) => cx.notify()); // the buttons count what is typed
  }

  holds(file) { return file === this.file; }
  // What another pane needs to open the same item.
  props() { return { review_dir: this.dir, review_id: this.id }; }

  start(cx) {
    this.poll(cx);
    cx.timer.every(POLL_MS, (cx) => this.poll(cx));
  }

  poll(cx) {
    if (this.busy || this.polling || OVER.has(this.state)) return;
    this.polling = true;
    const read = ++this.reads;
    cx.spawn(async (cx) => {
      try {
        const scan = await reviewItems(this.dir, isWaiting(terminals(), this.dir));
        // An answer written meanwhile knows better than a read that began before it.
        if (read === this.reads) this.took(scan, cx);
      } catch { /* the last state stays; the next poll asks again */ }
      finally { this.polling = false; }
    });
  }

  took(scan, cx) {
    if (!Array.isArray(scan?.rows)) return;
    const row = scan.rows.find((r) => r?.folder === this.id);
    if (!row && scan.more) return; // past the reader's cap: not known to be gone
    // The session removes an item's folder once it has the answer and raised the next one.
    const state = row ? row.state : this.state === "answered" ? "delivered" : "gone";
    const minutes = this.minutes();
    const before = this.state;
    this.state = state;
    if (row?.kind) this.kind = row.kind;
    if (Number.isFinite(row?.raisedMs)) this.raisedMs = row.raisedMs;
    const notes = this.text !== null && this.gather();
    if (notes || state !== before || minutes !== this.shownMinutes) cx.notify();
  }

  minutes() { return this.raisedMs ? Math.max(0, Math.floor((Date.now() - this.raisedMs) / 60000)) : 0; }

  // The item's text, read once: { text } to draw, or a throw saying why not.
  async read() {
    if (this.text !== null) return this.text;
    return this.reading ??= this.readOnce().finally(() => { this.reading = null; });
  }

  async readOnce() {
    const { text, sha } = await reviewFile(this.dir, this.id);
    this.text = text; this.sha = sha;
    this.restore();
    return text;
  }

  // ---- notes ----

  // Unsent notes outlive the pane, kept under the hash of the text they quote. Two panes on one
  // item share them: what one adds, removes or sends shows in the other.
  draftKey() { return `review:${this.dir}:${this.id}:${this.sha}`; }
  draft() {
    let d = null;
    try { d = JSON.parse(localStorage.getItem(this.draftKey()) ?? "null"); } catch { return null; } // one that doesn't read says nothing
    const pin = typeof d?.pin?.text === "string" ? { text: d.pin.text, range: Number.isInteger(d.pin.range?.start) && Number.isInteger(d.pin.range?.end) ? d.pin.range : null } : null;
    return { pin, notes: (Array.isArray(d?.notes) ? d.notes : []).filter((n) => typeof n?.text === "string"), typed: typeof d?.typed === "string" ? d.typed : "" };
  }
  // Takes in what another pane added or took out since this one last looked; whether it did.
  gather() {
    const d = this.draft(), kept = d?.notes;
    if (!kept) return false;
    // The words both panes had in the box were added, sent or cleared there.
    const used = Boolean(this.wrote) && !d.typed && this.input.value() === this.wrote;
    if (used) { this.wrote = ""; this.pin = null; this.input.set_value(""); }
    const there = new Set(kept.map(noteKey)), had = new Set(this.notes.map(noteKey));
    const still = this.notes.filter((n) => there.has(noteKey(n)) || !this.saved.has(noteKey(n)));
    const more = kept.filter((n) => !had.has(noteKey(n)) && !this.dropped.has(noteKey(n)));
    const moved = more.length > 0 || still.length < this.notes.length;
    if (moved) this.notes = [...still, ...more];
    this.saved = there;
    return moved || used;
  }
  restore() {
    this.gather();
    const d = this.draft();
    this.wrote = d?.typed ?? "";
    if (this.wrote) { this.input.set_value(this.wrote); this.pin = d.pin; }
  }
  keep() {
    if (this.sha === null) return;
    this.gather();
    // Words another pane left in its box stay, unless this one has its own.
    const mine = this.input.value(), d = this.draft(), kept = d?.typed ?? "";
    const typed = mine.trim() || kept === this.wrote ? mine : kept;
    if (typed === mine) this.wrote = mine;
    try {
      if (this.notes.length || typed.trim()) localStorage.setItem(this.draftKey(), JSON.stringify({ notes: this.notes, typed, pin: !typed.trim() ? null : typed === mine ? this.pin : d.pin }));
      else localStorage.removeItem(this.draftKey());
      this.saved = new Set(this.notes.map(noteKey)); this.dropped.clear();
    } catch { /* storage is a convenience */ }
  }

  // The words the next note goes on: the last ones highlighted. Any press outside the text, the
  // note box's too, clears the highlight itself, so they are held here until the note is added.
  // A place in the Source view isn't the same place in Read, so only the words count from there.
  selected(s) { if (s?.text) this.pin = { text: s.text, range: this.view.mode === "Source" ? null : s.range ?? null }; }
  unpin(cx) { this.pin = null; this.view.selection = null; cx.notify(); }

  // What is in the box as a note, on the pinned words if there are any; null when empty.
  typed() {
    const text = visible(this.input.value()).trim();
    if (!text) return null;
    const s = this.pin;
    const quote = s?.text ? visible(s.text).trim() : "";
    return quote ? { quote, text, ...(s.range ? { range: { start: s.range.start, end: s.range.end } } : {}) } : { text };
  }

  // Everything an answer would carry: a note still in the box counts, so it is never left behind.
  all() { const typed = this.typed(); return typed ? [...this.notes, typed] : this.notes; }

  tell(level, text, cx) { this.view.status = { level, text }; cx.notify(); }

  // Why these notes can't go in one answer, or null. Nothing is cut or dropped without saying so.
  tooMuch(notes) {
    if (notes.some((n) => Array.from(n.text).length > NOTE_MAX)) return `A note holds up to ${NOTE_MAX} characters. Split this one in two.`;
    if (notes.length > NOTES_MAX) return `An answer carries up to ${NOTES_MAX} notes. Remove one first.`;
    if ((answerFields("feedback", notes).notes ?? []).length < notes.length) return "These notes are too long for one answer. Shorten or remove some.";
    return null;
  }

  add(cx) {
    const note = this.typed();
    if (!note || this.busy || !canAnswer(this.state)) return;
    const why = this.tooMuch([...this.notes, note]);
    if (why) { this.tell("error", why, cx); return; }
    this.dropped.delete(noteKey(note));
    this.notes = [...this.notes, note];
    this.input.set_value("");
    this.pin = null; this.view.selection = null; this.view.status = null;
    this.keep();
    cx.notify();
  }

  remove(i, cx) {
    if (this.busy) return;
    this.dropped.add(noteKey(this.notes[i]));
    this.notes = this.notes.filter((_n, k) => k !== i);
    this.keep();
    cx.notify();
  }

  // ---- the answer ----

  answer(choice, cx) {
    if (this.busy || this.sha === null || this.cut || !canAnswer(this.state)) return;
    if (choice !== "resume" && this.gather()) { this.tell("error", "These notes changed in the other pane on this item. Read them, then send again.", cx); return; }
    const notes = choice === "resume" ? [] : this.all(), typed = this.input.value();
    const why = this.tooMuch(notes);
    if (why) { this.tell("error", why, cx); return; }
    const fields = choice === "resume" ? { choice } : answerFields(choice === "approve" && notes.length ? "approve_notes" : choice, notes);
    this.busy = true;
    this.reads++; // a poll on its way read the item before this answer
    this.view.status = null;
    cx.notify();
    cx.spawn(async (cx) => {
      try {
        await reviewAnswer(this.dir, this.id, "response", fields, { waiting: isWaiting(terminals(), this.dir), sha: this.sha });
        this.state = "answered"; this.choice = choice; this.sent = notes.length;
        for (const n of notes) this.dropped.add(noteKey(n));
        this.notes = []; this.pin = null; this.view.selection = null;
        if (this.input.value() === typed) this.input.set_value(""); // words typed while it was sent stay
        this.keep();
      } catch (e) {
        this.view.status = { level: "error", text: `Not sent: ${visible(String(e?.message ?? e)).slice(0, 200)}. Your notes are still here.` };
      } finally {
        this.busy = false;
        this.poll(cx);
        cx.notify();
      }
    });
  }

  // ---- drawing ----

  // Marks the words each note is pinned to, and the next one's, and goes to the ones just asked for.
  mark(text, t) {
    if (this.view.mode === "Source") return text;
    if (this.pin?.range && !this.view.selection) text = text.highlight_range(this.pin.range.start, this.pin.range.end, t.accent + "40");
    for (const n of this.notes) if (Number.isInteger(n.range?.start) && Number.isInteger(n.range?.end)) text = text.highlight_range(n.range.start, n.range.end, t.accent + "30");
    return this.jump ? text.scroll_to_offset(this.jump.offset, "center", this.jump.request) : text;
  }

  jumpTo(note, cx) {
    this.view.setMode("Read", cx);
    this.jump = { offset: note.range.start, request: (this.jump?.request ?? 0) + 1 };
    cx.notify();
  }

  strip(t) {
    this.shownMinutes = this.minutes();
    const s = reviewStrip(this.state, { minutes: this.shownMinutes, notes: this.sent, choice: this.choice });
    if (!s) return null;
    const color = { wait: t.accent, sent: t.done, ended: t.dim }[s.level];
    return h_flex().id("doc-review").h(32).flex_none().px(this.view.layout === "narrow" ? 12 : 16).gap(8).items_center().text_size(TEXT.meta)
      .bg(s.level === "ended" ? t.surface : color + "1f")
      .child(div().size(6).flex_none().rounded(RADIUS.pill).bg(color))
      .child(div().flex_none().font_medium().text_color(t.foreground).child(s.title))
      .when(Boolean(s.detail), (el) => el.child(div().flex_1().min_w(0).truncate().text_color(t.muted).tooltip(s.detail).child(s.detail)));
  }

  noteRow(t, n, i, open) {
    return h_flex().id(`doc-note-${i}`).flex_none().min_w(0).py(2).gap(8).items_center().text_size(TEXT.meta)
      .child(h_flex().size(16).flex_none().items_center().justify_center().rounded(RADIUS.pill).bg(t.accent).text_color(t.accent_foreground ?? t.background).font_semibold().child(String(i + 1)))
      .when(Boolean(n.quote), (el) => el.child(div().id(`doc-note-quote-${i}`).max_w("40%").min_w(0).flex_shrink(1).truncate().text_color(t.dim).tooltip(n.quote)
        .when(Number.isInteger(n.range?.start), (q) => q.cursor_pointer().hover(brighten(t)).active(dimMore).on_click((_e, cx) => this.jumpTo(n, cx)))
        .child(`“${n.quote.replace(/\s+/g, " ")}”`)))
      .child(div().flex_1().min_w(0).truncate().text_color(t.foreground).tooltip(n.text).child(n.text))
      .when(open, (el) => el.child(div().id(`doc-note-drop-${i}`).flex_none().px(4).rounded(RADIUS.control).text_color(t.dim).cursor_pointer().tooltip("Remove this note")
        .hover(liftText(t)).active(sink).on_click((_e, cx) => this.remove(i, cx)).child("✕")));
  }

  noteList(t, open, notes = this.notes) {
    return v_flex().id("doc-notes").flex_none().max_h(this.view.layout === "narrow" ? 84 : 132).overflow_y_scrollbar()
      .children(notes.map((n, i) => this.noteRow(t, n, i, open)));
  }

  // The one gold button: what lets Claude go on.
  go(t, text, enabled, onClick) {
    return h_flex().id("doc-review-go").h(32).px(14).flex_none().items_center().justify_center().rounded(RADIUS.control).text_size(TEXT.body).font_medium()
      .bg(t.accent).text_color(t.accent_foreground ?? t.background)
      .when(!enabled, (el) => el.opacity(STATE.disabled))
      .when(enabled, (el) => el.cursor_pointer().hover(dim).active(dimMore).on_click((_e, cx) => onClick(cx)))
      .child(text);
  }

  // The notes, the box and the answer buttons while the item is open. After that, only notes that
  // never went, to copy out; null when there is nothing to say.
  foot(t) {
    const narrow = this.view.layout === "narrow";
    const box = (el) => v_flex().id("doc-review-foot").flex_none().gap(8).border_t(1).border_color(t.border)
      .when(narrow, (b) => b.pt(12).px(12).pb(12)).when(!narrow, (b) => b.pt(12).mx(32).mb(16)).children(el);
    const say = (text) => div().text_size(TEXT.meta).text_color(t.dim).child(text);
    if (!canAnswer(this.state)) {
      const left = this.all(); // the item was answered elsewhere, or ended first
      if (this.state === null || !left.length) return null;
      const copy = (cx) => { cx.write_to_clipboard(left.map((n) => (n.quote ? `> ${n.quote.replace(/\s+/g, " ")}\n\n${n.text}` : n.text)).join("\n\n")); this.tell("info", "Your notes are on the clipboard.", cx); };
      return box([this.noteList(t, false, left), h_flex().gap(12).items_center().child(div().flex_1().min_w(0).child(say("These notes were not sent."))).child(this.view.button(t, "doc-notes-copy", "Copy notes", false, true, copy))]);
    }
    if (this.cut) return box([say("This is too long to show whole, so it can't be answered here. Answer in Claude's terminal.")]);
    const ready = !this.busy && this.sha !== null;
    if (this.kind === "handoff") return box([h_flex().child(div().flex_1()).child(this.go(t, this.busy ? "Sending…" : "Resume", ready, (cx) => this.answer("resume", cx)))]);
    const n = this.all().length, plan = this.kind === "plan";
    const quote = this.pin ? visible(this.pin.text).replace(/\s+/g, " ").trim() : "";
    const approve = this.go(t, this.busy ? "Sending…" : n ? `Approve with ${n} note${n === 1 ? "" : "s"}` : "Approve", ready, (cx) => this.answer("approve", cx));
    // With no note, a plan can still be turned down: Claude keeps planning. Anything else needs a word on why.
    const back = this.view.button(t, "doc-review-back", n || !plan ? "Send feedback" : "Keep planning", false, ready && (n > 0 || plan), (cx) => this.answer("feedback", cx));
    return box([
      ...(this.notes.length ? [this.noteList(t, true)] : []),
      h_flex().gap(4).items_center().child(say(quote ? `Note on “${quote.slice(0, 60)}${quote.length > 60 ? "…" : ""}”` : `Note on the whole ${plan ? "plan" : "document"} · select text to pin it`).id("doc-note-on").min_w(0).truncate())
        .when(Boolean(quote), (el) => el.child(div().id("doc-note-unpin").flex_none().px(4).rounded(RADIUS.control).text_size(TEXT.meta).text_color(t.dim).cursor_pointer().tooltip("Note on the whole text instead")
          .hover(liftText(t)).active(sink).on_click((_e, cx) => this.unpin(cx)).child("✕"))),
      h_flex().h(36).pl(10).pr(4).gap(8).items_center().rounded(RADIUS.card).border_1().border_color(t.input).bg(t.surface)
        .child(Input.new(this.input).flex_1().text_size(TEXT.body).text_color(t.foreground))
        .when(this.typed() !== null, (el) => el.child(div().id("doc-note-add").flex_none().px(8).py(4).rounded(RADIUS.control).text_size(TEXT.meta).text_color(t.accent).cursor_pointer()
          .tooltip("Enter").hover(liftText(t)).active(sink).on_click((_e, cx) => this.add(cx)).child("Add note"))),
      h_flex().gap(8).items_center()
        .when(narrow, (el) => el.child(back.flex_1().justify_center()).child(approve.flex_1()))
        .when(!narrow, (el) => el.child(div().flex_1()).child(back).child(approve)),
    ]);
  }
}

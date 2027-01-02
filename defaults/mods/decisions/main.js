// FORK(decisions): the decisions pane. Shows a cadence:ask-questions slate as cards inside
// Herdr, in place of the browser dashboard: pick options (one or many), compare candidates,
// type answers and notes, review, and send them all at once.
//
// Opened beside Claude's terminal by the skill's serve-decisions.py:
//   herdr-app do pane.split '{"direction":"right","mod":"decisions","props":{"dir":"<slate folder>"}}'
// It reads <dir>/slate.json. Send writes <dir>/response.json, the same file the dashboard's
// server writes; the script sees it, appends the ledger line and closes the pane.
// "Close without sending", closing the pane, or a slate the pane can't show writes (on a slate folder)
// <dir>/closed.json instead. Both carry props().run, the script's per-run nonce, so a
// pane left over from an earlier run can never answer this one. Keys (when no field has the
// keyboard): a-h pick, t Tie on a compare card, n or right next, p or left back, s skip, r take the recommended
// options on the review page. Send has no key, so a stray letter never sends.
//
// A card's context and the slate's intro are Markdown (card-text.js): the first paragraph is
// the card's lead, ```mermaid blocks are drawn by the app (`mermaidSvg`, as in the Doc pane),
// and `>` quotes fold into one row the person opens.
//
// A compare card shows its candidates as Markdown, side by side when the pane is wide and one
// at a time (tabs) when it is narrow, each scrolling on its own under its label, with chips for
// its headings and its length. "Show source" puts the raw text back, for when the source is what's
// judged. One verdict row picks a candidate or Tie (key t); Other stays a quiet link by the notes.
//
// FORK(review-items): opened on a review item instead (props review_dir and review_id, from Needs
// you or the Asks panel, docs/fork/review-items.md), it reads the item's slate.json with reviewFile
// and answers with reviewAnswer: Send writes `{ choice: "answer", slate }` bound to the hash it drew,
// and "Close without sending" closes the item. Closing the pane, or a slate it can't show, leaves the
// item open in Needs you.
import { View, div } from "gpui-kit";
import { v_flex, h_flex, InputState, Input, TextareaState, Textarea, TextView } from "gpui-base";
import { props, readTextFile, writeTextFile, reviewFile, reviewAnswer, nextCommand, theme, settings, mermaidSvg, run } from "herdr";
import { TEXT, RADIUS, STATE, reaches, lift, liftText, sink, dim, dimMore } from "astrolabe/tokens.js";
import { Slate, parseSlate, parseDir, reviewItemOf, clean, OTHER_ID, OTHER_LABEL, TIE_ID } from "./slate.js";
import { cardParts, quotePreview, mermaidBlocks, forView, linkRefs, openableLink, svgDataUrl, diagramColors, outline, headingsAsBold, MAX_DIAGRAMS } from "./card-text.js";

const LETTERS = "abcdefgh";
// The color API takes only theme colors and #rgb/#rrggbb/#rrggbbaa literals, not CSS keywords.
const CLEAR = "#00000000";
const RUN = /^[A-Za-z0-9_-]{1,64}$/;
// Compare cards: side by side from this body width (px) up; each candidate box scrolls at this height.
const WIDE = 620;
const CANDIDATE_H = 340;
// A drawing's key is its colors (JSON, so no raw newline), a newline, then its mermaid source.
const sourceOf = (key) => key.slice(key.indexOf("\n") + 1);

export default class Decisions extends View {
  init(_props, cx) {
    this.handle = cx.focus_handle();
    this.typing = 0;
    this.slate = null;
    this.error = null;
    this.saving = false;
    // Drawn diagrams by theme colors + source; the quotes the person opened, by card and place.
    this.diagrams = new Map();
    // Card moves so far: a drawer stop from before the latest move doesn't stop its retry.
    this.moves = 0;
    this.openQuotes = new Set();
    // Compare cards: the body's width (side by side when wide), and per card: "tabs" when the
    // person picked one at a time, the tab shown, and whether the raw source shows.
    this.wide = null; // not measured yet: one at a time
    this.oneAtATime = new Set();
    this.tab = new Map();
    this.source = new Set();
    const raw = props()?.dir;
    // FORK(review-items): a review item's slate. Its run is the item's, which the app checks itself.
    this.item = reviewItemOf(props());
    if (this.item?.bad) {
      this.item = null;
      this.dir = null;
      this.run = null;
      this.phase = "error";
      this.error = "This pane was opened on a review item it can't read.";
    } else if (this.item) {
      this.dir = `${this.item.dir}/${this.item.id}`;
      // A stand-in so the run checks pass: never written, the app stamps the item's own run.
      this.run = "item";
      // The draft key gets the file's hash once it is read: picks never fill in another version.
      this.draftKey = null;
      this.phase = "loading";
    } else {
      this.run = typeof props()?.run === "string" && RUN.test(props().run) ? props().run : null;
      // A draft belongs to one run, so picks made on an earlier slate never fill in a new one.
      this.draftKey = `draft:${raw}:${this.run ?? ""}`;
      this.dir = parseDir(raw);
      // No folder: an empty pane that says how one opens. A folder that isn't a slate folder
      // (an absolute path ending in .claude/decisions/<slug>) is refused before any read.
      this.phase = raw === undefined || raw === null ? "empty" : this.dir === null || this.run === null ? "error" : "loading";
      if (this.phase === "error")
        this.error = this.dir === null
          ? "This pane was opened on a folder that isn't a slate folder."
          : "This pane was opened without a run id, so it can't send answers. Ask Claude to open the slate again.";
    }

    // One field of each kind, reused across cards: a page change loads that card's text into it.
    this.notes = InputState.new({ placeholder: "Anything Claude should know about this pick" });
    this.answer = TextareaState.new({ placeholder: "Type your answer", rows: 4 });
    this.answer.set_auto_grow(3, 12);
    this.extra = TextareaState.new({ placeholder: "Anything else, about the slate as a whole", rows: 3 });
    this.extra.set_auto_grow(2, 10);
    for (const [field, write] of [
      [this.notes, (s, d, v) => s.setNotes(d, v)],
      [this.answer, (s, d, v) => s.setResponse(d, v)],
      [this.extra, (s, _d, v) => s.setSlateNotes(v)],
    ]) {
      field.on("change", (_e, cx) => {
        const s = this.slate;
        if (!s || this.loadingFields) return;
        // While the answers are being saved, an edit would miss the write: put the saved text back.
        if (this.saving) { this.loadFields(); cx.notify(); return; }
        const d = s.card();
        if (field !== this.extra && !d) return;
        write(s, d, field.value());
        this.saveDraft();
        cx.notify();
      });
      field.on("focus", (_e, cx) => { this.typing++; cx.notify(); });
      field.on("blur", (_e, cx) => { this.typing = Math.max(0, this.typing - 1); cx.notify(); });
    }

    if (this.phase === "loading") cx.spawn(async (cx) => { await this.load(cx); cx.notify(); });
    // A theme change re-renders without a cx to draw with: this checks for diagrams the new
    // colors lack (a lookup, no redraw) and draws them.
    cx.timer.every(1000, (cx) => {
      if (this.phase !== "open" || this.drawing) return;
      const key = this.diagramKey();
      if (key !== this.stoppedKey && this.wantedDiagram(key) != null) this.drawDiagrams(cx);
    });
    // "focusable" in mod.json: pane.go lands here and sends "focus".
    cx.spawn(async (cx) => {
      for (;;) {
        const c = await nextCommand();
        if (c === "focus") this.handle.focus();
        cx.notify();
      }
    });
  }

  async load(cx) {
    if (this.item) return this.loadItem(cx);
    try {
      const [spec, sent] = await Promise.all([readTextFile(`${this.dir}/slate.json`), readTextFile(`${this.dir}/response.json`)]);
      if (this.closing) return;
      if (spec === null) return this.fail("There's no slate.json in this pane's folder.", cx);
      let json;
      try { json = JSON.parse(spec); } catch { return this.fail("slate.json isn't valid JSON.", cx); }
      const parsed = parseSlate(json);
      if (!parsed.ok) return this.fail(`The slate can't be shown: ${parsed.error}.`, cx);
      this.slate = new Slate(parsed.spec, this.dir);
      // Only this run's answer counts as sent; the script moves an older one aside.
      let sentRun;
      try { sentRun = sent === null ? undefined : JSON.parse(sent)?.run; } catch { sentRun = undefined; }
      if (sent !== null && this.run !== null && sentRun === this.run) { this.phase = "sent"; return; }
      try { this.slate.restore(JSON.parse(localStorage.getItem(this.draftKey) ?? "null")); } catch { /* no draft */ }
      this.phase = "open";
      this.loadFields();
      this.drawDiagrams(cx);
    } catch (err) {
      this.fail(`The slate couldn't be read: ${err?.message ?? err}.`, cx);
    }
  }

  /** A review item: the slate is the item's file, read with its hash, so Send is bound to what was drawn. */
  async loadItem(cx) {
    try {
      const f = await reviewFile(this.item.dir, this.item.id);
      if (this.closing) return;
      let json;
      try { json = JSON.parse(f.text); } catch { return this.fail("The item's slate isn't valid JSON.", cx); }
      const parsed = parseSlate(json);
      if (!parsed.ok) return this.fail(`The slate can't be shown: ${parsed.error}.`, cx);
      this.sha = f.sha;
      this.draftKey = `draft:review:${this.dir}:${f.sha}`;
      this.slate = new Slate(parsed.spec, this.dir);
      try { this.slate.restore(JSON.parse(localStorage.getItem(this.draftKey) ?? "null")); } catch { /* no draft */ }
      this.phase = "open";
      this.loadFields();
      this.drawDiagrams(cx);
    } catch (err) {
      this.fail(`The slate couldn't be read: ${err?.message ?? err}.`, cx);
    }
  }

  fail(message, cx) {
    if (this.closing) return; // the pane is going away; close() has already written its marker
    this.phase = "error";
    this.error = clean(message, 400);
    // A review item stays open in Needs you; the session can raise a new one.
    if (this.item) return;
    // Tell the waiting script, so it opens the browser instead of waiting out its timeout.
    this.mark({ error: this.error }, cx);
  }

  /**
   * Writes closed.json once: create-only, so it never replaces a marker or a response. True when
   * it is written (now or before); false when the write failed, so the caller can say so and
   * the next attempt tries again. A failure can be an older run's closed.json the script has not
   * moved aside yet, so it retries once a second later, unless the pane is closing (`retry`
   * false): teardown gives unfinished work only a moment. `cx` is the calling callback's own.
   */
  async mark(extra, cx, retry = true) {
    if (this.marked) return true;
    if (this.dir === null || this.run === null) return false;
    // FORK(review-items): only the person's "Close without sending" closes an item.
    if (this.item) {
      if (extra?.reason !== "closed without sending") return false;
      try {
        await reviewAnswer(this.item.dir, this.item.id, "closed", { reason: "dismissed" }, { waiting: this.item.waiting });
        this.marked = true;
        return true;
      } catch { return false; }
    }
    const text = `${JSON.stringify({ run: this.run, closedAt: new Date().toISOString(), ...extra })}\n`;
    for (const wait of retry ? [0, 1000] : [0]) {
      if (wait) await new Promise((done) => cx.timer.after(wait, done));
      try {
        await writeTextFile(`${this.dir}/closed.json`, text, null);
        this.marked = true;
        return true;
      } catch { /* retried once below */ }
    }
    return false;
  }

  /** The pane is going away (its header's close, pane.close): unsent, it counts as closed. */
  async close(cx) {
    if (this.phase !== "open" && this.phase !== "loading") return;
    this.closing = true;
    // FORK(review-items): the item stays open in Needs you, to answer later.
    if (this.item) return;
    // Mid-send: the send's outcome decides. Saved, it needs no marker; failed, send() writes it.
    if (!this.saving) await this.mark({ reason: "pane closed" }, cx, false);
  }

  saveDraft() {
    try { localStorage.setItem(this.draftKey, JSON.stringify(this.slate.draft())); } catch { /* storage is a convenience */ }
  }

  /** Puts the shown card's text into the reused fields, without counting it as an edit. */
  loadFields() {
    const s = this.slate, d = s?.card();
    this.loadingFields = true;
    try {
      if (d) {
        const p = s.pick(d.id);
        this.notes.set_value(p.notes);
        this.answer.set_value(p.response);
      }
      this.extra.set_value(s?.notes ?? "");
    } finally { this.loadingFields = false; }
  }

  move(fn, cx) {
    if (!this.slate || this.phase !== "open" || this.saving) return;
    fn(this.slate);
    this.loadFields();
    this.saveDraft();
    this.handle.focus();
    this.stoppedKey = null;
    // A drawing still on its way for the old card must not stop this card's retry.
    this.moves++;
    if (cx) this.drawDiagrams(cx);
    cx?.notify();
  }

  act(fn, cx) {
    if (!this.slate || this.phase !== "open" || this.saving) return;
    fn(this.slate);
    this.saveDraft();
    cx?.notify();
  }

  async send(cx) {
    const s = this.slate;
    if (!s || this.phase !== "open" || this.saving || this.run === null) return;
    this.saving = true;
    this.error = null;
    cx.notify();
    try {
      // null: only create it. A response.json already there is never replaced.
      if (this.item) await reviewAnswer(this.item.dir, this.item.id, "response", { choice: "answer", slate: s.response() }, { waiting: this.item.waiting, sha: this.sha });
      else await writeTextFile(`${this.dir}/response.json`, `${JSON.stringify({ ...s.response(), run: this.run }, null, 2)}\n`, null);
      this.phase = "sent";
      try { localStorage.removeItem(this.draftKey); } catch { /* storage is a convenience */ }
    } catch (err) {
      this.error = clean(`Couldn't save your answers: ${err?.message ?? err}. Nothing was sent.`, 400);
      // The pane closed while this was saving: nobody sees the error, so tell the script instead.
      if (this.closing) await this.mark({ reason: "pane closed" }, cx, false);
    } finally {
      this.saving = false;
      cx.notify();
    }
  }

  async setAside(cx) {
    if (!this.slate || this.phase !== "open" || this.saving) return;
    this.saving = true;
    cx.notify();
    this.error = null;
    try {
      if (await this.mark({ reason: "closed without sending" }, cx)) this.phase = "closed";
      else this.error = "Couldn't tell Claude you closed this slate. Try again, or close the pane.";
    } finally {
      this.saving = false;
      cx.notify();
    }
  }

  key(e, cx) {
    if (this.typing > 0 || this.phase !== "open" || e.modifiers?.control || e.modifiers?.platform || e.modifiers?.alt) return;
    const s = this.slate, d = s.card(), k = e.key;
    if (k === "n" || k === "right") this.move((s) => s.go(1), cx);
    else if (k === "p" || k === "left") this.move((s) => s.go(-1), cx);
    else if (k === "s" && d) this.act((s) => s.skip(d), cx);
    else if (k === "r" && s.onReview) this.takeRecommended(cx);
    else if (k === "t" && d?.type === "compare") this.act((s) => s.choose(d, TIE_ID), cx);
    else if (d && d.type !== "text" && LETTERS.includes(k) && k.length === 1) {
      const ids = [...d.options.map((o) => o.id), OTHER_ID];
      const id = ids[LETTERS.indexOf(k)];
      if (id === undefined) return;
      this.pickCandidate(d, id, cx);
    } else return;
    cx.stop_propagation();
  }

  // The shown card's diagram sources, once each: the intro on the first card, the context, and a
  // compare card's candidates. Each text is read on its own, as each is drawn on its own, so an
  // unclosed fence in one never pairs with a fence in the next.
  shownBlocks() {
    const s = this.slate, d = s?.onReview ? null : s?.card();
    if (!d) return [];
    // Card text is read in its drawn parts, so a fence inside a `>` quote is found too.
    const parts = (text) => cardParts(text, { lead: false }).map((p) => p.text);
    const texts = [...(s.at === 0 ? parts(s.spec.intro) : []), ...parts(d.context), ...(d.type === "compare" ? d.options.map((o) => o.content) : [])];
    return [...new Set(texts.flatMap((text) => mermaidBlocks(text)))];
  }

  // Diagrams follow the theme: a theme change draws them again.
  diagramKey() { this.colors = diagramColors(theme()); return JSON.stringify(this.colors) + "\n"; }

  // The first of the shown card's diagrams (at most MAX_DIAGRAMS) not drawn in these colors.
  wantedDiagram(key) { return this.shownBlocks().slice(0, MAX_DIAGRAMS).find((src) => !this.diagrams.has(key + src)); }

  // Draws the shown card's mermaid blocks one at a time, each once (by source and colors).
  drawDiagrams(cx) {
    if (this.drawing) return;
    this.drawing = true;
    cx.spawn(async (cx) => {
      let busy = 0;
      try {
        for (;;) {
          if (this.phase !== "open") return;
          const key = this.diagramKey();
          const source = this.wantedDiagram(key);
          if (source == null) return;
          let entry;
          const moves = this.moves;
          try { entry = { url: svgDataUrl(await mermaidSvg(source, this.colors)) }; }
          catch (e) {
            const why = String(e?.message ?? e);
            // A busy drawer (other panes drawing) is not this diagram's fault: wait and try again.
            if (/waiting to be drawn/.test(why) && ++busy <= 10) { await cx.sleep(1000); continue; }
            if (/waiting to be drawn|worker/.test(why)) {
              // The person moved cards while this was drawing: that move's retry goes on.
              if (moves !== this.moves) { busy = 0; continue; }
              // A stopped drawer: the timer leaves these colors alone, the shown diagrams say so,
              // and a card move tries again.
              this.stoppedKey = key;
              this.stopWhy = why;
              cx.notify();
              return;
            }
            entry = { error: why };
          }
          busy = 0;
          // A drawing replaces the same source's drawings in other colors (a failed one keeps them).
          if (entry.url) for (const k of [...this.diagrams.keys()]) if (sourceOf(k) === source) this.diagrams.delete(k);
          this.diagrams.set(key + source, entry);
          // Keep the latest few drawings, oldest out first. The shown card's stay in any colors:
          // an older-colors drawing is what shows until a theme change's redraw reaches it.
          const shown = new Set(this.shownBlocks());
          for (const k of [...this.diagrams.keys()]) {
            if (this.diagrams.size <= MAX_DIAGRAMS * 4) break;
            if (!shown.has(sourceOf(k))) this.diagrams.delete(k);
          }
          cx.notify();
        }
      } finally { this.drawing = false; }
    });
  }

  // The newest drawing of `source` in any colors, for the moment between a theme change and its redraw.
  olderDrawing(source) {
    let found;
    for (const [k, entry] of this.diagrams) if (entry.url && sourceOf(k) === source) found = entry;
    return found;
  }

  /** Markdown as cards draw it: no raw HTML, http(s) links open beside, mermaid drawn by the app. */
  markdown(pid, body) {
    const key = this.diagramKey();
    // Until the timer draws them in new colors, a theme change keeps the old drawings.
    // While the drawer is stopped, a diagram not drawn yet says why (until a card move retries).
    const stopped = key === this.stoppedKey ? { error: `the drawer stopped, move to another card to try again (${this.stopWhy ?? "no reason given"})` } : null;
    // A redraw that failed in new colors still shows the old drawing, when there is one.
    const drawn = (source) => {
      const now = this.diagrams.get(key + source);
      return (now?.url ? now : this.olderDrawing(source) ?? now) ?? stopped;
    };
    return TextView.markdown(pid, forView(body, drawn)).raw_html(false).selectable(true)
      .on_link_click((url) => { const href = openableLink(url); if (href) run("browser.open", { url: href, place: "right" }); });
  }

  /** Card text: a brighter lead, Markdown, and quotes folded to one row. */
  cardText(t, id, text, lead) {
    // Each part is its own Markdown: give every part the text's link definitions.
    const refs = linkRefs(text);
    const md = (pid, body) => this.markdown(pid, refs ? `${body}\n\n${refs}` : body);
    return v_flex().gap(8).children(cardParts(text, { lead }).map((part, i) => {
      const pid = `${id}-${i}`;
      if (part.kind === "lead")
        return div().id(pid).text_size(TEXT.body).text_color(t.foreground).line_height("19px").child(md(`${pid}-md`, part.text));
      if (part.kind === "quote") {
        const open = this.openQuotes.has(pid);
        const row = h_flex().id(`${pid}-fold`).gap(8).px(8).py(8).rounded(RADIUS.control).bg(t.raised).items_center().cursor_pointer()
          .hover(lift(t)).active(sink).on_click((_e, cx) => { open ? this.openQuotes.delete(pid) : this.openQuotes.add(pid); cx.notify(); })
          .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(open ? "Quoted text" : quotePreview(part.text)))
          .child(div().text_size(TEXT.meta).font_medium().text_color(t.foreground).child(open ? "Hide" : "Show"));
        return v_flex().gap(8).child(row)
          .when(open, (el) => el.child(div().pl(8).text_size(TEXT.body).text_color(t.muted).line_height("19px").child(md(`${pid}-md`, part.text))));
      }
      return div().id(pid).text_size(TEXT.body).text_color(t.muted).line_height("19px").child(md(`${pid}-md`, part.text));
    }));
  }

  render() {
    const t = theme();
    const root = v_flex().id("decisions").track_focus(this.handle).on_key_down((e, cx) => this.key(e, cx))
      .size_full().min_h(0).bg(t.background).text_color(t.foreground).text_size(TEXT.body);
    if (this.phase === "empty") return root.child(this.notice(t, "No slate here", "Claude opens this pane when it has several decisions for you at once (cadence:ask-questions). Each card is one choice; you answer them all and send them together."));
    if (this.phase === "loading") return root.child(this.notice(t, "Opening the slate…", ""));
    if (this.phase === "error") return root.child(this.notice(t, "Can't show this slate", this.error ?? ""));
    const s = this.slate;
    if (this.phase === "sent") return root.child(this.notice(t, "Sent", `Your answers to ${s.spec.title} are saved for Claude. It picks them up when its wait for this slate ends.`));
    if (this.phase === "closed") return root.child(this.notice(t, "Closed without sending", "Claude was told you set this slate aside. Nothing was answered."));
    return root.child(this.header(t, s)).child(this.rail(t, s))
      .child(v_flex().id("decisions-body").flex_1().min_h(0).overflow_y_scrollbar().px(16).py(12).gap(12)
        .on_size_change(({ width }, cx) => { const wide = reaches(width / (settings().zoom || 1), WIDE, this.wide); if (wide !== this.wide) { this.wide = wide; cx.notify(); } })
        .child(s.onReview ? this.review(t, s) : this.page(t, s, s.card())))
      .when(Boolean(this.error), (el) => el.child(div().px(16).pb(8).text_size(TEXT.meta).text_color(t.blocked).child(this.error)))
      .child(this.footer(t, s));
  }

  notice(t, title, body) {
    return v_flex().flex_1().p(24).gap(8).justify_center()
      .child(div().text_size(TEXT.title).font_semibold().child(title))
      .when(Boolean(body), (el) => el.child(div().text_size(TEXT.body).text_color(t.muted).line_height("19px").child(body)));
  }

  header(t, s) {
    const where = s.onReview ? "Review" : `${s.at + 1} of ${s.total}`;
    const mode = s.spec.mode === "continue" ? "Claude keeps working meanwhile" : "Claude waits for these";
    return v_flex().px(16).pt(12).pb(8).gap(4)
      .child(h_flex().items_center().gap(8)
        .child(div().flex_1().min_w(0).text_size(TEXT.body).font_semibold().truncate().child(s.spec.title))
        .child(div().text_size(TEXT.meta).text_color(t.dim).child(where)))
      .child(div().text_size(TEXT.meta).text_color(t.dim).child(mode));
  }

  /** One segment per card, then the review page: filled when answered, outlined when skipped. */
  rail(t, s) {
    const segs = s.spec.decisions.map((d, i) => {
      const here = i === s.at;
      const fill = s.isDecided(d) ? t.done : s.isSkipped(d) ? CLEAR : t.raised;
      return div().id(`rail-${i}`).flex_1().h(6).rounded(RADIUS.mark).cursor_pointer()
        .bg(fill).border_1().border_color(here ? t.foreground : s.isSkipped(d) ? t.dim : fill)
        .hover(dim).active(dimMore).on_click((_e, cx) => this.move((s) => s.goTo(i), cx));
    });
    const review = div().id("rail-review").w(18).h(6).rounded(RADIUS.mark).cursor_pointer()
      .bg(s.onReview ? t.foreground : t.raised).hover(dim).active(dimMore)
      .on_click((_e, cx) => this.move((s) => s.goTo(s.total), cx));
    return h_flex().px(16).pb(8).gap(4).items_center().children([...segs, review]);
  }

  block(t, text) {
    return div().w_full().p(8).rounded(RADIUS.control).bg(t.raised).font_family(settings().font_family ?? "JetBrains Mono").text_size(TEXT.mono)
      .line_height("16px").overflow_hidden().child(text);
  }

  page(t, s, d) {
    const p = s.pick(d.id);
    const kids = [];
    if (d.issues.length) kids.push(h_flex().gap(8).flex_wrap().children(d.issues.map((i) => div().px(8).py(1).rounded(RADIUS.control).bg(t.raised).text_size(TEXT.meta).text_color(t.muted).child(i))));
    kids.push(div().text_size(TEXT.title).font_semibold().line_height("24px").child(d.title));
    if (s.at === 0 && s.spec.intro) kids.push(this.cardText(t, "intro", s.spec.intro, false));
    kids.push(this.cardText(t, `ctx-${d.id}`, d.context, true));
    for (const f of d.walkthrough) kids.push(v_flex().gap(4).child(div().text_size(TEXT.meta).font_medium().text_color(t.dim).child(f.label)).child(this.block(t, f.content)));
    if (d.type === "text") {
      kids.push(this.label(t, "Your answer"),
        Textarea.new(this.answer).w_full().px(8).py(8).rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background).text_size(TEXT.body));
      return v_flex().gap(12).children(kids);
    }
    const chosen = (id) => (d.multi ? p.choices.includes(id) : p.choice === id);
    if (d.type === "compare") return v_flex().gap(12).children([...kids, ...this.compare(t, d, p)]);
    if (d.multi) kids.push(div().text_size(TEXT.meta).text_color(t.dim).child("Pick any that apply"));
    const rows = [...d.options, { id: OTHER_ID, label: OTHER_LABEL, recommended: false, pros: [], cons: [], content: "" }].map((o, i) => {
      const on = chosen(o.id);
      const lines = [
        h_flex().items_center().gap(8)
          .child(this.picked(t, on, d.multi))
          .child(div().flex_1().min_w(0).font_medium().child(o.label))
          .child(div().text_size(TEXT.meta).text_color(t.dim).child(LETTERS[i]?.toUpperCase() ?? "")),
        ...(o.recommended ? [div().pl(24).text_size(TEXT.meta).text_color(t.dim).child("Recommended")] : []),
        ...(o.content ? [this.block(t, o.content)] : []),
        ...o.pros.map((pro) => div().pl(24).text_size(TEXT.meta).text_color(t.foreground).child(`+ ${pro}`)),
        ...o.cons.map((con) => div().pl(24).text_size(TEXT.meta).text_color(t.dim).child(`− ${con}`)),
      ];
      return v_flex().id(`${d.id}:opt:${o.id}`).w_full().px(12).py(8).gap(4).rounded(RADIUS.card).border_1()
        .border_color(on ? t.foreground : t.border).bg(on ? t.selected : t.raised).cursor_pointer()
        .hover(lift(t)).active(sink)
        .on_click((_e, cx) => this.act((s) => s.choose(d, o.id), cx))
        .children(lines);
    });
    kids.push(v_flex().gap(8).children(rows),
      this.label(t, p.choice === OTHER_ID || p.choices.includes(OTHER_ID) ? "Notes (say what else you mean)" : "Notes (optional)"),
      Input.new(this.notes).h(34).px(8).rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background).text_size(TEXT.body));
    return v_flex().gap(12).children(kids);
  }

  /** Whether an option is picked: a circle for one of them, a square where any may be. */
  picked(t, on, square = false) {
    return div().size(14).flex_none().flex().items_center().justify_center().rounded(square ? RADIUS.mark : RADIUS.pill).border_1().border_color(on ? t.foreground : t.dim)
      .when(on, (el) => el.child(div().size(6).rounded(square ? RADIUS.mark : RADIUS.pill).bg(t.foreground)));
  }

  // Take recommended: a compare card it answers shows the answer's tab, even after the person
  // browsed another; tabs browsed afterwards stay theirs.
  takeRecommended(cx) {
    this.act((s) => {
      const before = new Map(s.spec.decisions.map((d) => [d.id, s.pick(d.id).choice]));
      s.acceptRecommended();
      for (const d of s.spec.decisions) if (d.type === "compare" && s.pick(d.id).choice !== before.get(d.id)) this.tab.delete(d.id);
    }, cx);
  }

  /** Picks an option; on a compare card shown one at a time, the picked candidate's tab opens too. */
  pickCandidate(d, id, cx) {
    const i = d.type === "compare" ? d.options.findIndex((o) => o.id === id) : -1;
    if (i >= 0) this.tab.set(d.id, i);
    this.act((s) => s.choose(d, id), cx);
  }

  /** A small two-way switch: `items` are [id, text, on]; a click runs `pick(id)`. */
  segmented(t, id, items, pick) {
    return h_flex().id(id).p(2).gap(2).rounded(RADIUS.control).bg(t.raised).children(items.map(([key, text, on]) =>
      div().id(`${id}-${key}`).px(8).py(2).rounded(RADIUS.control).text_size(TEXT.meta).cursor_pointer()
        .bg(on ? t.selected : CLEAR).text_color(on ? t.foreground : t.dim)
        .hover(liftText(t)).active(sink).on_click((_e, cx) => { pick(key); cx.notify(); })
        .child(text)));
  }

  /** A compare card under its context: the candidates, then A / Tie / B and the notes. */
  compare(t, d, p) {
    const side = this.wide && !this.oneAtATime.has(d.id);
    const raw = this.source.has(d.id);
    const letter = (i) => LETTERS[i].toUpperCase();
    const shape = d.options.map((o) => outline(o.content));
    const stat = (i, short) => {
      const { headings, words } = shape[i];
      if (short) return `${words} w`;
      return headings.length ? `${words} words · ${headings.length} ${headings.length === 1 ? "section" : "sections"}` : `${words} words`;
    };
    const toggle = (set) => (on) => { on ? set.add(d.id) : set.delete(d.id); };
    const bar = h_flex().items_center().gap(8)
      .when(this.wide, (el) => el.child(this.segmented(t, `${d.id}:layout`,
        [["side", "Side by side", side], ["tabs", "One at a time", !side]], (k) => toggle(this.oneAtATime)(k === "tabs"))))
      .child(this.segmented(t, `${d.id}:as`, [["md", "Formatted", !raw], ["src", "Source", raw]], (k) => toggle(this.source)(k === "src")));
    // One candidate's box: its label (pinned over its own scroll), chips, text, then pros and cons.
    const box = (o, i, head) => {
      const on = p.choice === o.id;
      const body = raw ? this.block(t, o.content) : div().text_size(TEXT.body).text_color(t.muted).line_height("19px").child(this.markdown(`${d.id}:md:${o.id}`, headingsAsBold(o.content)));
      return v_flex().id(`${d.id}:cand:${o.id}`).flex_1().min_w(0).rounded(RADIUS.card).border_1()
        .border_color(on ? t.foreground : t.border).bg(on ? t.selected : t.raised)
        .when(head, (el) => el.child(h_flex().px(12).py(8).gap(8).items_center().border_b_1().border_color(t.border)
          .child(this.picked(t, on))
          .child(div().flex_1().min_w(0).truncate().font_medium().child(o.label))
          .child(div().text_size(TEXT.meta).text_color(t.dim).child(`${o.recommended ? "Recommended · " : ""}${stat(i, false)} · ${letter(i)}`))))
        .when(shape[i].headings.length > 0, (el) => el.child(h_flex().px(12).py(8).gap(4).flex_wrap().border_b_1().border_color(t.border)
          .children(shape[i].headings.map((h) => div().px(8).py(1).rounded(RADIUS.control).bg(t.background).text_size(TEXT.meta).text_color(t.muted).child(h)))))
        .child(v_flex().id(`${d.id}:scroll:${o.id}`).h(CANDIDATE_H).overflow_y_scrollbar().px(12).py(8).gap(8)
          .child(body)
          .children(o.pros.map((pro) => div().text_size(TEXT.meta).text_color(t.foreground).child(`+ ${pro}`)))
          .children(o.cons.map((con) => div().text_size(TEXT.meta).text_color(t.dim).child(`− ${con}`))));
    };
    let shown;
    if (side) shown = h_flex().gap(8).items_start().children(d.options.map((o, i) => box(o, i, true)));
    else {
      // Until the person opens a tab, the picked candidate's shows (a restored draft, Take recommended).
      const picked = d.options.findIndex((o) => o.id === p.choice);
      const at = Math.min(this.tab.get(d.id) ?? Math.max(picked, 0), d.options.length - 1);
      const tabs = h_flex().gap(8).children(d.options.map((o, i) => {
        const on = p.choice === o.id;
        return h_flex().id(`${d.id}:tab:${o.id}`).flex_1().min_w(0).px(8).py(8).gap(8).items_center().rounded(RADIUS.card).border_1()
          .border_color(i === at ? t.foreground : t.border).bg(on ? t.selected : t.raised).cursor_pointer()
          .hover(lift(t)).active(sink).on_click((_e, cx) => { this.tab.set(d.id, i); cx.notify(); })
          .when(on, (el) => el.child(this.picked(t, true))) // a tab only shows its answer: an empty circle would say it picks
          .child(div().flex_1().min_w(0).truncate().font_medium().child(o.label))
          // Narrow, the tab keeps its label and letter; the word count shows only when there's room.
          .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(`${o.recommended ? "Recommended · " : ""}${this.wide ? `${stat(i, true)} · ` : ""}${letter(i)}`));
      }));
      shown = v_flex().gap(8).child(tabs).child(box(d.options[at], at, false));
    }
    // The verdict: A, Tie, B for two; A, B, C, Tie for three. Key letters match.
    const verdicts = d.options.map((o, i) => [o.id, letter(i), LETTERS[i].toUpperCase()]);
    const tie = [TIE_ID, "Tie", "T"];
    const order = verdicts.length === 2 ? [verdicts[0], tie, verdicts[1]] : [...verdicts, tie];
    const verdict = h_flex().gap(8).children(order.map(([id, text, key]) => {
      const on = p.choice === id;
      return h_flex().id(`${d.id}:pick:${id}`).flex_1().py(8).gap(8).justify_center().items_center().rounded(RADIUS.card).border_1()
        .border_color(on ? t.foreground : t.border).bg(on ? t.selected : t.raised).cursor_pointer()
        .hover(lift(t)).active(sink)
        .on_click((_e, cx) => this.pickCandidate(d, id, cx))
        .child(div().text_size(TEXT.body).font_medium().child(text))
        .when(key !== text, (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(key)));
    }));
    const other = p.choice === OTHER_ID;
    const otherKey = LETTERS[d.options.length].toUpperCase();
    const notesRow = h_flex().items_center().gap(8)
      .child(div().flex_1().child(this.label(t, other ? "Notes (say what else you mean)" : "What tipped it? (optional)")))
      .child(h_flex().id(`${d.id}:pick:${OTHER_ID}`).pt(4).gap(4).items_center().cursor_pointer()
        .text_size(TEXT.meta).text_color(other ? t.foreground : t.dim).hover(liftText(t)).active(sink)
        .on_click((_e, cx) => this.act((s) => s.choose(d, OTHER_ID), cx))
        .child(this.picked(t, other)).child(`Something else (${otherKey})`));
    return [bar, shown, verdict, notesRow,
      Input.new(this.notes).h(34).px(8).rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background).text_size(TEXT.body)];
  }

  review(t, s) {
    const { decided, skipped, open } = s.counts();
    const parts = [`${decided} answered`, skipped ? `${skipped} skipped` : "", open ? `${open} still open` : ""].filter(Boolean).join(" · ");
    const rows = s.spec.decisions.map((d, i) => {
      const state = s.isDecided(d) ? "done" : s.isSkipped(d) ? "skipped" : "open";
      return h_flex().id(`review:${d.id}`).w_full().px(12).py(8).gap(8).rounded(RADIUS.card).bg(t.raised).cursor_pointer()
        .hover(lift(t)).active(sink).on_click((_e, cx) => this.move((s) => s.goTo(i), cx))
        .child(this.picked(t, state === "done"))
        .child(v_flex().flex_1().min_w(0).gap(2)
          .child(div().truncate().child(d.title))
          .child(div().text_size(TEXT.meta).truncate().text_color(state === "open" ? t.blocked : t.muted)
            .child(state === "done" ? s.summary(d) : state === "skipped" ? "Skipped" : "Not answered yet")));
    });
    return v_flex().gap(12)
      .child(div().text_size(TEXT.title).font_semibold().child("Review and send"))
      .child(div().text_size(TEXT.body).text_color(t.muted).child(`${parts}. Open cards go to Claude as skipped.`))
      .child(v_flex().gap(8).children(rows))
      .child(this.label(t, "Anything else"))
      .child(Textarea.new(this.extra).w_full().px(8).py(8).rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background).text_size(TEXT.body));
  }

  label(t, text) {
    return div().pt(4).text_size(TEXT.meta).text_color(t.dim).child(text);
  }

  button(t, id, text, kind, action) {
    const primary = kind === "primary", quiet = kind === "quiet";
    return h_flex().id(id).h(28).px(12).flex_none().items_center().rounded(RADIUS.control).text_size(TEXT.meta).font_medium()
      .when(primary, (el) => el.bg(t.solid).text_color(t.solid_foreground).hover(dim).active(dimMore))
      .when(quiet, (el) => el.text_color(t.dim).hover(liftText(t)).active(sink))
      .when(!primary && !quiet, (el) => el.bg(t.raised).text_color(t.foreground).hover(lift(t)).active(sink))
      .when(this.saving, (el) => el.opacity(STATE.disabled))
      .cursor_pointer().on_click(action).child(text);
  }

  footer(t, s) {
    const bar = h_flex().px(16).py(12).gap(8).items_center().border_t_1().border_color(t.border);
    if (s.onReview) {
      const { decided } = s.counts();
      const hasRecommended = s.spec.decisions.some((d) => d.type !== "text" && !s.isDecided(d) && !s.isSkipped(d) && d.options.some((o) => o.recommended));
      return bar
        .child(this.button(t, "back", "Back", "plain", (_e, cx) => this.move((s) => s.go(-1), cx)))
        .when(hasRecommended, (el) => el.child(this.button(t, "accept", "Take recommended (R)", "plain", (_e, cx) => this.takeRecommended(cx))))
        .child(div().flex_1())
        .child(this.button(t, "set-aside", "Close without sending", "quiet", (_e, cx) => this.setAside(cx)))
        .child(this.button(t, "send", decided === 1 ? "Send 1 answer" : `Send ${decided} answers`, "primary", (_e, cx) => this.send(cx)));
    }
    const d = s.card();
    const last = s.at === s.total - 1;
    return bar
      .when(s.at > 0, (el) => el.child(this.button(t, "back", "Back", "plain", (_e, cx) => this.move((s) => s.go(-1), cx))))
      .child(div().flex_1())
      .when(s.canSkip(d) || s.isSkipped(d), (el) => el.child(this.button(t, "skip", s.isSkipped(d) ? "Skipped: undo" : "Skip", "quiet", (_e, cx) => this.act((s) => s.skip(d), cx))))
      .child(this.button(t, "next", last ? "Review answers" : "Next question", "primary", (_e, cx) => this.move((s) => s.go(1), cx)));
  }
}

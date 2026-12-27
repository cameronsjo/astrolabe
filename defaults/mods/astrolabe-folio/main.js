// FORK(astrolabe-folio): the Study Folio shelf mod.
// Reads deliverables published by `astrolabe-ctl mcp --role folio` from
// `<home>/.local/state/astrolabe/folio/index.json` and lets the operator preview
// sanitized markdown inline or open the file beside the active pane in `astrolabe-doc`
// (`untrusted: true`, so remote images and raw HTML stay disabled).

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle, TextView, InputState, Input } from "gpui-base";
import { props, home, notify, openOverlay, readTextFile, watchFolder, theme, checking, run, settings, shared } from "herdr";
import { FOLIO_KINDS, isValidFolioId, parseIndex, filterItems, sanitizePreviewMarkdown, openInDocArgs, parseOpenRequest } from "./folio.js";
import { commands, reach } from "./actions.js";
import { connection, connectPage, empty } from "./connect.js";
import { LINE, copy, item, open, rows } from "./rowkeys.js"; // FORK(text-menu)
import { headRow, mainButton, paneName, segments, toolButton, toolRow } from "./toolbar.js";
import { TEXT, RADIUS, lift, reaches, sink, quiet } from "./tokens.js";

const BODY_LIMIT = 200000;
// From this width the shelf and the preview sit side by side.
const BESIDE_W = 480;
// How long until it looks again for a shelf folder that isn't there yet.
const NO_FOLDER_MS = 5000;
// Each kind as one piece's name, and as the choice that shows only those.
const KINDS = { brief: ["Brief", "Briefs"], walkthrough: ["Walkthrough", "Walkthroughs"], table: ["Table", "Tables"], diagram: ["Diagram", "Diagrams"], proposal: ["Proposal", "Proposals"], note: ["Note", "Notes"] };

// The newest request to open a piece that some Folio pane has answered. The panes share this, and each
// of them reads the same request.
let taken = 0;

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

// "8 min ago", then the day; "" for a piece with no time.
export function ago(ms, now) {
  if (!(ms > 0)) return "";
  const min = Math.floor(Math.max(0, now - ms) / 60_000);
  if (min < 1) return "just now";
  if (min < 60) return `${min} min ago`;
  if (min < 1440) return `${Math.floor(min / 60)} h ago`;
  // Spelled out here: the app's JavaScript has only one date format, 12/25/2026.
  const day = new Date(ms), year = day.getFullYear();
  return `${MONTHS[day.getMonth()]} ${day.getDate()}${year === new Date(now).getFullYear() ? "" : `, ${year}`}`;
}

const pieces = (n) => `${n} piece${n === 1 ? "" : "s"}`;
const says = (it) => `${KINDS[it.kind][0]}, version ${it.version}`;
const from = (it) => (it.nodeId === "local" ? null : `From ${it.nodeId}`);

export default class Folio extends View {
  init(_props, cx) {
    this.shelf = ScrollHandle.new();
    // FORK(text-menu): a piece's menu, and the keys that go over the shelf.
    this.list = rows(cx, (id) => this.pieceItems(id), { moved: (_id, i) => this.shelf.scroll_to_item(i) });
    commands(cx, (text, cx) => this.list.hear(text, cx)); // Tab reaches its buttons from the start
    const p = props() ?? {};
    const h = String(home() ?? "").replace(/\/+$/, "");
    this.folioDir = h ? `${h}/.local/state/astrolabe/folio` : "";
    this.home = h;
    this.claude = null; // the Connect page, while it is up
    this.changing = null; // the last one, while Claude Code still makes its change
    this.items = [];
    this.selectedId = isValidFolioId(p.id) ? p.id : null;
    this.width = null; this.beside = null;
    this.reading = this.selectedId !== null; // narrow: the preview is up, not the shelf
    this.body = null;
    this.bodyFor = null;
    this.kind = "all";
    this.query = "";
    this.search = InputState.new({ placeholder: "Find in Folio" });
    this.search.on("change", (ev, cx) => {
      this.query = typeof ev?.value === "string" ? ev.value : this.search.value();
      this.reading = false; // a narrow pane shows what matches, not the preview over it
      this.syncSelection(cx);
      cx.notify();
    });
    this.finding = false;
    this.loaded = false;
    this.error = null;
    this.watch = null;
    this.seen = null; // the last request this pane read; null before its first look
    this.asked = null; // a request that waits for a pane on screen
    this.wake = null;
    if (checking()) return;
    cx.spawn(async (cx) => { for (;;) this.show(await new Promise((resolve) => { this.wake = resolve; }), cx); });
    this.reload(cx);
    this.follow(cx);
    cx.timer.every(60_000, (cx) => this.reload(cx)); // keeps "8 min ago" right, and finds what the watch missed
  }

  async reload(cx) {
    if (this.seen === null) await this.readRequest(cx); // first, so one made while the shelf loads counts
    await this.readShelf(cx);
    await this.readRequest(cx);
  }

  // `open.json` names the piece an agent asked to open when a Folio pane is already up.
  async readRequest(cx) {
    if (!this.folioDir) return;
    const raw = await readTextFile(`${this.folioDir}/open.json`).catch(() => null);
    const next = parseOpenRequest(raw, this.seen ?? 0), first = this.seen === null;
    this.seen = next?.seq ?? this.seen ?? 0;
    if (!next) return;
    // One from before this pane opened is no reason to move: a new pane was told its piece.
    if (first) { taken = Math.max(taken, next.seq); return; }
    if (!this.items.some((it) => it.id === next.id)) await this.readShelf(cx); // published since
    if (this.seen !== next.seq) return; // a newer one came meanwhile
    this.asked = next;
    cx.notify();
  }

  // Only panes on screen draw, so the first to draw answers and one in another tab keeps its place.
  // With two side by side either may answer: a pane isn't told which one it is.
  answer() {
    const { id, seq } = this.asked;
    this.asked = null;
    if (seq <= taken) return;
    taken = seq;
    this.wake?.(id); // drawing can't change what is drawn
  }

  // Puts one piece up. A kind or a search that hides it gives way.
  show(id, cx) {
    if (!this.items.some((it) => it.id === id)) return;
    this.leaveConnect();
    if (!filterItems(this.items, this.kind, this.query).some((it) => it.id === id)) { this.kind = "all"; this.find(false, cx); }
    this.selectedId = id;
    if (this.list.at !== id) this.list.pressed(id); // the keys go on from the piece that is up
    this.reading = true;
    this.loadBody(id, cx);
    cx.notify();
  }

  async readShelf(cx) {
    if (!this.folioDir) {
      this.items = [];
      this.loaded = true;
      cx.notify();
      return;
    }
    try {
      const raw = await readTextFile(`${this.folioDir}/index.json`);
      if (raw == null || !String(raw).trim()) {
        this.items = [];
        this.body = null;
        this.bodyFor = null;
        this.error = null;
        this.loaded = true;
        cx.notify();
        return;
      }
      this.items = parseIndex(raw);
      this.error = null;
      this.loaded = true;
      // Pick from what the kind and Find leave on show, since that is the piece the pane draws.
      const visible = filterItems(this.items, this.kind, this.query), shown = visible.length ? visible : this.items;
      if (!shown.some((it) => it.id === this.selectedId)) this.selectedId = shown[0]?.id ?? null;
      if (this.selectedId) {
        await this.loadBody(this.selectedId, cx);
      } else {
        this.body = null;
        this.bodyFor = null;
      }
      cx.notify();
    } catch (e) {
      this.error = String(e?.message ?? e);
      this.loaded = true;
      cx.notify();
    }
  }

  async loadBody(id, cx) {
    if (!this.folioDir || !isValidFolioId(id)) return;
    const raw = await readTextFile(`${this.folioDir}/${id}.md`).catch(() => null);
    if (this.selectedId !== id) return;
    const text = typeof raw === "string" ? raw.slice(0, BODY_LIMIT) : null;
    this.body = text == null ? null : sanitizePreviewMarkdown(text);
    this.bodyFor = id;
    cx.notify();
  }

  syncSelection(cx) {
    const visible = filterItems(this.items, this.kind, this.query);
    if (!visible.length) return;
    if (!visible.some((it) => it.id === this.selectedId)) {
      this.selectedId = visible[0].id;
      this.loadBody(this.selectedId, cx);
    }
  }

  follow(cx) {
    if (!this.folioDir) return;
    cx.spawn(async (cx) => {
      try {
        for (;;) {
          this.watch = watchFolder(this.folioDir);
          const changed = await this.watch;
          if (!changed.length) break;
          await this.reload(cx);
        }
      } catch {
        // The folder comes with the first piece an agent publishes, so look again until it is there.
        cx.timer.after(NO_FOLDER_MS, (cx) => { this.follow(cx); return this.reload(cx); });
      }
    });
  }

  openInDoc(id) {
    const args = openInDocArgs(this.folioDir, id, "right");
    if (!args) return;
    run("pane.split", args);
  }

  // Find takes the kinds' place while it is open, so it searches every kind. Closing it shows everything again.
  find(on, cx) {
    this.finding = on;
    if (on) this.kind = "all";
    else { this.query = ""; this.search.set_value(""); }
    this.syncSelection(cx);
    cx.notify();
    if (on) cx.timer.after(20, () => { if (this.finding) this.search.focus(); }); // once it is drawn
  }

  // The two rows at the top: what is open, then which kinds show, Find and Open in Doc.
  //   alone: a narrow pane with one piece up, in the shelf's place.
  rows(t, active, beside, alone, count) {
    const up = active && (beside || alone);
    const about = active && [says(active), active.room, from(active)].filter(Boolean).join(" · ");
    const back = alone && !this.claude && reach(toolButton(t, "folio-back", false).tooltip("Back to the shelf").on_click((_e, cx) => { this.reading = false; cx.notify(); }), t, "folio-back", svg("mods/workspace-chrome/chevron-left.svg").size(12).flex_none().text_color(t.muted), true);
    const which = this.claude ? "" : up ? active.title : this.items.length ? pieces(count) : "";
    const head = headRow(t, "folio-head").children(back ? [back] : [])
      .children(paneName(t, "Folio", which, up && !alone ? about : null, about && [about, active.summary].filter(Boolean).join("\n")));
    if (this.error || !this.items.length || this.claude) return [head];
    const kinds = FOLIO_KINDS.filter((k) => k === "all" || k === this.kind || this.items.some((it) => it.kind === k));
    const pick = (k) => ({ id: `folio-kind-${k}`, label: k === "all" ? "All" : KINDS[k][1], on: this.kind === k, press: (cx) => { this.kind = k; this.reading = false; this.syncSelection(cx); } });
    const left = alone ? div().id("folio-about").min_w(0).flex_1().truncate().font_normal().text_color(t.dim).tooltip([about, active.summary].filter(Boolean).join("\n")).child(about)
      : this.finding ? h_flex().id("folio-find-box").h(28).flex_1().min_w(0).px(8).items_center().rounded(RADIUS.control).bg(t.chrome ?? t.surface).on_key_down((e, cx) => { if (e.key === "escape") { this.find(false, cx); cx.stop_propagation(); } }).child(Input.new(this.search).flex_1().text_size(TEXT.meta))
        : segments(t, "folio-kinds", kinds.map(pick));
    const look = !alone && reach(toolButton(t, "folio-find", this.finding).tooltip(this.finding ? "Close Find" : "Find in Folio").on_click((_e, cx) => this.find(!this.finding, cx)), t, "folio-find",
      svg("mods/workspace-chrome/search.svg").size(14).flex_none().text_color(this.finding ? t.foreground : t.muted), true);
    return [head, toolRow(t, "folio-bar").child(left).when(!alone && !this.finding, (el) => el.child(div().flex_1()))
      .children(look ? [look] : []).children(up ? [mainButton(t, "folio-open-doc", "Open in Doc", () => this.openInDoc(active.id))] : [])];
  }

  connect(cx) {
    // Asked anew each time: "Connected" from an earlier look may be old.
    this.claude = this.changing?.saving() ? this.changing : connection(this.home);
    if (!this.claude.saving()) this.claude.check.start(cx);
    cx.notify();
  }

  leaveConnect() {
    if (!this.claude) return; // not up: a change still running stays remembered
    this.claude.leave();
    this.changing = this.claude;
    this.claude = null;
  }

  pieceItems(id) {
    if (!this.items.some((it) => it.id === id)) return [];
    const file = openInDocArgs(this.folioDir, id)?.props.file;
    return [open((cx) => this.show(id, cx)), item("Open beside", () => this.openInDoc(id)), LINE,
      copy("Copy path", file, { exact: true }),
      item("Copy as markdown", (cx) => cx.spawn(async (cx) => {
        const text = await readTextFile(file).catch(() => null);
        if (typeof text === "string") copy("", text, { lines: true }).run(cx);
        else notify({ title: "Folio", body: "This piece's file is missing, so nothing was copied.", level: "warning" });
      })), LINE,
      item("Connect Claude Code…", (cx) => this.connect(cx))];
  }

  shelfRow(t, it, lit) {
    const id = `folio-item-${it.id}`, where = from(it);
    const row = v_flex().id(id).w_full().h(where ? 68 : 52).flex_none().px(8).gap(2).justify_center().rounded(RADIUS.card).cursor_pointer()
      .when(lit, (el) => el.bg(t.selected)).when(Boolean(it.summary), (el) => el.tooltip(it.summary)).hover(lift(t)).active(sink)
      .on_click((_e, cx) => this.show(it.id, cx));
    return reach(this.list.row(t, it.id, row), t, id, v_flex().w_full().min_w(0).gap(2)
      .child(div().truncate().text_size(TEXT.body).font_medium().text_color(t.foreground).child(it.title))
      .child(div().truncate().text_size(TEXT.meta).text_color(t.dim).child([says(it), ago(it.updatedAtMs, Date.now())].filter(Boolean).join(", ")))
      .children(where ? [div().truncate().text_size(TEXT.meta).text_color(t.dim).child(where)] : []), true);
  }

  // One piece. Its own first heading is its title; one that starts without a heading gets the shelf's.
  piece(t, it) {
    const ready = this.bodyFor === it.id;
    const page = v_flex().id("folio-detail").flex_1().h_full().min_h(0).min_w(0).px(24).py(16).gap(12).overflow_y_scrollbar();
    if (ready && this.body == null) return page.child(quiet(div, t, { id: "folio-gone", title: "This piece's file is missing", hint: "The shelf still lists it. The agent that made it can publish it again." }));
    return page.when(ready && !/^\s*#{1,6}\s/.test(this.body), (el) => el.child(div().text_size(TEXT.title).font_semibold().child(it.title)))
      .child(ready ? TextView.markdown(`folio-body-${it.id}`, this.body).raw_html(false).selectable(true)
        : div().text_size(TEXT.meta).text_color(t.dim).child("Loading preview…"));
  }

  render() {
    this.list.start();
    if (this.asked) this.answer();
    const t = theme();
    const visible = filterItems(this.items, this.kind, this.query);
    const active = visible.find((it) => it.id === this.selectedId) ?? visible[0] ?? null;
    // Without room for both, the shelf is the pane, and what is picked takes its place until the back button.
    const beside = !this.width || reaches(this.width / (settings().zoom || 1), BESIDE_W, this.beside);
    if (this.width) this.beside = beside; // a guess before the first layout is no answer to hold to
    const alone = !beside && this.reading && active !== null;
    const root = v_flex().id("astrolabe-folio").size_full().min_h(0).overflow_hidden().bg(t.background).text_color(t.foreground)
      .on_size_change(({ width }, cx) => { if (width !== this.width) { this.width = width; cx.notify(); } })
      .children(this.rows(t, active, beside, alone, visible.length));
    if (this.claude) {
      return root.child(connectPage(div, t, this.claude, { home: this.home, mono: settings().font_family, close: (cx) => { this.leaveConnect(); cx.notify(); } }));
    }
    if (this.error) {
      return root.child(quiet(div, t, { id: "folio-error", title: "Could not read Folio shelf", hint: this.error, error: true, action: { label: "Try again", onClick: (cx) => this.reload(cx) } }));
    }
    if (!this.items.length) {
      return root.child(empty(div, t, mainButton, {
        // Only the astrolabe layout's palette lists chats (defaults/frame/palette/tidy.js).
        start: shared("layout") === "astrolabe" ? () => openOverlay({ mod: "frame-palette", kind: "popup", at: "top", offset: 60, width: 620, height: 0.85, props: { start: "study" } }) : null,
        connect: (cx) => this.connect(cx),
      }));
    }
    // Built only where it shows: Tab counts every button that is built.
    const list = () => this.list.area(v_flex().id("folio-list")).track_scroll(this.shelf).h_full().min_h(0).when(beside, (el) => el.w(268).min_w(200).border_r_1().border_color(t.border)).when(!beside, (el) => el.flex_1().min_w(0)).p(8).gap(4).overflow_y_scrollbar()
      .children(visible.length ? visible.map((it) => this.shelfRow(t, it, beside && active?.id === it.id))
        : [quiet(div, t, { id: "folio-none", title: "Nothing matches", action: { label: "Show all", onClick: (cx) => { this.kind = "all"; this.find(false, cx); } } })]);
    return root.child(h_flex().flex_1().min_h(0).w_full()
      .when(!alone, (el) => el.child(list()))
      .when((beside || alone) && active !== null, (el) => el.child(this.piece(t, active))));
  }
}

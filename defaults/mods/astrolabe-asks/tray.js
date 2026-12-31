// FORK(astrolabe-asks): the lists of what needs you and what is parked. On the astrolabe layout they
// are part of Home (`home`, Cameron 2026-12-26: one place for it, no popup). A layout without a Home
// gets them as a tray, two tabs in a popup (`draw`). This file draws them and keeps which row is open;
// what a row can do is main.js's (`view`).
//
// Keys: up and down move, Enter goes where the row's menu says first (its agent, its pull request; a parked one
// comes back), Esc closes. No key approves, answers or ends anything. The app sends all but Esc (rowkeys.js).

import { div, svg } from "gpui-kit";
import { h_flex, v_flex } from "gpui-base";
import { agents, home, layout, layoutOptions, notify, panes, run, setShared, shared, spaces, terminals, focused } from "herdr";
import { askedBy, awaySpan, canApprove, canClear, laterLine, openReviews, changedReviews, recapLine, REVIEW_CHIPS, sourceNotes, spendShown, complete } from "./rows.js";
import { waiting, parkedRows, endedRows, endedAgo, endsIn, limitMs, shortAge, idleShells, SWEEP_FROM, endAsk, refusal } from "./parked.js";
import { TEXT, RADIUS, tall, lift, sink, liftText, brighten, dim, dimMore } from "astrolabe/tokens.js";
import { look, star, statusMark } from "astrolabe/parts.js"; // FORK(astrolabe-parts)
import { homeInFront } from "./homeview.js";
import { LINE, copy, item as entry, open as first, rows as rowKeys } from "astrolabe/rowkeys.js"; // FORK(text-menu)

export const TRAY_W = 440;
export const TRAY_H = 626;

// FORK(row-picks): more ended agents than this started at once is a slip.
const AT_ONCE = 10;

// How soon after a question comes up as the open row it is read.
const TICK_MS = 400;
// A question that came up by itself is read before a click answers it: that click was meant for what stood there.
const READ_MS = 1000;
// Whether this click is a later one of a double click. A key's click never is.
const doubled = (e) => (e?.click_count ?? 1) > 1;
// What stands above the lists in Home's scroll (homelook.js): the heading and its line.
const HOME_ABOVE = 2;
// How many Parked rows the Parked command brings into view with their line.
const REVEAL = 5;

// The terminal of a waiting agent whose note can be put away (agent.dismiss refuses a real question), or null.
const dismissable = (r) => {
  const a = agents().find((x) => (r.open?.pane ? x.pane === r.open.pane : r.open?.terminal && x.address === r.open.terminal));
  return a?.status === "blocked" && (a.reason === "error" || a.reason === "attention") ? a.address : null;
};

// The mark's column, so every row's words start at the same place: 8, the mark's 16, 8.
const mark = (child) => div().size(16).flex_none().flex().items_center().justify_center().when(Boolean(child), (el) => el.child(child));
const spot = (color) => mark(div().size(4).rounded(RADIUS.pill).bg(color));

export class Tray {
  // `onHome`: drawn on Home, which never takes the keys by itself.
  constructor(view, cx, onHome = false) {
    this.view = view;
    this.onHome = onHome;
    this.unfolded = false; // Home's Parked list is shown
    this.open = undefined; // the open row's key; null: the person closed it; undefined: the first one
    this.list = rowKeys(cx, (id) => this.rowOf(id)?.menu(), { moved: (id, _i, cx) => this.moved(id, cx), // FORK(text-menu)
      group: (ids) => this.several(ids), kin: (id) => this.rowOf(id)?.kin ?? null, focus: () => this.handle.focus(), // FORK(row-picks)
      refuse: (id) => notify({ title: this.rowOf(id)?.parked ? "An agent waiting for you is handled by itself" : "Approvals are answered one by one", level: "info" }) });
    this.over = null; // the parked row under the pointer
    this.asking = null; // the parked row whose End asks first ("*": all idle shells, a list: the picked ones)
    this.since = Date.now();
    this.rows = []; // the tab's rows as last drawn, for the keys and the menu: { key, i, menu() → its items, kin: its list }
    this.approved = null; // the approvals Home last drew, so a new one is brought into view
    this.wantsKeys = false; // a person just asked for Home: it takes the keys, as the tray does
    this.first = null; // the open row's question, to read once it is drawn
    this.handle = cx.focus_handle();
    if (!onHome) {
      this.handle.focus();
      cx.timer.after(200, () => { if (!view.asking) this.handle.focus(); });
    }
    cx.timer.every(TICK_MS, (cx) => this.read(cx));
    cx.timer.every(30_000, (cx) => cx.notify()); // the times count
  }

  // The row the arrow keys and the menu are on.
  get at() { return this.list.at; }
  set at(id) { this.list.at = id; }

  hear(text, cx) { this.list.hear(text, cx); }

  moved(id, cx) {
    this.asking = null;
    const row = this.rowOf(id);
    if (row) this.view.rowsAt.scroll_to_item(row.i);
    cx.notify();
  }

  rowOf(id) { return this.rows.find((r) => r.key === id); }

  // FORK(row-picks): a row's click. Taking rows in or out gives the list the keyboard, for what is done with them next.
  click(id, go) {
    const click = this.list.click(id, go);
    return (e, cx) => { if (this.list.taker(e)) this.handle.focus(); click(e, cx); };
  }

  picked(id) { return this.list.picked.has(id); }

  // FORK(row-picks): the items of several rows of one list.
  several(ids) {
    const rows = ids.map((id) => this.rowOf(id)).filter(Boolean), n = rows.length, all = (key) => rows.every((r) => r[key]);
    const noun = rows.every((r) => r.noun === rows[0].noun) ? rows[0].noun : "title";
    const names = copy(`Copy ${n} ${noun}s`, rows.map((r) => r.text).join("\n"), { lines: true });
    if (rows[0].kin !== "parked") return [names, ...(all("dismiss") ? [LINE, entry(`Dismiss ${n}`, (cx) => this.dismiss(rows.map((r) => r.dismiss), cx))] : [])];
    const parked = rows.map((r) => r.parked), sessions = parked.filter((r) => r.ended);
    return [{ ...first((cx) => { this.list.letGo(cx); this.back(parked); }, `Bring back ${n}`), off: sessions.length > AT_ONCE }, names, LINE,
      !sessions.length ? entry(parked.some((r) => endAsk(r)) ? `End ${n}…` : `End ${n}`, (cx) => this.endAll(parked, cx), { ends: true })
        : sessions.length === n && entry(`Forget ${n}`, (cx) => { this.list.letGo(cx); run(`parked-end.forget:${ids.join(",")}`); }, { ends: true })];
  }

  dismiss(picked, cx) {
    this.list.letGo(cx);
    // One may have come to a real question while the menu was open.
    const terminals = picked.filter((id) => dismissable({ open: { terminal: id } })), terminal = terminals.join(",");
    if (!terminals.length) return;
    run("agent.dismiss", { terminal });
    notify({ title: `Dismissed ${terminals.length}`, level: "info", timeout: 20_000, verb: "Undo", action: { name: "agent.dismiss", args: { terminal, undo: true } } });
  }

  // FORK(text-menu): a right press on a row's line opens its menu. The list takes the keyboard, which a press on
  // a box being typed in keeps.
  menued(t, id, el) {
    return el.relative().on_mouse_down("right", (_e, cx) => { this.handle.focus(); this.list.press(id, cx); }).children(this.list.mark(t, id, null));
  }

  // Reads the question of the row that is open, when it came to be open by itself.
  read(cx) {
    if (this.onHome && !homeInFront(layout())) return;
    if (this.wantsKeys) {
      this.wantsKeys = false;
      if (this.view.asking?.typing) this.at = null; // an Enter on its way acts on no row
      this.handle.focus(); // from an open question's box too: it may have scrolled away, and keeps its draft
    }
    const key = this.first?.key ?? null;
    if (key === (this.view.asking?.key ?? null)) return;
    this.view.ask(this.first, cx, false, false);
  }

  pick(item, cx) {
    this.open = this.shown === item.key ? null : item.key;
    this.at = item.key;
    this.view.ask(this.open && item.question ? item.question : null, cx);
    cx.notify();
  }

  tab() {
    return shared("astrolabe.asks.open")?.tab === "parked" ? "parked" : "needs";
  }

  draw(t) {
    const tab = this.tab();
    const inbox = this.view.inbox();
    const ending = shared("parked-end.ending");
    const parked = parkedRows(terminals(), panes(), ending, home(), shared("fork.held")); // FORK(held-close)
    this.list.start(tab); // by the rows it drew last
    this.rows = [];
    if (tab === "needs") this.arrived(inbox);
    const body = tab === "parked" ? this.parked(t, parked, ending) : this.needs(t, inbox, parked.length);
    this.list.hold(this.rows.map((r) => r.key));
    const seg = (id, label, n) => h_flex().id(`tray-${id}`).flex_none().h(28).px(12).gap(4).items_center().rounded(RADIUS.control).cursor_pointer()
      .font_medium().text_color(tab === id ? t.foreground : t.muted)
      .when(tab === id, (el) => el.bg(t.selected))
      .hover(liftText(t)).active(sink)
      .on_click((_e, cx) => this.show(id, cx))
      .child(label).when(n > 0, (el) => el.child(div().font_normal().text_color(t.dim).child(String(n))));
    return v_flex().id("asks-panel").track_focus(this.handle).w(TRAY_W).max_h(TRAY_H).p(8).gap(8)
      .bg(t.popover).border_1().border_color(t.border).rounded(RADIUS.card).shadow_lg()
      .text_size(TEXT.body).text_color(t.foreground)
      .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
      .on_key_down((e, cx) => this.key(e, cx))
      .child(h_flex().flex_none().gap(4).items_center()
        .child(seg("needs", "Needs you", inbox.n)).child(seg("parked", "Parked", parked.length))
        .child(div().flex_1())
        .child(div().id("asks-close").flex_none().size(28).flex().items_center().justify_center().rounded(RADIUS.control)
          .text_color(t.dim).cursor_pointer().tooltip("Close (Esc)").hover(liftText(t)).active(sink)
          .on_click(() => this.view.closePanel()).child(svg("mods/workspace-chrome/x.svg").size(14))))
      .child(v_flex().id("asks-rows").flex_shrink(1).min_h(0).overflow_y_scrollbar().track_scroll(this.view.rowsAt).children(body));
  }

  // Whether an approval or an agent's question not drawn before is here. The list then goes to its top, since one no one sees
  // times out as a deny. That and its card move an open question's box, maybe out of sight: a box being
  // typed in gives up the keys, and only Send sends it from then on (`moved`, main.js). The draft is kept.
  arrived(inbox) {
    const ids = [...inbox.relay.approvals, ...inbox.relay.forms.filter((f) => f.asks)].map((a) => a.id);
    const fresh = ids.some((id) => !this.approved?.includes(id));
    this.approved = ids;
    if (!fresh) return false;
    this.view.rowsAt.scroll_to_item(0);
    const a = this.view.asking;
    if (a) a.moved = true;
    if (a?.typing) this.wantsKeys = true;
    return true;
  }

  // Both lists in one, for Home: what needs you, then Parked, folded to a line.
  home(t, inbox) {
    const ending = shared("parked-end.ending");
    const running = parkedRows(terminals(), panes(), ending, home(), shared("fork.held")); // FORK(held-close)
    const n = running.length + endedRows(shared("parked-end.ended"), terminals(), ending, home()).length;
    // The Parked command (astrolabe-asks.parked) shows the list; a fold after it holds.
    const asked = shared("astrolabe.asks.parked") ?? null;
    if (asked !== (this.askedFor ?? null)) {
      this.askedFor = asked;
      if (asked) this.unfolded = this.reveal = this.wantsKeys = true;
    }
    // Asked for, Home starts at its top; for a new approval too, over Parked's rows.
    const top = shared("astrolabe.asks.top") ?? null;
    const wanted = top !== null && top !== (this.toppedFor ?? null);
    this.toppedFor = top;
    if (this.arrived(inbox)) this.reveal = false;
    else if (wanted && !this.reveal) this.view.rowsAt.scroll_to_item(0);
    if (wanted) this.wantsKeys = true;
    this.list.start(); // by the rows it drew last
    this.rows = [];
    const out = this.lists(t, inbox, running, ending, n);
    this.list.hold(this.rows.map((r) => r.key));
    return out;
  }

  lists(t, inbox, running, ending, n) {
    const out = this.needs(t, inbox, 0, HOME_ABOVE);
    if (!n && !this.unfolded) return out;
    const at = HOME_ABOVE + out.length; // the Parked line's place in the scroll
    out.push(this.section(t, "home-parked", "Parked", this.link(t, "home-parked-show", this.unfolded ? "Hide" : `Show ${n}`, (cx) => {
      this.unfolded = !this.unfolded;
      this.at = this.over = this.asking = null;
      cx.notify();
    })));
    if (!this.unfolded) return out;
    const list = this.parked(t, running, ending, at + 1);
    // The command brings the line and the first few rows into view.
    if (this.reveal) this.view.rowsAt.scroll_to_item(at + Math.min(list.length, REVEAL));
    this.reveal = false;
    return [...out, ...list];
  }

  show(tab, cx) {
    if (tab === this.tab()) return;
    this.at = this.over = this.asking = this.first = null;
    this.view.ask(null, cx);
    setShared("astrolabe.asks.open", { ...shared("astrolabe.asks.open"), tab });
    cx.notify();
  }

  key(e, cx) {
    if (!this.handle.is_focused()) return; // the answer box has the keys while it is typed in
    if (e.key !== "escape") return;
    if (!this.asking && this.list.letGo(cx)) return void cx.stop_propagation(); // FORK(row-picks)
    if (!this.asking) return this.onHome ? undefined : this.view.closePanel();
    this.asking = null;
    cx.stop_propagation();
    cx.notify();
  }

  section(t, id, label, end = null) {
    return h_flex().id(id).flex_none().px(8).pt(12).pb(4).gap(8).items_center().text_size(TEXT.meta).text_color(t.dim)
      .child(div().flex_1().min_w(0).truncate().child(label)).when(Boolean(end), (el) => el.child(end));
  }

  // A row's first line: its mark, its name over who it is, and what stands at the end.
  head(t, { key, mark: m, title, sub, end, open = false, wrap = false }) {
    return h_flex().id(`tray-row-${key}`).flex_none().w_full().min_w(0).min_h(tall(48)).px(8).py(tall(4)).gap(8).items_center().rounded(RADIUS.card)
      .child(m)
      .child(v_flex().flex_1().min_w(0)
        .child(div().min_w(0).when(open, (el) => el.font_semibold().whitespace_normal()).when(!open, (el) => el.font_medium().truncate()).child(title))
        .when(Boolean(sub), (el) => el.child(div().min_w(0).when(!wrap, (x) => x.truncate()).text_size(TEXT.meta).text_color(t.dim).child(sub))))
      .when(Boolean(end), (el) => el.child(typeof end === "string" ? div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(end) : end));
  }

  // One button. `kind`: "go" is the gold one for what an agent is stopped on, "main" the filled one,
  // "bad" ends something; else a quiet outline.
  button(t, id, label, click, kind = "") {
    const own = look(t);
    const el = h_flex().id(id).flex_none().h(28).px(12).rounded(RADIUS.control).items_center().text_size(TEXT.meta).font_medium().cursor_pointer()
      .on_click((e, cx) => { cx.stop_propagation(); click(e, cx); }).child(label);
    if (kind === "go") return el.font_semibold().bg(own?.fill ?? t.accent).text_color(own?.ink ?? t.accent_foreground ?? t.background).hover(dim).active(dimMore);
    if (kind === "main") return el.bg(t.solid ?? t.foreground).text_color(t.solid_foreground ?? t.background).hover(dim).active(dimMore);
    const bad = kind === "bad";
    return el.border_1().border_color(bad ? t.blocked : t.input ?? t.border).text_color(bad ? t.blocked : t.foreground).hover(lift(t)).active(sink);
  }

  // A verb as { label, click } or, when it can't act, { label, why }.
  verb(t, id, act, kind) {
    return act.click ? this.button(t, id, act.label, act.click, kind).when(Boolean(act.tip), (el) => el.tooltip(act.tip)) : this.view.quiet(t, id, act.label, act.why);
  }

  // ── Needs you ──────────────────────────────────────────────────────────────

  // What each kind of row is, on one shape: { key, hot, title, sub, wait, acts() → its buttons, or
  // question: the desk question its body asks }.
  items(t, { relay, waiting, blocking, yours, reviews, later }) {
    const now = Date.now(), view = this.view;
    const age = (at) => (at ? shortAge(now - at) : "");
    // FORK(text-menu): the row's menu: where its button goes first, then its words. `act`: { label, click? }.
    const goes = (act, label = act.label) => ({ ...first((cx) => act.click(null, cx), label), off: !act.click });
    const link = (r) => r.open?.kind === "pr" && copy("Copy link", r.open.url, { long: true });
    const noun = (r) => (r.open?.kind === "ask" || (r.kind === "agent" && !["error", "attention"].includes(r.reason)) ? "question" : r.kind === "agent" ? "message" : "title");
    const plain = (r, hot) => ({
      noun: noun(r), text: r.title, kin: r.kind === "agent" && r.reason === "permission" ? null : "needs", dismiss: r.kind === "agent" ? dismissable(r) : null, // FORK(row-picks)
      menu: (i) => [r.open?.kind === "ask" ? first((cx) => this.pick(i, cx), this.shown === r.key ? "Close" : "Answer") : goes(view.rowAction(r), r.open?.kind === "pane" ? "Go to agent" : undefined),
        copy(`Copy ${noun(r)}`, r.title), link(r),
        ...(r.kind === "agent" && dismissable(r) ? [LINE, entry("Dismiss", () => run("agent.dismiss", { terminal: dismissable(r) }))] : [])],
      key: r.key, hot, title: r.title.replace(/\.$/, ""), sub: r.who ?? r.detail, wait: age(r.at),
      ...(r.open?.kind === "ask" ? { question: r } : { acts: () => [this.verb(t, `asks-open-${r.key}`, view.rowAction(r), hot && r.reason === "permission" ? "go" : "main")] }),
    });
    // A handoff's button is an answer, which no key gives: Return shows the row's buttons.
    const review = (r) => ({
      menu: (i) => [r.clearing || (r.review.kind === "handoff" && r.state === "open") ? first((cx) => this.pick(i, cx), this.shown === r.key ? "Close" : "Open") : goes(view.reviewAct(r)),
        copy("Copy title", r.title), ...(canClear(r) && !r.clearing && !view.answering?.has(r.key) ? [LINE, entry("Clear", () => run(`astrolabe-needs-you.clear:${r.key}`, {}))] : [])],
      key: r.key, hot: r.blocking && !r.clearing, title: `${r.label}: ${r.title}`, sub: r.who, wait: age(r.at),
      acts: () => (r.clearing ? [view.reviewCleared(t, r)] : [
        this.verb(t, `asks-open-${r.key}`, view.reviewAct(r), "main"),
        canApprove(r) && this.verb(t, `asks-approve-${r.key}`, view.approveAct(r)),
        canClear(r) && view.reviewClear(t, r),
      ].filter(Boolean)),
    });
    // An agent's question, answered on the app's own card. `card` draws the row's body.
    const asked = (f) => {
      const { who, open: at } = askedBy(f.session, shared("astrolabe.sessions"), panes());
      const chat = at && (() => { view.closePanel(); run(at.command, at.args); });
      return {
        menu: (i) => [first((cx) => this.pick(i, cx), this.shown === `form-${f.id}` ? "Close" : "Answer"), copy("Copy question", f.title), chat && entry("Open the chat", chat)],
        key: `form-${f.id}`, hot: true, title: f.title, sub: who, wait: "",
        card: () => view.question(f.id, chat && this.link(t, `asks-chat-${f.id}`, "Open the chat", chat)),
      };
    };
    const open = openReviews(reviews);
    // One answered here is done with, before forgectl's next read says so.
    const here = (r) => !view.answeredNow(r.key);
    return {
      hot: [
        ...open.filter((r) => r.blocking).map(review),
        ...relay.forms.map((f) => (f.asks ? asked(f) : { menu: () => [goes(view.formAct(f)), copy("Copy title", f.title)], key: `form-${f.id}`, hot: true, title: f.title, sub: "a form from the relay", wait: "", acts: () => [this.verb(t, `asks-open-form-${f.id}`, view.formAct(f), "main")] })),
        // Counted as one that waits: an approval may be in the file that can't be read.
        ...(relay.unreadable ? [{ menu: () => [first(() => run("astrolabe-needs-you.refresh", {}), "Read again")], key: "relay-unreadable", kin: null, hot: true, title: "The relay's state could not be read", sub: "an approval may be waiting that is not listed here", wait: "", acts: () => [this.button(t, "asks-open-relay-unreadable", "Read again", () => run("astrolabe-needs-you.refresh", {}), "main")] }] : []),
        ...waiting.map((r) => plain(r, true)),
        ...blocking.filter(here).map((r) => plain(r, true)),
      ],
      rest: [...open.filter((r) => !r.blocking).map(review), ...yours.filter(here).map((r) => plain(r, false))],
      later: later.filter(here).map((r) => plain(r, false)),
      changed: changedReviews(reviews).map((r) => ({ ...review(r), hot: false, sub: r.detail, chip: r.clearing ? null : REVIEW_CHIPS[r.state], acts: () => (r.clearing ? [view.reviewCleared(t, r)] : [
        r.state === "superseded" && this.verb(t, `asks-open-${r.key}`, view.reviewAct(r), "main"), canClear(r) && view.reviewClear(t, r)].filter(Boolean)) })),
    };
  }

  item(t, i) {
    const open = this.shown === i.key;
    const body = !open ? null : i.card ? i.card() : i.question ? this.view.askBody(t, i.question) : i.acts();
    const empty = Array.isArray(body) && body.length === 0;
    const own = look(t);
    // On Home, what is stopped on you is a card; everything else is a plain row. Under the look a row has an outline only while the keys are on it.
    const card = this.onHome && i.hot, at = this.at === i.key;
    return v_flex().id(`asks-${i.key}`).flex_none().min_w(0).rounded(RADIUS.card).border_1().border_color(at ? (card ? t.foreground : t.border) : card && !own ? t.accent : "#00000000")
      .when(card, (el) => el.mb(8).bg(t.surface))
      .when(open && !card, (el) => el.bg(t.hover))
      .when(this.picked(i.key), (el) => el.bg(t.selected))
      .child(this.menued(t, i.key, this.head(t, { ...i, open, end: i.chip ?? i.wait, mark: i.hot ? mark(own ? star(own.needs) : div().size(8).rounded(RADIUS.pill).bg(t.accent)) : spot(t.dim) })
        .cursor_pointer().when(!open, (el) => el.hover(lift(t)).active(sink))
        .on_click(this.click(i.key, (_e, cx) => this.pick(i, cx)))))
      .when(Boolean(body) && !empty, (el) => el.child(div().pl(32).pr(8).pt(4).pb(12).min_w(0)
        .child(Array.isArray(body) ? h_flex().gap(8).items_center().flex_wrap().children(body) : body)));
  }

  // `above`: what stands over these in the scroll.
  needs(t, inbox, parked, above = 0) {
    const { data, relay, recap } = inbox;
    const groups = this.items(t, inbox);
    const lines = recap ? recap.lines.map(recapLine) : [];
    const known = complete(data) && relay.read;
    const later = this.view.later ? groups.later : [];
    const all = [...groups.hot, ...groups.rest, ...later, ...groups.changed];
    // The first row is open until the person opens another or closes it; once theirs is done with, the
    // first again. An approval's own card is open already, so then none is.
    if (this.open !== null && !all.some((i) => i.key === this.open)) this.open = undefined;
    // A question that is open stays open while it waits: it may be half typed, or counting down with
    // its Undo, and what arrives above it must not fold it.
    const kept = groups.hot.find((i) => i.card && i.key === this.shown);
    const opened = kept ?? (relay.approvals.length ? null : groups.hot[0] ?? (this.onHome ? null : groups.rest[0]));
    this.shown = this.open === undefined ? opened?.key ?? null : this.open;
    this.first = all.find((i) => i.key === this.shown)?.question ?? null;

    const out = [];
    const add = (el) => { out.push(el); };
    const addItem = (i) => { this.rows.push({ kin: "needs", noun: "title", text: i.title, ...i, i: above + out.length, menu: () => i.menu(i) }); add(this.item(t, i)); };
    const notes = data ? sourceNotes(data.sources, data.failure) : [];
    const note = (id, says) => div().id(id).flex_none().px(8).py(4).text_size(TEXT.meta).text_color(t.dim).child(says);

    // An approval no one sees times out as a deny, so each is drawn whole, first, whatever is open.
    for (const a of relay.approvals) add(this.onHome ? div().flex_none().pb(4).child(this.view.approval(a)) : this.view.approval(a));
    groups.hot.forEach(addItem);
    if (groups.rest.length) {
      if (this.onHome || groups.hot.length || relay.approvals.length) add(this.section(t, "tray-rest", "Can wait", String(groups.rest.length)));
      groups.rest.forEach(addItem);
    }
    if (groups.later.length) {
      add(this.section(t, "asks-later", laterLine(inbox.later), this.link(t, "asks-later-show", this.view.later ? "Hide" : "Show", (cx) => { this.view.later = !this.view.later; cx.notify(); })));
      later.forEach(addItem);
    }
    if (groups.changed.length) {
      add(this.section(t, "tray-changed", "Changed since you looked"));
      groups.changed.forEach(addItem);
    }
    if (lines.length) {
      const spend = spendShown(recap.spend);
      add(this.section(t, "tray-away", `${lines.every((l) => l.status === "done") ? "Finished while" : "While"} you were away · ${awaySpan(recap.leftAt, recap.backAt)}${spend !== null ? ` · spent $${spend.toFixed(2)}` : ""}`,
        this.link(t, "asks-read", "Clear", () => setShared("astrolabe.recap", null))));
      for (const l of lines) {
        const go = l.pane ? () => { this.view.closePanel(); if (agents().some((a) => a.pane === l.pane)) run("pane.focus", { pane: l.pane }); } : null;
        if (go) this.rows.push({ key: `away-${l.address}`, kin: "away", noun: "name", text: l.name, i: above + out.length, menu: () => [first(go, "Go to agent"), copy("Copy name", l.name)] });
        add(this.menued(t, `away-${l.address}`, h_flex().id(`asks-recap-${l.address}`).flex_none().h(tall(32)).px(8).gap(8).items_center().rounded(RADIUS.card)
          .border_1().border_color(this.at === `away-${l.address}` ? t.border : "#00000000")
          .when(Boolean(go), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(this.click(`away-${l.address}`, go)))
          .when(this.picked(`away-${l.address}`), (el) => el.bg(t.selected))
          .child(l.status === "gone" ? spot(t.blocked) : mark(statusMark(t, { status: l.status, address: `away-${l.address}` }, { compact: true })))
          .child(div().flex_none().max_w(240).truncate().child(l.name))
          .child(div().flex_1().min_w(0).truncate().text_size(TEXT.meta).text_color(t.dim).child(l.text.replace(/\.$/, "").toLowerCase()))
          .when(Boolean(l.at), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(shortAge(Date.now() - l.at))))));
      }
    }
    if (!relay.read) add(note("asks-relay-reading", "Reading the relay's approvals…"));
    if (!known && !out.length && (data || !this.onHome)) add(note("asks-reading", data ? "The asks could not be read." : "Reading the asks…"));
    else if (!known && data && !all.length && !relay.approvals.length) add(note("asks-reading", "The asks could not be read."));
    // Never "nothing is waiting" on part of a read.
    // Home's heading says it.
    if (!out.length && !this.onHome) add(this.empty(t, "Nothing is waiting on you.", parked ? `${parked} parked` : ""));
    notes.forEach((says, i) => add(note(`asks-note-${i}`, says)));
    return out;
  }

  link(t, id, label, click) {
    return div().id(id).flex_none().cursor_pointer().hover(brighten(t)).active(dimMore).on_click((_e, cx) => click(cx)).child(label);
  }

  empty(t, says, more) {
    return v_flex().id("tray-empty").flex_none().py(32).items_center().gap(4)
      .child(div().text_color(t.muted).child(says))
      .when(Boolean(more), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(more)));
  }

  // ── Parked ─────────────────────────────────────────────────────────────────

  parked(t, running, ending, above = 0) {
    const now = Date.now();
    const clocks = shared("parked-end.since") ?? {};
    const options = layoutOptions();
    const limits = { shell: limitMs(options), agent: limitMs(options, "parked_agent_end") };
    const ended = endedRows(shared("parked-end.ended"), terminals(), ending, home());
    const idle = idleShells(running, clocks);
    const many = idle.length >= SWEEP_FROM;
    const loose = many ? running.filter((r) => !idle.includes(r)) : running;
    // An agent End was pressed on here that parked-end won't end without asking.
    const cant = shared("parked-end.cant");
    const refused = cant && cant.at >= this.since ? cant : null;
    // A question whose row went is not asked again.
    const asked = Array.isArray(this.asking) ? running.filter((r) => this.asking.includes(r.id)) : [];
    if (this.asking && !(this.asking === "*" ? many : asked.length ? this.list.taking.length === asked.length && asked.every((r) => this.list.taking.includes(r.id)) : running.some((r) => r.id === this.asking))) this.asking = null;
    const meta = (r) => (r.ended ? endedAgo(r.ended, now) : r.status === "working" ? "working"
      : r.status === "blocked" ? "needs you" : endsIn(clocks[r.id], r.status ? limits.agent : limits.shell, now) ?? "");

    const out = [], waits = waiting(terminals());
    let drawn = false; // the question over the picked ones
    const add = (r) => {
      if (this.asking && asked.includes(r) && !drawn) { drawn = true; out.push(this.endThese(t, asked)); }
      this.rows.push({ key: r.id, kin: waits.has(r.id) ? null : "parked", noun: "name", text: r.title, parked: r, i: above + out.length, menu: () => [first(() => this.back(r), "Bring back"), copy("Copy name", r.title), LINE,
        r.ended ? entry("Forget", () => run(`parked-end.forget:${r.id}`), { ends: true }) : entry(endAsk(r) ? "End…" : "End", (cx) => this.end(r, cx), { ends: true })] });
      const why = refusal(refused, r.id, terminals());
      out.push(why || this.asking === r.id ? this.confirm(t, r, why) : this.row(t, r, meta(r)));
    };
    loose.forEach(add);
    if (many) {
      out.push(this.asking === "*"
        ? this.ask(t, "sweep", { title: `End ${idle.length} idle shells?`, says: "Nothing runs in them. They can't be brought back." }, "End them", "Keep them",
          () => run(`parked-end.sweep:${now}`), () => {})
        : this.section(t, "tray-idle", `${idle.length} idle shells`, this.link(t, "tray-sweep", "End all", (cx) => { this.asking = "*"; cx.notify(); })));
      idle.forEach(add);
    }
    if (ended.length) {
      out.push(this.section(t, "tray-ended", "Ended, can come back"));
      ended.forEach(add);
    }
    if (!out.length) out.push(this.empty(t, "Nothing parked.", "Park a pane to keep it running out of sight."));
    return out;
  }

  row(t, r, meta) {
    const on = this.over === r.id || this.at === r.id;
    const several = this.picked(r.id) && this.list.picked.size > 1; // its own buttons would act on it alone
    const m = r.ended ? mark(div().size(8).rounded(RADIUS.pill).border_1().border_dashed().border_color(t.dim))
      : r.status === "working" || r.status === "blocked" ? mark(statusMark(t, { status: r.status, address: r.id }, { compact: true })) : spot(t.dim);
    // The second click of a double on Keep it, or on End it in the row above, lands here and is meant for neither.
    const once = (act) => (e, cx) => { if (!doubled(e)) act(cx); };
    const back = once(() => this.back(r));
    const buttons = () => h_flex().flex_none().gap(8)
      .child(this.button(t, `pk-back-${r.id}`, "Bring back", back))
      .child(r.ended ? this.button(t, `pk-forget-${r.id}`, "Forget", once(() => run(`parked-end.forget:${r.id}`)))
        : this.button(t, `pk-end-${r.id}`, "End", once((cx) => this.end(r, cx))));
    return this.menued(t, r.id, this.head(t, { key: r.id, mark: m, title: r.title, sub: r.sub, end: on && !several ? buttons() : meta }))
      .border_1().border_color(this.at === r.id ? t.border : "#00000000").cursor_pointer().hover(lift(t)).active(sink)
      .when(this.picked(r.id), (el) => el.bg(t.selected))
      .on_hover((over, cx) => {
        if (over) this.over = r.id;
        else if (this.over === r.id) this.over = null;
        cx.notify();
      })
      .on_click(this.click(r.id, back));
  }

  // FORK(row-picks): the question over the picked ones, when some can't come back.
  endThese(t, rows) {
    const lost = rows.filter((r) => endAsk(r) && !r.kids).length, kids = rows.some((r) => r.kids);
    const says = [lost === rows.length ? "They can't be brought back." : lost && `${lost} of them can't be brought back.`, kids && "Helpers end too, and can't be brought back."].filter(Boolean).join(" ");
    return this.ask(t, "picked", { title: `End ${rows.length}${kids ? " and their helpers" : ""}?`, says }, "End them", "Keep them", () => {
      const going = this.unasking(rows), agents = going.filter((r) => r.status).map((r) => r.id);
      this.list.picked.clear();
      if (agents.length) run(`parked-end.endpicked:${agents.join(",")}`);
      for (const r of going) if (!r.status) run("terminal.kill", { terminal: r.id });
    }, () => {});
  }

  // Of these, the ones that don't wait for an answer now, nor a helper of theirs: one may have come to a question while the menu or the question here was open.
  unasking(rows) {
    const asks = waiting(terminals()), kept = rows.filter((r) => !asks.has(r.id));
    if (kept.length < rows.length) notify({ title: `Kept ${rows.length - kept.length} waiting for you`, level: "info" });
    return kept;
  }

  endAll(picked, cx) {
    const rows = this.unasking(picked);
    if (!rows.length) return;
    if (rows.some((r) => endAsk(r))) this.asking = rows.map((r) => r.id);
    else {
      this.list.letGo(cx);
      run(`parked-end.endpicked:${rows.map((r) => r.id).join(",")}`);
    }
    cx.notify();
  }

  // `why`: parked-end just said this agent can't come back, so End it means for good.
  confirm(t, r, why) {
    const forget = () => { if (shared("parked-end.cant")?.terminal === r.id) setShared("parked-end.cant", null); };
    return this.ask(t, r.id, endAsk(r, why) ?? endAsk({ ...r, status: null }), "End it", "Keep it",
      () => {
        const still = why && refusal(shared("parked-end.cant"), r.id, terminals()); // else parked-end looks again
        forget();
        run(...(r.status && !still ? [`parked-end.end:${r.id}`] : ["terminal.kill", { terminal: r.id }]));
      }, forget, why ? shared("parked-end.cant")?.at : 0);
  }

  // A question in a row's place, with verbs for answers. The yes stands at the end, where the button that asked
  // was, so the pointer stays. A double click there is no answer, nor is a click as the question comes up by
  // itself (`since`). They stay at a two-line row's height when the words need more lines.
  ask(t, key, { title, says }, yes, no, end, keep, since = 0) {
    const done = (act) => (_e, cx) => { act(); this.asking = null; cx.notify(); };
    const sure = (e, cx) => { if (!doubled(e) && Date.now() - since >= READ_MS) done(end)(e, cx); };
    return this.head(t, { key, mark: spot(t.dim), title, sub: says, open: true, wrap: true, end: h_flex().flex_none().gap(8)
      .self_start().min_h(tall(48) - 2 * tall(4) - 2) // what `head` leaves inside its padding and border
      .child(v_flex().child(" ").child(div().text_size(TEXT.meta).child(" "))) // as tall as the row's two lines, at any text size
      .child(this.button(t, `pk-no-${key}`, no, done(keep))).child(this.button(t, `pk-yes-${key}`, yes, sure, "bad")) }).border_1().border_color("#00000000").bg(t.hover);
  }

  // An agent that can come back ends at once, with Undo; anything else asks first.
  end(r, cx) {
    if (endAsk(r)) this.asking = r.id;
    else run(`parked-end.end:${r.id}`);
    cx.notify();
  }

  // Back in a tab of the space shown, or of one on this computer: terminal.keep takes no other.
  back(rows) {
    const ended = [rows].flat().filter((r) => r.ended), running = [rows].flat().filter((r) => !r.ended);
    for (const r of ended) run(`parked-end.restore:${r.id}`);
    if (running.length) {
      const all = spaces(), shown = all.find((s) => s.id === focused()?.space);
      const here = shown && !shown.machine ? shown : all.find((s) => !s.machine);
      if (!here) return void notify({ title: "Parked", body: "No space on this computer to open it in: open one, then try again.", level: "warning" });
      if (here !== shown) run("space.select", { id: here.id });
      for (const r of running) run("terminal.keep", { terminal: r.id, place: "tab" });
    }
    this.view.closePanel();
  }
}

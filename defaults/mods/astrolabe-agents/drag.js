// FORK(tab-batch): drag a sidebar row onto a project to move its tab there; a picked row takes every
// pick along. A row stands for its tab, and a tab moves whole, its agents still running. Letting go
// anywhere else moves nothing. The move happens at once, and its notice offers Undo.
// FORK(tab-join): dropped on an agent's row instead, the tab joins that agent's, side by side (Cameron,
// 2026-12-27).

import { div } from "gpui-kit";
import { h_flex } from "gpui-base";
import { notify, panes, run, setShared, settings, shared, spaces } from "herdr";
import { TEXT, RADIUS, tall } from "astrolabe/tokens.js";
import { UNDO_KEY, undoRecord } from "./undo.js";

const START_PX = 5; // a press that moves less is a click
const CLICK_MS = 150; // the click a drag's release can still send is not one
const LAND_MS = 3000;
const LAND_REMOTE_MS = 8000; // another machine's core answers slower
const POLL_MS = 80;
const UNDO_MS = 20_000; // docs/fork/interactions.md; the foot offers it for longer (undo.js)

const plural = (n) => `${n} tab${n === 1 ? "" : "s"}`;
const homeOf = (tab) => spaces().find((s) => (s.tabs ?? []).some((c) => c.id === tab)) ?? null;

// The color a picked row fills with: the theme's violet, see-through so hover and the row's own text
// stay plain. `strong`: under the pointer.
export const pickFill = (t, strong = false) => (/^#[0-9a-f]{6}$/i.test(t.ansi13 ?? "") ? `${t.ansi13}${strong ? "55" : "40"}` : t.selected);

export class RowDrag {
  constructor(unpick, readsTab = () => null) {
    this.unpick = unpick; // takes tabs that moved out of the picks
    this.readsTab = readsTab; // the pane that reads a tab's name, which a join would take from it: { pane, name }
    this.at = null; // { tabs, name, from, x, y, wide, live, over, row, hit } from the press to the release
    this.ended = 0;
    this.moves = new Map(); // what each notice's Undo puts back: number -> { to, tabs: [{ id, space, index }] }
    this.joins = new Map(); // what each join's Undo takes apart: number -> { into, tabs: [id], named: Map(id -> { pane, name }) }
    this.count = 0;
  }

  get live() { return this.at?.live === true; }
  get over() { return this.live ? this.at.over : null; }
  has(tab) { return this.live && this.at.tabs.includes(tab); }
  // Whether a click now is only the end of a drag.
  clicked() { return this.live || Date.now() - this.ended < CLICK_MS; }

  // A press on a row: `tabs` go if it turns into a drag. Nothing shows until the pointer moves.
  press(tabs, name) {
    return (e) => { this.at = e?.position && tabs.length ? { tabs, name, from: e.position, x: 0, y: 0, wide: 0, live: false, over: null, row: null, hit: false } : null; };
  }

  // Every move of the pointer in the window; `e` measures from the sidebar's own corner.
  move(e, cx) {
    const d = this.at;
    if (!d) return;
    if (e.pressed_button !== "left") return this.end(cx);
    const z = settings().zoom || 1;
    if (!d.live && Math.hypot(e.position.x - d.from.x, e.position.y - d.from.y) < START_PX * z) return;
    d.live = true;
    d.x = (e.local_position?.x ?? 0) / z;
    d.y = (e.local_position?.y ?? 0) / z;
    d.wide = (e.bounds?.width ?? 0) / z;
    if (this.outside(e)) d.over = d.row = null;
    cx.notify();
  }

  outside(e) {
    const { x = 0, y = 0 } = e.local_position ?? {}, { width = Infinity, height = Infinity } = e.bounds ?? {};
    return x < 0 || y < 0 || x > width || y > height;
  }

  // Tabs don't cross machines, and a project that already holds them all is no move.
  can(id) {
    const space = spaces().find((s) => s.id === id);
    const homes = (this.at?.tabs ?? []).map(homeOf).filter(Boolean);
    return Boolean(space) && homes.length > 0 && homes.every((s) => (s.machine ?? null) === (space.machine ?? null)) && homes.some((s) => s.id !== id);
  }

  // Makes `el`, a project's row or one under it, a place to let go. Only during a drag.
  into(el, id) {
    if (!this.live || !this.can(id)) return el;
    return el
      .on_mouse_move((_e, cx) => {
        if (!this.live) return;
        this.at.hit = true;
        if (this.at.over === id) return;
        this.at.over = id;
        this.at.row = null;
        cx.notify();
      })
      .on_mouse_up("left", (_e, cx) => this.drop(id, cx));
  }

  // FORK(tab-join): whether the dragged tabs can join `tab`: on its machine, and it isn't one of them.
  canJoin(tab) {
    const to = homeOf(tab);
    const homes = (this.at?.tabs ?? []).map(homeOf).filter(Boolean);
    return Boolean(to) && homes.length > 0 && !this.has(tab) && homes.every((s) => (s.machine ?? null) === (to.machine ?? null));
  }

  // Makes `el`, row `key` of an agent's tab, a place to join that tab. Only during a drag. `name`: what
  // the row reads.
  onto(el, tab, key, name) {
    if (!this.live || !this.canJoin(tab)) return null;
    return el
      .on_mouse_move((_e, cx) => {
        if (!this.live) return;
        this.at.hit = true;
        if (this.at.row === key) return;
        this.at.over = `tab:${tab}`;
        this.at.row = key;
        cx.notify();
      })
      .on_mouse_up("left", (_e, cx) => this.dropOnto(tab, key, name, cx));
  }

  // The row that says "Join this tab".
  joining(key) { return this.live && this.at.row === key; }

  dropOnto(tab, key, name, cx) {
    // Only the row that says it: rows can shift under a still pointer.
    if (!this.joining(key) || !this.canJoin(tab)) return this.end(cx);
    const { tabs, name: what } = this.at;
    this.end(cx);
    cx.spawn((cx) => this.join(cx, tabs.filter((x) => homeOf(x)), what, tab, name));
  }

  async join(cx, tabs, what, into, name) {
    run("astrolabe-projects.main", {}); // Home lets go, so what joined is in sight
    const was = new Map(tabs.map((x) => [x, homeOf(x)]));
    const reads = new Map(tabs.map((x) => [x, this.readsTab(x)]));
    for (const from of tabs) run("tab.arrange", { id: into, from, how: "side-by-side" });
    const joined = () => (homeOf(into) ? tabs.filter((x) => !homeOf(x)) : []);
    for (let left = LAND_MS; left > 0 && joined().length < tabs.length; left -= POLL_MS) await cx.sleep(POLL_MS);
    const done = joined();
    this.unpick(done);
    if (!done.length) return notify({ title: `Nothing joined ${name}`, body: "A terminal there may still be opening or closing. Drag it again to retry.", level: "warning" });
    const key = String(++this.count);
    const undo = `astrolabe-agents.unjoin:${key}`;
    // A session keeps the name it went by, so two side by side don't read alike.
    const named = new Map(done.filter((x) => reads.get(x)).map((x) => [x, reads.get(x)]));
    for (const { pane, name } of named.values()) run("pane.rename", { pane, name });
    this.joins.set(key, { into, tabs: done, named });
    for (const old of [...this.joins.keys()].slice(0, -20)) this.joins.delete(old);
    setShared(UNDO_KEY, undoRecord(`Joined ${plural(done.length)}`, undo));
    const all = done.length === tabs.length;
    // A project whose last tab left has closed, so Undo has only the other tab's project to put it in.
    const shut = [...new Map(done.map((x) => was.get(x)).filter((s) => !spaces().some((o) => o.id === s.id)).map((s) => [s.id, s.name])).values()];
    const body = [
      !all && "The rest stayed where they were. Drag them again to retry.",
      shut.length > 0 && `${shut.length > 2 ? `${shut.length} projects` : shut.join(" and ")} had no tab left and closed, so Undo puts its tab in ${homeOf(into)?.name || "this project"}.`,
    ].filter(Boolean).join(" ");
    notify({
      title: !all ? `Joined ${done.length} of ${plural(tabs.length)} to ${name}` : tabs.length === 1 ? `${what} joined ${name}` : `${plural(tabs.length)} joined ${name}`,
      level: all ? "success" : "warning",
      ...(body ? { body } : {}),
      timeout: UNDO_MS, verb: "Undo", action: { name: undo },
    });
  }

  // A join notice's Undo: each tab on its own again, the last to join first. One the app refused (its
  // terminals may still be settling in; the app says why) can be undone again from the notice that says so.
  async unjoin(key, cx) {
    const join = this.joins.get(key);
    if (!join) return;
    this.joins.delete(key);
    if (shared(UNDO_KEY)?.action === `astrolabe-agents.unjoin:${key}`) setShared(UNDO_KEY, null);
    for (const from of [...join.tabs].reverse()) run("tab.arrange", { id: join.into, from, how: "apart" });
    const still = () => join.tabs.filter((x) => !homeOf(x));
    for (let left = LAND_MS; left > 0 && still().length; left -= POLL_MS) await cx.sleep(POLL_MS);
    const rest = still();
    // Back in its own tab it reads that tab's name again. One renamed since keeps its new name.
    for (const [x, { pane, name }] of join.named) {
      if (!rest.includes(x) && panes().some((p) => p.pane === pane && p.name === name)) run("pane.rename", { pane, name: "" });
    }
    if (!rest.length) return;
    this.joins.set(key, { into: join.into, tabs: rest, named: new Map([...join.named].filter(([x]) => rest.includes(x))) });
    const undo = `astrolabe-agents.unjoin:${key}`;
    if (!shared(UNDO_KEY)) setShared(UNDO_KEY, undoRecord(`Joined ${plural(rest.length)}`, undo)); // a newer one keeps the line
    notify({ title: `${plural(rest.length)} not taken apart`, body: "Still settling in, closed since, or the only one left in its tab.", level: "warning", timeout: UNDO_MS, verb: "Undo", action: { name: undo } });
  }

  // The sidebar around the rows. It hears a move after the row under the pointer does, so a move no
  // row took is over no project.
  around(el) {
    return el.relative().on_window_mouse_move((e, cx) => this.move(e, cx)).when(this.live, (all) => all
      // Let go over a pane. Over the sidebar the row, then the sidebar, hears it after this does.
      .on_window_mouse_up("left", (e, cx) => { if (this.outside(e)) this.end(cx); })
      .on_mouse_move((_e, cx) => {
        const d = this.at;
        if (!d) return;
        if (!d.hit && d.over !== null) { d.over = d.row = null; cx.notify(); }
        d.hit = false;
      })
      .on_mouse_up("left", (_e, cx) => this.end(cx)));
  }

  end(cx) {
    if (this.at?.live) this.ended = Date.now();
    this.at = null;
    cx?.notify?.();
  }

  drop(id, cx) {
    // Only the project that says "Drop to move here": rows can shift under a still pointer.
    if (this.over !== id || !this.can(id)) return this.end(cx);
    const back = [], already = [];
    for (const tab of this.at.tabs) {
      const s = homeOf(tab);
      if (s?.id === id) already.push(tab);
      else if (s) back.push({ id: tab, space: s.id, from: s.name || "Untitled", index: s.tabs.findIndex((c) => c.id === tab) + 1 });
    }
    this.end(cx);
    if (already.length) this.unpick(already);
    cx.spawn((cx) => this.send(cx, back, id));
  }

  async send(cx, tabs, id) {
    for (const x of tabs) run("tab.move_to_space", { space: id, id: x.id });
    const there = () => tabs.filter((x) => homeOf(x.id)?.id === id);
    const far = Boolean(spaces().find((s) => s.id === id)?.machine);
    for (let left = far ? LAND_REMOTE_MS : LAND_MS; left > 0 && there().length < tabs.length; left -= POLL_MS) await cx.sleep(POLL_MS);
    const moved = there();
    const name = spaces().find((s) => s.id === id)?.name || "the project";
    if (moved.length) this.unpick(moved.map((x) => x.id));
    // A project whose last tab left has closed, so that tab has nothing to go back into.
    const back = moved.filter((x) => spaces().some((s) => s.id === x.space));
    const shut = [...new Set(moved.filter((x) => !back.includes(x)).map((x) => x.from))];
    const key = String(++this.count);
    if (back.length) this.moves.set(key, { to: id, tabs: back });
    for (const old of [...this.moves.keys()].slice(0, -20)) this.moves.delete(old);
    const all = moved.length === tabs.length;
    const body = [
      !all && "The rest stayed where they were. Drag them again to retry.",
      shut.length > 0 && `${shut.length > 2 ? `${shut.length} projects` : shut.join(" and ")} had no tab left and closed${back.length ? ", so Undo leaves its tabs here" : ", so this can't be undone"}.`,
    ].filter(Boolean).join(" ");
    if (back.length) setShared(UNDO_KEY, undoRecord(`Moved ${plural(moved.length)}`, `astrolabe-agents.unmove:${key}`));
    notify({
      title: all ? `Moved ${plural(moved.length)} to ${name}` : moved.length ? `Moved ${moved.length} of ${plural(tabs.length)} to ${name}` : `Nothing moved to ${name}`,
      level: all ? "success" : "warning",
      ...(body ? { body } : {}),
      ...(back.length ? { timeout: UNDO_MS, verb: "Undo", action: { name: `astrolabe-agents.unmove:${key}` } } : {}),
    });
  }

  // A notice's Undo: each tab back to its project and its place there, the first place first. One moved
  // again since stays where it is now.
  undo(key) {
    const move = this.moves.get(key);
    if (!move) return;
    this.moves.delete(key);
    if (shared(UNDO_KEY)?.action === `astrolabe-agents.unmove:${key}`) setShared(UNDO_KEY, null);
    let kept = 0;
    for (const x of [...move.tabs].sort((a, b) => a.index - b.index)) {
      if (homeOf(x.id)?.id === move.to && spaces().some((s) => s.id === x.space)) run("tab.move_to_space", { space: x.space, id: x.id, index: x.index });
      else kept++;
    }
    if (kept) notify({ title: `${plural(kept)} not moved back`, body: "Closed or moved since, or the old project is gone.", level: "warning" });
  }

  // What the pointer carries: the row's name, and how many more come along.
  ghost(t) {
    const d = this.at;
    const room = Math.max(120, (d.wide || 268) - 24);
    return div().id("drag-ghost").absolute().left(Math.max(8, Math.min(d.x + 12, d.wide - 132))).top(d.y + 8).max_w(Math.min(room, 220))
      .rounded(RADIUS.card).bg(t.popover).shadow_md()
      .child(h_flex().h(tall(30)).px(12).gap(8).items_center().rounded(RADIUS.card).bg(pickFill(t, true)).text_size(TEXT.body).text_color(t.foreground)
        .child(div().min_w(0).truncate().child(d.name))
        .when(d.tabs.length > 1, (el) => el.child(div().flex_none().font_medium().child(`+${d.tabs.length - 1}`))));
  }
}

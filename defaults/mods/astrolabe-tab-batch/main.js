// FORK(tab-batch): act on several sidebar rows at once (Cameron, 2026-12-18). The sidebar
// (astrolabe-agents) picks rows with ⌘-click and ⇧-click; a row stands for its tab. Right-click
// opens this mod as a popup menu (props { part: "menu", tabs }), and its Move items open it again as
// a dialog (props { part: "move", tabs, start: "new" | "space" }) that moves the whole tabs, panes
// and running agents with them, to a new space or another space on the same machine
// (tab.move_to_space). Once it acts it clears the picks (shared PICKS_KEY).

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { run, props, closeOverlay, openOverlay, notify, theme, spaces, agents, setShared, checking } from "herdr";
import { TEXT, RADIUS, lift, sink } from "./tokens.js";

// astrolabe-agents/tree.js PICKS_KEY (a mod can't import another mod's code).
const PICKS_KEY = "astrolabe.picked";
const STEP_MS = 3000;
const REMOTE_STEP_MS = 8000; // another machine's core answers slower
const POLL_MS = 80;
// Modal: a click beside the dialog would close it, and closing cancels a move part way.
export const DIALOG = { width: 460, height: 400, modal: true };

async function waitFor(cx, ok, ms = STEP_MS) {
  for (let left = ms; left > 0; left -= POLL_MS) {
    if (ok()) return true;
    await cx.sleep(POLL_MS);
  }
  return ok();
}

const spaceOfTab = (sps, tab) => sps.find((s) => (s?.tabs ?? []).some((c) => c?.id === tab)) ?? null;
const plural = (n, one, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

// The tabs to act on, as they are now: [{ id, name, space, machine, folder, agents }]. A tab that
// has gone drops out; so does one on another machine than the first (tabs don't cross machines).
export function batchOf(ids, sps, ags) {
  const out = [];
  for (const id of Array.isArray(ids) ? ids : []) {
    if (typeof id !== "string" || out.some((b) => b.id === id)) continue;
    const s = spaceOfTab(sps, id);
    if (!s) continue;
    const machine = s.machine ?? null;
    if (out.length && out[0].machine !== machine) continue;
    const tab = s.tabs.find((c) => c.id === id);
    out.push({ id, name: tab?.name ?? id, space: s.id, machine, folder: s.folder ?? "", agents: (ags ?? []).filter((a) => a?.tab === id).length });
  }
  return out;
}

// "3 tabs · 7 agents"
export function countText(batch) {
  const n = batch.reduce((k, b) => k + b.agents, 0);
  return `${plural(batch.length, "tab")} · ${n ? plural(n, "agent") : "no agents"}`;
}

// The spaces a batch can move to: on its machine, leaving out one that already holds every tab.
export function targetsOf(batch, sps) {
  if (!batch.length) return [];
  const m = batch[0].machine;
  return sps.filter((s) => (s.machine ?? null) === m && !batch.every((b) => b.space === s.id));
}

// The menu: [label, icon, { start }, off]. An item that can't run stays, dim, with why (`off`), so
// the menu keeps one height (the sidebar sizes the popup before it opens).
export function menuItems(batch, sps) {
  if (!batch.length) return [];
  const none = targetsOf(batch, sps).length === 0;
  return [
    ["Move to new space…", "folder-plus", { start: "new" }, null],
    ["Move to space…", "layers", { start: "space" }, none ? "no other space" : null],
  ];
}

// Moves the batch: target { kind: "space", id } or { kind: "new", name }. A new space starts in the
// first tab's space folder, on its machine; space.new opens it with a shell tab, which closes once
// a moved tab is there. -> { space, moved } or { error }.
export async function moveTabs(cx, batch, target, wait = waitFor) {
  if (!batch.length) return { error: "no tab to move" };
  const m = batch[0].machine;
  const ms = m ? REMOTE_STEP_MS : STEP_MS;
  let space = target.kind === "space" ? target.id : null;
  let shell = null;
  if (target.kind === "new") {
    const before = new Set(spaces().map((s) => s.id));
    const name = String(target.name ?? "").trim();
    // Its first tab gets a one-off name, so the wait below finds this space and no other.
    const mark = `moving ${Date.now().toString(36)}${Math.random().toString(36).slice(2, 8)}`;
    run("space.new", { ...(name ? { name } : {}), ...(batch[0].folder ? { folder: batch[0].folder } : {}), tab: mark, machine: m ?? "" });
    let made = null;
    // The space this call opened: new, on the machine, holding only its shell tab, named `mark`.
    const ours = (s) => !before.has(s.id) && (s.machine ?? null) === m && s.tabs.length === 1 && s.tabs[0]?.name === mark;
    const ok = await wait(cx, () => {
      made = spaces().find(ours) ?? null;
      return Boolean(made);
    }, ms);
    if (!ok) return { error: "the new space didn't open" };
    space = made.id;
    shell = made.tabs[0].id;
  }
  if (!spaces().some((s) => s.id === space)) return { error: "that space has closed" };
  for (const b of batch) run("tab.move_to_space", { space, id: b.id });
  const here = () => batch.filter((b) => spaceOfTab(spaces(), b.id)?.id === space).length;
  await wait(cx, () => here() === batch.length, ms);
  const moved = here();
  // The shell tab (found by its one-off name) closes, ending its shell, only while it is still in
  // the new space beside a moved tab.
  if (shell && moved > 0 && spaceOfTab(spaces(), shell)?.id === space) run("tab.close", { id: shell, confirmed: true });
  return { space, moved };
}

export default class TabBatch extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.part = p.part === "move" ? "move" : "menu";
    this.ids = Array.isArray(p.tabs) ? p.tabs : [];
    this.handle = cx.focus_handle();
    this.busy = false;
    // The menu's row, or the dialog's: 0 is New space, then each target space.
    this.at = this.part === "move" && p.start === "space" ? 1 : 0;
    if (this.part === "move") {
      this.input = InputState.new({ placeholder: "Name (empty: called after its folder)" });
      this.input.on("change", (_e, cx) => { this.at = 0; cx.notify(); });
      this.input.on("submit", (_e, cx) => this.choose(cx));
      if (this.at === 0) this.input.focus();
      else this.handle.focus();
      if (!checking() && this.at === 0) cx.timer.after(400, () => this.input.focus());
    } else {
      this.handle.focus();
    }
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  batch() {
    return batchOf(this.ids, spaces(), agents());
  }

  pickMenu(item) {
    if (!item || item[3]) return;
    this.dismiss();
    openOverlay({ mod: "astrolabe-tab-batch", kind: "dialog", ...DIALOG, props: { part: "move", tabs: this.ids, start: item[2].start } });
  }

  choose(cx) {
    if (this.busy) return;
    const batch = this.batch();
    if (!batch.length) {
      notify({ title: "Move tabs", body: "Those tabs have closed; nothing moved.", level: "warning" });
      return this.dismiss();
    }
    const list = targetsOf(batch, spaces());
    const target = this.at === 0 ? { kind: "new", name: this.input?.value() ?? "" } : list[this.at - 1] ? { kind: "space", id: list[this.at - 1].id } : null;
    if (!target) return;
    this.busy = true;
    cx.notify();
    // The dialog stays open until the move ends: closing it cancels this task.
    cx.spawn(async (cx) => {
      let r;
      try {
        r = await moveTabs(cx, batch, target);
      } catch (err) {
        r = { error: String(err?.message ?? err) };
      }
      // Picks stay after a failure, so the move can be tried again.
      if (!r.error && r.moved > 0) setShared(PICKS_KEY, []);
      const where = spaces().find((s) => s.id === r.space);
      if (r.error) notify({ title: "Move tabs", body: `Stopped: ${r.error}.`, level: "error" });
      else if (r.moved === 0) notify({ title: "Move tabs", body: `Nothing moved to ${where?.name ?? "the space"}.`, level: "warning" });
      else if (r.moved < batch.length) notify({ title: "Move tabs", body: `Moved ${r.moved} of ${plural(batch.length, "tab")} to ${where?.name ?? "the space"}.`, level: "warning" });
      else notify({ title: "Move tabs", body: `Moved ${plural(r.moved, "tab")} to ${where?.name ?? "the space"}`, level: "success", action: { name: "space.select", args: { id: r.space } } });
      this.dismiss();
    });
  }

  renderMenu(t) {
    const batch = this.batch();
    const list = menuItems(batch, spaces());
    return v_flex()
      .id("tab-batch-menu")
      .track_focus(this.handle)
      .w_full()
      .min_h(0)
      .p(4)
      .bg(t.popover)
      .text_size(TEXT.meta)
      .on_key_down((e, cx) => {
        const n = Math.max(1, list.length);
        // Up and down skip an item that can't run.
        const step = (d) => { for (let k = 0; k < n; k++) { this.at = (this.at + d + n) % n; if (!list[this.at]?.[3]) break; } };
        if (e.key === "down") step(1);
        else if (e.key === "up") step(-1);
        else if (e.key === "enter") this.pickMenu(list[this.at]);
        else if (e.key === "escape") this.dismiss();
        else return;
        cx.notify();
      })
      .child(div().px(8).pt(4).pb(4).text_color(t.dim).child(batch.length ? countText(batch) : "Those tabs have closed."))
      .children(list.map((it, i) => h_flex()
        .id(`tb-mi-${i}`)
        .h(31)
        .px(8)
        .gap(8)
        .rounded(RADIUS.card)
        .items_center()
        .text_color(it[3] ? t.dim : t.foreground)
        .when(i === this.at && !it[3], (el) => el.bg(t.selected))
        .when(!it[3], (el) => el.hover(lift(t)).active(sink).on_click(() => this.pickMenu(it)))
        .child(svg(`mods/workspace-chrome/${it[1]}.svg`).size(14).flex_none().text_color(it[3] ? t.dim : t.muted))
        .child(div().flex_1().child(it[0]))
        .when(Boolean(it[3]), (el) => el.child(div().flex_none().text_color(t.dim).child(it[3])))));
  }

  renderMove(t) {
    const batch = this.batch();
    const list = targetsOf(batch, spaces());
    const rows = 1 + list.length;
    if (this.at >= rows) this.at = rows - 1;
    const kbd = (k) => div().px(4).h(18).flex_none().flex().items_center().rounded(RADIUS.control).border_1().border_color(t.border).text_size(TEXT.meta).text_color(t.muted).child(k);
    const hint = (k, what) => h_flex().gap(4).items_center().child(kbd(k)).child(div().child(what));
    const row = (i) => h_flex().id(`tb-${i}`).mx(4).px(12).h(32).flex_none().rounded(RADIUS.control).gap(12).items_center().cursor_pointer()
      .when(i === this.at, (el) => el.bg(t.selected))
      .hover(lift(t)).active(sink)
      .on_click((_e, cx) => { this.at = i; this.choose(cx); });
    const names = batch.map((b) => b.name).join(", ");
    return v_flex()
      .id("tab-batch-move")
      .track_focus(this.handle)
      .size_full()
      .min_h(0)
      .p(16)
      .gap(8)
      .bg(t.popover)
      .text_size(TEXT.body)
      .on_key_down((e, cx) => {
        if (this.busy) return cx.stop_propagation();
        if (e.key === "escape") return this.dismiss();
        if (e.key === "enter" && this.at > 0) return this.choose(cx);
        if (e.key === "down") this.at = (this.at + 1) % rows;
        else if (e.key === "up") this.at = (this.at + rows - 1) % rows;
        else return;
        if (this.at === 0) this.input.focus();
        else this.handle.focus();
        cx.stop_propagation();
        cx.notify();
      })
      .child(h_flex().items_center().gap(8)
        .child(div().flex_none().text_size(TEXT.body).font_semibold().text_color(t.foreground).child(`Move ${plural(batch.length, "tab")}`))
        .child(div().flex_1().truncate().text_size(TEXT.meta).text_color(t.dim).child(names))
        .child(kbd("esc")))
      .when(this.busy, (el) => el.child(div().px(12).text_color(t.muted).child("Moving…")))
      .when(!this.busy && !batch.length, (el) => el.child(div().px(12).text_color(t.dim).child("Those tabs have closed.")))
      .when(!this.busy && batch.length > 0, (el) => el
        .child(row(0).text_color(t.foreground)
          .child(svg("mods/workspace-chrome/folder-plus.svg").size(14).flex_none().text_color(t.accent))
          .child(div().flex_1().child("New space"))
          .when(this.at === 0, (r) => r.child(kbd("↵"))))
        .child(h_flex().h(32).flex_none().ml(42) // grid-exempt: 4 + 12 + 14 + 12 puts the box under the New space label
          .mr(4).px(12).items_center().rounded(RADIUS.card).border_1().border_color(this.at === 0 ? t.accent : t.border).bg(t.background)
          .child(Input.new(this.input).flex_1().h_full().text_size(TEXT.body).text_color(t.foreground)))
        .child(div().h(1).mx(4).my(2).flex_none().bg(t.border))
        .when(list.length > 0, (el) => el.child(h_flex().px(16).pt(2).gap(4).text_size(TEXT.meta).text_color(t.dim)
          .child(div().font_semibold().text_color(t.muted).child("Spaces"))
          .child(div().child(batch[0].machine ? `· on ${batch[0].machine}` : "· this computer"))))
        .child(v_flex().flex_1().min_h(0).gap(1).overflow_y_scrollbar().children(list.map((s, k) => row(k + 1).text_color(t.foreground)
          .child(svg("mods/workspace-chrome/layers.svg").size(14).flex_none().text_color(t.dim))
          .child(div().flex_1().truncate().child(s.name))
          .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(plural((s.tabs ?? []).length, "tab")))))))
      .child(h_flex().flex_none().gap(12).items_center().text_size(TEXT.meta).text_color(t.dim)
        .child(hint("↵", "move"))
        .child(hint("↑↓", "pick"))
        .child(div().flex_1())
        .child(div().child("panes and agents move with their tab")));
  }

  render() {
    const t = theme();
    return this.part === "move" ? this.renderMove(t) : this.renderMenu(t);
  }
}

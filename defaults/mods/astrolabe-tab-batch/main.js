// FORK(tab-batch): act on several sidebar rows at once (Cameron, 2026-12-18). The sidebar
// (astrolabe-agents) picks rows with ⌘-click and ⇧-click; a row stands for its tab. Right-click
// opens this mod as a popup menu (props { part: "menu", tabs, pane, name }; `pane`: the pane menu of a lone
// agent's row, for "Pane actions…"). "Move to space" lists the spaces in the same popup; "Move to new
// space…" opens this mod again as a dialog (props { part: "move", tabs, name }). Both move the whole tabs,
// panes and running agents with them, to a space on the same machine (tab.move_to_space). Rename
// hands the tab to the sidebar, which edits the name in its row (astrolabe-agents.rename:<tab>).
// "End…" at the sidebar's foot opens it as a third dialog (props { part: "end", tabs, name, names }), which says
// what stops before anything does.
// Once it acts, the tabs it acted on leave the picks (shared PICKS_KEY).

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input, ScrollHandle } from "gpui-base";
import { run, props, closeOverlay, openOverlay, notify, theme, spaces, agents, shared, setShared, checking, window, panes } from "herdr";
import { TEXT, RADIUS, lift, sink } from "astrolabe/tokens.js";

// astrolabe-agents/tree.js PICKS_KEY (a mod can't import another mod's code).
const PICKS_KEY = "astrolabe.picked";
const STEP_MS = 3000;
const REMOTE_STEP_MS = 8000; // another machine's core answers slower
const POLL_MS = 80;
const ARM_MS = 3000; // Close's second press counts within this
const ARM_MIN_MS = 300; // and not sooner: a double-click or a bounce isn't a second look
const MENU_LIST_H = 412; // the popup's most (mod.json) less its header and padding
// Modal: a click beside the dialog would close it, and closing cancels a move part way.
export const DIALOG = { width: 460, height: 400, modal: true };
export const END_DIALOG = { width: 400, height: 260, modal: true };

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

// The batch's agents whose error or attention note can be put away (agent.dismiss refuses the
// rest), as the sidebar's own row menu decides (astrolabe-agents paneMenu `dismissable`).
export function dismissable(batch, ags) {
  const ids = new Set(batch.map((b) => b.id));
  return (ags ?? []).filter((a) => ids.has(a?.tab) && a.status === "blocked" && (a.reason === "error" || a.reason === "attention") && a.dismissed !== true);
}

const agentsOf = (batch, ags) => (ags ?? []).filter((a) => batch.some((b) => b.id === a?.tab));

// What closing the batch takes along: its agents, and the spaces it leaves with no tab (tab.close
// closes such a space).
export function endsOf(batch, sps, ags) {
  return {
    agents: agentsOf(batch, ags),
    emptied: (sps ?? []).filter((s) => (s.tabs ?? []).length > 0 && s.tabs.every((c) => batch.some((b) => b.id === c.id))),
  };
}

// How long a close can be undone, as the app says (0: it can't).
const holdSeconds = () => Number(shared("fork.held")?.hold_s) || 0;

// The End dialog's words: { title, body, keep, end }. pns: panes(), for the terminals no agent is in.
// holdS: holdSeconds().
export function endWords(batch, sps, ags, name = null, pns = [], holdS = 0) {
  const { agents: inside, emptied } = endsOf(batch, sps, ags);
  const one = batch.length === 1;
  const working = inside.filter((a) => a.status === "working").length;
  const plain = (pns ?? []).filter((p) => p?.terminal && batch.some((b) => b.id === p.tab) && !inside.some((a) => a.address === p.terminal)).length;
  const shells = plain ? `${plural(plain, inside.length ? "other terminal" : "terminal")} ${plain === 1 ? "closes" : "close"}.` : "";
  const stops = !inside.length ? (shells || `Nothing is running in ${one ? "it" : "them"}.`)
    : `${plural(inside.length, "agent")} ${inside.length === 1 ? "stops" : "stop"}.${working ? ` ${working === inside.length ? (working === 1 ? "It is" : "All are") : working === 1 ? "1 is" : `${working} are`} still working.` : ""}${shells ? ` ${shells}` : ""}`;
  const shut = emptied.length ? ` ${emptied.length > 2 ? `${emptied.length} projects` : emptied.map((s) => s.name || "Untitled").join(" and ")} ${emptied.length === 1 ? "has" : "have"} nothing left and ${emptied.length === 1 ? "closes" : "close"} too.` : "";
  // The app holds closed tabs for a while (settings.json hold_close_s), but only this computer's.
  const undo = holdS > 0 && batch.every((b) => !b.machine) ? ` You can undo this for ${holdS < 60 ? `${holdS} s` : `${Math.floor(holdS / 60)} min`}.` : "";
  return { title: one ? `End ${name ?? batch[0].name}?` : `End ${plural(batch.length, "tab")}?`, body: `${stops}${shut}${undo}`, keep: one ? "Keep it" : "Keep them", end: one ? "End it" : "End them" };
}

// The menu: { label, act, note, rule, danger, more }. An item that can't run isn't listed (the
// popup is as tall as its items). `rule`: a line above it; `more`: it opens a list in this popup.
// picked: the batch is the sidebar's picks; pane: a lone agent's row has a pane menu too; mac: the
// ⌘ key's name fits.
export function menuItems(batch, sps, ags, { picked = false, pane = false, mac = false } = {}) {
  if (!batch.length) return [];
  const one = batch.length === 1;
  const { agents: inside, emptied: shut } = endsOf(batch, sps, ags);
  const emptied = shut.length; // closing a space's last tab closes the space: say so
  const pinned = inside.length > 0 && inside.every((a) => a.pinned === true);
  const errs = dismissable(batch, ags).length;
  const ends = [inside.length ? plural(inside.length, "agent") : "", emptied ? plural(emptied, "space") : ""].filter(Boolean).join(", ");
  return [
    one && { label: "Rename…", act: "rename" },
    inside.length > 0 && (pinned
      ? { label: one ? "Unpin" : "Unpin all", act: "unpin" }
      : { label: one ? "Pin to top" : "Pin all to top", act: "pin" }),
    picked
      ? { label: "Clear picks", act: "unpick" }
      : { label: "Pick", act: "pick", note: mac ? "⌘-click" : null },
    one && { label: "Copy name", act: "copy-name", note: mac ? "⌘C" : "Ctrl C" },
    { label: "Move to new space…", act: "move-new", rule: true },
    targetsOf(batch, sps).length > 0 && { label: "Move to space", act: "move-space", more: true },
    { label: "Put away", act: "settle", note: inside.length ? "still running" : null, rule: true },
    errs > 0 && { label: errs === 1 ? "Dismiss error" : "Dismiss errors", act: "dismiss", note: errs > 1 ? String(errs) : null },
    one && pane && { label: "Pane actions…", act: "pane" },
    { label: one ? "Close tab…" : `Close ${plural(batch.length, "tab")}…`, act: "close", note: ends ? `ends ${ends}` : null, rule: true, danger: true },
  ].filter(Boolean);
}

// The commands an act runs on the batch: [[command, args], ...]. Moves run in the dialog instead.
export function actCommands(act, batch, ags) {
  if (act === "settle") return batch.map((b) => ["tab.settle", { id: b.id }]);
  if (act === "dismiss") return dismissable(batch, ags).map((a) => ["agent.dismiss", { terminal: a.address }]);
  if (act === "pin" || act === "unpin") {
    const pinned = act === "pin";
    return agentsOf(batch, ags).filter((a) => (a.pinned === true) !== pinned).map((a) => ["terminal.pin", { terminal: a.address, pinned }]);
  }
  // One command, so the tabs are held together and one Undo brings them all back.
  if (act === "close") return batch.length ? [["tab.end", { ids: batch.map((b) => b.id) }]] : [];
  return [];
}

// Moves the batch: target { kind: "space", id } or { kind: "new", name }. A new space starts in the
// first tab's space folder, on its machine; space.new opens it with a shell tab, which closes once
// a moved tab is there. -> { space, moved, landed } or { error }.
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
  const landed = () => batch.filter((b) => spaceOfTab(spaces(), b.id)?.id === space).map((b) => b.id);
  const here = () => landed().length;
  await wait(cx, () => here() === batch.length, ms);
  const done = landed();
  const moved = done.length;
  // The shell tab (found by its one-off name) closes, ending its shell, only while it is still in
  // the new space beside a moved tab.
  if (shell && moved > 0 && spaceOfTab(spaces(), shell)?.id === space) run("tab.close", { id: shell, confirmed: true });
  return { space, moved, landed: done };
}

export default class TabBatch extends View {
  init(_props, cx) {
    const p = props() ?? {};
    this.part = p.part === "move" || p.part === "end" ? p.part : "menu";
    this.ids = Array.isArray(p.tabs) ? p.tabs : [];
    this.handle = cx.focus_handle();
    this.busy = false;
    this.pane = p.pane && typeof p.pane === "object" ? p.pane : null;
    this.names = Array.isArray(p.names) ? p.names : []; // what each tab's row reads, in the tabs' order
    this.name = typeof p.name === "string" && p.name ? p.name : null; // what a lone tab's row reads
    // The menu's row, or the dialog's: 0 is New space, then each target space.
    this.at = 0;
    this.scroll = ScrollHandle.new?.() ?? null; // the list of spaces can be longer than the popup
    this.listing = false; // the menu shows the spaces to move to instead of its items
    if (this.part === "move") {
      this.input = InputState.new({ placeholder: "Name (empty: called after its folder)" });
      this.input.on("change", (_e, cx) => { this.at = 0; cx.notify(); });
      this.input.on("submit", (_e, cx) => this.choose(cx));
      this.input.focus();
      if (!checking()) cx.timer.after(400, () => this.input.focus());
    } else {
      this.handle.focus();
      this.opened = Date.now();
      // An armed Close turns back after ARM_MS.
      this.armed = 0;
      cx.timer?.every?.(500, (cx) => { if (this.armed && Date.now() - this.armed >= ARM_MS) { this.armed = 0; cx.notify(); } });
    }
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  // Closes the menu or dialog with the picks as they are. While there are any, the sidebar takes the keyboard,
  // as on a ⌘-click, so Esc clears them and never reaches the agent.
  leave() {
    this.dismiss();
    if (batchOf(shared(PICKS_KEY), spaces(), []).length) run("astrolabe-agents.picked", {});
  }

  batch() {
    return batchOf(this.ids, spaces(), agents());
  }

  // Takes tabs out of the picks; other picks stay (the menu can act on a row that isn't picked).
  unpick(ids) {
    const gone = new Set(ids);
    const picks = shared(PICKS_KEY);
    setShared(PICKS_KEY, (Array.isArray(picks) ? picks : []).filter((id) => !gone.has(id)));
  }

  pickMenu(item, cx) {
    if (!item || this.busy) return;
    if (item.act === "move-space") {
      this.armed = 0;
      this.listing = true;
      this.at = 0;
      cx?.notify?.();
      return;
    }
    if (item.act === "move-to") return this.move({ kind: "space", id: item.id }, cx);
    if (item.act === "back") return this.back(cx);
    if (item.act === "move-new") {
      this.dismiss();
      openOverlay({ mod: "astrolabe-tab-batch", kind: "dialog", ...DIALOG, props: { part: "move", tabs: this.ids, name: this.name } });
      return;
    }
    if (item.act === "pane") {
      this.dismiss();
      openOverlay({ ...this.pane, kind: "popup" });
      return;
    }
    if (item.act === "rename") {
      this.dismiss();
      run(`astrolabe-agents.rename:${this.ids[0]}`, {});
      return;
    }
    if (item.act === "copy-name") {
      const [tab] = this.batch();
      if (tab) cx.write_to_clipboard((this.name ?? tab.name).replace(/[\p{Cc}\u200b\u200e\u200f\u2028-\u202e\u2066-\u2069]/gu, ""));
      return this.leave();
    }
    if (item.act === "pick" || item.act === "unpick") {
      const picks = batchOf(shared(PICKS_KEY), spaces(), []);
      const mine = this.batch();
      // Picks stay on one machine: a row on another one starts afresh.
      const join = picks.length > 0 && picks[0].machine === mine[0]?.machine;
      setShared(PICKS_KEY, item.act === "pick" ? [...new Set([...(join ? picks : []), ...mine].map((b) => b.id))] : []);
      return this.leave();
    }
    const batch = this.batch();
    // Close ends terminals: the first press arms it for these tabs, a second one between
    // ARM_MIN_MS and ARM_MS closes them. A change in the tabs meanwhile arms afresh.
    if (item.act === "close") {
      const key = batch.map((b) => b.id).join(" ");
      const age = Date.now() - this.armed;
      if (!this.armed || age >= ARM_MS || this.armedFor !== key) {
        this.armed = Date.now();
        this.armedFor = key;
        cx?.notify?.();
        return;
      }
      if (age < ARM_MIN_MS) return;
    }
    for (const [name, args] of actCommands(item.act, batch, agents())) run(name, args);
    // Pinning moves no tab and ends nothing: the picks stay for the next action.
    if (item.act !== "pin" && item.act !== "unpin") this.unpick(this.ids);
    this.leave();
  }

  // From the list of spaces to the menu, on the item that opened it.
  back(cx) {
    this.listing = false;
    this.at = Math.max(0, this.items().findIndex((i) => i.act === "move-space"));
    cx?.notify?.();
  }

  // What the menu lists now: its items, or the spaces the tabs can move to under a way back.
  items() {
    const batch = this.batch();
    if (this.listing) {
      return [{ label: "Move to space", act: "back" }, ...targetsOf(batch, spaces()).map((s, i) => ({ label: s.name || "Untitled", act: "move-to", id: s.id, note: plural((s.tabs ?? []).length, "tab"), rule: i === 0 }))];
    }
    const picks = shared(PICKS_KEY);
    const picked = Array.isArray(picks) && batch.length > 0 && batch.every((b) => picks.includes(b.id));
    return menuItems(batch, spaces(), agents(), { picked, pane: Boolean(this.pane), mac: window()?.platform === "macos" });
  }

  choose(cx) {
    const list = targetsOf(this.batch(), spaces());
    const target = this.at === 0 ? { kind: "new", name: this.input?.value() ?? "" } : list[this.at - 1] ? { kind: "space", id: list[this.at - 1].id } : null;
    this.move(target, cx);
  }

  move(target, cx) {
    if (this.busy) return;
    const batch = this.batch();
    if (!batch.length) {
      notify({ title: "Move tabs", body: "Those tabs have closed; nothing moved.", level: "warning" });
      return this.leave();
    }
    if (!target) return;
    this.busy = true;
    cx.notify();
    // The dialog or menu stays open until the move ends, and Esc waits for it: closing it cancels
    // this task. The menu's move has sent every command by then, so a click outside loses the toast
    // and leaves the moved tabs picked.
    cx.spawn(async (cx) => {
      let r;
      try {
        r = await moveTabs(cx, batch, target);
      } catch (err) {
        r = { error: String(err?.message ?? err) };
      }
      // Picks stay after a failure, and a partial move keeps the tabs that didn't move, so the
      // move can be tried again.
      if (!r.error && r.moved > 0) this.unpick(r.landed ?? []);
      const where = spaces().find((s) => s.id === r.space);
      if (r.error) notify({ title: "Move tabs", body: `Stopped: ${r.error}.`, level: "error" });
      else if (r.moved === 0) notify({ title: "Move tabs", body: `Nothing moved to ${where?.name ?? "the space"}.`, level: "warning" });
      else if (r.moved < batch.length) notify({ title: "Move tabs", body: `Moved ${r.moved} of ${plural(batch.length, "tab")} to ${where?.name ?? "the space"}.`, level: "warning" });
      else notify({ title: "Move tabs", body: `Moved ${plural(r.moved, "tab")} to ${where?.name ?? "the space"}`, level: "success", action: { name: "space.select", args: { id: r.space } } });
      this.leave();
    });
  }

  renderMenu(t) {
    const batch = this.batch();
    const list = this.items();
    if (this.at >= list.length) this.at = Math.max(0, list.length - 1);
    const armed = this.armed && Date.now() - this.armed < ARM_MS;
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
        const step = (d) => { this.armed = 0; this.at = (this.at + d + n) % n; this.scroll?.scroll_to_item?.(this.at); }; // moving on disarms Close
        if (e.key === "down") step(1);
        else if (e.key === "up") step(-1);
        else if (e.key === "enter") {
          if (e.is_held) return; // a held key would arm and close in one press
          this.pickMenu(list[this.at], cx);
        }
        else if (e.key === "c" && (e.modifiers?.platform || e.modifiers?.control)) {
          cx.stop_propagation?.();
          this.pickMenu(list.find((it) => it.act === "copy-name"), cx);
        }
        else if (e.key === "right" && list[this.at]?.more) this.pickMenu(list[this.at], cx);
        else if (e.key === "left" && this.listing && !this.busy) this.back(cx);
        else if (e.key === "escape") {
          cx.stop_propagation?.();
          if (this.busy || e.is_held) return; // closing would cut the move short; a held Esc steps back once
          if (this.listing) this.back(cx);
          else this.leave();
        }
        else return;
        cx.notify();
      })
      // One tab says its name, so the menu shows which row it is for.
      .when(!this.listing || !batch.length, (el) => el.child(h_flex().px(8).pt(4).pb(4).gap(4).text_color(t.dim)
        .when(batch.length === 1, (h) => h.child(div().min_w(0).truncate().font_medium().text_color(t.muted).child(this.name ?? batch[0].name)))
        .child(div().flex_none().child(!batch.length ? "Those tabs have closed." : batch.length === 1 ? `· ${batch[0].agents ? plural(batch[0].agents, "agent") : "no agents"}` : countText(batch)))))
      .child(v_flex().id("tab-batch-items").min_h(0).max_h(MENU_LIST_H).overflow_y_scroll().when(Boolean(this.scroll), (el) => el.track_scroll(this.scroll)).children(list.map((it, i) => {
        const hot = it.act === "close" && armed;
        const tone = it.danger ? t.blocked : t.foreground;
        const fill = /^#[0-9a-f]{6}$/i.test(t.blocked ?? "") ? `${t.blocked}26` : t.selected;
        return v_flex()
          .when(Boolean(it.rule), (el) => el.child(div().mx(8).my(4).h(1).bg(t.border)))
          .child(h_flex()
            .id(`tb-mi-${i}`)
            .h(31)
            .px(8)
            .gap(8)
            .rounded(RADIUS.card)
            .items_center()
            .text_color(tone)
            .when(i === this.at && !hot, (el) => el.bg(t.selected))
            .when(hot, (el) => el.bg(fill).font_semibold()) // armed: a red fill
            .hover(lift(t)).active(sink)
            .on_click((e, cx) => {
              // A double- or triple-click's later clicks are one gesture: never Close's second press,
              // nor a pick in the list that the first click opened under the pointer.
              if ((e?.click_count ?? 1) > 1) return;
              this.pickMenu(it, cx);
            })
            .when(it.act === "back", (el) => el.child(svg("mods/workspace-chrome/chevron-left.svg").size(11).flex_none().text_color(t.dim)))
            .child(div().flex_1().truncate().child(hot ? "Press again to close" : this.busy && it.act === "back" ? "Moving…" : it.label))
            .when(Boolean(it.note), (el) => el.child(div().flex_none().text_color(it.danger ? t.blocked : t.dim).child(it.note)))
            .when(it.more === true, (el) => el.child(svg("mods/workspace-chrome/chevron-right.svg").size(11).flex_none().text_color(t.dim))));
      })));
  }

  // Ends the dialog's tabs. A press sooner than ARM_MIN_MS is the second click of the one that opened it.
  end() {
    if (Date.now() - this.opened < ARM_MIN_MS) return;
    for (const [name, args] of actCommands("close", this.batch(), agents())) run(name, args);
    this.unpick(this.ids);
    this.leave();
  }

  // What a tab's row in the sidebar reads.
  read(b) {
    return this.names[this.ids.indexOf(b.id)] || b.name;
  }

  renderEnd(t) {
    const batch = this.batch();
    const words = batch.length ? endWords(batch, spaces(), agents(), this.name ?? this.read(batch[0]), panes(), holdSeconds()) : null;
    const button = (id, label, press) => h_flex().id(id).h(32).px(12).items_center().rounded(RADIUS.control).border_1().border_color(t.border).font_medium().cursor_pointer().hover(lift(t)).active(sink).on_click(press).child(label);
    return v_flex().id("tab-batch-end").track_focus(this.handle).size_full().min_h(0).p(16).gap(8).bg(t.popover).text_size(TEXT.body)
      .on_key_down((e, cx) => {
        if (e.key !== "escape") return; // Enter ends nothing: that takes the button
        this.leave();
        cx.stop_propagation?.();
      })
      .child(div().flex_none().truncate().text_size(TEXT.title).font_semibold().text_color(t.foreground).child(words?.title ?? "Those tabs have closed"))
      .when(Boolean(words), (el) => el
        .child(div().flex_none().max_h(80).overflow_hidden().line_height("20px").text_color(t.muted).child(words.body))
        // Two or more are named, so a pick that a scroll hides is still seen here.
        .when(batch.length > 1, (all) => all.child(v_flex().id("tab-batch-names").flex_1().min_h(0).overflow_y_scrollbar().children(batch.map((b) => div().h(24).flex_none().truncate().text_color(t.foreground).child(this.read(b)))))))
      .when(batch.length < 2, (el) => el.child(div().flex_1()))
      .child(h_flex().flex_none().gap(8).justify_end()
        .child(button("end-keep", words?.keep ?? "Close", () => this.leave()).text_color(t.foreground))
        .when(Boolean(words), (el) => el.child(button("end-them", words.end, () => this.end()).text_color(t.blocked))));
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
    const names = batch.length === 1 && this.name ? this.name : batch.map((b) => b.name).join(", ");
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
        if (e.key === "escape") return this.leave();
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
          .child(svg("mods/workspace-chrome/folder-plus.svg").size(14).flex_none().text_color(t.dim))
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
    return this.part === "move" ? this.renderMove(t) : this.part === "end" ? this.renderEnd(t) : this.renderMenu(t);
  }
}

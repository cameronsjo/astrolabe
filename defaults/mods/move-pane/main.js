// FORK(move): move a pane to another tab, a new tab or a new space (the pane header's move button, or mod.open from a key).
// Move a pane to another tab, a new tab, or a new space: the app's take on the
// herdr TUI's prefix+m. herdr-app has no pane.move, so this parks the terminal
// (its pane goes, it keeps running) and keeps it again where it should land.
//
// Opened as a dialog. props().target = { pane, terminal } from the pane
// header's move button; with no target (mod.open from a key) it moves the
// focused pane. New tab and New space sit pinned under the search field; the other
// tabs scroll below them, grouped by space (this space first) with the sidebar's
// status marks. Type to filter tabs, ↑/↓, Enter lands it right of the target tab's
// focused pane, Shift+Enter or Cmd+Enter (or Shift+click) below it, Esc leaves.
//
// On this machine, tabs that belong with the pane (same repo or worktree, a parent
// folder, a sibling repo) move to the top under "Suggested", best one selected; see
// the ranking notes below. The list shows at once and re-sorts when git answers,
// unless you've already typed or moved. The smart-move mod (its own key) opens this
// with go: { kind: "smart" }: it moves at once only when exactly one tab is the same
// repo, and otherwise leaves the dialog open on the suggestions.
//
// park and keep finish in the background, so every step waits on live data
// (panes(), focused()) with a timeout. If the move stalls after the park, the
// terminal is kept back as a tab where it came from. If the app closes the dialog
// mid-move, close() keeps it as a tab wherever focus is, after showing a space on
// the terminal's own machine if focus is on another (terminal.keep refuses that),
// unless the move's own keep is already pending: that one lands where it was sent.
// Esc does nothing while a move runs.
//
// Known limits: quitting the app, a crash, or a hot reload of this mod mid-move can
// still leave the terminal running without a pane (on quit the app guarantees only
// exec and terminal.kill go out). So can a park that lands after both waits
// (about 13 s here, 18 s for another machine: the step wait, then 10 s more), or
// the dialog closing during that late wait. Recover with
//   herdr-app do terminal.keep --terminal <t> --place tab

import { View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { run, props, closeOverlay, notify, theme, panes, spaces, focused, exec, checking, home } from "herdr";
import { TEXT, RADIUS, lift, sink } from "astrolabe/tokens.js";

// Ranking (this machine only): which tab belongs with the pane, from folders alone.
// One shell per distinct folder prints $HOME, the real path, and git's common dir
// (every worktree shape — <repo>-wt-*, <repo>-worktrees/<slug>, .claude/worktrees/<slug> —
// shares its main repo's) and top level. Score per tab, best over its panes' cwds and
// its space folder: 3 same repo, 2 an ancestor folder of the pane's (deeper wins; ~ and
// / never count), 1 a sibling of the pane's repo root (or of its folder, outside a repo).
const RANK_MS = 2000;
const GIT_MS = 1500;
const GIT_AT_ONCE = 6;
const PROBE = '(cd -- "$HOME" && pwd -P) || exit 4; cd -- "$1" 2>/dev/null || exit 3; pwd -P; git rev-parse --path-format=absolute --git-common-dir --show-toplevel 2>/dev/null; exit 0';
const MISSING = { missing: true };

const trimSlash = (p) => (p && p.length > 1 ? p.replace(/\/+$/, "") : p);
const parentOf = (p) => { const i = p.lastIndexOf("/"); return i > 0 ? p.slice(0, i) : "/"; };
const depthOf = (p) => p.split("/").filter(Boolean).length;

// -> { home, real, key }; MISSING when the folder is gone; null when it couldn't be
// answered (exec rejected, timeout), which keeps the smart key from moving on a guess.
async function resolveFolder(folder) {
  try {
    const r = await exec("/bin/sh", ["-c", PROBE, "sh", folder], { timeout: GIT_MS });
    if (r.code === 3) return MISSING;
    if (r.code !== 0) return null;
    const [home, real, common] = r.stdout.split("\n");
    if (!real) return null;
    const key = common ? trimSlash(common).replace(/\/\.git$/, "") : null;
    return { home: trimSlash(home), real: trimSlash(real), key };
  } catch {
    return null;
  }
}

async function resolveAll(folders) {
  const out = new Map();
  const queue = [...folders];
  const worker = async () => { for (let f; (f = queue.shift()) !== undefined; ) out.set(f, await resolveFolder(f)); };
  await Promise.all(Array.from({ length: Math.min(GIT_AT_ONCE, queue.length) }, worker));
  return out;
}

// [score, depth] for one candidate folder against the source.
function scoreFolder(c, s) {
  if (!c?.real || !s?.real) return [0, 0];
  if (c.key && c.key === s.key) return [3, depthOf(c.real)];
  if (c.real === s.real) return [2, depthOf(c.real) + 1]; // same folder, outside a repo
  const counts = c.real !== "/" && c.real !== s.home && (c.real.startsWith(`${s.home}/`) || depthOf(c.real) >= 2);
  if (counts && s.real.startsWith(`${c.real}/`)) return [2, depthOf(c.real)];
  const sib = parentOf(s.key ?? s.real);
  if (sib !== "/" && sib !== s.home && parentOf(c.key ?? c.real) === sib) return [1, 0];
  return [0, 0];
}
const better = (a, b) => a[0] - b[0] || a[1] - b[1];

const STEP_MS = 3000;
// Another machine's core answers slower; a park can also land after its wait.
const REMOTE_STEP_MS = 8000;
const LATE_MS = 10000;
const POLL_MS = 80;

async function waitFor(cx, ok, ms = STEP_MS) {
  if (ok()) return true;
  await Promise.resolve();
  for (let left = ms; left > 0; left -= POLL_MS) {
    if (ok()) return true;
    await cx.sleep(POLL_MS);
  }
  return ok();
}

// A folder as the dialog shows it: under `own` (the home folder, when known) as ~,
// otherwise in full. Display only.
const tilde = (p, own) => {
  const f = String(p ?? "");
  const h = own ? trimSlash(own) : null;
  return h && h !== "/" && (f === h || f.startsWith(`${h}/`)) ? `~${f.slice(h.length)}` : f;
};
// This computer's home folder, or null when it can't be read (then folders show in full).
const ownHome = () => { try { return home() || null; } catch { return null; } };
// A row's identity, kept across renders: a tab by its id, an action by its kind.
const keyOf = (r) => (r ? (r.kind === "tab" ? `tab:${r.tab}` : r.kind) : null);

const paneOf = (terminal) => panes().find((p) => p.terminal === terminal);
const spaceOfTab = (tab) => spaces().find((s) => s.tabs.some((c) => c.id === tab));

// The pane to move, captured once: after the park its tab (or space) may be gone.
function source() {
  const p = props() ?? {};
  const tg = p.target ?? {};
  const f = focused();
  const paneId = tg.pane ?? f?.pane;
  const pane = paneId && panes().find((x) => x.pane === paneId);
  if (!pane) return { error: "No pane to move: focus a terminal pane first." };
  if (!pane.terminal) return { error: "Only terminal panes move; this one is a mod." };
  const space = spaceOfTab(pane.tab);
  if (!space) return { error: "Couldn't find the pane's space." };
  const tab = space.tabs.find((c) => c.id === pane.tab);
  return { terminal: pane.terminal, pane: pane.pane, tab: pane.tab, tabPanes: tab?.panes ?? 1, space, machine: space.machine, cwd: pane.cwd || space.folder, title: pane.title, home: space.machine ? null : ownHome() };
}

export default class MovePane extends View {
  init(_props, cx) {
    this.src = source();
    this.filter = "";
    this.pick(this.first());
    this.busy = null;
    this.handle = cx.focus_handle();
    this.input = InputState.new({ placeholder: "Move to a tab…" });
    this.ranks = null; // tab id -> [score, depth], once resolved
    this.sorted = false; // ranks applied to the list (only if nothing was touched first)
    this.touched = false;
    this.input.on("change", (_e, cx) => { this.filter = this.input.value(); this.pick(this.first()); this.touched = true; cx.notify(); });
    this.input.on("submit", (e, cx) => {
      // Settle first: a tab may have opened or closed since the last draw.
      const rows = this.rows();
      this.settle(rows, rows.length - this.live(), this.live());
      if (this.at >= 0) this.go(rows[this.at], e?.shift || e?.secondary ? "down" : "right", cx);
    });
    this.input.focus();
    // herdr-app check runs init for real: render the list, but probe, toast and move nothing.
    if (checking()) return;
    cx.timer.after(400, () => this.input.focus());
    if (this.src.error) {
      notify({ title: "Move pane", body: this.src.error, level: "warning" });
      this.dismiss();
      return;
    }
    // Rank in the background; the list shows at once in space order, then re-sorts
    // once if the person hasn't typed or moved the selection yet.
    const g = props()?.go;
    // A direct go target never reads the ranks, so it starts no git probes.
    const direct = g && g.kind !== "smart";
    const ranking = direct || this.src.machine || !this.src.cwd ? null : this.rank();
    if (ranking) {
      cx.spawn(async (cx) => {
        await ranking;
        if (!this.touched && !this.busy) { this.sorted = true; this.pick(this.first()); }
        cx.notify();
      });
    }
    // props().go = { kind: "tab" | "new-tab" | "new-space", tab?, place? } moves at once.
    // { kind: "smart" } (the smart-move key) moves only when exactly one tab is the
    // same repo; otherwise the dialog stays open with its suggestions.
    if (g?.kind === "smart") {
      cx.spawn(async (cx) => {
        const done = ranking ? await Promise.race([ranking.then(() => true), cx.sleep(RANK_MS).then(() => false)]) : false;
        const sure = done && !this.partial ? this.rows().filter((r) => r.score === 3) : [];
        if (sure.length === 1 && !this.touched && !this.busy) {
          this.announce = true;
          this.go(sure[0], g.place === "down" ? "down" : "right", cx);
        } else {
          if (!this.touched && this.ranks) { this.sorted = true; this.pick(this.first()); }
          cx.notify();
        }
      });
    } else if (g) {
      const r = this.rows().find((x) => x.kind === g.kind && (g.kind !== "tab" || x.tab === g.tab));
      if (r) this.go(r, g.place === "down" ? "down" : "right", cx);
      else {
        notify({ title: "Move pane", body: `No such target: ${JSON.stringify(g)}`, level: "warning" });
        this.dismiss();
      }
    }
  }

  // Resolves every candidate folder once (deduped) and scores each other tab.
  // A tab's folders are its panes' cwds; the space folder stands in only for a tab
  // with none, so a log or notes tab in a repo's space doesn't count as that repo.
  // this.partial: some folder couldn't be answered; the smart key won't move then.
  async rank() {
    try {
      const s = this.src;
      const byTab = new Map();
      const cwds = new Map(); // tab id -> its panes' folders, from one panes() read
      for (const p of panes()) if (p.cwd) (cwds.get(p.tab) ?? cwds.set(p.tab, new Set()).get(p.tab)).add(trimSlash(p.cwd));
      for (const sp of spaces()) {
        if (sp.machine !== s.machine) continue;
        for (const tab of sp.tabs) {
          if (tab.id === s.tab) continue;
          const folders = new Set(cwds.get(tab.id));
          if (!folders.size && sp.folder) folders.add(trimSlash(sp.folder));
          byTab.set(tab.id, folders);
        }
      }
      const all = new Set([trimSlash(s.cwd)]);
      for (const fs of byTab.values()) for (const f of fs) all.add(f);
      const info = await resolveAll(all);
      this.partial = [...info.values()].some((v) => v === null);
      const me = info.get(trimSlash(s.cwd));
      const ranks = new Map();
      for (const [tab, fs] of byTab) {
        let best = [0, 0];
        for (const f of fs) { const sc = scoreFolder(info.get(f), me); if (better(sc, best) > 0) best = sc; }
        ranks.set(tab, best);
      }
      this.ranks = ranks;
    } catch {
      this.ranks = null;
      this.partial = true;
    }
  }

  // New tab and New space, pinned over the list so they never scroll away. off: why one
  // can't run for this pane; it is drawn dim in its place and never selected.
  actions() {
    const s = this.src;
    if (s.error) return [];
    return [
      { kind: "new-tab", label: `New tab in ${s.space.name}`, name: "New tab", where: `in ${s.space.name}`, off: s.tabPanes > 1 ? null : "already alone in its tab" },
      { kind: "new-space", label: "New space", name: "New space", where: s.cwd ? `in ${tilde(s.cwd, s.home)}` : "", off: s.space.tabs.length === 1 && s.tabPanes === 1 ? "already alone in its space" : null },
    ];
  }

  // The other tabs on this machine: this space's first, then the rest in spaces() order.
  // Once ranked, suggestions lead and leave their space's group. Ids and names are read
  // now, before the park changes anything. The filter matches "space / tab".
  tabs() {
    const s = this.src;
    if (s.error) return [];
    const f = this.filter.toLowerCase();
    const list = spaces().filter((sp) => sp.machine === s.machine);
    const mine = list.findIndex((sp) => sp.id === s.space.id);
    if (mine > 0) list.unshift(...list.splice(mine, 1));
    const out = [];
    for (const sp of list) {
      for (const tab of sp.tabs) {
        if (tab.id === s.tab) continue;
        const [score, depth] = this.ranks?.get(tab.id) ?? [0, 0];
        out.push({ kind: "tab", space: sp.id, spaceName: sp.name, here: sp.id === s.space.id, tab: tab.id, name: tab.name, panes: tab.panes ?? 0, status: tab.status ?? null, zoomed: tab.zoomed, label: `${sp.name} / ${tab.name}`, active: sp.active && tab.active, tabActive: tab.active, score, depth });
      }
    }
    const shown = f ? out.filter((r) => r.label.toLowerCase().includes(f)) : out;
    if (!this.sorted) return shown;
    // Suggestions (score > 0) first, best first; ties: the space's shown tab, then
    // list order. Everything else keeps its place below them.
    const sug = shown.map((r, i) => [r, i]).filter(([r]) => r.score > 0)
      .sort(([a, i], [b, j]) => b.score - a.score || b.depth - a.depth || Number(b.tabActive) - Number(a.tabActive) || i - j)
      .map(([r]) => ({ ...r, suggested: true }));
    return [...sug, ...shown.filter((r) => !(r.score > 0))];
  }

  // Selects row i on purpose (a key, the filter, the first sort) and remembers which row it is.
  pick(i) {
    this.at = i;
    this.last = { at: i, key: i >= 0 ? keyOf(this.rows()[i]) : null };
  }

  // How many actions can run: the rows before the first tab.
  live() {
    return this.actions().filter((a) => !a.off).length;
  }

  // Keeps the selection on the same row while the list changes under it (a tab opens or
  // closes with the dialog open). A selected tab that is gone falls to the first tab, or
  // to nothing, never onto an action. Called by render before drawing.
  settle(rows, tabCount, live) {
    const was = this.last;
    if (was && this.at === was.at && was.key) {
      const j = rows.findIndex((r) => keyOf(r) === was.key);
      if (j >= 0) this.at = j;
      else if (was.key.startsWith("tab:")) this.at = tabCount ? live : -1;
    }
    this.at = Math.max(-1, Math.min(this.at, rows.length - 1));
    this.last = { at: this.at, key: this.at >= 0 ? keyOf(rows[this.at]) : null };
  }

  // What ↑/↓ and Enter walk: the actions that can run, then the tabs.
  rows() {
    return [...this.actions().filter((a) => !a.off), ...this.tabs()];
  }

  // Where the selection starts: the first tab (the top suggestion once ranked), else the
  // first action. A filter that matches no tab selects nothing, so a typo and Enter
  // never makes a tab or space; ↑/↓ still reach the actions.
  first() {
    if (this.tabs().length) return this.live();
    return this.filter ? -1 : 0;
  }

  dismiss() {
    const id = props()?.overlay;
    if (id) closeOverlay(id);
  }

  // The app calls this when the dialog goes. A move cut off
  // after the park would leave the terminal paneless with keep off: keep it as a
  // tab wherever focus is. run() goes out before the task is cancelled.
  async close(cx) {
    const t = this.src?.terminal;
    if (!this.parked || !t) return;
    // The park may not have applied yet, and a keep sent before it does is lost:
    // wait for the pane to go, inside close()'s 250 ms budget.
    for (let i = 0; i < 4 && paneOf(t); i++) await cx.sleep(50);
    if (paneOf(t)) return;
    const shown = spaces().find((x) => x.id === focused()?.space);
    const elsewhere = (shown?.machine ?? null) !== (this.src.machine ?? null);
    // The move's own keep (or rollback's) is already sent and lands where it was
    // sent; core refuses this one while it is pending. Send it only as a backup,
    // without moving focus to another space. That keep may have been refused (its
    // tab or space closed), and the backup can't land on another machine's space:
    // then say how to get the terminal back.
    if (this.keeping) {
      run("terminal.keep", { terminal: t, place: "tab" });
      if (elsewhere) notify({ title: "Move pane", body: `Stopped mid-move. If ${t} stays paneless (running), recover: herdr-app do terminal.keep --terminal ${t} --place tab`, level: "warning", timeout: 30000 });
      return;
    }
    // keep lands in the shown space and refuses one on another machine. space.select
    // applies before the keep (commands run in order), so no wait is needed.
    if (elsewhere) {
      const sp = this.home();
      // No space on its machine: a keep here would be refused, and parked lists
      // only this computer's terminals, so say how to get it back.
      if (!sp) return notify({ title: "Move pane", body: `Stopped, and ${t} is paneless (running). Recover: herdr-app do terminal.keep --terminal ${t} --place tab`, level: "error", timeout: 30000 });
      run("space.select", { id: sp.id });
    }
    run("terminal.keep", { terminal: t, place: "tab" });
  }

  ms() {
    return this.src?.machine ? REMOTE_STEP_MS : STEP_MS;
  }

  go(row, place, cx) {
    if (!row || this.busy) return;
    this.busy = row.label;
    cx.notify();
    // The overlay stays open until the move ends: closing it cancels this task.
    cx.spawn(async (cx) => {
      try {
        await this.move(cx, row, place);
      } catch (err) {
        notify({ title: "Move pane failed", body: String(err?.message ?? err), level: "error" });
      }
      this.dismiss();
    });
  }

  async move(cx, row, place) {
    const s = this.src;
    const t = s.terminal;

    // The dialog can sit open a while: the pane may have closed since.
    if (!paneOf(t)) return notify({ title: "Move pane", body: `${t}'s pane is gone; nothing moved.`, level: "warning" });

    run("terminal.park", { terminal: t });
    this.parked = true;
    if (!(await waitFor(cx, () => !paneOf(t), this.ms()))) {
      // The park may still land late: keep watching, and put it back if it does.
      if (await waitFor(cx, () => !paneOf(t), LATE_MS)) return this.rollback(cx, "the park landed late");
      this.parked = false;
      notify({ title: "Move pane", body: `${t} didn't leave its pane; nothing moved.`, level: "error" });
      return;
    }

    let autoTab = null;
    let want = null; // where it should land: a tab id, or { space }
    if (row.kind === "tab") {
      want = this.want = row.tab; // rollback reads it: this keep can land late
      run("space.select", { id: row.space });
      run("tab.select", { id: row.tab });
      if (!(await waitFor(cx, () => focused()?.tab === row.tab, this.ms()))) return this.rollback(cx, `couldn't reach ${row.label}`);
      // A zoomed tab would hide the new pane: unzoom it first.
      const zoomed = panes().find((p) => p.tab === row.tab && p.zoomed);
      if (zoomed) run("pane.zoom", { pane: zoomed.pane });
      run("terminal.keep", { terminal: t, place });
      this.keeping = true;
    } else if (row.kind === "new-tab") {
      const sp = this.home();
      if (!sp) return this.rollback(cx, "no space left to open a tab in");
      run("space.select", { id: sp.id });
      if (!(await waitFor(cx, () => focused()?.space === sp.id, this.ms()))) return this.rollback(cx, `couldn't reach ${sp.name}`);
      want = { space: sp.id };
      run("terminal.keep", { terminal: t, place: "tab" });
      this.keeping = true;
    } else {
      const before = new Set(spaces().map((x) => x.id));
      run("space.new", { folder: s.cwd, ...(s.machine ? { machine: s.machine } : {}) });
      let made = null;
      const ok = await waitFor(cx, () => {
        made = spaces().find((x) => !before.has(x.id) && x.machine === s.machine);
        return made && focused()?.space === made.id && made.tabs.length > 0;
      }, this.ms());
      if (!ok) return this.rollback(cx, "the new space didn't open");
      autoTab = made.tabs[0].id;
      want = { space: made.id };
      run("terminal.keep", { terminal: t, place: "tab" });
      this.keeping = true;
    }

    if (!(await waitFor(cx, () => Boolean(paneOf(t)), this.ms()))) return this.rollback(cx, `${t} didn't get a pane at ${row.label}`);
    this.parked = this.keeping = false;
    // space.new starts a shell in its first tab; the moved terminal replaces it.
    if (autoTab) run("tab.close", { id: autoTab, confirmed: true });
    run("pane.focus", { terminal: t });
    // Focus can change mid-move (a click elsewhere): say so if it landed somewhere else.
    const landed = paneOf(t)?.tab;
    const ok = typeof want === "string" ? landed === want : spaceOfTab(landed)?.id === want.space;
    if (!ok) notify({ title: "Move pane", body: `${t} landed in ${spaceOfTab(landed)?.name ?? "?"}, not ${row.label}.`, level: "warning" });
    else if (this.announce) notify({ title: "Move pane", body: `Moved to ${row.label}`, level: "success" });
  }

  // Where "new tab" and rollback land: the source space if it survived the park,
  // else the first space on the same machine.
  home() {
    const s = this.src;
    return spaces().find((x) => x.id === s.space.id) ?? spaces().find((x) => x.machine === s.machine) ?? null;
  }

  async rollback(cx, why) {
    const s = this.src;
    const t = s.terminal;
    if (paneOf(t)) {
      this.parked = this.keeping = false;
      return notify({ title: "Move pane", body: `Stopped: ${why}. ${t} still has a pane.`, level: "warning" });
    }
    let sp = this.home();
    let autoTab = null;
    if (sp) {
      run("space.select", { id: sp.id });
      await waitFor(cx, () => focused()?.space === sp.id, this.ms());
    } else {
      // Every space on that machine is gone: make one (its shell tab is closed after).
      const before = new Set(spaces().map((x) => x.id));
      run("space.new", { folder: s.cwd, ...(s.machine ? { machine: s.machine } : {}) });
      await waitFor(cx, () => {
        sp = spaces().find((x) => !before.has(x.id) && x.machine === s.machine) ?? null;
        return sp && focused()?.space === sp.id && sp.tabs.length > 0;
      }, this.ms());
      autoTab = sp?.tabs[0]?.id ?? null;
    }
    // Sent even if the wait above timed out: keep "tab" lands in the focused space.
    run("terminal.keep", { terminal: t, place: "tab" });
    this.keeping = true;
    if (await waitFor(cx, () => Boolean(paneOf(t)), this.ms())) {
      this.parked = this.keeping = false;
      run("pane.focus", { terminal: t });
      // The move's own keep can land after all (core then refuses this one, as a
      // change is in progress): say where it is, not where it was sent.
      const landed = paneOf(t)?.tab;
      const at = spaceOfTab(landed);
      // Rollback's own space: its shell tab goes, and the whole space only when the
      // terminal is known to be elsewhere and the space holds nothing but that shell
      // tab (closing a space ends its terminals).
      if (autoTab && at?.id === sp?.id) run("tab.close", { id: autoTab, confirmed: true });
      else if (autoTab && at) {
        const mine = spaces().find((x) => x.id === sp?.id);
        if (mine?.tabs.length === 1 && mine.tabs[0].id === autoTab) run("space.close", { id: mine.id, confirmed: true });
        else if (mine?.tabs.some((c) => c.id === autoTab)) run("tab.close", { id: autoTab, confirmed: true });
      }
      const where = landed && landed === this.want ? `${at?.name ?? "?"} / ${at?.tabs.find((c) => c.id === landed)?.name ?? landed}`
        : sp && at && at.id !== sp.id ? at.name : null;
      if (where) {
        notify({ title: "Move pane", body: `${why}, but ${t} landed in ${where} after all.`, level: "warning" });
        return;
      }
      // Its tab is in no listed space: don't guess where it is.
      if (!at) return notify({ title: "Move pane", body: `${why}. ${t} has a pane again.`, level: "warning" });
      notify({ title: "Move pane failed", body: `${why}. Put ${t} back as a tab${sp ? ` in ${sp.name}` : ""}.`, level: "error" });
    } else {
      notify({ title: "Move pane failed", body: `${why}, and ${t} is still paneless (running). Recover: herdr-app do terminal.keep --terminal ${t} --place tab`, level: "error", timeout: 30000 });
    }
  }

  render() {
    const t = theme();
    const s = this.src;
    const acts = this.actions();
    const tabs = this.tabs();
    const rows = this.rows();
    const live = this.live();
    this.settle(rows, tabs.length, live);

    // The sidebar's marks for a tab's most urgent agent (TabInfo.status): Needs you a gold dot, working spins, done a dot, idle a ring.
    const mark = (st, i) => {
      const slot = div().w(14).flex_none().flex().items_center().justify_center();
      if (st === "working") return slot.child(svg("mods/workspace-chrome/spinner.svg").id(`mp-spin-${i}`).size(12).text_color(t.working ?? t.dim).spin(900));
      if (st === "blocked") return slot.child(div().size(7).rounded(RADIUS.pill).bg(t.accent));
      if (st === "done") return slot.child(div().size(7).rounded(RADIUS.pill).bg(t.done ?? t.dim));
      if (st === "idle") return slot.child(div().size(7).rounded(RADIUS.pill).border(1.5).border_color(t.idle ?? t.dim));
      return slot;
    };
    const base = (i) =>
      h_flex().id(`mp-${i}`).mx(4).px(8).h(32).flex_none().rounded(RADIUS.control).gap(8).items_center();
    const pick = (el, r, i) => el
      .cursor_pointer()
      .when(i === this.at, (e) => e.bg(t.selected))
      .hover(lift(t)).active(sink)
      .on_click((e, cx) => this.go(r, e?.modifiers?.shift ? "down" : "right", cx));

    let n = 0;
    const action = (a) => {
      const icon = svg(`mods/workspace-chrome/${a.kind === "new-tab" ? "plus" : "folder-plus"}.svg`).size(14).flex_none().text_color(t.dim);
      if (a.off) {
        return base(`off-${a.kind}`).text_color(t.dim).child(icon)
          .child(div().flex_1().truncate().child(`${a.name} · ${a.off}`));
      }
      const i = n++;
      return pick(base(i), a, i).text_color(t.foreground).child(icon)
        .child(h_flex().flex_1().min_w(0).gap(4).child(div().flex_none().child(a.name)).child(div().flex_1().truncate().text_color(t.dim).child(a.where)));
    };

    // Tab rows under a label per group: Suggested, then each space (this one first).
    const label = (text, note) => h_flex().px(16).pt(8).pb(4).flex_none().gap(4).text_size(TEXT.meta).text_color(t.dim)
      .child(div().font_semibold().text_color(t.muted).child(text))
      .when(Boolean(note), (el) => el.child(div().child(`· ${note}`)));
    const list = [];
    let group = null;
    tabs.forEach((r, k) => {
      const i = live + k;
      const g = r.suggested ? "suggested" : r.space;
      if (g !== group) {
        group = g;
        list.push(r.suggested ? label("Suggested") : label(r.spaceName, r.here ? "this space" : ""));
      }
      const meta = [r.suggested ? r.spaceName : "", r.panes ? `${r.panes} pane${r.panes === 1 ? "" : "s"}` : "", r.zoomed ? "zoomed" : ""].filter(Boolean).join(" · ");
      list.push(pick(base(i), r, i).when(!r.suggested, (el) => el.pl(24)).text_color(t.foreground)
        .child(mark(r.status, i))
        .child(div().flex_1().truncate().when(Boolean(r.active), (d) => d.font_semibold()).child(r.name))
        .when(Boolean(meta), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(meta))));
    });

    const kbd = (k) => div().px(8).h(18).flex_none().flex().items_center().rounded(RADIUS.control).border_1().border_color(t.border).text_size(TEXT.meta).text_color(t.muted).child(k);
    const hint = (k, what) => h_flex().gap(4).items_center().child(kbd(k)).child(div().child(what));

    return v_flex()
      .id("move-pane")
      .track_focus(this.handle)
      .size_full()
      .min_h(0)
      .p(16)
      .gap(8)
      .bg(t.popover)
      .text_size(TEXT.body)
      .on_key_down((e, cx) => {
        if (this.busy) return cx.stop_propagation();
        const k = e.key;
        if (k === "escape") return this.dismiss();
        const len = Math.max(1, rows.length);
        if (k === "down") this.pick((this.at + 1) % len);
        else if (k === "up") this.pick(this.at < 0 ? len - 1 : (this.at + len - 1) % len);
        else return;
        this.touched = true;
        cx.stop_propagation();
        cx.notify();
      })
      .child(
        h_flex().items_center().gap(8)
          .child(div().flex_none().text_size(TEXT.title).font_semibold().text_color(t.foreground).child("Move pane"))
          .child(div().flex_1().truncate().text_size(TEXT.meta).text_color(t.dim).child(s.error ? "" : `${s.title || s.terminal} · ${s.terminal}`))
          .child(kbd("esc")),
      )
      .child(
        h_flex().h(36).flex_none().px(8).gap(8).items_center().rounded(RADIUS.control).border_1().border_color(t.input).bg(t.background)
          .child(svg("mods/workspace-chrome/search.svg").size(15).text_color(t.dim))
          .child(Input.new(this.input).flex_1().h_full().text_size(TEXT.body).text_color(t.foreground)),
      )
      .when(Boolean(this.busy), (el) => el.child(div().px(8).text_color(t.muted).child(`Moving to ${this.busy}…`)))
      .when(!this.busy, (el) =>
        el
          .child(v_flex().flex_none().gap(1).children(acts.map(action)))
          .child(div().h(1).mx(4).flex_none().bg(t.border))
          .child(
            tabs.length
              ? v_flex().flex_1().min_h(0).gap(1).overflow_y_scrollbar().children(list)
              : div().flex_1().px(16).text_color(t.dim).child(this.filter ? "No tab matches." : "No other tab on this machine."),
          ),
      )
      .child(
        h_flex().flex_none().gap(16).items_center().text_size(TEXT.meta).text_color(t.dim)
          .child(hint("↵", "right"))
          .child(hint("⇧↵", "below"))
          .child(hint("↑↓", "pick"))
          .child(div().flex_1())
          .child(div().child("type to filter tabs")),
      );
  }
}

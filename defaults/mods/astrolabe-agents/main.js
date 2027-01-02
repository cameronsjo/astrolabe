// Astrolabe's sidebar: one tree of project, tab group and agents (Linear CAM-2380). Fork-owned:
// it began as a clone of upstream's agents list and still carries upstream's icon, status, tree,
// subRow, clean, paneLabel, track and migratePins helpers (docs/fork/CHANGES.md § Astrolabe layout).
// Each space is a project. Each one opens and folds on its own (its chevron); a folded one keeps a
// row for each blocked or pinned agent in it. Each tab is a group (a one-agent tab is that agent's
// row), and a project's tabs sort by state, as the Agents view does (tree.js sortGroups).
// The tree's shape, order and clicks are pure functions in tree.js; this file draws them.

import { View, div, image, svg } from "gpui-kit";
import { v_flex, h_flex, ScrollHandle, InputState, Input } from "gpui-base";
import { agents, terminals, focused, spaces, run, theme, shared, setShared, setAgentOrder, openOverlay, window, layout, panes, layoutOptions, machines, keys, home, nextCommand } from "herdr";
import * as fork from "astrolabe/agents-fork.js"; // FORK(agents): the task line, name, pairs, cache timer and Elsewhere rows
import { buildTree, urgencyList, runCounts, STALE_MS, projectRows, treeOrder, clickFor, chatActionFor, assignColors, projectMark, withUnder, looped, strayRoots, markStatus, sharedNames, folderTail, spacelessProjects, relayChats, chatText, updateState, PICKS_KEY, livePicks, clickPicks, machineOfTab } from "./tree.js";
import { crashedAgents, offlineNote } from "./trouble.js"; // FORK(astrolabe-trouble): crashed rows and the offline note
import { TEXT, RADIUS, tall, calm, lift, liftText, brighten, sink, dim, dimMore } from "astrolabe/tokens.js";
import { look, projectHue, star, statusMark, stepLine } from "astrolabe/parts.js"; // FORK(astrolabe-parts)
import { updateDot, updateLine } from "./update.js"; // FORK(update-line)
import { RowDrag, pickFill } from "./drag.js"; // FORK(tab-batch): rows dragged onto a project
import { STEPS_KEY, STEPS_EVERY_MS, pollSteps } from "./steps.js"; // FORK(astrolabe-steps)
import { heldLabel, heldLine, heldDot } from "./held.js"; // FORK(held-close): the foot's Held line
import { UNDO_KEY, undoState, undoLine } from "./undo.js"; // FORK(undo-line): the last thing taken away, with Undo
import { Chats } from "./chats.js"; // FORK(astrolabe-sessions): closing a chat
import { STRIP_W, marked, doing, summary, brief, stripHead, stripProject, stripOthers } from "./strip.js"; // FORK(sidebar-strip)
import { Clocks, rowWords, speaks } from "./terminals.js"; // FORK(terminal-rows): what a plain terminal's row says
import { paneTabs, withItems, underAgents, paneWords, listed as listedPanes, Folds, OTHERS, PANE_ICON } from "./panes.js"; // FORK(pane-rows): a tab's panes besides its agents

// FORK(tab-batch): the most the tab menu's popup takes; it is as tall as its items (that mod's mod.json says the same).
const BATCH_MENU_H = 460;
// FORK(tab-batch): its dialogs' sizes (DIALOG and END_DIALOG there).
const BATCH_MOVE = { width: 460, height: 400 };
const BATCH_END = { width: 400, height: 260 };
// FORK(tab-batch): a rename field keeps the keyboard this long after it opens, while the menu that
// asked for it closes and the app hands the keyboard back to the pane.
const RENAME_HOLD_MS = 500;

// FORK(pane-rows): a tab's row in the Other tabs list, a pane's row under a tab or an agent, and how much of the
// list shows before it scrolls: the half row says that there are more.
const OTHER_H = 30;
const PANE_H = 28;
const OTHER_ROWS = 6.5;
const AGENTS_MIN = 120;

// The selected row's outline: the accent at 28 % (Cameron 2026-12-11: no gold left edge), else the border color.
const faintAccent = (t) => (/^#[0-9a-f]{6}$/i.test(t.accent ?? "") ? `${t.accent}47` : t.border);

function find(node, id) {
  if (node?.id === id) return node;
  for (const child of node?.children ?? []) {
    const found = find(child, id);
    if (found) return found;
  }
  return null;
}

// The sidebar's strip (its rail) goes by its width, not a flag: dragging its edge narrows it too.
const narrow = () => (find(layout(), "sidebar")?.size?.px ?? Infinity) < 160;

// The width this layout's sidebar had, under the key sheet-side's top toggle uses too
// (sheet-side/sidebar.js `sidebarWidthKey`), so the width comes back whichever layout's mod reads it.
const widthKey = () => JSON.stringify(["sidebar.width", shared("layout")]);

// To the strip (FORK(sidebar-strip)), or back to the width it had. The one way this layout's sidebar folds:
// sheet-side's top button and ⌘B both run astrolabe-agents.fold.
function toggleSidebar() {
  const key = widthKey();
  const width = find(layout(), "sidebar")?.size?.px;
  if (!narrow()) setShared(key, width);
  // Mods edited before the rail went by width still read the flag.
  setShared("sidebar.collapsed", !narrow());
  run("layout.resize", { id: "sidebar", px: narrow() ? (shared(key) ?? shared("sidebar.width") ?? 268) : STRIP_W });
}

// The palette's key (or another action's) as the field's macOS hint ("⇧⌘P"), or null. It is asked for
// only on macOS, so there is no other platform's spelling here.
function paletteHint(bindings, action = "app.palette") {
  const b = (bindings ?? []).find((k) => k.section === "global" && k.action === action);
  const keys = b?.keys?.trim();
  if (!keys || /\s/.test(keys)) return null; // a chord of two strokes: no short hint
  const parts = keys.endsWith("--") ? [...keys.slice(0, -2).split("-"), "-"] : keys.split("-");
  const key = parts.pop();
  const held = new Set(parts.map((p) => p.toLowerCase()));
  const keyText = key.length === 1 ? key.toUpperCase() : key[0].toUpperCase() + key.slice(1);
  const order = [["ctrl", "⌃"], ["alt", "⌥"], ["shift", "⇧"], ["cmd", "⌘"]];
  const cmd = (m) => m === "cmd" && ["super", "win", "secondary"].some((x) => held.has(x));
  return order.filter(([m]) => held.has(m) || cmd(m)).map(([, g]) => g).join("") + keyText;
}

// Where the search-or-run field goes in a windowed app (CAM-2608). On macOS outside full screen
// the window buttons take sheet-side's top row, so it draws the field nowhere on this layout
// (upstream puts it atop its spaces list, which this layout doesn't have). Here it sits in its
// own 28 px row at the tree's top. In full screen, and on Windows and Linux, the top row has it.
function searchInTree(win, collapsed) {
  return !collapsed && win?.platform === "macos" && !win?.fullscreen;
}

// FORK(sidebar-strip): whether the strip draws the sidebar button: the window's buttons take the row
// above it, where sheet-side draws it otherwise (its `top`).
const buttonInStrip = (win) => win?.platform === "macos" && !win?.fullscreen && win?.titlebar === "none";

const go = (node) => {
  const c = clickFor(node);
  if (!c) return;
  // The home view lets go even when the row's pane already had focus (CAM-2799).
  run("astrolabe-projects.main", {});
  run(c.command, c.args);
};

// Drops what an agent puts before its title: a status glyph or spinner and the separator
// after it ("✦  Working", "⠋ - Thinking"), and Codex's blinking "[ ! ] " / "[ . ] " mark.
// Stops at an opening bracket or quote, so a title that starts with one ("[web] login") keeps it,
// and at an emoji ("🔴 login", "❤️ deploy"), except for known status marks.
const clean = (s) => (s ?? "").replace(/^(?:\[ [!.] \] |[✋⏳]\uFE0F?(?=\s)|(?!(?:\p{Emoji}\uFE0F|[#*]\u20E3))[^\p{L}\p{N}\p{Ps}\p{Pi}\p{Emoji_Presentation}])+/u, "").trim();

// pi's title (pi-cc-extensions working-message) is "π - <session> - <cwd>", led by
// "<spinner> <verb> — " while it works. The session is its only stable name; without
// one ("π - <cwd>") the title names nothing. undefined: not a pi title.
function piTitle(title) {
  const m = /(?:^|— )π - (.*)$/u.exec(title ?? "");
  if (!m) return undefined;
  const parts = m[1].split(" - ");
  return parts.length > 1 ? parts.slice(0, -1).join(" - ").trim() || null : null;
}

// The agent's own title when it says something (not the program name, a path or user@host).
// Each answer is kept, by everything it reads: its regexes cost a row about as much as drawing it,
// every render, and a title changes far less often than the sidebar draws.
const liveTitles = new Map();
function liveTitle(l) {
  const title = l?.title, self = l?.terminal ?? l?.address, prog = l?.program?.name, key = l?.program?.key;
  if (typeof title !== "string" || typeof self !== "string") return readTitle(l);
  const at = `${self}\u0000${title}`;
  const hit = liveTitles.get(at);
  if (hit && hit.self === self && hit.title === title && hit.prog === prog && hit.key === key) return hit.out;
  const out = readTitle(l);
  if (liveTitles.size >= 2000) liveTitles.clear(); // titles of agents long gone
  liveTitles.set(at, { self, title, prog, key, out });
  return out;
}
function readTitle(l) {
  const pi = piTitle(l?.title);
  if (pi !== undefined) return pi;
  const prog = l?.program?.name;
  const live = clean(l?.title);
  // clean() would strip a path's leading ~ or /: test the title with only its status glyph gone.
  const path = /^[~/]|^[A-Za-z]:\\/.test((l?.title ?? "").replace(/^[^\p{L}\p{N}~/]+/u, ""));
  const telling = live && live !== (l?.terminal ?? l?.address) && live !== prog && !path && !live.includes("@") && live.toLowerCase() !== l?.program?.key;
  return telling ? live : null;
}

// The tab's name when an agent alone in it reads that, else "".
function tabsName(a, tab, alone, kept = false) {
  const harness = !kept && tab?.name?.toLowerCase() === a.program?.name?.toLowerCase();
  return alone && tab?.named && !/^\d+$/.test(tab.name) && !harness ? tab.name : "";
}
// FORK(tab-join): the agent alone in tab `id` that reads the tab's name, or null: in a tab with others
// it wouldn't, so a join gives its pane that name. Not when the agent's own title says the same (name-sync
// names a tab from it, a long one cut short with "…"): the row reads that title then, and follows it when it changes.
function readsTab(id) {
  const own = agents().filter((a) => a.tab === id), tab = spaces().flatMap((s) => s.tabs).find((x) => x.id === id);
  const kept = shared("name-sync.kept");
  const name = own.length === 1 && own[0].pane && !clean(own[0].pane_name) && tabsName(own[0], tab, true, Array.isArray(kept) && kept.includes(id));
  if (!name) return null;
  const said = [liveTitle(own[0]), clean(terminals().find((l) => l.address === own[0].address)?.labels?.["agent-title"])];
  const words = (x) => (x ?? "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, " ").trim();
  const follows = words(name) !== "" && said.some((x) => words(x) === words(name) || (name.endsWith("…") && words(x).startsWith(words(name))));
  return follows ? null : { pane: own[0].pane, name };
}

// The name someone gave the pane comes first. An agent alone in a named tab then reads the
// tab's name, so the tab and its row agree (name-sync names it from the agent's first task).
// A name of digits doesn't count: a row reads it as a tab number. Nor does the program's own name
// ("Claude Code"): it names the harness, and the agent's title says what the session is. A tab
// someone renamed to the program's name on purpose (`kept`: name-sync saw it, CAM-2593) does count.
// Else the row names its own pane, so two agents sharing a tab read differently: the agent's
// live title, else the tab's name.
// named: a title the terminal carries as a label (`agent-title`, which the threads mod sets for agents
// like Antigravity that never retitle their terminal); it beats the bare title ("agy").
function paneLabel(a, tab, named, alone, kept = false) {
  return clean(a.pane_name) || tabsName(a, tab, alone, kept) || named || liveTitle(a) || tab?.name || a.program?.name || "";
}
// A sub-agent without a pane isn't in agents(): its raw word, error counting as
// blocked. It's never done: it reports to its parent, and the parent's done is the news.
// A kept sub-agent (one with a pane) is in agents() too: it keeps its own status, done included.
const kidStatus = (k, listed) => {
  if (listed.has(k.address)) return listed.get(k.address);
  const s = k.status;
  return s === "error" ? "blocked" : s === "done" ? "idle" : s;
};

function duration(ms) {
  const m = Math.floor(ms / 60000);
  if (m < 1) return "<1m";
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return h < 24 ? `${h}h` : `${Math.floor(h / 24)}d`;
}

// The agent's icon from the app's program table: a one-color glyph or a picture.
function icon(p, size, color) {
  if (!p?.icon) return null;
  return p.tint ? svg(p.icon).size(size).flex_none().text_color(color) : image(p.icon).w(size).h(size).flex_none();
}

export default class Agents extends View {
  init(_props, cx) {
    // Agents whose helpers someone unfolded; helpers fold into a count by default.
    this.opened = new Set();
    // Whether the Helpers with no parent list shows all its helpers, not only blocked ones.
    this.straysOpen = false;
    this.scroll = ScrollHandle.new();
    this.shownSpace = null;
    // Each agent's last state and when it changed (ms), kept across restarts.
    try { this.changed = JSON.parse(localStorage.getItem("changed") ?? "{}"); } catch { this.changed = {}; }
    if (!this.changed || typeof this.changed !== "object" || Array.isArray(this.changed)) this.changed = {};
    try { this.pendingPins = JSON.parse(localStorage.getItem("pins") ?? "[]"); } catch { this.pendingPins = []; }
    if (!Array.isArray(this.pendingPins)) this.pendingPins = [];
    if (!this.pendingPins.length) localStorage.removeItem("pins");
    this.migratingPins = new Set();
    // Spaces folded by hand. Every project starts open; folding one never folds another.
    try { this.folded = new Set(JSON.parse(localStorage.getItem("folded") ?? "[]").filter((x) => typeof x === "string")); } catch { this.folded = new Set(); }
    // Tabs folded by hand: a tab of two or more agents folds to its row, as a project does.
    try { this.tabsFolded = new Set(JSON.parse(localStorage.getItem("tabsFolded") ?? "[]").filter((x) => typeof x === "string")); } catch { this.tabsFolded = new Set(); }
    // By project (the tree) or by state (headed runs, most urgent first), whose headings each fold;
    // Frozen and Idle over 8h start folded. `sections` and `staleOpen`, the keys before `runsFolded`, are dropped.
    // Tabs opened by hand in the State view, where a shared tab starts folded.
    this.view = localStorage.getItem("view") === "state" ? "state" : "projects";
    try { this.runsFolded = new Set(JSON.parse(localStorage.getItem("runsFolded") ?? '["frozen","stale"]').filter((x) => typeof x === "string")); } catch { this.runsFolded = new Set(["frozen", "stale"]); }
    localStorage.removeItem("sections");
    localStorage.removeItem("staleOpen");
    try { this.tabsOpen = new Set(JSON.parse(localStorage.getItem("tabsOpen") ?? "[]").filter((x) => typeof x === "string")); } catch { this.tabsOpen = new Set(); }
    // FORK(tab-batch): the last row ⌘-clicked (⇧-click runs from it), and the sidebar's own key
    // focus, taken on a pick so Esc can clear the picks.
    this.anchor = null;
    this.drag = new RowDrag((ids) => setShared(PICKS_KEY, livePicks(shared(PICKS_KEY), spaces()).filter((id) => !ids.includes(id))), readsTab);
    this.keyFocus = cx.focus_handle?.() ?? null;
    // FORK(tab-batch): the row whose name is being edited, { tab, pane, was, at }, or null, and what
    // each drawn tab row reads (tab -> { text, pane }), which a rename starts from.
    this.renaming = null;
    this.names = new Map();
    // The row the pointer is on, which under a look shows its details (`over`), and the heading it is
    // on, which offers Pick all (FORK(tab-batch)).
    this.overBox = null;
    this.drawnRows = new Set(); // the keys `overBox` can hold, filled as rows draw
    this.overRun = null;
    this.otherScroll = ScrollHandle.new(); // FORK(pane-rows): the Other tabs list's own scroll, and the row it last scrolled to
    this.shownOther = null;
    // FORK(pane-rows): which tabs show their panes. `termsFolded`, the key before `panes`, is dropped: panes start folded.
    this.panesOpen = new Folds(localStorage.getItem("panes"));
    localStorage.removeItem("termsFolded");
    // Whether the State view names each tab's project (the footer's folder button; Cameron, 2026-12-31).
    this.stateNames = localStorage.getItem("stateNames") !== "off";
    this.tell();
    // The name of the agent that opened each terminal, which its row still says once that agent is gone.
    this.openers = new Map();
    // FORK(terminal-rows): what each plain terminal does and since when, kept across restarts.
    let seen = null;
    try { seen = JSON.parse(localStorage.getItem("terminals") ?? "null"); } catch { /* as with none kept */ }
    this.clocks = new Clocks(seen, Date.now());
    this.chatRows = new Chats(); // FORK(astrolabe-sessions)
    this.coldByAddr = new Map(); // FORK(atmosphere): last Frozen cache state per live agent
    // The tab menu's Rename (astrolabe-agents.rename:<tab>) and Pick (astrolabe-agents.picked: take the
    // keyboard once the menu has closed and handed it to the pane, so Esc clears the picks).
    cx.spawn?.(async (cx) => {
      for (;;) {
        const text = String(await nextCommand());
        if (text.startsWith("rename:")) this.startRename(text.slice("rename:".length), cx);
        else if (this.chatRows.hear(text, cx)) continue; // FORK(astrolabe-sessions): a chat's menu, Close and Undo
        else if (text === "picked") this.takeKeys(cx);
        else if (text.startsWith("unmove:")) this.drag.undo(text.slice("unmove:".length)); // a move notice's Undo
        else if (text.startsWith("unjoin:")) this.drag.unjoin(text.slice("unjoin:".length), cx); // FORK(tab-join): a join notice's Undo
        else if (text === "fold") toggleSidebar(); // FORK(sidebar-strip): ⌘B and sheet-side's button
        else if (text === "view") { this.setView(this.view === "state" ? "projects" : "state"); cx.notify(); } // the footer's view button and the palette
        else if (text === "panes") { this.panesOpen.flipAll(); this.keepPanes(); cx.notify(); } // FORK(pane-rows): the footer's button and the palette
        else if (text === "names") { this.flipNames(); cx.notify(); }
      }
    });
    cx.timer.every(30000, (cx) => cx.notify());
    if (shared(UNDO_KEY)?.action?.startsWith?.("astrolabe-agents.")) setShared(UNDO_KEY, null); // FORK(undo-line): the moves an earlier copy could put back went with it
    // FORK(astrolabe-steps): only a theme that draws step lines reads them.
    this.stepsSeen = new Map();
    this.stepsBusy = false;
    cx.timer.every(STEPS_EVERY_MS, async () => {
      if (this.stepsBusy || !look(theme())) return;
      this.stepsBusy = true;
      try {
        const next = await pollSteps(agents(), terminals(), shared(STEPS_KEY), this.stepsSeen);
        if (next) setShared(STEPS_KEY, next); // redraws the rows and pane headers that read it
      } catch (e) { console.log(`steps: ${e?.message ?? e}`); } finally { this.stepsBusy = false; }
    });
    // A Needs you chip breathes for BREATHE_FOR after it appears, then holds still: when any
    // chip's breath ends, one more render stills it (render can't start a timer of its own).
    this.breaths = new Set();
    cx.timer.every(1000, (cx) => {
      if (!this.breaths.size) return;
      const now = Date.now();
      let ended = false;
      for (const end of this.breaths) if (end <= now) { this.breaths.delete(end); ended = true; }
      if (ended) cx.notify();
    });
  }

  // FORK(tab-batch): the sidebar takes the keyboard while rows are picked, so Esc clears them and never
  // reaches the agent. It waits for a closing popup or field to hand the keyboard to the pane first.
  takeKeys(cx) {
    if (!livePicks(shared(PICKS_KEY), spaces()).length) return;
    cx.timer.after(60, () => { if (!this.renaming) this.keyFocus?.focus(); });
  }

  // FORK(tab-batch): turns a tab's row into a field holding its name, selected. ↵ or a click elsewhere
  // saves, Esc leaves it, and an empty name goes back to the tab's number (tab.rename).
  startRename(tab, cx) {
    const row = this.names.get(tab);
    // No row draws its name now (a folded project or run, the rail): the app asks for it instead.
    if (!row) return run("tab.rename", { id: tab });
    this.endRename();
    const input = InputState.new({ value: row.text });
    const mine = { tab, pane: row.pane, was: row.text, at: Date.now(), input };
    this.renaming = mine;
    const take = () => {
      if (this.renaming === mine && this.names.has(tab)) input.focus();
    };
    input.set_selected_range({ start: 0, end: row.text.length });
    input.on("submit", (_e, cx) => { if (this.renaming === mine) { this.saveRename(cx); this.takeKeys(cx); } });
    input.on("blur", (_e, cx) => {
      if (this.renaming !== mine) return void input.release?.();
      // Its row went away (a fold, a closed tab): nobody finished the name, so nothing is saved.
      if (!this.names.has(tab)) this.endRename();
      else if (Date.now() - mine.at < RENAME_HOLD_MS) cx.timer.after(30, take);
      else this.saveRename(cx);
    });
    take();
    cx.timer.after(60, take); // once the field is drawn
    cx.notify();
  }

  saveRename(cx) {
    const { tab, pane, was, input } = this.renaming;
    const name = input.value().trim();
    this.endRename();
    if (name !== was) {
      run("tab.rename", { id: tab, name });
      // The row reads its pane's own name first, so that one follows.
      if (pane) run("pane.rename", { pane, name });
    }
    cx.notify();
  }

  // Lets go of the field; the app hands the keyboard back to the pane.
  endRename() {
    const input = this.renaming?.input;
    this.renaming = null;
    input?.blur();
    input?.release?.();
  }

  // Whether this blocked agent's chip still breathes: for BREATHE_FOR after its state changed,
  // never with Reduce motion. Notes when the breath ends, so the timer above stills it (a render
  // side effect, as track's stamps are).
  breathing(a) {
    if (this.still ?? calm()) return false;
    const since = Number(a.since) || this.since(a);
    const ends = since ? since + BREATHE_FOR : 0;
    if (ends <= Date.now()) return false;
    this.breaths.add(ends);
    return true;
  }

  // Stamps agents whose state changed. Done and idle count as one: looking at a
  // finished agent turns done into idle, and looking isn't the agent doing anything.
  track(list, now) {
    let dirty = false;
    for (const a of list) {
      const s = a.status === "done" ? "idle" : a.status;
      if (this.changed[a.address]?.s === s) continue;
      this.changed[a.address] = { s, at: now };
      dirty = true;
    }
    if (!dirty) return;
    // Gone and old: the list alone is empty right after a start.
    const listed = new Set(list.map((a) => a.address));
    for (const [k, c] of Object.entries(this.changed)) if (!listed.has(k) && now - c.at > 30 * 86400000) delete this.changed[k];
    localStorage.setItem("changed", JSON.stringify(this.changed));
  }

  // Keep offline pins until their terminal returns, and keep each pending until
  // core echoes the label so a failed write doesn't erase the old pin.
  migratePins(all) {
    const listed = new Map(all.filter((t) => t.state === "live").map((t) => [t.address, t]));
    const pending = this.pendingPins.filter((address) => {
      const terminal = listed.get(address);
      if (!terminal) return true;
      if (terminal.labels?.["herdr.pinned"]) return false;
      if (!this.migratingPins.has(address)) {
        this.migratingPins.add(address);
        run("terminal.pin", { terminal: address, pinned: true });
      }
      return true;
    });
    if (pending.length === this.pendingPins.length) return;
    this.pendingPins = pending;
    if (pending.length) localStorage.setItem("pins", JSON.stringify(pending));
    else localStorage.removeItem("pins");
  }

  since(a) {
    return this.changed[a.address]?.at ?? 0;
  }

  // Folds or opens one project; `open`: force it open (a click on its row).
  fold(id, open = false) {
    if (open && !this.folded.has(id)) return;
    if (this.folded.has(id)) this.folded.delete(id);
    else this.folded.add(id);
    localStorage.setItem("folded", JSON.stringify([...this.folded]));
  }

  foldTab(id) {
    if (this.tabsFolded.has(id)) this.tabsFolded.delete(id);
    else this.tabsFolded.add(id);
    localStorage.setItem("tabsFolded", JSON.stringify([...this.tabsFolded]));
  }

  openTab(id) {
    if (this.tabsOpen.has(id)) this.tabsOpen.delete(id);
    else this.tabsOpen.add(id);
    localStorage.setItem("tabsOpen", JSON.stringify([...this.tabsOpen]));
  }

  setView(view) {
    this.view = view;
    localStorage.setItem("view", view);
    this.tell();
  }

  // FORK(pane-rows): what the footer's buttons show as on (sheet-side look-fork.js draws them).
  tell() {
    setShared("astrolabe.sidebar", { view: this.view, names: this.stateNames, panes: this.panesOpen.all });
  }

  keepPanes() {
    localStorage.setItem("panes", this.panesOpen.text);
    this.tell();
  }

  foldPanes(key) {
    this.panesOpen.flip(key);
    this.keepPanes();
  }

  // Shows or hides the State view's project names. From the other view (the palette) it goes there, with names.
  flipNames() {
    this.stateNames = this.view === "state" ? !this.stateNames : true;
    localStorage.setItem("stateNames", this.stateNames ? "on" : "off");
    this.setView("state");
  }

  // Forgets folds of spaces that are gone, once every machine's layout has loaded.
  // live: every terminal by address.
  pruneFolds(sp, live) {
    const ms = machines();
    if ((!this.folded.size && !this.tabsFolded.size && !this.tabsOpen.size && !this.panesOpen.not.size) || !sp.length || !ms.length || !ms.every((m) => m.layout === "ready")) return;
    const ids = new Set(sp.map((x) => x.id));
    const gone = [...this.folded].filter((id) => !ids.has(id));
    for (const id of gone) this.folded.delete(id);
    if (gone.length) localStorage.setItem("folded", JSON.stringify([...this.folded]));
    const tabs = new Set(sp.flatMap((x) => (x.tabs ?? []).map((c) => c.id)));
    const goneTabs = [...this.tabsFolded].filter((id) => !tabs.has(id));
    for (const id of goneTabs) this.tabsFolded.delete(id);
    if (goneTabs.length) localStorage.setItem("tabsFolded", JSON.stringify([...this.tabsFolded]));
    const goneOpen = [...this.tabsOpen].filter((id) => !tabs.has(id));
    for (const id of goneOpen) this.tabsOpen.delete(id);
    if (goneOpen.length) localStorage.setItem("tabsOpen", JSON.stringify([...this.tabsOpen]));
    if (this.panesOpen.prune((key) => tabs.has(key) || live.has(key))) localStorage.setItem("panes", this.panesOpen.text); // FORK(pane-rows)
  }

  peek(addr) {
    run("terminal.peek", { terminal: addr });
  }

  // Live sub-agents of `addr`, depth first, each with the tree lines in front of it.
  // `byParent` is a Map<parentAddr, Terminal[]> pre-filtered to live, non-looped terminals.
  // keep(k): whether k draws under this tree; the walk doesn't go past one that doesn't, so a
  // worker in another project takes its own helpers with it (CAM-2593).
  tree(byParent, addr, lead = [], keep = () => true) {
    const raw = byParent.get(addr);
    if (!raw) return [];
    const kids = raw.filter(keep);
    return kids.flatMap((k, i) => {
      const last = i === kids.length - 1;
      return [
        { t: k, lines: [...lead, last ? "└" : "├"] },
        ...this.tree(byParent, k.address, [...lead, last ? "" : "│"], keep),
      ];
    });
  }

  // depth: its parent's level under the project (agentRow's), so it lines up under its parent.
  subRow(t, s, shown, compact, depth = 0, hue = null) {
    const k = s.t;
    const st = kidStatus(k, this.listed);
    const pic = look(t) ? null : icon(k.program, 14, t.foreground);
    const on = k.address === shown;
    return h_flex()
      .id(`sub-${k.address}`)
      .when(depth > 0, (el) => el.ml(INDENT * depth))
      .pl(24)
      .pr(8)
      .rounded(RADIUS.card)
      .h(tall(26))
      .flex_none()
      .gap(0)
      .items_center()
      .text_size(TEXT.meta)
      .when(on, (el) => el.bg(t.raised))
      .hover(lift(t)).active(sink)
      .when(Boolean(look(t)) && Boolean(k.program?.name), (el) => el.tooltip(k.program.name)) // no icon says it
      .on_click(() => (this.listed.has(k.address) ? run("pane.focus", { terminal: k.address }) : this.peek(k.address)))
      .children(s.lines.map(l => div().self_start().mt(-4).w(7).h(4 + Math.round(tall(26) / 2)).mr(2).flex_none()
        .when(Boolean(l), el => el.border_l(1.5).border_color(t.input))
        .when(l === "└" || l === "├", el => el.border_b(1.5).rounded_bl(6))))
      .when(Boolean(pic), el => el.child(div().mr(8).child(pic)))
      .when(Boolean(look(t)), el => el.child(div().mr(8).child(this.front(t, { status: st, pane: this.panes?.get(k.address), hue }))))
      .child(div().flex_1().truncate().text_color(on ? t.foreground : t.muted).child(k.name || k.template || k.program?.name || k.address))
      .when(!look(t), el => el.child(this.status(t, { status: st, pane: this.panes?.get(k.address), hue }, compact)));
  }

  // Under a look a row is its mark and its name; the rest (why it waits, its steps, its chevron)
  // shows while the pointer is on it. `watch` makes a row say when that is, `over` asks.
  over(key) {
    return this.overBox === key;
  }

  pointer(key) {
    return (on, cx) => {
      if (on) this.overBox = key;
      else if (this.overBox === key) this.overBox = null;
      cx.notify();
    };
  }

  watch(el, key) {
    this.drawnRows.add(key);
    return el.on_hover(this.pointer(key));
  }

  // The mark at the start of a row under a look: one 16 px column, where the program's icon sits
  // without a look, so names line up and a task line (fork.js withTask) starts under its name. What a wider
  // chip would say in words ("Crashed", "Stalled") the row's tooltip says.
  // hue: the mark's color, else `a.hue` (a row passes its project's hue here, not a copy of its agent).
  front(t, a, hue = a.hue) {
    return div().w(16).flex_none().flex().items_center().justify_center()
      .child(this.status(t, a, a.status === "crashed", a.stalled === true, hue));
  }

  // One status per row, drawn by the shared part (parts.js statusMark). Working spins, as in the
  // Agents view (Cameron asked for it back over the design's still dot, 2026-12-08); `spin` runs on
  // the host's spinner layer, as upstream's. A new needs-you mark breathes (BREATHE, CAM-2392) for
  // BREATHE_FOR, then holds: `loop` runs natively too, but the host redraws the view about 30 times
  // a second while a mark breathes. A click on it focuses the agent's pane, as the row does.
  // A relay ask on this row, and the mark opening its review, wait on CAM-2395 (CAM-2541).
  status(t, a, compact = false, small = false, hue = a.hue) {
    return statusMark(t, a, {
      compact,
      rail: a.stalled === true && (small || narrow()),
      hue: hue ?? null,
      breathe: a.status === "blocked" && this.breathing(a) ? BREATHE : null,
      onNeeds: a.pane ? () => go({ kind: "chip", pane: a.pane }) : null,
    });
  }

  // FORK(astrolabe-sessions): a "Chats" header and a row per live relay session (tree.js relayChats):
  // its status mark, its project, its topic and harness. A click opens or focuses its Chat pane.
  // list: the chats to draw.
  chats(t, list) {
    if (!list.length) return [];
    const own = Boolean(look(t));
    const header = h_flex().id("relay-chats").px(8).pt(8).h(tall(30)).flex_none().gap(8).items_center().text_size(own ? TEXT.body : TEXT.meta).font_medium().when(own, (el) => el.mt(4))
      .child(div().text_color(t.dim).child("Chats"))
      .when(!own, (el) => el.child(div().text_color(t.dim).child(String(list.length))));
    const mark = (chat) => ({ status: chat.status, address: `chat-${chat.id}` });
    const open = (chat) => () => {
      run("astrolabe-projects.main", {}); // the home view lets go, even when this pane already has focus
      const c = chat.click;
      run(c.command, c.args);
    };
    const row = (chat) => this.watch(h_flex(), `chat-${chat.id}`).when(own, (el) => el.ml(INDENT))
      .id(`chat-row-${chat.id}`)
      .px(8)
      .h(tall(30))
      .flex_none()
      .rounded(RADIUS.card)
      .items_center()
      .gap(8)
      .tooltip(chat.inTerminal ? `${chat.title} · in a terminal` : chat.title)
      .when(Boolean(chat.click), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(open(chat)))
      .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); this.chatRows.openMenu({ ...chat, open: open(chat) }); })
      .when(own, (el) => el.child(this.front(t, mark(chat))))
      .when(Boolean(chat.where) && (!own || this.over(`chat-${chat.id}`)), (el) => el.child(div().flex_none().max_w(96).truncate().text_color(t.dim).child(`${chat.where} ·`)))
      .child(div().flex_1().min_w(0).truncate().text_color(chat.status === "idle" && !own ? t.muted : t.foreground).child(chat.title))
      .when(Boolean(chat.harness) && own === this.over(`chat-${chat.id}`), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(chat.harness)))
      // Without a look the ✕ stands where the harness did, so the marks stay in their column.
      .when(own || this.over(`chat-${chat.id}`), (el) => el.child(this.chatRows.button(t, chat, this.over(`chat-${chat.id}`))))
      .when(!own, (el) => el.child(this.status(t, mark(chat))));
    return [header, ...list.map(row)];
  }

  // Keeps `space.colors` as sheet-side's spaces list did (tree.js assignColors).
  keepColors(sp) {
    const ms = machines();
    const ready = ms.length > 0 && ms.every((m) => m.layout === "ready");
    const { colors, changed } = assignColors(sp, shared("space.colors"), ready);
    if (changed) setShared("space.colors", colors);
    return colors;
  }

  render(cx) {
    const t = theme();
    const collapsed = narrow();
    // Reduce motion, read once a render: every blocked row's mark asks (breathing).
    this.still = calm();
    // panes() once a render: each read copies every pane into the VM, and three parts ask.
    const ps = panes();
    let list = agents();
    this.listed = new Map(list.map((a) => [a.address, a.status]));
    this.panes = new Map(list.map((a) => [a.address, a.pane]));
    const all = withUnder(terminals()); // `under` labels stand in for the core's parent
    // Each row looks its terminal up: by address, the first one listed, as a find would.
    const terminalOf = new Map();
    for (const x of all) if (x && !terminalOf.has(x.address)) terminalOf.set(x.address, x);
    this.looped = looped(all);
    this.migratePins(all);
    const shown = focused()?.agent;
    const inFront = focused()?.pane; // FORK(pane-rows)
    const now = Date.now();
    this.track(list, now);
    // A kept sub-agent (one with a pane) is in agents() too: it draws under its parent, not in
    // its own tab, when both are in one project and it isn't pinned (CAM-2577). Pinned, it stays
    // at the top of its tab; in another project, it stays in its tab, so a fold there hides nothing.
    const byAddress = new Map(list.map((a) => [a.address, a]));
    const under = (a, k) => {
      if (termOwn.has(k.address)) return false; // FORK(terminal-rows)
      const own = byAddress.get(k.address);
      return !own || (!own.pinned && own.space === a.space);
    };
    // Pre-index live, non-looped terminals by parent once per render so tree() is O(T) not O(A*T).
    const byParent = new Map();
    for (const k of all) {
      if (k.parent && k.state === "live" && !this.looped.has(k.address)) {
        let arr = byParent.get(k.parent);
        if (!arr) { arr = []; byParent.set(k.parent, arr); }
        arr.push(k);
      }
    }
    const trouble = shared("astrolabe.trouble"); // FORK(astrolabe-trouble): a crashed agent keeps a row that says so
    const crashed = crashedAgents(trouble, ps, new Set(this.listed.keys()));
    // FORK(pane-rows): the tabs with no agent, and what stands beside the agents in theirs. Each terminal is
    // looked at whether or not its row draws, so its time stays right while it is folded or the sidebar is the rail.
    const sp = spaces();
    const chatList = this.chatRows.shown(relayChats(shared("astrolabe.sessions"), ps, all, sp)); // FORK(astrolabe-sessions)
    const chatIds = new Set(chatList.map((c) => c.id));
    const agentTabs = new Set([...list, ...crashed].map((a) => a.tab));
    // A chat's pane has its row under Chats.
    const isChat = (p) => p.mod === "astrolabe-session" && chatIds.has(p.session);
    const withPanes = paneTabs(sp, ps, all, isChat);
    const chatTabs = new Set(ps.filter(isChat).map((p) => p.tab));
    const otherTabs = withPanes.filter((x) => !agentTabs.has(x.tab.id));
    const otherIds = new Set(otherTabs.map((x) => x.tab.id));
    this.clocks.sees(terminalOf, now);
    // Beside an agent, a terminal with helpers of its own stays in the helpers' tree when that tree is of an
    // agent in the same tab: every terminal above it, up to that agent, still runs.
    const isAgent = new Set([...list, ...crashed].map((a) => a.address));
    const helps = (x, tab) => {
      for (let i = 0, k = x; k?.parent && k.state === "live" && !this.looped.has(k.address) && i < 32; i++, k = terminalOf.get(k.parent)) if (byAddress.has(k.parent)) return byAddress.get(k.parent).tab === tab;
      return false;
    };
    const besides = withPanes.filter((x) => agentTabs.has(x.tab.id))
      .map((x) => withItems(x, x.items.filter((y) => !y.t || (!isAgent.has(y.t.address) && !(byParent.has(y.t.address) && helps(y.t, x.tab.id))))))
      .filter((x) => x.items.length > 0);
    for (const x of [...otherTabs, ...besides]) x.looks = x.terminals.map((y) => this.clocks.look(y.t, now));
    // Those have a row of their own, so none under the agent that opened them or among the strays, unless
    // it holds helpers that need a row to hang under.
    const termOwn = new Set(collapsed ? [] : [...otherTabs, ...besides].flatMap((x) => x.terminals.map((y) => y.t.address)).filter((x) => !byParent.has(x)));
    // Each agent's live sub-agents, walked once per render.
    const kids = new Map(list.map((a) => [a.address, this.tree(byParent, a.address, [], (k) => under(a, k))]));
    // The rail draws no helper rows, so there a kept sub-agent keeps its own mark.
    const nested = new Set(collapsed ? [] : [...kids.values()].flat().map((s) => s.t.address));
    // Tabs whose agents now draw under a parent elsewhere: emptied by nesting, they draw no name row.
    const away = new Set(list.filter((a) => nested.has(a.address)).map((a) => a.tab));
    // Whether an agent is alone in its tab counts the nested ones too: one left beside a worker
    // that moved under its parent names its own pane, not the worker's tab.
    const tabCounts = new Map();
    for (const a of list) tabCounts.set(a.tab, (tabCounts.get(a.tab) ?? 0) + 1);
    list = list.filter((a) => !nested.has(a.address));
    for (const c of crashed) tabCounts.set(c.tab, (tabCounts.get(c.tab) ?? 0) + 1);
    list = [...list, ...crashed];
    // FORK(pane-rows): an agent's tab shows its panes at its own row, or its lone agent's; `sitting` has them. One whose
    // agents all draw under a parent elsewhere hands them to that parent, as does a tab an agent opened.
    const tabAgents = new Map();
    for (const a of [...byAddress.values(), ...crashed]) tabAgents.set(a.tab, [...(tabAgents.get(a.tab) ?? []), a.address]);
    const drawnTabs = new Set(list.map((a) => a.tab));
    const sitting = new Map(besides.filter((x) => drawnTabs.has(x.tab.id)).map((x) => [x.tab.id, x]));
    const panesOf = underAgents(otherTabs, besides.filter((x) => !drawnTabs.has(x.tab.id)), {
      rows: new Set(list.map((a) => a.address)),
      parentOf: (address) => terminalOf.get(address)?.parent ?? null,
      agentsIn: (tab) => tabAgents.get(tab) ?? [],
    });
    const taken = new Set(); // the tabs whose panes a drawn row has, as a pin splits a tab's agents over two runs
    const sit = (tab) => {
      const row = taken.has(tab) ? null : sitting.get(tab);
      if (row) taken.add(tab);
      return row ? [{ row, beside: true }] : [];
    };
    const seated = new Set(); // the tabs a drawn agent opened, filled as rows draw
    const blockedKids = (a) => (kids.get(a.address) ?? []).filter((s) => kidStatus(s.t, this.listed) === "blocked");
    // An agent with a blocked helper stays in sight when its project folds, so the helper does too.
    const urgent = new Set(list.filter((a) => blockedKids(a).length > 0).map((a) => a.address));
    // Helpers whose parent chain loops or breaks hang under no row: they draw under the tree (CAM-2593).
    const reached = new Set([...kids.values()].flat().map((s) => s.t.address));
    // A crashed agent keeps its own row in its tab, so it is never a stray too.
    const rowed = new Set([...this.listed.keys(), ...crashed.map((c) => c.address)]);
    for (const address of termOwn) rowed.add(address); // FORK(terminal-rows)
    const strays = collapsed ? [] : strayRoots(all, rowed, reached, this.looped).map((r) => ({ root: r, subs: [{ t: r, lines: [] }, ...this.tree(byParent, r.address, [], (k) => !rowed.has(k.address))] }));
    // FORK(sidebar-strip): the strip draws no helper rows. An agent there answers for its helpers with no
    // pane: one with a pane has its own mark, and answers for those under it.
    const lent = (a, status) => (kids.get(a.address)?.length ? this.tree(byParent, a.address, [], (k) => under(a, k) && !this.listed.has(k.address)) : []).some((s) => kidStatus(s.t, this.listed) === status);
    const railUrgent = new Set(collapsed ? list.filter((a) => lent(a, "blocked")).map((a) => a.address) : []);

    const colors = this.keepColors(sp);
    this.pruneFolds(sp, terminalOf);
    // FORK(astrolabe-parts): a theme that names the look's colors draws a project as its name in its
    // hue, with no square and no program icons on its rows (the row's tooltip names the program).
    const skin = look(t);
    const letters = layoutOptions().space_marks === "letter";
    const hues = new Map(sp.map((x) => [x.id, projectHue(t, projectMark(x, letters, colors).color)]));
    const sinceOf = (a) => Number(a.since) || this.since(a);
    // A kept sub-agent drawn under its parent counts for the parent's tab: a working worker under an
    // idle parent puts the tab in Working, not in folded Idle.
    // Most agents have no helpers, and every tab asks for each of its agents (tree.js sortGroups).
    const kidsOf = (a) => {
      const subs = kids.get(a.address);
      return subs?.length ? subs.filter((k) => nested.has(k.t.address)).map((k) => byAddress.get(k.t.address)).filter(Boolean) : [];
    };
    const tree = buildTree(sp, list, urgent, away, { folded: this.folded, sinceOf, kidsOf });
    // A helper still working keeps its agent out of Frozen, also one with no pane (not in kidsOf).
    const helped = (a) => (kids.get(a.address) ?? []).some((s) => kidStatus(s.t, this.listed) === "working");
    const isCold = (a) => fork.cacheCold(a, this.since(a), now, all) && !helped(a);
    // FORK(atmosphere): a shown pane's agent transitioning from warm cache to Frozen gets a brief top-rim frost cue.
    const shownTab = sp.find((s) => s.active === true)?.tabs?.find((c) => c.active === true)?.id ?? null;
    const shownPanes = shownTab ? new Set((ps ?? []).map((p) => p?.pane).filter(Boolean)) : null;
    this.coldByAddr ??= new Map();
    for (const addr of this.coldByAddr.keys()) if (!byAddress.has(addr)) this.coldByAddr.delete(addr);
    for (const a of byAddress.values()) {
      const cold = isCold(a);
      const wasCold = this.coldByAddr.get(a.address);
      this.coldByAddr.set(a.address, cold);
      if (wasCold === false && cold && !this.still && a.pane && a.tab === shownTab && shownPanes?.has(a.pane)) {
        run("pane.atmosphere", { preset: "frost", pane: a.pane });
      }
    }
    // The strip always follows the tree; the wide sidebar draws the view picked in its header.
    const sections = !collapsed && this.view === "state" ? urgencyList(tree, urgent, sinceOf, kidsOf, { now, folded: this.runsFolded, isCold }) : null;
    // A kept sub-agent (listed, with a pane) walks right after its parent (CAM-2593); a pane-less
    // helper has no pane to walk to. On the strip each has its own mark.
    const listedKids = (address) => (kids.get(address) ?? []).map((k) => k.t.address).filter((k) => nested.has(k) && this.listed.has(k));
    // A crashed row is not a live agent, so the walk skips it (CAM-2391).
    // The walk follows what is drawn: in the state view, run by run. A folded run's
    // agents are left out here, and the app puts agents the mod left out after the rest. A
    // folded tab's agents are still walked, as a folded project's are.
    const walked = sections ? [{ groups: sections.filter((r) => !this.runsFolded.has(r.status)).flatMap((r) => r.items.map((x) => x.group)) }] : tree;
    const order = treeOrder(walked, listedKids).filter((x) => this.listed.has(x));
    const orderKey = order.join("\0");
    if (orderKey !== this.lastOrderKey) {
      this.lastOrderKey = orderKey;
      setAgentOrder(order);
    }

    const tabs = new Map(sp.flatMap((s) => s.tabs ?? []).map((tab) => [tab.id, tab]));
    // FORK(tab-batch): picked rows (⌘-click one, ⇧-click a run). A row stands for its tab; tabs on
    // another machine than the picks can't join (tabs don't cross machines) and draw dim.
    const picks = livePicks(shared(PICKS_KEY), sp);
    const pickMachine = picks.length ? machineOfTab(sp, picks[0]) : undefined;
    const pickOrder = []; // tab ids in drawn order, filled as rows draw, for ⇧-click runs
    const isPicked = (tab) => picks.includes(tab);
    const foreign = (tab) => picks.length > 0 && machineOfTab(sp, tab) !== pickMachine;
    const pickSeen = new Set(); // pickOrder's ids, so a row's check is no walk of every row before it
    const drawn = (tab) => { if (tab && !pickSeen.has(tab)) { pickSeen.add(tab); pickOrder.push(tab); } };
    const setPicks = (next) => setShared(PICKS_KEY, next);
    // Adds or drops a tab, or (range) adds the run to it. The sidebar takes the keyboard, so Esc clears.
    const pickRow = (tab, range, cx) => {
      cx?.stop_propagation?.();
      // A ⇧-click runs only from an anchor that is still picked (cleared picks leave none).
      const anchor = picks.includes(this.anchor) ? this.anchor : null;
      const next = clickPicks(picks, anchor, pickOrder, tab, { range, same: (id) => !foreign(id) });
      this.anchor = next.anchor;
      setPicks(next.picks);
      this.keyFocus?.focus();
      cx?.notify?.();
    };
    // Clears the picks and hands the keyboard back to the shown pane.
    const clearPicks = (cx) => {
      setPicks([]);
      const f = focused();
      if (f?.pane) run("pane.focus", { pane: f.pane });
      cx?.notify?.();
    };
    // A row's click opens it; with ⌘ or ⇧ it picks. Once a row is picked every plain click picks too,
    // until none is left, or Esc or the foot's ✕ ends it. A row that can't join opens and ends it.
    // named: the tab whose name this row reads, or null.
    const rowClick = (named, tab, open) => (e, cx) => {
      const m = e?.modifiers ?? {};
      if (this.drag.clicked()) return;
      // A double-click on a row that reads its tab's name renames it, as on the tab bar.
      if (e?.click_count === 2 && !m.platform && !m.shift && !picks.length && named) return this.startRename(named, cx);
      if ((m.platform || m.shift || (picks.length > 0 && !foreign(tab))) && tab) return pickRow(tab, m.shift === true && m.platform !== true, cx);
      if (picks.length) setPicks([]);
      open();
    };
    // The picks' menu, or this one tab's when the row isn't picked. pane: a lone agent's pane menu.
    const batchMenu = (tab, pane = null) => {
      // Only picks with a row in sight: a fold or the other view can hide one, and Close ends agents.
      const batch = isPicked(tab) ? picks.filter((id) => pickOrder.includes(id)) : [tab];
      // One tab's menu says the name its row reads, which can be its agent's rather than the tab's.
      const name = batch.length === 1 ? this.names.get(batch[0])?.text ?? null : null;
      openOverlay({ mod: "astrolabe-tab-batch", kind: "popup", width: 280, height: BATCH_MENU_H, props: { part: "menu", tabs: batch, pane, name } });
    };
    // A row's name, or the field that edits it. Presses in the field stay there: the row opens nothing.
    this.names.clear();
    const nameOr = (tab, text, pane, plain) => {
      this.names.set(tab, { text, pane });
      if (this.renaming?.tab !== tab) return plain;
      return div().id(`rename-${tab}`).flex_1().min_w(0).h(24).px(4).flex().items_center().rounded(RADIUS.control).border_1().border_color(t.accent).bg(t.background)
        .on_mouse_down("left", (_e, cx) => cx.stop_propagation())
        .on_mouse_down("right", (_e, cx) => cx.stop_propagation())
        .on_click((_e, cx) => cx.stop_propagation())
        .on_key_down((e, cx) => {
          if (e.key !== "escape") return;
          cx.stop_propagation();
          this.endRename();
          this.takeKeys(cx);
          cx.notify();
        })
        .child(Input.new(this.renaming.input).flex_1().h_full().text_size(TEXT.body).text_color(t.foreground));
    };
    // A picked row fills with violet, and keeps it under the pointer; one being dragged goes dim. The
    // foot says how many are picked. gold stays with needs you.
    const pickedLook = (el) => el.bg(pickFill(t));
    const rowLift = (tab) => (isPicked(tab) ? (el) => el.bg(pickFill(t, true)) : lift(t));
    // A press on a row can turn into a drag of its tab, or of every pick in sight when it is one of them.
    const grab = (tab) => (e, cx) => this.drag.press(!tab ? [] : isPicked(tab) ? [tab, ...picks.filter((id) => id !== tab && pickOrder.includes(id))] : [tab], this.names.get(tab)?.text || tabs.get(tab)?.name || "Tab")(e, cx);
    // Whether a tab's rows are dim: they can't join the picks, or they are on the move.
    const faded = (tab) => foreign(tab) || this.drag.has(tab);
    // FORK(tab-join): a row of an agent's tab takes a dragged tab in, side by side; the row under the pointer
    // says so. `joins`: the rows that do, which so don't stand for their project (`land`).
    const joins = new Set();
    const joinable = (el, tab, key, name) => {
      const to = this.drag.onto(el, tab, key, name);
      if (to) joins.add(to);
      return to ?? el;
    };
    const joinLook = (key) => (el) => (!this.drag.joining(key) ? el : el.bg(pickFill(t, true)).px(7).border_1().border_color(t.ansi13 ?? t.accent) // grid-exempt: 7 + the 1 px outline keeps the row still
      .child(div().flex_none().text_size(TEXT.meta).text_color(t.foreground).child("Join this tab")));
    const boxes = this.drawnRows; // under a look, the rows this render draws
    boxes.clear();
    // A row at its level. Under a look the whole line hears the pointer, which shows the row's details.
    const placed = (key, depth, row) => {
      if (!skin) return row.when(depth > 0, (el) => el.ml(INDENT * depth));
      boxes.add(key);
      return h_flex().id(`line-${key}`).flex_none().items_center().ml(INDENT * depth).on_hover(this.pointer(key)).child(row.flex_1().min_w(0));
    };
    // The shown tab's row: a fill, and a faint gold outline unless the look keeps gold for needs you.
    // Whether a row's details show: always without a look, else only under the pointer.
    const detailed = (key) => !skin || this.over(key);
    // A chevron keeps its place and its click, and is seen when the row's details are.
    const quietly = (key) => (el) => (detailed(key) ? el : el.opacity(0));
    const shownLook = (el) => (skin ? el.bg(t.selected) : el.bg(t.selected).px(7).border_1().border_color(faintAccent(t))); // grid-exempt: 7 + the 1 px outline keeps the row still
    const agentTitles = new Map(all.map((x) => [x.address, typeof x?.labels?.["agent-title"] === "string" ? x.labels["agent-title"].trim() : ""]));
    // Tabs named like their program on purpose (name-sync's list; display only, any mod can write it).
    const keptRaw = shared("name-sync.kept");
    const kept = new Set(Array.isArray(keptRaw) ? keptRaw.filter((x) => typeof x === "string") : []);
    const label = (a) => paneLabel(a, tabs.get(a.tab), agentTitles.get(a.address), tabCounts.get(a.tab) === 1, kept.has(a.tab));

    // Every row reads its session's name, also in a tab it shares (CAM-2610): the mark says the harness.
    const nameOf = (a) => {
      const own = label(a), digits = /^\d+$/.test(own);
      return fork.detailOf(all, a.address, tabs.get(a.tab)?.named && tabCounts.get(a.tab) === 1, digits ? null : own) ?? (digits ? a.program?.name || own : own); // FORK(agents)
    };

    // A helper with its own pane draws under its parent; a blocked one always keeps its own row;
    // the rest (no pane) fold into a count the chevron unfolds.
    const subsOf = (a) => (collapsed ? [] : kids.get(a.address) ?? []);
    const shownKid = (s) => this.listed.has(s.t.address) || kidStatus(s.t, this.listed) === "blocked";
    // folded: in a folded project only the blocked ones draw, as that project keeps only those rows.
    const helpers = (a, folded = false) => (collapsed ? [] : folded ? blockedKids(a) : this.opened.has(a.address) ? subsOf(a) : subsOf(a).filter(shownKid));
    const count = (a, subs, folded) => {
      const hidden = subs.length - helpers(a, folded).length;
      if (!hidden && !this.opened.has(a.address)) return null;
      const open = this.opened.has(a.address);
      return div()
        .id(`fold-${a.address}`)
        .h(18)
        .px(4)
        .gap(4)
        .flex()
        .items_center()
        .rounded(RADIUS.control)
        .text_size(TEXT.meta)
        .text_color(t.dim)
        .cursor_pointer()
        .hover(liftText(t)).active(sink)
        .tooltip(open ? "Fold its helpers" : `${hidden} helper${hidden === 1 ? "" : "s"}`)
        .on_click((_e, cx) => {
          cx.stop_propagation();
          open ? this.opened.delete(a.address) : this.opened.add(a.address);
          cx.notify();
        })
        .when(!open, (el) => el.child(String(hidden)))
        .child(svg(`mods/workspace-chrome/chevron-${open ? "down" : "right"}.svg`).size(11).flex_none());
    };

    // FORK(pane-rows): how many panes a row has besides its agents, which opens and folds them. rows: what
    // stands under it. keep(): run before it folds.
    const paneCount = (key, under, keep = null) => {
      const items = under.flatMap((x) => x.row.items);
      const open = this.panesOpen.open(key);
      return h_flex()
        .id(`panes-${key}`)
        .h(18)
        .px(4)
        .gap(4)
        .flex_none()
        .items_center()
        .rounded(RADIUS.control)
        .text_size(TEXT.meta)
        .text_color(t.dim)
        .cursor_pointer()
        .hover(liftText(t)).active(sink)
        .tooltip(`${open ? "Fold" : "Show"} ${listedPanes(items)}`)
        .on_click((_e, cx) => {
          cx.stop_propagation();
          keep?.();
          this.foldPanes(key);
          cx.notify();
        })
        .child(svg(PANE_ICON).size(12).flex_none())
        .child(String(items.length))
        .child(svg(`mods/workspace-chrome/chevron-${open ? "down" : "right"}.svg`).size(11).flex_none());
    };

    // An agent's row. edge: it stands for the shown tab (a one-agent tab), so it takes the group's fill
    // and faint gold outline; depth: its level (1 under its project, 2 under a tab's group row; one more in the State view);
    // tabbed: it stands under its tab's row, which has the tab's other panes.
    const plans = skin ? shared(STEPS_KEY) : null;
    // shared("agents.cacheTtlMin"), read once a render, by the first row that asks (cacheShown).
    let ttlRead = false;
    let ttl;
    const cacheTtl = () => {
      if (!ttlRead) [ttlRead, ttl] = [true, shared("agents.cacheTtlMin")];
      return ttl;
    };
    const sideWidth = find(layout(), "sidebar")?.size?.px ?? 268;
    const agentRow = (a, { edge = false, depth = 0, folded = false, project = null, tabbed = false } = {}) => {
      drawn(a.tab);
      const start = skin ? null : icon(a.program, 16, t.foreground);
      const alone = tabCounts.get(a.tab) === 1;
      const name = nameOf(a);
      // An agent on another machine (`vps/t7`) says which.
      const machine = a.address.includes("/") ? a.address.split("/")[0] : null;
      const subs = subsOf(a);
      // A folded project draws only blocked helpers and opens nothing more: no count to click (CAM-2593).
      const full = detailed(`ag-${a.address}`);
      const fold = full && subs.length > 0 && !folded ? count(a, subs, folded) : null;
      // FORK(pane-rows): its tab's panes, then the tabs it opened. A folded project draws none; those tabs are in Other tabs.
      const under = folded ? [] : [...(tabbed ? [] : sit(a.tab)), ...(panesOf.get(a.address) ?? [])];
      // Its own fold where its tab holds other agents, whose row opens by the tab's.
      const paneKey = alone ? a.tab : a.address;
      const when = this.since(a);
      const idle = !skin && a.status === "idle" && !a.focused;
      const chat = chatActionFor(a, terminalOf); // FORK(astrolabe-session): one-motion Flip/Open in Chat
      const plainName = div().flex_1().min_w(0).truncate().text_color(idle ? t.muted : t.foreground).child(name);
      const why = a.status === "blocked" && Boolean(reasonOf(a));
      const state = a.status === "crashed" ? "Crashed" : a.status === "blocked" ? reasonOf(a) ?? "Needs you" : a.stalled ? "Stalled" : null;
      const steps = skin && full && !(why && sideWidth < 320) ? stepLine(t, plans?.[a.address], { hue: a.status === "idle" ? null : hues.get(a.space) }) : null;
      const row = h_flex()
        .id(`ag-${a.address}`)
        .px(8)
        .h(tall(30))
        .flex_none()
        .rounded(RADIUS.card)
        .items_center()
        .gap(9) // grid-exempt: 8 + 16 + 9 = 33, where upstream's task line (fork.js) starts under the name
        .when(edge, shownLook)
        .when(a.focused && !edge, (el) => el.bg(t.selected))
        .when(isPicked(a.tab), pickedLook) // FORK(tab-batch)
        .when(faded(a.tab), (el) => el.opacity(0.45)) // FORK(tab-batch)
        .cursor_pointer()
        .hover(rowLift(a.tab)).active(sink)
        .on_mouse_down("left", grab(a.tab)) // FORK(tab-batch)
        .when(Boolean(skin), (el) => el.tooltip([name, state, machine, a.program?.name].filter(Boolean).join(" · ")))
        .on_click(rowClick(alone ? a.tab : null, a.tab, () => go({ kind: "agent", pane: a.pane })))
        // FORK(tab-batch): an agent alone in its tab stands for the tab, so its row opens the tab's menu
        // (its pane's is under "Pane actions…"), as a picked row does. One that shares its tab opens its
        // pane's menu: rename, pin, move and close there act on that pane alone (CAM-2610).
        .when(Boolean(a.pane) || isPicked(a.tab), (el) => el.on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); alone || isPicked(a.tab) ? batchMenu(a.tab, alone && a.pane ? paneMenu(a) : null) : openOverlay({ kind: "popup", ...paneMenu(a) }); }))
        // project: the State view's row, when two or more projects hold agents, leads with its project's mark.
        .when(Boolean(project), (el) => el.child(mark(project, true)))
        .when(Boolean(start), (el) => el.child(start))
        .when(Boolean(skin), (el) => el.child(this.front(t, a, hues.get(a.space) ?? null)))
        .child(alone ? nameOr(a.tab, name, clean(a.pane_name) ? a.pane : null, plainName) : plainName)
        .when(full && Boolean(machine), (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(machine)))
        .when(full && Boolean(chat), (el) => el.child(
          div()
            .id(`chat-${a.address}`)
            .flex_none()
            .h(18)
            .px(4)
            .flex()
            .items_center()
            .rounded(RADIUS.control)
            .border_1()
            .border_color(t.border)
            .text_size(TEXT.meta)
            .text_color(t.dim)
            .cursor_pointer()
            .hover(liftText(t)).active(sink)
            .tooltip(chat.label)
            .on_click((_e, cx) => {
              cx.stop_propagation();
              const c = chat;
              run(c.command, c.args);
            })
            .child("Chat"),
        ))
        .when(Boolean(fold), (el) => el.child(fold))
        .when(under.length > 0, (el) => el.child(paneCount(paneKey, under))) // FORK(pane-rows)
        // No age on a row (CAM-2610): a finished row with a prompt cache shows its time left, nothing else.
        // FORK(attention): an error the person put away (agent.dismiss) says so, dim.
        .when(full && a.dismissed === true, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child("Error · dismissed")))
        .when(full && cacheShown(a, when, terminalOf, now, cacheTtl), (el) => el.child(fork.timeColumn(a, when, now, t, duration, 11, all)))
        // FORK(astrolabe-steps): the steps it planned. A row that says why it waits needs the room for its name.
        .when(Boolean(steps), (el) => el.child(steps))
        // A blocked row says why in words, then the chip (CAM-2610).
        .when(full && why, (el) => el.child(div().flex_none().max_w(110).truncate().text_size(TEXT.meta).text_color(t.muted).child(reasonOf(a))))
        .when(!skin, (el) => el.child(this.status(t, a)))
        // A pinned row says so last, so the pin keeps one column whatever sits before it
        // (cache time, reason, status mark; Cameron, 2026-12-16). The status mark sits one
        // pin-width left of an unpinned row's; in the State view pinned rows are their own run.
        .when(a.pinned === true, (el) => el.child(svg("mods/workspace-chrome/pin.svg").id(`pinned-${a.address}`).size(11).flex_none().text_color(t.dim)))
        .when(true, joinLook(`ag-${a.address}`)); // FORK(tab-join)
      // The level's margin goes on the row with its task line, so the two stay aligned.
      // Under a look the task line starts under the name, as past an icon; withTask draws a row with no
      // task as it is, so only a row with one pays for that copy of its agent.
      const block = placed(`ag-${a.address}`, depth, fork.withTask(row, skin && fork.taskOf(all, a.address) ? { ...a, program: { ...a.program, icon: true } } : a, all, t, false)); // FORK(agents)
      for (const x of under) if (!x.beside) seated.add(x.row.tab.id); // FORK(pane-rows)
      return [joinable(block, a.tab, `ag-${a.address}`, name), ...helpers(a, folded).map((s) => this.subRow(t, s, shown, false, depth, hues.get(a.space))), ...underRows(under, this.panesOpen.open(paneKey), depth)];
    };

    // A tab with two or more agents, or none: the tab's name; the shown tab has a fill and a faint gold outline.
    // depth: its level. A tab of two or more agents has a chevron that folds it; folded, it shows how
    // many agents it holds and their most urgent mark.
    // A tab with no agent takes no other in: its row stands for its project.
    // under: FORK(pane-rows) its panes besides the agents, which its count opens.
    const groupRow = (g, depth = 1, folded = false, under = []) => (g.members.length ? joinable : (el) => el)(placed(`tab-${g.tab.id}`, depth, (drawn(g.tab.id), h_flex())
      .id(`grp-${g.tab.id}`)
      .px(8)
      .h(tall(26))
      .flex_none()
      .rounded(RADIUS.card)
      .items_center()
      .gap(8)
      .text_size(TEXT.meta)
      .cursor_pointer()
      .when(g.shown, shownLook)
      .when(isPicked(g.tab.id), pickedLook) // FORK(tab-batch)
      .when(faded(g.tab.id), (el) => el.opacity(0.45)) // FORK(tab-batch)
      .hover(rowLift(g.tab.id)).active(sink)
      .on_mouse_down("left", grab(g.tab.id)) // FORK(tab-batch)
      .on_click(rowClick(g.tab.id, g.tab.id, () => go({ kind: "group", id: g.tab.id })))
      .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); batchMenu(g.tab.id); }) // FORK(tab-batch)
      .when(Boolean(skin) && folded && Boolean(g.top), (el) => el.child(this.front(t, { status: g.top, hue: hues.get(g.members[0]?.space) })))
      .child(nameOr(g.tab.id, g.tab.name || "", null, div().flex_1().min_w(0).truncate().text_color(g.shown ? t.foreground : t.muted).child(g.tab.name || "")))
      .when(folded, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(String(g.members.length))))
      .when(!skin && folded && Boolean(g.top), (el) => el.child(this.status(t, { status: g.top }, true)))
      .when(under.length > 0, (el) => el.child(paneCount(g.tab.id, under))) // FORK(pane-rows)
      .when(g.members.length > 1, (el) => el.child(div()
        .id(`fold-tab-${g.tab.id}`)
        .size(18)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS.control)
        .text_color(t.dim)
        .hover(liftText(t)).active(sink)
        .when(!folded, quietly(`tab-${g.tab.id}`))
        .tooltip(folded ? "Open" : "Fold")
        .on_click((_e, cx) => {
          cx.stop_propagation();
          this.foldTab(g.tab.id);
          cx.notify();
        })
        .child(svg(`mods/workspace-chrome/chevron-${folded ? "right" : "down"}.svg`).size(11).flex_none())))
      .when(true, joinLook(`tab-${g.tab.id}`))), g.tab.id, `tab-${g.tab.id}`, g.tab.name || "the tab"); // FORK(tab-join)

    const twins = sharedNames(sp);
    // small: the State view's project label (2026-12-09), the same mark at label size.
    const fillOf = (p, m) => hues.get(p.space.id) ?? (/^#[0-9a-f]{6}$/i.test(m.color) ? m.color : t[m.color] ?? t.dim);
    const mark = (p, small = false) => {
      const m = projectMark(p.space, letters, colors);
      const fill = fillOf(p, m);
      return m.letter
        ? h_flex().size(small ? 14 : 18).flex_none().rounded(small ? 4 : 5).bg(m.strong ?? fill).items_center().justify_center().text_size(small ? 9 : 10.5).font_bold().text_color("#ffffff").child(m.letter)
        : div().size(small ? 8 : 12).flex_none().rounded(small ? 3 : 4).bg(fill).opacity(small || p.shown ? 1 : 0.75);
    };
    // The hue a project's name takes in place of its square, or null: it keeps its square (or letter).
    const nameHue = (p) => (letters ? null : hues.get(p.space.id) ?? null);
    // A project's menu (sheet-side's), from its row.
    const spaceMenu = (p) => openOverlay({ mod: "sheet-side", kind: "popup", width: 216, height: 260, props: { menu: "space", space: p.space.id } });
    const agentsIn = (p) => p.groups.reduce((n, g) => n + g.members.length, 0);
    const holds = (p, status) => p.groups.reduce((n, g) => n + g.members.filter((a) => a.status === status).length, 0);
    // The folder's last part, for a project whose name another one has too.
    const tailOf = (p) => (twins.has(p.space.name) ? folderTail(p.space.folder) : "");
    // Folded, a project says what it hides (Cameron, 2026-12-21, from a mock): a "!" with no number
    // when an agent needs you, how many work, its total, and a dot when one has finished, whatever
    // else goes on. Its machine gives way to the "!", so the name keeps its room.
    // FORK(tab-batch): a project's row while dragged rows are over it or a row under it.
    const dropRow = (id, p, small = false) => this.drag.into(h_flex().when(Boolean(skin) && !small, (el) => el.mt(4)).id(id).px(8).when(!small, (el) => el.pt(4)).h(tall(small ? 26 : 30)).flex_none().rounded(RADIUS.card).items_center().gap(8)
      .bg(/^#[0-9a-f]{6}$/i.test(hues.get(p.space.id) ?? "") ? `${hues.get(p.space.id)}26` : t.selected)
      .when(!nameHue(p), (el) => el.child(mark(p, small)))
      .child(div().flex_1().min_w(0).truncate().font_medium().text_color(nameHue(p) ?? t.foreground).child(p.space.name || ""))
      .child(div().flex_none().text_size(TEXT.meta).text_color(t.muted).child("Drop to move here")), p.space.id);
    const projectRow = (p) => (this.drag.over === p.space.id ? dropRow(`proj-${p.space.id}`, p) : this.drag.into(skin ? this.watch(h_flex().mt(4), `proj-${p.space.id}`) : h_flex(), p.space.id)
      .id(`proj-${p.space.id}`)
      .px(8)
      .pt(4)
      .h(tall(30))
      .flex_none()
      .rounded(RADIUS.card)
      .items_center()
      .gap(8)
      .cursor_pointer()
      .hover(lift(t)).active(sink)
      // Showing a project opens it; it never folds another.
      .on_click((_e, cx) => {
        if (!p.open) {
          this.fold(p.space.id, true);
          cx.notify();
        }
        go({ kind: "project", id: p.space.id });
      })
      .on_mouse_down("right", () => spaceMenu(p))
      .when(!p.open, (el) => el.tooltip([p.space.name, tailOf(p), p.space.machine].map((x) => chatText(x)).filter(Boolean).join(" · ") || "Loading…"))
      .when(!nameHue(p), (el) => el.child(mark(p)))
      .child(div().flex_1().min_w(0).truncate().font_medium().text_color(nameHue(p) ?? (p.shown ? t.foreground : t.muted)).child(p.space.name || ""))
      .when(Boolean(tailOf(p)), (el) => el.child(div().flex_none().max_w(90).truncate().text_size(TEXT.meta).text_color(t.dim).child(tailOf(p))))
      .when((p.open || p.needs === 0) && Boolean(p.space.machine), (el) => el.child(div().flex_none().when(!p.open, (m) => m.max_w(48).truncate()).text_size(TEXT.meta).text_color(t.dim).child(p.space.machine)))
      .when(!p.open && p.needs > 0, (el) => el.child(div().id(`folded-needs-${p.space.id}`).flex_none().text_size(TEXT.body).font_bold().text_color(t.blocked).child(skin ? star(skin.needs) : "!")))
      .when(!p.open && holds(p, "working") > 0, (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.working ?? t.dim).child(`${holds(p, "working")} working`)))
      .when(agentsIn(p) > 0 && (!p.open || detailed(`proj-${p.space.id}`)), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(String(agentsIn(p)))))
      .when(!p.open && holds(p, "done") > 0, (el) => el.child(div().id(`folded-done-${p.space.id}`).flex_none().child(this.status(t, { status: "done" }, true))))
      // A space no machine lists yet stays folded until it loads: no chevron to fold or open it.
      .when(p.space.unlisted !== true, (el) => el.child(div()
        .id(`fold-proj-${p.space.id}`)
        .size(18)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS.control)
        .text_color(t.dim)
        .hover(liftText(t)).active(sink)
        .when(p.open, quietly(`proj-${p.space.id}`))
        .tooltip(p.open ? "Fold" : "Open")
        .on_click((_e, cx) => {
          cx.stop_propagation();
          this.fold(p.space.id);
          cx.notify();
        })
        .child(svg(`mods/workspace-chrome/chevron-${p.open ? "down" : "right"}.svg`).size(11).flex_none()))));

    const HEADS = { pinned: "Pinned", blocked: "Needs you", working: "Working", idle: "Idle", frozen: "Frozen", others: "Other tabs", stale: `Idle over ${Math.round(STALE_MS / 3600000)}h` };
    // A click on a heading folds its run, and is remembered. Folded, it keeps its count.
    const heading = (run) => {
      const folded = run.status === OTHERS ? !this.panesOpen.open(OTHERS) : this.runsFolded.has(run.status); // FORK(pane-rows)
      const { count, needs } = run.status === OTHERS ? { count: run.items.length, needs: 0 } : runCounts(run, kidsOf);
      // FORK(tab-batch): Pick all, under the pointer or once a row is picked; never for rows out of sight.
      const ids = [...new Set(run.items.map((x) => x.group.tab.id))];
      const first = picks.length ? pickMachine : machineOfTab(sp, ids[0]);
      const mine = ids.filter((id) => machineOfTab(sp, id) === first);
      const all = mine.length > 0 && mine.every(isPicked);
      const offer = !folded && mine.length > 0 && (picks.length > 0 || this.overRun === run.status);
      const color = run.status === "blocked" ? skin?.needs ?? t.blocked : run.status === "working" ? t.working ?? t.dim : t.dim;
      return h_flex()
        .id(`run-${run.status}`)
        .px(8)
        .pt(8)
        .h(tall(32))
        .flex_none()
        .gap(8)
        .items_center()
        .text_size(TEXT.meta)
        .rounded(RADIUS.card)
        .cursor_pointer()
        .hover(lift(t)).active(sink)
        .on_hover((on, cx) => {
          if (on) this.overRun = run.status;
          else if (this.overRun === run.status) this.overRun = null;
          cx.notify();
        })
        .on_click((_e, cx) => {
          if (run.status === OTHERS) {
            this.foldPanes(OTHERS);
            return cx.notify();
          }
          if (!this.runsFolded.delete(run.status)) this.runsFolded.add(run.status);
          localStorage.setItem("runsFolded", JSON.stringify([...this.runsFolded]));
          cx.notify();
        })
        .child(div().flex_none().font_medium().text_color(color).child(HEADS[run.status]))
        .child(div().flex_none().text_color(color).child(String(count)))
        .when(needs > 0, (el) => el.child(div().flex_none().text_color(skin?.needs ?? t.blocked).child(`· ${needs} ${needs === 1 ? "needs" : "need"} you`)))
        .child(div().flex_1())
        .when(offer, (el) => el.child(div().id(`pick-all-${run.status}`).flex_none().h(18).px(8).flex().items_center().rounded(RADIUS.control).border_1().border_color(t.border).text_color(t.dim).hover(liftText(t)).active(sink)
          .on_click((_e, cx) => {
            cx.stop_propagation();
            setPicks(all ? picks.filter((id) => !mine.includes(id)) : [...new Set([...picks, ...mine])]);
            this.keyFocus?.focus();
            cx.notify();
          })
          .child(all ? "Unpick all" : mine.length < ids.length ? `Pick ${mine.length} of ${ids.length}` : "Pick all")))
        // Folded, Idle still says that something in it finished.
        .when(folded && run.status === "idle" && run.items.some((x) => x.group.members.some((a) => a.status === "done")), (el) => el.child(div().id("folded-done-idle").flex_none().child(this.status(t, { status: "done" }, true))))
        .child(h_flex().size(18).flex_none().items_center().justify_center().text_color(t.dim)
          .child(svg(`mods/workspace-chrome/chevron-${folded ? "right" : "down"}.svg`).size(11).flex_none()));
    };

    // FORK(pane-rows): what a tab with no agent says in its row: the name someone gave it, else its terminal (one that runs
    // something, or the first), else its first pane. `at`: which of its items that is.
    const homeDir = otherTabs.length || besides.length ? home() : "";
    for (const k of this.openers.keys()) if (!terminalOf.has(k)) this.openers.delete(k);
    for (const x of otherTabs) for (const y of x.terminals) {
      const by = byAddress.get(terminalOf.get(y.t.address)?.parent);
      if (by) this.openers.set(y.t.address, label(by));
    }
    const settle = (looks) => { for (const l of looks) if (l.due) this.breaths.add(l.due); };
    const leads = (x) => {
      if (x.terminals.length) {
        settle(x.looks);
        const opener = x.terminals.map((y) => byAddress.get(terminalOf.get(y.t.address)?.parent)).find(Boolean);
        const ended = opener ? null : x.terminals.map((y) => this.openers.get(y.t.address)).find(Boolean) ?? null;
        const words = rowWords(x, x.looks, { home: homeDir, opener: opener ? label(opener) : null, ended, now, duration, kept: kept.has(x.tab.id) });
        return { ...words, at: x.items.indexOf(x.terminals[speaks(x.looks)]), mark: terminalMark(x.looks) };
      }
      const words = paneWords(x.items[0], x.items);
      const named = x.tab.named === true && !/^\d+$/.test(x.tab.name ?? "") ? chatText(x.tab.name) : "";
      return { title: named || words.title, age: words.detail, at: 0, mark: paneMark(words), tip: [named, named === words.title ? "" : words.tip, chatText(x.space.name), chatText(x.space.machine)].filter(Boolean).join(" · ") };
    };
    // What a tab's row does, wherever it stands: it opens, picks, drags and has the menu of any tab's row.
    const tabOfPanes = (el, x) => el
      .when(x.shown, shownLook)
      .when(isPicked(x.tab.id), pickedLook)
      .when(faded(x.tab.id), (e) => e.opacity(0.45))
      .cursor_pointer()
      .hover(rowLift(x.tab.id)).active(sink)
      .on_mouse_down("left", grab(x.tab.id))
      .on_click(rowClick(x.tab.id, x.tab.id, () => go({ kind: "group", id: x.tab.id })))
      .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); batchMenu(x.tab.id); });
    const terminalMark = (looks) => svg("mods/workspace-chrome/terminal.svg").size(14).flex_none().text_color(looks.some((l) => l.runs !== null) ? t.foreground : t.dim);
    const paneMark = (words) => svg(words.icon).size(14).flex_none().text_color(t.dim);
    const small = (id, depth) => h_flex()
      .id(id)
      .ml(INDENT * depth)
      .pl(32)
      .pr(8)
      .h(tall(PANE_H))
      .flex_none()
      .rounded(RADIUS.card)
      .items_center()
      .gap(8)
      .text_size(TEXT.meta);
    const says = (text) => div().flex_1().min_w(0).truncate().text_color(t.muted).child(text);
    const aside = (text) => div().flex_none().max_w(110).truncate().text_color(t.dim).child(text);
    // One pane, which a click goes to. Its tab's name is the agent's, or its tab's row says it, so it says its own.
    const paneRow = (x, item, depth) => {
      let words, mark;
      if (item.t) {
        const looks = [x.looks[x.terminals.indexOf(item)]];
        settle(looks);
        const own = rowWords({ ...x, tab: {}, terminals: [item] }, looks, { home: homeDir, now, duration });
        words = { title: chatText(item.p.name) || own.title, detail: own.age, tip: own.tip };
        mark = terminalMark(looks);
      } else {
        words = paneWords(item, x.items);
        mark = paneMark(words);
      }
      return small(`pane-${item.pane}`, depth)
        .when(item.pane === inFront, (el) => el.bg(t.selected))
        .cursor_pointer().hover(lift(t)).active(sink)
        .on_click(() => go({ kind: "agent", pane: item.pane }))
        .tooltip(words.tip)
        .child(mark)
        .child(says(words.title))
        .when(Boolean(words.detail), (el) => el.child(aside(words.detail)));
    };
    // The rows under an agent or a tab. A tab an agent opened has a row for the tab, then one for each other pane
    // in it. Folded, only such a tab on screen stays in sight.
    const underRows = (under, open, depth) => under.flatMap(({ row: x, beside }) => {
      if (beside) return open ? x.items.map((item) => paneRow(x, item, depth)) : [];
      if (!open && !x.shown) return [];
      const id = x.tab.id;
      const words = leads(x);
      drawn(id);
      const lead = tabOfPanes(small(`other-${id}`, depth), x)
        .pl(x.shown && !skin ? 31 : 32) // grid-exempt: 31 + the shown row's 1 px outline
        .tooltip(words.tip)
        .child(words.mark)
        .child(nameOr(id, words.title, null, says(words.title)))
        .when(Boolean(words.age), (el) => el.child(aside(words.age)));
      return [lead, ...(open ? x.items.filter((_, i) => i !== words.at).map((item) => paneRow(x, item, depth)) : [])];
    });
    // A tab with no agent's row to stand under, in the Other tabs list: its line, a count of its other panes, and
    // its project's color. Its project, who opened it and for how long are in its tooltip.
    const otherRow = (x) => {
      const id = x.tab.id;
      const words = leads(x);
      const rest = withItems(x, x.items.filter((_, i) => i !== words.at));
      const hue = hues.get(x.space.id) ?? null;
      drawn(id);
      return [tabOfPanes(h_flex()
        .id(`other-${id}`)
        .px(8)
        .h(tall(OTHER_H))
        .flex_none()
        .rounded(RADIUS.card)
        .items_center()
        .gap(9), x) // grid-exempt: as an agent's row, so names line up
        .tooltip(words.tip)
        .child(div().w(16).flex_none().flex().items_center().justify_center().child(words.mark))
        .child(nameOr(id, words.title, null, div().flex_1().min_w(0).truncate().text_color(t.foreground).child(words.title)))
        .when(rest.items.length > 0, (el) => el.child(paneCount(id, [{ row: rest, beside: true }])))
        .when(Boolean(hue), (el) => el.child(div().size(8).flex_none().rounded(RADIUS.pill).bg(hue))),
      ...(this.panesOpen.open(id) ? rest.items.map((item) => paneRow(x, item, 0)) : [])];
    };

    let rows;
    // FORK(tab-batch): the rows drawn since `from` stand for their project when something is dropped on them.
    const land = (from, p) => { for (let i = from; i < rows.length; i++) if (!joins.has(rows[i])) rows[i] = this.drag.into(rows[i], p.space.id); };
    let shownAt = -1;
    if (collapsed) {
      // FORK(sidebar-strip): each project with agents, in tree order. An agent takes the blocked mark
      // for a helper it answers for (CAM-2592), an idle one the working mark too.
      const says = (a) => { const s = markStatus(a, railUrgent); return s === "idle" && lent(a, "working") ? "working" : s; };
      const cardName = (a) => brief(nameOf(a)) || a.program?.name || "";
      rows = tree.filter((p) => p.groups.some((g) => g.members.length > 0)).map((p) => {
        // shown: the one with the keyboard, or the only agent in the shown tab.
        const members = p.groups.flatMap((g) => g.members.map((a) => ({ a, status: says(a), shown: a.focused === true || (g.shown && g.members.length === 1) })));
        return stripProject(t, {
          id: p.space.id,
          name: [brief(p.space.name) || "Loading…", brief(tailOf(p)), brief(p.space.machine)].filter(Boolean).join(" · "),
          color: fillOf(p, projectMark(p.space, letters, colors)),
          letter: letters ? mark(p, true) : null,
          sum: summary(members.map((m) => m.status)),
          open: () => go({ kind: "project", id: p.space.id }),
          agents: members.filter((m) => marked(m.status, m.shown)).map(({ a, status, shown }) => {
            const at = sinceOf(a);
            return {
              a,
              shown,
              name: cardName(a),
              line: doing(a, status, { why: reasonOf(a), time: at > 0 && now - at >= 60000 ? duration(now - at) : "", steps: plans?.[a.address] }),
              mark: this.status(t, { ...a, status, hue: hues.get(a.space) }, true),
              open: () => go({ kind: "agent", pane: a.pane }),
            };
          }),
          idle: members.filter((m) => !marked(m.status, m.shown)).map((m) => cardName(m.a)),
        }, toggleSidebar);
      });
    } else if (sections) {
      // By state (Cameron, 2026-12-21): a heading and a count per run, most urgent first (tree.js
      // urgencyList). With two or more projects holding agents, each run's rows sit under a label per
      // project; a pinned row leads with its project's small mark instead.
      const many = tree.filter((p) => p.groups.some((g) => g.members.length > 0)).length > 1;
      // A tab of two or more agents is one row (its harness marks, name, count, most urgent mark),
      // folded until opened; folded, it still shows its agents that need you.
      // Its harness marks.
      const starts = (g) => (skin ? [] : [...new Map(g.members.map((a) => [a.program?.key ?? a.program?.name, a.program])).values()].slice(0, 3).map((p) => icon(p, 16, t.foreground)).filter(Boolean));
      const tabRow = (g, open, depth, under, pics = starts(g)) => joinable(placed(`grp-${g.tab.id}`, depth, (drawn(g.tab.id), h_flex())
        .id(`grp-${g.tab.id}`)
        .px(8)
        .h(tall(30))
        .flex_none()
        .rounded(RADIUS.card)
        .items_center()
        .gap(8)
        .cursor_pointer()
        .when(g.shown, shownLook)
        .when(isPicked(g.tab.id), pickedLook) // FORK(tab-batch)
        .when(faded(g.tab.id), (el) => el.opacity(0.45)) // FORK(tab-batch)
        .hover(rowLift(g.tab.id)).active(sink)
        .on_mouse_down("left", grab(g.tab.id)) // FORK(tab-batch)
        // No icons under a look: the tooltip names the tab's programs, as an agent's row does.
        .when(Boolean(skin), (el) => el.tooltip([g.tab.name || label(g.members[0]), ...new Set(g.members.map((a) => a.program?.name).filter(Boolean))].join(" · ")))
        .on_click(rowClick(g.tab.id, g.tab.id, () => go({ kind: "group", id: g.tab.id })))
        .on_mouse_down("right", (_e, cx) => { cx.stop_propagation(); batchMenu(g.tab.id); }) // FORK(tab-batch)
        .when(Boolean(skin) && Boolean(g.top), (el) => el.child(this.front(t, { status: g.top, address: `grp-${g.tab.id}`, hue: hues.get(g.members[0]?.space) })))
        .when(pics.length > 0, (el) => el.child(h_flex().flex_none().items_center().gap(2).children(pics)))
        .child(nameOr(g.tab.id, g.tab.name || label(g.members[0]), null, div().flex_1().min_w(0).truncate().text_color(g.top === "idle" && !skin ? t.muted : t.foreground).child(g.tab.name || label(g.members[0]))))
        .child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(String(g.members.length)))
        // FORK(pane-rows): its panes' count, once the tab is open. Folding them keeps the tab open.
        .when(under.length > 0, (el) => el.child(paneCount(g.tab.id, under, () => { if (!this.tabsOpen.has(g.tab.id)) this.openTab(g.tab.id); })))
        .when(!skin && Boolean(g.top), (el) => el.child(h_flex().w(14).flex_none().items_center().justify_center().child(this.status(t, { status: g.top, address: `grp-${g.tab.id}` }, true))))
        .child(div()
          .id(`open-tab-${g.tab.id}`)
          .size(18)
          .flex_none()
          .flex()
          .items_center()
          .justify_center()
          .rounded(RADIUS.control)
          .text_color(t.dim)
          .hover(liftText(t)).active(sink)
          .when(open, quietly(`grp-${g.tab.id}`))
          .tooltip(open ? "Fold" : "Show agents")
          .on_click((_e, cx) => {
            cx.stop_propagation();
            // Folding a tab folds its panes (FORK(pane-rows)), which would keep it open.
            if (open && this.panesOpen.open(g.tab.id)) this.foldPanes(g.tab.id);
            if (this.tabsOpen.has(g.tab.id) === open) this.openTab(g.tab.id);
            cx.notify();
          })
          .child(svg(`mods/workspace-chrome/chevron-${open ? "down" : "right"}.svg`).size(11).flex_none()))
        .when(true, joinLook(`grp-${g.tab.id}`))), g.tab.id, `grp-${g.tab.id}`, g.tab.name || label(g.members[0])); // FORK(tab-join)
      rows = [];
      // A project's label in a run. It opens nothing, so it has no hover.
      const projectLabel = (run, p) => this.drag.over === p.space.id ? dropRow(`in-${run.status}-${p.space.id}`, p, true) : this.drag.into(h_flex(), p.space.id)
        .id(`in-${run.status}-${p.space.id}`)
        .px(8)
        .h(tall(26))
        .flex_none()
        .gap(8)
        .items_center()
        .text_size(TEXT.meta)
        .when(!nameHue(p), (el) => el.child(mark(p, true)))
        .child(div().min_w(0).truncate().text_color(nameHue(p) ?? t.muted).child(p.space.name || "Loading…"))
        .when(Boolean(tailOf(p)), (el) => el.child(div().flex_none().max_w(90).truncate().text_color(t.dim).child(tailOf(p))))
        .when(Boolean(p.space.machine), (el) => el.child(div().flex_none().text_color(t.dim).child(p.space.machine)));
      for (const run of sections) {
        rows.push(heading(run));
        if (this.runsFolded.has(run.status)) continue;
        const labelled = many && run.status !== "pinned" && this.stateNames;
        const depth = labelled || skin ? 1 : 0;
        let last = null;
        for (const { project, group } of run.items) {
          if (labelled && project !== last) rows.push(projectLabel(run, project));
          last = project;
          const from = rows.length;
          // Pinned agents draw one by one, with no tab fill (their tab's other agents draw in their own run).
          if (group.members.length === 1 || run.status === "pinned") {
            for (const a of group.members) rows.push(...agentRow(a, { edge: run.status !== "pinned" && group.shown, depth, project: many && this.stateNames && !labelled ? project : null }));
            if (labelled) land(from, project);
            continue;
          }
          // FORK(pane-rows): the footer's button opens a shared tab too, whatever panes it has just now.
          const open = this.tabsOpen.has(group.tab.id) || this.panesOpen.open(group.tab.id);
          const under = open ? sit(group.tab.id) : [];
          rows.push(tabRow(group, open, depth, under));
          for (const a of open ? group.members : group.needing ?? []) rows.push(...agentRow(a, { depth: depth + 1, tabbed: true }));
          rows.push(...underRows(under, this.panesOpen.open(group.tab.id), depth));
          if (labelled) land(from, project);
        }
      }
      if (!sections.length) rows.push(div().id("no-agents").px(8).h(tall(28)).flex_none().flex().items_center().text_size(TEXT.meta).text_color(t.dim).child("No agents yet."));
    } else {
      rows = [];
      for (const p of tree) {
        if (p.shown) shownAt = rows.length;
        rows.push(projectRow(p));
        const from = rows.length;
        // FORK(pane-rows): a shared tab's panes come after its agents, so they wait for its last one.
        let tail = null;
        const finish = () => {
          if (tail) rows.push(...underRows(tail.under, this.panesOpen.open(tail.group.tab.id), 1));
          tail = null;
        };
        for (const r of projectRows(p, this.tabsFolded)) {
          if (tail && r.group !== tail.group) finish();
          // FORK(pane-rows): a tab with no agent has its row under the agent that opened it, in Other tabs, or as a chat.
          if (r.kind === "group" && !r.group.members.length && (otherIds.has(r.group.tab.id) || chatTabs.has(r.group.tab.id))) continue;
          if (r.kind === "empty") rows.push(div().id(`empty-${p.space.id}`).ml(INDENT).px(8).h(tall(24)).flex_none().flex().items_center().text_size(TEXT.meta).text_color(t.dim).child("No sessions yet."));
          else if (r.kind === "group") {
            tail = { group: r.group, under: r.folded || !r.group.members.length ? [] : sit(r.group.tab.id) };
            rows.push(groupRow(r.group, 1, r.folded === true, tail.under));
          } else {
            const lone = r.group?.members.length === 1;
            rows.push(...agentRow(r.agent, { edge: lone && r.group.shown, depth: lone || !p.open ? 1 : 2, folded: !p.open, tabbed: !lone }));
          }
        }
        finish();
        land(from, p);
      }
      // Projects in the projects file with no space yet (CAM-2610): a click opens one, a shell
      // only; the projects mod looks the name up in its own read of the file.
      for (const q of spacelessProjects(shared("astrolabe.projects"), sp, ps, home())) {
        rows.push(h_flex()
          .id(`proj-new-${q.name}`)
          .px(8)
          .pt(4)
          .h(tall(30))
          .flex_none()
          .rounded(RADIUS.card)
          .items_center()
          .gap(8)
          .cursor_pointer()
          .hover(lift(t)).active(sink)
          .tooltip(`Open ${q.name}`)
          .on_click(() => run(`astrolabe-projects.open:${q.name}`, {}))
          .on_mouse_down("right", (_e, cx) => {
            cx.stop_propagation();
            openOverlay({ mod: "astrolabe-projects", kind: "popup", width: 200, height: 84, props: { part: "project-menu", name: q.name } });
          })
          .when(!skin || letters, (el) => el.child(div().size(12).flex_none().rounded(RADIUS.mark).border(1.5).border_color(t.dim)))
          .child(div().flex_1().min_w(0).truncate().text_color(t.muted).child(q.name)));
      }
    }
    // Helpers with no parent to hang under: a header, the blocked ones, and a count the chevron unfolds.
    if (strays.length) {
      const subs = strays.flatMap((x) => x.subs);
      const open = this.straysOpen === true;
      const blocked = subs.filter((s) => kidStatus(s.t, this.listed) === "blocked");
      const drawn = open ? subs : blocked;
      const hidden = subs.length - drawn.length;
      rows.push(h_flex()
        .id("strays")
        .px(8)
        .pt(8)
        .h(tall(30))
        .flex_none()
        .gap(8)
        .items_center()
        .rounded(RADIUS.card)
        .text_size(TEXT.meta)
        .text_color(t.muted)
        .cursor_pointer()
        .hover(lift(t)).active(sink)
        .tooltip(open ? "Fold these helpers" : "Helpers whose parent session is gone")
        .on_click((_e, cx) => {
          this.straysOpen = !open;
          cx.notify();
        })
        .child(div().flex_1().min_w(0).truncate().child("Helpers with no parent"))
        .when(hidden > 0, (el) => el.child(div().text_size(TEXT.meta).text_color(t.dim).child(String(hidden))))
        .child(svg(`mods/workspace-chrome/chevron-${open ? "down" : "right"}.svg`).size(11).flex_none().text_color(t.dim)));
      // Folded, a blocked helper draws without the tree lines of helpers that are not drawn.
      rows.push(...drawn.map((s) => this.subRow(t, open ? s : { t: s.t, lines: [] }, shown, false)));
    }
    const chats = this.chats(t, chatList); // on the rail too: a notice there asks by the chat's state now
    if (!collapsed) rows.push(...chats); // FORK(astrolabe-sessions): the relay's live sessions
    // FORK(pane-rows): the tabs with no agent's row to stand under: none opened them, it ended, or its row is folded
    // away with its project or its heading. In either view, under one heading, folded to begin with; the one on screen
    // stays in sight. They stand under the scrolling tree, so a long list of agents never hides them, and scroll on
    // their own. In a short window their list gives way first: the agents keep AGENTS_MIN.
    let foot = null;
    // FORK(sidebar-strip): the strip draws no pane under an agent, so there every agent seats the tabs it opened.
    if (collapsed) for (const x of list.flatMap((a) => panesOf.get(a.address) ?? [])) if (!x.beside) seated.add(x.row.tab.id);
    const loose = otherTabs.filter((x) => !seated.has(x.tab.id));
    if (collapsed && loose.length) foot = stripOthers(t, loose.length, loose.some((x) => x.shown), toggleSidebar);
    else if (loose.length) {
      const open = this.panesOpen.open(OTHERS);
      const drawnRows = (open ? loose : loose.filter((x) => x.shown)).map(otherRow);
      const height = drawnRows.reduce((h, [, ...rest]) => h + tall(OTHER_H) + rest.length * tall(PANE_H), 0);
      foot = v_flex().id("other-tabs").min_h(0).px(8).pb(4)
        .child(div().mx(8).h(1).flex_none().bg(t.border))
        .child(heading({ status: OTHERS, items: loose.map((x) => ({ group: { tab: x.tab, members: [] } })) }))
        .when(drawnRows.length > 0, (el) => el.child(v_flex().id("other-list").h(Math.min(height, tall(OTHER_H) * OTHER_ROWS)).min_h(0).overflow_y_scrollbar().track_scroll(this.otherScroll).children(drawnRows.flat())));
      // The shown one scrolls into sight when it changes.
      const at = loose.findIndex((x) => x.shown);
      const shownOther = loose[at]?.tab.id ?? null;
      if (open && shownOther !== this.shownOther) {
        this.shownOther = shownOther;
        if (at >= 0) this.otherScroll.scroll_to_item(drawnRows.slice(0, at).flat().length);
      }
    }
    if (this.clocks.written(terminalOf, now)) localStorage.setItem("terminals", JSON.stringify(this.clocks.seen));
    rows.push(...fork.outside(t, "tree", collapsed, shared("fork.outside-agents"), (a) => this.status(t, { status: a.status, reason: a.reason }))); // FORK(outside-agents)
    const note = collapsed ? null : offlineNote(trouble); // FORK(astrolabe-trouble): one note while a machine is offline
    if (note) rows.push(div().id("offline-note").mt(8).mx(2).p(8).flex_none().rounded(RADIUS.control).border_1().border_color(t.border).text_size(TEXT.meta).line_height("18px").text_color(t.muted).child(note));

    // FORK(tab-batch): a rename whose row is no longer drawn is over, so its field never comes back later.
    if (this.renaming && !this.names.has(this.renaming.tab)) this.renaming = null;
    // A box or heading no longer drawn never says the pointer left it.
    if (!boxes.has(this.overBox)) this.overBox = null;
    if (!sections?.some((run) => run.status === this.overRun) && !(this.overRun === OTHERS && loose.length)) this.overRun = null;
    const inSight = picks.filter((id) => pickOrder.includes(id));

    // Scroll to the shown project when the shown space changes; the strip never scrolls to one, so
    // a change made there scrolls once the sidebar is wide again.
    const shownId = tree.find((p) => p.shown)?.space.id ?? null;
    if (shownAt >= 0 && shownId !== this.shownSpace) {
      this.shownSpace = shownId;
      this.scroll.scroll_to_item(shownAt);
    }

    // FORK(held-close): closed spaces and tabs still held; Reopen brings back the newest, or lists them.
    const held = heldLabel(shared("fork.held"));
    const heldAct = () => run("held.reopen");
    const undo = undoState(shared(UNDO_KEY), now); // FORK(undo-line)
    // FORK(update-line): a waiting build's "Quit to update" runs the pill's Restart (app.update);
    // "What's new" opens the notes and clears the line.
    const update = updateState(shared("fork.updated"), shared("fork.update_ready"), layoutOptions());
    const updateAct = () => {
      if (update?.kind === "ready") return run("app.update");
      run("app.whats_new");
      setShared("fork.updated", null);
    };

    const win = window();
    const search = searchInTree(win, collapsed);
    // As sheet-side's field: the hint shows only where the sidebar has room for it.
    const hint = search && (find(layout(), "sidebar")?.size?.px ?? 268) >= 210 ? paletteHint(keys()) : null;

    return this.drag.around(v_flex()) // FORK(tab-batch)
      .size_full()
      .min_h(0)
      .bg(t.chrome)
      // FORK(tab-batch): Esc clears the picks (the sidebar takes key focus on a pick), and hands
      // focus back to the shown pane.
      .when(Boolean(this.keyFocus), (el) => el.track_focus(this.keyFocus).on_key_down((e, cx) => {
        if (e.key !== "escape" || !picks.length) return;
        cx.stop_propagation();
        if (this.drag.live) return this.drag.end(cx); // the picks stay
        // Esc still held from closing the menu: clearing now would send its next repeat to the agent.
        if (!e.is_held) clearPicks(cx);
      }))
      // The field's row takes the top edge's place: the rule went where nothing sat above the tree.
      .when(!search && !collapsed, (el) => el.border_t(1).border_color(t.border))
      .text_size(TEXT.body)
      .when(collapsed, (el) => el.child(stripHead(t, { // FORK(sidebar-strip)
        expand: buttonInStrip(win) ? toggleSidebar : null,
        home: () => run("astrolabe-projects.home"),
        search: () => run("app.palette"),
        keys: win?.platform === "macos" ? { sidebar: paletteHint(keys(), "layout.toggle:sidebar"), palette: paletteHint(keys()) } : null,
      })))
      .when(search, (el) => el.child(
        h_flex()
          .flex_none()
          .px(8)
          // FORK(astrolabe-head): the mark opens Home.
          .when(Boolean(skin), (el) => el.gap(8).items_center().child(
            div().id("ag-logo").size(32).flex_none().rounded(RADIUS.control).cursor_pointer().hover(dim).active(dimMore).tooltip("Home")
              .on_click(() => run("astrolabe-projects.home")).child(image("mods/astrolabe-agents/logo.svg").w(32).h(32))))
          .child(
            h_flex()
              .id("ag-search")
              .h(skin ? 32 : 28)
              .flex_1()
              .min_w(0)
              .px(8)
              .gap(8)
              .items_center()
              .rounded(RADIUS.control)
              .bg(t.hover)
              .text_size(TEXT.meta)
              .text_color(t.dim)
              .cursor_pointer()
              .hover((s) => s.bg(t.selected).text_color(t.foreground)).active(sink)
              .on_click(() => run("app.palette"))
              // With the look the mark stands beside the field, which then needs no icon of its own.
              .when(!skin, (el) => el.child(svg("mods/workspace-chrome/search.svg").size(14).flex_none()))
              .child(div().flex_1().min_w(0).truncate().child("Search or run"))
              .when(Boolean(hint), (el) => el.child(div().flex_none().text_size(TEXT.meta).child(hint))),
          ),
      ))
      // The header: how many agents, and the view picker (By project / By state). A look has no header:
      // the sidebar starts with its first project, and the footer's view button switches (sheet-side look-fork.js).
      .when(!collapsed && !skin, (el) => el.child(
        h_flex()
          .id("agents-head")
          .flex_none()
          .h(28)
          .px(16)
          .mt(4)
          .gap(8)
          .items_center()
          .text_size(TEXT.meta)
          .child(div().text_color(t.muted).child("Agents"))
          .child(div().text_color(t.dim).child(String(tree.reduce((n, p) => n + p.groups.reduce((m, g) => m + g.members.length, 0), 0))))
          .child(div().flex_1())
          .child(h_flex().flex_none().rounded(RADIUS.control).bg(t.hover).p(2).gap(2).children([["projects", "Projects"], ["state", "State"]].map(([view, label]) => div()
            .id(`view-${view}`)
            .px(8)
            .h(18)
            .flex()
            .items_center()
            .rounded(RADIUS.control)
            .text_size(TEXT.meta)
            .cursor_pointer()
            .when(this.view === view, (el) => el.bg(t.selected).text_color(t.foreground))
            .when(this.view !== view, (el) => el.text_color(t.dim))
            .hover(brighten(t)).active(dimMore)
            .tooltip(view === "state" ? "Group agents by state" : "Group agents by project")
            .on_click((_e, cx) => {
              this.setView(view);
              cx.notify();
            })
            .child(label)))),
      ))
      .child(v_flex().id("ag-list").flex_1().min_h(foot && !collapsed ? AGENTS_MIN : 0).pt(collapsed ? 0 : 8).px(collapsed ? 0 : 8).overflow_y_scrollbar().mode("always").track_scroll(this.scroll).children(rows))
      .when(Boolean(foot), (el) => el.child(foot)) // FORK(pane-rows)
      // FORK(tab-batch): while rows are picked, how many, what can be done with them, and the way out.
      .when(!collapsed && picks.length > 0, (el) => {
        const act = (id, press) => h_flex().id(id).flex_none().h(24).px(8).items_center().rounded(RADIUS.control).text_color(t.ansi13 ?? t.foreground).cursor_pointer().hover(lift(t)).active(sink).on_click(press);
        const reads = (id) => this.names.get(id)?.text ?? null; // a dialog names a tab as its row does
        const dialog = (part, size) => openOverlay({ mod: "astrolabe-tab-batch", kind: "dialog", ...size, modal: true, props: { part, tabs: inSight, name: inSight.length === 1 ? reads(inSight[0]) : null, names: inSight.map(reads) } });
        return el.child(h_flex().id("picks-strip").mx(8).pl(8).h(36).flex_none().items_center().border_t(1).border_color(t.border).text_size(TEXT.meta)
          .child(div().flex_1().min_w(0).truncate().font_medium().text_color(t.foreground).child(inSight.length === picks.length ? `${picks.length} picked` : `${inSight.length} picked · ${picks.length - inSight.length} hidden`))
          .when(inSight.length > 0, (strip) => strip
            .child(act("picks-move", () => dialog("move", BATCH_MOVE)).child("Move…"))
            .child(act("picks-end", () => dialog("end", BATCH_END)).child("End…")))
          .child(act("picks-clear", (_e, cx) => clearPicks(cx)).px(4).text_color(t.dim).tooltip("Done picking").accessibility_label("Done picking").child(svg("mods/workspace-chrome/x.svg").size(12).flex_none().text_color(t.dim))));
      })
      .when(Boolean(update), (el) => el.child(collapsed ? updateDot(t, update, updateAct) : updateLine(t, update, updateAct)))
      .when(Boolean(held), (el) => el.child(collapsed ? heldDot(t, held, heldAct) : heldLine(t, held, heldAct))) // FORK(held-close)
      .when(Boolean(undo) && !collapsed, (el) => el.child(undoLine(t, undo, () => { setShared(UNDO_KEY, null); run(undo.action); }))) // FORK(undo-line)
      // The line over the sidebar's foot: the Needs you row under it is astrolabe-asks'.
      .when(Boolean(skin) && !collapsed, (el) => el.child(div().mx(8).h(1).flex_none().bg(t.border)))
      .when(this.drag.live, (el) => el.child(this.drag.ghost(t))); // FORK(tab-batch): what the pointer carries, over everything
  }
}

// How far each level under a project sits in (px).
const INDENT = 12;

// The attention move: 3.2 s there and back, full to 60 % and back. Nothing else on the
// Astrolabe layout loops (scripts/fork-mods.test.ts pins it). It stops after BREATHE_FOR, and
// Reduce motion holds it still.
const BREATHE = { from: 1, to: 0.6, period: 3200 };
// How long a new chip breathes: three breaths, then it holds still. A chip that breathes forever
// pulls at the eye from the edge of the screen; the color alone keeps saying "needs you".
const BREATHE_FOR = 3 * BREATHE.period;

// FORK(attention): why a blocked agent needs you (agents()'s `reason`, cameronsjo/herdr-app#16), in
// words, or null when it gave none. Drawn before the Needs you chip.
function reasonOf(a) {
  const words = { permission: "Approval", question: "Question", auth: "Sign in", error: "Error" };
  // The agent's own line: control and format (bidi, zero-width) characters become spaces.
  const own = typeof a.attention === "string" ? a.attention.replace(/[\p{Cc}\p{Cf}]/gu, " ").replace(/\s+/g, " ").trim() : "";
  if (a.reason === "attention" && own) return own;
  return words[a.reason] ?? null;
}

// Whether a row shows its prompt cache's time left: a finished row (done or idle) whose status line
// publishes `cache_until`, or, with a recorded status change (`when`), whose harness has a cache
// lifetime (as fork.js ttlFor, which it doesn't export). Else the row shows no time at all
// (CAM-2610: the design has no age on a row).
// `terminalOf`: terminals() by address; `ttl()`: shared "agents.cacheTtlMin".
function cacheShown(a, when, terminalOf, now, ttl) {
  if (a.status !== "done" && a.status !== "idle") return false;
  if (fork.cacheUntil(terminalOf.get(a.address), now) !== null) return true;
  if (!when) return false;
  const set = ttl();
  const key = a.program?.key;
  const raw = set !== null && typeof set === "object" ? set[key] : key === "claude" ? set : undefined;
  return (Number.isFinite(Number(raw)) && Number(raw) > 0) || key === "claude";
}

// The pane's own menu, as openOverlay takes it: the layout's terminal menu, with the pane's own props. Sized for
// what astrolabe-menu lists for a row (no Copy or Paste); the host's right-click reads that file, a mod can't.
// FORK(attention): `dismissable` offers Dismiss for an error or attention note (agent.dismiss).
function paneMenu(a) {
  const name = layout()?.terminal_menu || "menu";
  const dismissable = a.status === "blocked" && (a.reason === "error" || a.reason === "attention");
  const target = { pane: a.pane, terminal: a.address, ...(dismissable ? { dismissable: true } : {}) };
  return { mod: name, width: 220, height: 409, props: { tab: "pane", target } };
}

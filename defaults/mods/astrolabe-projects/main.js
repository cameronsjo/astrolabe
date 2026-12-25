// FORK(astrolabe-projects): a projects file feeds the astrolabe layout (Linear
// CAM-2352). <app home>/astrolabe/projects.json lists projects in display order
// (rules: projects.js and projects.schema.json beside this file).
//
// Two kinds of copy:
// - the background copy (src/window/fork_mods.rs, on every layout) reads and
//   watches the file, writes the schema and sample beside it, publishes shared
//   "astrolabe.projects" for display, keeps project spaces in file order, switches
//   the `work-main` stack between `main` and `first-open`, and owns
//   astrolabe-projects.start:<name>:<grant>[:<shown>] and
//   astrolabe-projects.handoff:<terminal>:<grant>:<check>:<name>[:<shown>][:<plan>] and
//   astrolabe-projects.capture:<terminal>:<grant>:<check>:<name>:<harness>:<mode>:<model> (the Capture box), the only paths
//   that start anything, and astrolabe-projects.open:<name> (the sidebar's row for a project
//   with no space: opens a space in its folder, a shell only) and
//   astrolabe-projects.remove:<name> (that row's right-click menu: drops it from the file);
// - the layout block (`first-open` in the `work-main` stack) draws one pane per
//   project and "Other…" while no space has a tab. It reads no commands;
// - the hand-off dialog (`part: "handoff"`, opened by the palette, Linear CAM-2384)
//   shows which projects cover an agent's folder and the exact first message, then
//   sends handoff:. It reads no commands either;
// - the project menu (`part: "project-menu"`, the sidebar row's right-click) sends
//   open: or remove:. It reads no commands either.
// Everything visible acts only on a layout with the `work-main` stack and the
// astrolabe terminal menu.

import { Background, PathBuilder, View, div, svg } from "gpui-kit";
import { v_flex, h_flex, InputState, Input } from "gpui-base";
import { agents, appHome, checking, closeOverlay, exec, focused, home, layout, machines, nextCommand, notify, panes, pickFolder, props, readTextFile, run, setShared, shared, spaces, terminals, theme, watchFolder, window, writeTextFile } from "herdr";
import { MASCOT, STARS, dotOf, finishedWords, lastText, lookAt, markOf, parseLast, sessionOf, skySteps } from "./firstopen.js";
import { FOLDER_PROBE, HARNESSES, PLAN_PROBE, PROBE_MS, append, belongs, captureCommand, captureMessage, clipCheck, clipCommand, clipMessage, clipPath, covering, expandHome, grant, handoffCheck, handoffCommand, handoffMessage, modeShown, orderMoves, parse, planInside, planPath, probeOf, remove, restore, shownField, startArgv, startCommand, thoughtCheck, thoughtText, tildeHome } from "./projects.js";
import { TEXT, RADIUS, fade, riseSoon, lift, brighten, sink, dimMore, dim } from "./tokens.js";
import { LEDGER_KEY, pace, sessionToday, spentToday } from "./cost.js";
import { cards, needsWords, span, stats } from "./home.js";
import { look } from "./parts.js"; // FORK(astrolabe-home)
import { DAY_KEY, nextDay, runsOf } from "./dial.js"; // FORK(astrolabe-home)
import { homeLook } from "./homelook.js"; // FORK(astrolabe-home)

const KEY = "astrolabe.projects";
// A thought the Capture box hands to a new agent ({terminal, thought, at}), used once within CAPTURED_MS.
const CAPTURED = "astrolabe.capture.handoff";
const CAPTURED_MS = 30000;
// A web page the browser saved for a new agent ({path, at}), used once within CAPTURED_MS.
const CLIPPED = "astrolabe.clip.handoff";
// The last finished session on this computer, for the first-open view (Linear CAM-2612).
const LAST = "astrolabe.lastSession";
const LAST_FILE = "last-session.json";
// How often the background copy looks for a finished session.
const SESSION_TICK_MS = 2000;
const ORDER = "astrolabe.projects.order";
const DIR = "astrolabe";
const FILE = "projects.json";
const SHIPPED = ["projects.schema.json", "projects.sample.json"];
const STACK = "work-main";
// The first look waits this long after start (as outside-agents), which also
// keeps a window still loading its spaces from flashing first-open.
const START_MS = 2000;
// A failed watch or folder: try again this long after.
const RETRY_MS = 5000;
// A file that does not parse is read once more this long after the event: an
// editor rewriting in place, or a create, can fire before the write ends.
const REREAD_MS = 300;
// How often the background copy looks at the tabs, and at the space order.
const STACK_TICK_MS = 500;
const ORDER_TICK_MS = 1000;
// FORK(astrolabe-home): the dial's record is shared at most this often.
const DAY_SHARE_MS = 15000;
// A file problem shows on the first-open view at once, and as a toast only once
// it has lasted this long (an autosaving editor passes through broken states).
const TOAST_AFTER_MS = 2000;
// Moves that did not take are tried again, at most this many times.
const ORDER_TRIES = 3;

// Text from the file drawn on one line: control, format and bidi characters dropped, cut to `n`.
const clip = (v, n = 200) => {
  if (typeof v !== "string") return "";
  const s = v.replace(/[\p{Cc}\p{Cf}\u{2028}\u{2029}]+/gu, " ").trim();
  return Array.from(s).slice(0, n).join("");
};

function findNode(node, id) {
  if (node?.id === id) return node;
  for (const c of node?.children ?? []) {
    const f = findNode(c, id);
    if (f) return f;
  }
  return null;
}

// The `work-main` stack when the shown layout is the astrolabe one, else null.
function astrolabeStack(lay) {
  if (lay?.terminal_menu !== "astrolabe-menu") return null;
  const s = findNode(lay, STACK);
  return s?.type === "stack" ? s : null;
}

// Which copy this is: the background one (fork_mods.rs passes background: true), the
// hand-off dialog, else a block.
const roleOf = (p) => (p?.background === true ? "background" : p?.part === "handoff" ? "handoff" : p?.part === "project-menu" ? "project-menu" : "block");

// What a command asks: {action: "start", name, grant}, {action: "handoff", ...handoffCommand},
// {action: "capture", terminal, grant, check, name}, {action: "clip", name, grant, shown, check}, or null.
function commandOf(text) {
  const s = String(text ?? "");
  if (s.startsWith("clip:")) {
    const c = clipCommand(s.slice("clip:".length));
    return c && { action: "clip", ...c };
  }
  if (s.startsWith("capture:")) {
    const c = captureCommand(s.slice("capture:".length));
    return c && { action: "capture", ...c };
  }
  // The sidebar's row for a project with no space yet (CAM-2610): open it, a shell only.
  if (s.startsWith("open:")) {
    const name = s.slice("open:".length);
    return /^[A-Za-z0-9._ -]{1,64}$/.test(name) ? { action: "open", name } : null;
  }
  // Sidebar menu "Remove from list" (herdr-app#235): remove the named entry from projects.json.
  if (s.startsWith("remove:")) {
    const name = s.slice("remove:".length);
    return /^[A-Za-z0-9._ -]{1,64}$/.test(name) ? { action: "remove", name } : null;
  }
  // Undo on that remove's toast.
  if (s.startsWith("restore:")) {
    const name = s.slice("restore:".length);
    return /^[A-Za-z0-9._ -]{1,64}$/.test(name) ? { action: "restore", name } : null;
  }
  if (s.startsWith("handoff:")) {
    const h = handoffCommand(s.slice("handoff:".length));
    return h && { action: "handoff", ...h };
  }
  // The home view (CAM-2799): "home" shows it and holds it until the person picks a pane or
  // tab; "main" lets go and shows the tabs.
  if (s === "home" || s === "main") return { action: s };
  if (!s.startsWith("start:")) return null;
  const c = startCommand(s.slice("start:".length));
  return c && { action: "start", ...c };
}

// How long Undo stays on a toast (docs/fork/interactions.md), and a failure that waits to be dismissed.
const UNDO_MS = 8000;
const STAYS_MS = 86_400_000;

// The stack child the tabs call for: `first-open` (the home view) while it is held, `main`
// once any space has a tab, `first-open` after `noTabTicks` looks in a row with none, else
// null (wait).
function wantedChild(anyTab, noTabTicks, held = false) {
  if (anyTab) return held ? "first-open" : "main";
  return noTabTicks >= 2 ? "first-open" : null;
}

const anyTab = (sp) => sp.some((s) => (s.tabs ?? []).length > 0);
// `held` set by the Home command: hold at the next focus seen (the palette that sent it may
// still have the keyboard).
const HOLD_NEXT = "next";
// Where the keyboard is, as one string: a change means the person picked a pane or tab.
const focusKey = (f) => `${f?.space ?? ""}/${f?.tab ?? ""}/${f?.pane ?? ""}`;

// The record shared state carries for one project (display only).
function record(p, homeDir, exists) {
  const local = p.machine === null;
  return {
    position: p.position,
    name: p.name,
    folder: p.folder,
    shownFolder: p.folder && local ? tildeHome(expandHome(p.folder, homeDir), homeDir) : p.folder,
    machine: p.machine,
    openable: p.openable && exists !== false,
    startable: p.startable && exists !== false,
    exists,
    harness: p.harness,
    harnessName: HARNESSES[p.harness]?.label ?? null,
    model: p.model,
    mode: p.mode,
    modeShown: modeShown(p),
    grant: p.startable ? grant(p) : null,
    reason: exists === false ? "Folder not found" : p.reason,
  };
}

// The message for a bad or missing file.
function fileMessage(path, bad, hasList) {
  const tail = hasList ? " Herdr keeps using the list it last read until the file is fixed." : "";
  if (bad.reason === "the file is missing") {
    return hasList
      ? `${path} is missing. Herdr shows the list it last read. Copy projects.sample.json in the same folder to projects.json, or save {"projects": []} there to show no projects.`
      : `${path} is missing. Copy projects.sample.json in the same folder to projects.json, or use Other… to start a new list.`;
  }
  const at = bad.line ? `, line ${bad.line}, column ${bad.column}` : "";
  return `${path}${at}: ${bad.reason}.${tail}`;
}

// Space order bookkeeping. `state`: {members: {spaceId: projectName | null},
// names: [file order], applied: [space ids last put in order]}. Returns the next
// state and the ids to order (null: nothing to do). A space's project is decided
// once, when it first appears; after that a cd, a drag or a restart moves nothing.
// `ps`: the panes, or a function returning them (read only when a space is new).
function planOrder(state, sp, ps, projects, homeDir) {
  let panesNow = typeof ps === "function" ? null : ps;
  const panesOf = () => (panesNow ??= ps());
  const members = {};
  const live = new Set(sp.map((s) => s.id));
  for (const [id, m] of Object.entries(state?.members ?? {})) if (live.has(id)) members[id] = m;
  const open = projects.filter((p) => p.openable);
  for (const s of sp) {
    if (Object.prototype.hasOwnProperty.call(members, s.id)) continue;
    members[s.id] = open.find((p) => belongs(s, p, panesOf(), homeDir))?.name ?? null;
  }
  const names = open.map((p) => p.name);
  const first = new Map();
  for (const s of sp) if (members[s.id] && !first.has(members[s.id])) first.set(members[s.id], s.id);
  const wanted = names.filter((n) => first.has(n)).map((n) => first.get(n));
  const applied = new Set(state?.applied ?? []);
  const changed = JSON.stringify(names) !== JSON.stringify(state?.names ?? null) || wanted.some((id) => !applied.has(id));
  return { next: { members, names, applied: wanted }, wanted: changed ? wanted : null };
}

// Whether `wanted` ids stand in that order within `order`.
const inOrder = (order, wanted) => {
  const at = wanted.map((id) => order.indexOf(id)).filter((i) => i >= 0);
  return at.every((v, i) => i === 0 || at[i - 1] < v);
};

export default class Projects extends View {
  init(_props, cx) {
    this.role = roleOf(props());
    this.adding = false;
    if (this.role === "handoff") return this.initHandoff(cx);
    if (checking() || this.role !== "background") return;
    this.homeDir = home();
    this.dir = `${appHome().replace(/[\\/]+$/, "")}/${DIR}`;
    this.path = `${this.dir}/${FILE}`;
    // The list this process parsed from the file: the only one a start uses.
    this.parsed = null;
    this.problem = null; // {text, since, toasted}
    this.sent = null;
    this.removed = new Map(); // name -> the entry a remove took out, for Undo
    this.order = []; // the names as they stood, removed ones included
    this.started = Date.now();
    this.noTabTicks = 0;
    this.held = undefined; // the focus the home view was held at (undefined: not looked yet; null: let go)
    this.pending = null; // {wanted, at, tries}: moves that may not have taken yet
    cx.spawn(async () => {
      for (;;) {
        const text = await nextCommand();
        // One failed command must not end the loop: every later start would be lost.
        try {
          await this.command(text);
        } catch (e) {
          notify({ title: "Projects", body: `Can't run that command: ${clip(String(e?.message ?? e), 200)}`, level: "error" });
        }
      }
    });
    cx.spawn(async (cx) => {
      await new Promise((done) => cx.timer.after(START_MS, done));
      for (;;) {
        let watch = null;
        try {
          await this.prepare();
          // Watching before the first read, so a write in between isn't missed.
          watch = watchFolder(this.dir);
          watch.catch(() => {});
          await this.reload(cx);
          for (;;) {
            await watch;
            watch = watchFolder(this.dir);
            watch.catch(() => {});
            await this.reload(cx);
          }
        } catch {
          watch?.cancel();
          await new Promise((done) => cx.timer.after(RETRY_MS, done));
        }
      }
    });
    // A thought left in the saved shared store by an earlier run is never handed over.
    setShared(CAPTURED, null);
    setShared(CLIPPED, null);
    this.seen = null; // {address: session} at the last look
    this.last = null; // the newest finished session known, as in LAST_FILE
    this.lastFileText = undefined;
    cx.spawn(async (cx) => {
      await new Promise((done) => cx.timer.after(START_MS, done));
      await this.loadLast();
      cx.timer.every(SESSION_TICK_MS, () => void this.sessionTick());
    });
    cx.timer.every(STACK_TICK_MS, () => this.stackTick());
    cx.timer.every(ORDER_TICK_MS, () => {
      this.orderTick();
      this.toastTick();
    });
  }

  // The folder, and the shipped schema and sample in it: written when missing,
  // replaced (compare-and-swap) when the shipped text changed. A link found by `test -L`
  // is skipped; one swapped in between that check and the write is followed (only a
  // process of this user can do that, and the bytes are the shipped ones).
  async prepare() {
    const unix = window()?.platform !== "windows";
    const link = async (p) => unix && (await exec("test", ["-L", p])).code === 0;
    if (await link(this.dir)) return;
    const src = `${appHome().replace(/[\\/]+$/, "")}/mods/astrolabe-projects`;
    for (const name of SHIPPED) {
      const target = `${this.dir}/${name}`;
      try {
        const shipped = await readTextFile(`${src}/${name}`);
        if (shipped == null || (await link(target))) continue;
        const now = await readTextFile(target);
        if (now === shipped) continue;
        await writeTextFile(target, shipped, now);
      } catch {}
    }
  }

  // Reads the file; a text that does not parse is read once more after REREAD_MS.
  async reload(cx) {
    let text = await readTextFile(this.path).catch(() => undefined);
    // An event that left the file as it was (an editor's temp file, the schema's own write).
    if (text !== undefined && text === this.lastText) return;
    let r = parse(text ?? null);
    if (r.bad && typeof text === "string") {
      await new Promise((done) => cx.timer.after(REREAD_MS, done));
      text = await readTextFile(this.path).catch(() => undefined);
      r = parse(text ?? null);
    }
    if (text === undefined) r = { bad: { reason: "the file can't be read" } };
    this.lastText = text;
    if (r.bad) return this.trouble(r.bad);
    this.parsed = r;
    this.problem = null;
    const exists = await this.folders(r.projects);
    this.publish({ path: this.path, message: null, projects: r.projects.map((p, i) => record(p, this.homeDir, exists[i])) });
  }

  // Whether each local project's folder exists (true/false), null when unknown or remote.
  async folders(projects) {
    if (window()?.platform === "windows") return projects.map(() => null);
    return Promise.all(projects.map(async (p) => {
      if (!p.openable || p.machine !== null) return null;
      try { return (await exec("test", ["-d", expandHome(p.folder, this.homeDir)])).code === 0; } catch { return null; }
    }));
  }

  // A bad or missing file: the last good list stays, with one message.
  trouble(bad) {
    const last = shared(KEY);
    const projects = Array.isArray(last?.projects) ? last.projects : [];
    const text = fileMessage(this.path, bad, projects.length > 0);
    if (this.problem?.text !== text) this.problem = { text, since: Date.now(), toasted: false };
    this.publish({ path: this.path, message: text, projects });
  }

  publish(value) {
    const json = JSON.stringify(value);
    if (json === this.sent) return;
    this.sent = json;
    setShared(KEY, value);
  }

  // ---- the last finished session (Linear CAM-2612) ----

  // Reads LAST_FILE once at start: what the first-open view shows before any agent finishes here.
  async loadLast() {
    try {
      const text = await readTextFile(`${this.dir}/${LAST_FILE}`).catch(() => null);
      this.lastFileText = text ?? null;
      this.last = parseLast(text);
    } catch {
      this.lastFileText = null;
      this.last = null;
    }
    setShared(LAST, this.last);
  }

  // FORK(astrolabe-home): today's runs for the home view's dial, kept only while a theme draws one.
  dayTick() {
    if (!look(theme())) return;
    const now = Date.now();
    this.day ??= shared(DAY_KEY);
    const next = nextDay(this.day, (agents() ?? []).filter((a) => typeof a?.address === "string"), now);
    if (next) { this.day = next; this.dayDirty = true; }
    // An agent that flips every few seconds redraws the view a few times a minute, not each time.
    if (!this.dayDirty || now - (this.dayShared ?? 0) < DAY_SHARE_MS) return;
    this.dayDirty = false;
    this.dayShared = now;
    setShared(DAY_KEY, this.day);
  }

  // One look at this computer's agents: an agent that left, or one done or idle, may be a newer
  // finished session. Only a newer one is written (compare-and-swap, once more after losing to
  // another window's write) and published.
  async sessionTick() {
    if (this.lastFileText === undefined || this.writingLast) return;
    // While this computer's layout loads, agents are missing, not gone.
    const local = (machines() ?? []).find((m) => m.name == null);
    if (local && local.layout !== "ready") return;
    this.dayTick(); // FORK(astrolabe-home)
    const ps = panes() ?? [];
    const now = (agents() ?? [])
      .filter((a) => typeof a?.address === "string" && !a.address.includes("/"))
      .map((a) => ({ a, s: sessionOf(a, ps.find((p) => p.terminal === a.address)?.cwd ?? null) }));
    const look = lookAt(this.seen, now, Date.now());
    this.seen = look.seen;
    // An agent that left is seen leaving once, so a record whose write failed waits here.
    const p = this.pendingLast;
    const latest = p && (!look.latest || p.at > look.latest.at) ? p : look.latest;
    this.pendingLast = null;
    if (!latest || (this.last && latest.at <= this.last.at)) return;
    this.writingLast = true;
    try {
      for (let attempt = 0; attempt < 2; attempt++) {
        const text = lastText(latest);
        try {
          await writeTextFile(`${this.dir}/${LAST_FILE}`, text, this.lastFileText);
          this.lastFileText = text;
          this.last = latest;
          break;
        } catch {
          // Another write got there first: keep the newer of the two.
          this.lastFileText = await readTextFile(`${this.dir}/${LAST_FILE}`).catch(() => null);
          const theirs = parseLast(this.lastFileText);
          if (theirs && theirs.at >= latest.at) { this.last = theirs; break; }
        }
      }
      if (this.last !== latest && !(this.last && this.last.at >= latest.at)) this.pendingLast = latest;
    } finally {
      this.writingLast = false;
    }
    if (this.last) setShared(LAST, this.last);
  }

  // The toast for a file problem, once, after it has lasted TOAST_AFTER_MS, on the astrolabe layout
  // while the first-open view is not the one showing.
  toastTick() {
    const p = this.problem;
    const stack = astrolabeStack(layout());
    // The first-open view already shows the problem in place.
    if (!p || p.toasted || Date.now() - p.since < TOAST_AFTER_MS || !stack || stack.active === "first-open") return;
    p.toasted = true;
    notify({ title: "Projects", body: p.text, level: "error" });
  }

  // The stack follows the tabs: main once any space has one, first-open after two looks with none.
  stackTick() {
    const stack = astrolabeStack(layout());
    if (!stack || Date.now() - this.started < START_MS) {
      this.noTabTicks = 0;
      // Home is where launch lands: a window that starts on another layout never holds it.
      if (!stack && Date.now() - this.started >= START_MS && this.held === undefined) this.held = null;
      return;
    }
    const local = (machines() ?? []).find((m) => m.name == null);
    if (local && local.layout !== "ready") return;
    const tab = anyTab(spaces() ?? []);
    this.noTabTicks = tab ? 0 : this.noTabTicks + 1;
    // Launch lands on home (CAM-2799); it stays until the focused pane or tab changes (a click in
    // the sidebar, a new tab) or a home button lets go.
    // No focus yet (a restart, an overlay open): wait for one rather than hold an empty one.
    const f = focused();
    const at = f && (f.tab || f.pane) ? focusKey(f) : null;
    if (at !== null) {
      if (this.held === undefined || this.held === HOLD_NEXT) this.held = at;
      else if (this.held !== null && this.held !== at) this.held = null;
    }
    const want = wantedChild(tab, this.noTabTicks, this.held !== null);
    // Asked once per change of `active`: a layout whose stack lacks the child never takes it.
    const ask = `${stack.active}>${want}`;
    if (!want || stack.active === want) this.asked = null;
    if (want && stack.active !== want && this.asked !== ask) {
      this.asked = ask;
      run("layout.select", { stack: STACK, child: want });
    }
  }

  // Project spaces in file order, on the astrolabe layout, when that order or a project space is new.
  orderTick() {
    if (!this.parsed || !astrolabeStack(layout())) return;
    if ((machines() ?? []).some((m) => m.layout !== "ready")) return;
    const sp = spaces() ?? [];
    const order = sp.map((s) => s.id);
    const stored = shared(ORDER);
    const { next, wanted } = planOrder(stored, sp, () => panes() ?? [], this.parsed.projects, this.homeDir);
    if (JSON.stringify(next) !== JSON.stringify(stored)) setShared(ORDER, next);
    if (wanted?.length) {
      this.pending = { wanted, at: Date.now(), tries: 0 };
      this.move(order, wanted);
      return;
    }
    const p = this.pending;
    if (!p || Date.now() - p.at < 1000) return;
    if (inOrder(order, p.wanted) || p.tries >= ORDER_TRIES) { this.pending = null; return; }
    p.tries += 1;
    p.at = Date.now();
    this.move(order, p.wanted);
  }

  move(order, wanted) {
    for (const m of orderMoves(order, wanted)) run("space.move", m);
  }

  // astrolabe-projects.<command>: home, main, open:<name>, remove:<name>, restore:<name>, start:<name>:<grant>[:<shown>], handoff:<terminal>:<grant>:<check>:<name>[:<shown>][:<plan>]
  // capture:<terminal>:<grant>:<check>:<name>:<harness>:<mode>:<model> and clip:<name>:<grant>:<shown>:<check>.
  async command(text) {
    const c = commandOf(text);
    if (c?.action === "start") await this.start(c.name, c.grant, c.shown);
    else if (c?.action === "handoff") await this.handoff(c);
    else if (c?.action === "capture") await this.capture(c);
    else if (c?.action === "clip") await this.clip(c);
    else if (c?.action === "open") { this.held = null; this.openNamed(c.name); }
    else if (c?.action === "remove") await this.removeNamed(c.name);
    else if (c?.action === "restore") await this.restoreNamed(c.name);
    else if (c?.action === "home") { this.held = HOLD_NEXT; this.asked = null; }
    else if (c?.action === "main") { this.held = null; this.asked = null; }
    else if (String(text ?? "").startsWith("clip:")) {
      setShared(CLIPPED, null);
      notify({ title: "Send to agent", body: "Can't start an agent with the page: the command is not one the browser sends. Nothing started; the page is in the clips folder.", level: "error" });
    } else if (String(text ?? "").startsWith("handoff:")) notify({ title: "Hand off", body: "Can't hand off: the command is not one the hand-off dialog sends. Nothing started.", level: "error" });
    else if (String(text ?? "").startsWith("start:")) notify({ title: "Projects", body: "Can't start: the command is not one the palette sends (start:<name>:<grant>[:<shown>]). Nothing started.", level: "error" });
  }

  // Hands an agent's work to a new agent: only a project from this process's own parse
  // of the file, only its own grant, only in the project's real folder or a same-repo
  // worktree of it, and only with the message the dialog showed (the check binds the
  // start folder and message). The old agent is left running, untouched.
  async handoff(c) {
    const a = (agents() ?? []).find((x) => x.address === c.terminal);
    const who = a ? agentName(a, spaces() ?? []) : c.terminal;
    const fail = (why) => notify({ title: "Hand off", body: `Can't hand off ${who}: ${why}`, level: "error" });
    if (window()?.platform === "windows") return notify({ title: "Hand off", body: WINDOWS, level: "error" });
    if (!a) return fail("it has closed. Nothing started.");
    if (!this.parsed) return fail("projects.json has not been read since Herdr started. Nothing started.");
    const p = this.parsed.projects.find((x) => x.openable && x.name === c.name);
    if (!p) return fail("no project of that name in projects.json. Nothing started.");
    if (!p.startable) return fail(`${clip(p.reason, 160)}. Nothing started.`);
    if (grant(p) !== c.grant || (c.shown !== null && shownField(p) !== c.shown)) return fail(`${p.name} changed in projects.json since this list opened. Pick Hand again to see its current settings.`);
    let argv;
    try { argv = startArgv(p); } catch (e) { return fail(`${String(e?.message ?? e)}. Nothing started.`); }
    const cwd = (panes() ?? []).find((x) => x.terminal === c.terminal)?.cwd ?? null;
    const [mine, theirs] = await Promise.all([probeFolder(cwd), probeFolder(expandHome(p.folder, this.homeDir))]);
    if (mine.timeout || theirs.timeout) return fail("checking its folder timed out. Nothing started; try again.");
    const { start, projects } = covering([p], mine.probe, [theirs.probe]);
    if (!projects.length) return fail(`it is working in ${clip(cwd ?? "an unknown folder", 200)}, which is not a project folder or another checkout of its repo. Nothing started.`);
    if (c.plan && !(await planFound(start, c.plan))) return fail(`${c.plan} is not a file inside ${clip(start, 200)}. Nothing started.`);
    const labels = (terminals() ?? []).find((t) => t.address === c.terminal)?.labels ?? {};
    const message = handoffMessage({ app: a.app, task: labels.task, topic: labels.topic, plan: c.plan });
    if (handoffCheck(start, message) !== c.check) return fail("its folder or labels changed since the dialog showed them. Pick Hand again.");
    const name = Array.from(`${who} (handed off)`).slice(0, 40).join("");
    run("tab.new", { space: a.space, folder: start, name, argv, task: message });
    notify({ title: "Hand off", body: `Started ${HARNESSES[p.harness].label} in a new tab in ${clip(a.space_name, 40)}, in ${clip(start, 200)}. ${who} is still running.` });
  }

  // Hands a captured thought to a new agent (Linear CAM-2387): the Capture box showed the
  // project, harness and mode it would start, put the thought in shared CAPTURED and sends that
  // project's name and grant with the thought's digest. Only that project, from this process's
  // own parse, with the grant unchanged, and only when it covers the folder of the agent the
  // person was in; the project's allowlisted argv; the thought rides as the agent's
  // first-message argument after fixed words, never typed into a terminal. The agent the
  // person was in is untouched.
  async capture(c) {
    const fail = (why) => notify({ title: "Capture", body: `Can't hand it to a new agent: ${why}`, level: "error" });
    const held = shared(CAPTURED);
    // Used once, whatever happens next.
    setShared(CAPTURED, null);
    if (window()?.platform === "windows") return fail("checking folders needs /bin/sh, so this is off on Windows. Nothing started.");
    const thought = thoughtText(held?.thought);
    const age = Date.now() - Number(held?.at);
    if (!thought || held.terminal !== c.terminal || thoughtCheck(held.thought) !== c.check || !(age >= 0 && age <= CAPTURED_MS)) {
      return fail("the command doesn't match a thought the Capture box just sent. Nothing started.");
    }
    const a = (agents() ?? []).find((x) => x.address === c.terminal);
    if (!a) return fail("the agent you were in has closed. Nothing started.");
    if (!this.parsed) return fail("projects.json has not been read since Herdr started. Nothing started.");
    const p = this.parsed.projects.find((x) => x.openable && x.name === c.name);
    if (!p || p.machine != null) return fail("no project of that name on this computer in projects.json. Nothing started.");
    if (!p.startable) return fail(`${clip(p.reason, 160)}. Nothing started.`);
    if (grant(p) !== c.grant || p.harness !== c.harness || (p.mode ?? null) !== c.mode || (p.model ?? null) !== c.model) return fail(`${p.name} in projects.json is not what the box showed. Nothing started.`);
    let argv;
    try { argv = startArgv(p); } catch (e) { return fail(`${String(e?.message ?? e)}. Nothing started.`); }
    const cwd = (panes() ?? []).find((x) => x.terminal === c.terminal)?.cwd ?? null;
    const [mine, theirs] = await Promise.all([probeFolder(cwd), probeFolder(expandHome(p.folder, this.homeDir))]);
    if (mine.timeout || theirs.timeout) return fail("checking its folder timed out. Nothing started; try again.");
    const { start, projects } = covering([p], mine.probe, [theirs.probe]);
    if (!projects.length) return fail(`the agent you were in is working in ${clip(cwd ?? "an unknown folder", 200)}, which is not ${p.name}'s folder or another checkout of its repo. Nothing started.`);
    run("tab.new", { space: a.space, folder: start, name: "Captured thought", argv, task: captureMessage(thought, a.app) });
    notify({ title: "Capture", body: `Started ${HARNESSES[p.harness].label} (${p.name}) in a new tab in ${clip(a.space_name, 40)}, with your thought as its first message.` });
  }

  // Hands a web page the browser saved as markdown to a new agent (Linear CAM-2836): the
  // browser's markdown menu showed the project's name, harness, mode and model, the window
  // saved the page, put its path in shared CLIPPED and sent this command with the path's
  // digest. Only a local project from this process's own parse, with the grant and shown
  // fields (harness, mode, model, folder) unchanged; its allowlisted argv, in its own
  // folder. The path rides as the first-message argument after fixed words, never typed
  // into a terminal. No running agent is touched. One send at a time: a second page sent
  // within the same moment replaces the first, whose command then fails its digest.
  async clip(c) {
    const fail = (why) => notify({ title: "Send to agent", body: `Can't start an agent with the page: ${why}`, level: "error" });
    const held = shared(CLIPPED);
    // Used once, whatever happens next.
    setShared(CLIPPED, null);
    const path = clipPath(held?.path);
    const age = Date.now() - Number(held?.at);
    if (!path || clipCheck(path) !== c.check || !(age >= 0 && age <= CAPTURED_MS)) return fail("the command doesn't match a page the browser just saved. Nothing started.");
    const saved = `The page is saved as ${clip(path, 300)}.`;
    if (!this.parsed) return fail(`projects.json has not been read since Herdr started. ${saved}`);
    const p = this.parsed.projects.find((x) => x.openable && x.name === c.name);
    if (!p || p.machine != null) return fail(`no project of that name on this computer in projects.json. ${saved}`);
    if (!p.startable) return fail(`${clip(p.reason, 160)}. ${saved}`);
    if (grant(p) !== c.grant || shownField(p) !== c.shown) return fail(`${p.name} in projects.json is not what the menu showed. ${saved}`);
    let argv;
    try { argv = startArgv(p); } catch (e) { return fail(`${String(e?.message ?? e)}. ${saved}`); }
    const folder = expandHome(p.folder, this.homeDir);
    if (window()?.platform !== "windows" && (await exec("test", ["-d", folder])).code !== 0) return fail(`${p.name}'s folder is not found. ${saved}`);
    const task = clipMessage(path);
    const there = (spaces() ?? []).find((s) => belongs(s, p, panes() ?? [], this.homeDir));
    if (there) run("tab.new", { space: there.id, folder, name: "Clipped page", argv, task });
    else run("space.new", { name: p.name, folder, tab: "Clipped page", argv, task });
    selectMain();
    const file = path.split("/").pop();
    notify({ title: "Send to agent", body: `Started ${HARNESSES[p.harness].label} in ${p.name} with ${clip(file, 120)}.` });
  }

  // Starts a project's harness: only from this process's own parse of the file,
  // only when the palette's grant digest still matches it, only an allowlisted argv.
  // `seen`: what the palette row showed (shownField), compared exactly; null from a key binding.
  async start(name, shown, seen = null) {
    const fail = (why) => notify({ title: "Projects", body: `Can't start ${clip(name, 40)}: ${why}`, level: "error" });
    if (!this.parsed) return fail("projects.json has not been read since Herdr started.");
    const p = this.parsed.projects.find((x) => x.openable && x.name === name);
    if (!p) return fail("no project of that name in projects.json.");
    if (!p.startable) return fail(`${p.reason}.`);
    if (grant(p) !== shown || (seen !== null && shownField(p) !== seen)) return fail("projects.json changed since the palette opened, or the palette showed other settings; open it again.");
    let argv;
    try { argv = startArgv(p); } catch (e) { return fail(`${String(e?.message ?? e)}.`); }
    const there = (spaces() ?? []).find((s) => belongs(s, p, panes() ?? [], this.homeDir));
    // The folder is part of the grant: a tab in an existing space gets it too, or it
    // would start wherever that space's focused pane has cd'd to.
    const folder = expandHome(p.folder, this.homeDir);
    if (window()?.platform !== "windows" && (await exec("test", ["-d", folder])).code !== 0) return fail("Folder not found.");
    if (there) run("tab.new", { space: there.id, folder, argv });
    else run("space.new", { name: p.name, folder, argv });
    selectMain();
  }

  // ---- the hand-off dialog (an overlay copy, part: "handoff") ----

  initHandoff(cx) {
    const p = props() ?? {};
    this.terminal = typeof p.terminal === "string" ? p.terminal : "";
    this.opened = Date.now();
    riseSoon(this, cx);
    this.sel = 0;
    this.cover = null; // {start, projects} once the folders are probed
    this.problem = null;
    this.shown = null; // what the last frame showed: {start, message, plan, planError, rows}
    this.input = InputState.new({ placeholder: "docs/plans/<file>.md" });
    this.input.on("change", (_e, cx) => cx.notify());
    // Enter is ignored at first, so the palette's own Enter does not start anything.
    this.input.on("submit", () => { if (Date.now() - this.opened >= ENTER_GUARD_MS) this.pick(this.sel); });
    this.input.focus();
    if (checking()) return;
    cx.spawn(async (cx) => {
      await this.probeAll();
      cx.notify();
    });
  }

  // Which projects cover the agent's folder, by real path.
  async probeAll() {
    const a = (agents() ?? []).find((x) => x.address === this.terminal);
    const who = a ? agentName(a, spaces() ?? []) : this.terminal || "this agent";
    if (window()?.platform === "windows") { this.problem = WINDOWS; return; }
    if (this.terminal.includes("/")) { this.problem = `Can't hand off ${who}: it runs on another machine, and hand-offs start only on this one.`; return; }
    if (!a || !TERMINAL_ID.test(this.terminal)) { this.problem = `Can't hand off ${who}: it has closed. Nothing started.`; return; }
    const homeDir = home();
    const records = listedProjects(shared(KEY));
    const cwd = (panes() ?? []).find((x) => x.terminal === this.terminal)?.cwd ?? null;
    const [mine, ...theirs] = await probeMany([cwd, ...records.map((r) => expandHome(r.folder, homeDir))]);
    if (mine.timeout) { this.problem = `Can't hand off ${who}: checking its folder timed out. Nothing started; try again.`; return; }
    if (!mine.probe) { this.problem = `Can't hand off ${who}: it is working in ${clip(cwd ?? "an unknown folder", 200)}, which is not a project folder or another checkout of its repo. Nothing started.`; return; }
    this.cover = covering(records, mine.probe, theirs.map((x) => x.probe ?? null));
  }

  // Runs the hand-off for row `i` with exactly what the last frame showed.
  pick(i) {
    const s = this.shown;
    const r = s?.rows?.[i];
    if (!r || s.planError) return;
    const plan = s.plan ? `:${s.plan}` : "";
    run(`astrolabe-projects.handoff:${this.terminal}:${r.grant}:${handoffCheck(s.start, s.message)}:${r.name}:${shownField(r)}${plan}`, {});
    closeOverlay(props()?.overlay);
  }

  renderHandoff(t) {
    const a = (agents() ?? []).find((x) => x.address === this.terminal);
    const who = a ? agentName(a, spaces() ?? []) : this.terminal || "this agent";
    const line = (text, color, size = TEXT.meta) => div().text_size(size).text_color(color).child(text);
    const head = line(`Hand ${who} to another agent`, t.foreground, TEXT.body);
    const frame = (...kids) =>
      v_flex()
        .id("handoff")
        .size_full()
        .min_h(0)
        .p(18)
        .gap(10)
        .bg(t.popover)
        .on_key_down((e, cx) => {
          const k = e.key;
          if (k === "escape") return closeOverlay(props()?.overlay);
          const n = this.shown?.rows?.length ?? 0;
          if (k === "down" && n) this.sel = Math.min(this.sel + 1, n - 1);
          else if (k === "up") this.sel = Math.max(this.sel - 1, 0);
          else return;
          cx.stop_propagation();
          cx.notify();
        })
        .children([head, ...kids]);
    this.shown = null;
    if (this.problem) return frame(div().id("handoff-problem").text_size(TEXT.meta).text_color(t.blocked).child(this.problem));
    if (!this.cover) return frame(line("Checking folders…", t.dim));
    const { start, projects } = this.cover;
    if (!projects.length) {
      return frame(div().id("handoff-none").text_size(TEXT.meta).text_color(t.blocked).child(`No project includes ${clip(start, 200)}. To hand off here, add an entry to ${clip(`${appHome().replace(/[\\/]+$/, "")}/${DIR}/${FILE}`, 200)} whose "folder" is ${clip(start, 200)}, then pick Hand again.`));
    }
    const labels = (terminals() ?? []).find((x) => x.address === this.terminal)?.labels ?? {};
    const plan = planPath(this.input.value());
    const message = handoffMessage({ app: a?.app, task: labels.task, topic: labels.topic, plan: plan.path });
    this.sel = Math.min(this.sel, projects.length - 1);
    this.shown = { start, message, plan: plan.path, planError: plan.error ?? null, rows: projects };
    const rows = projects.map((p, i) => {
      const model = p.model ? ` · ${clip(p.model, 40)}` : "";
      return v_flex()
        .id(`handoff-row-${i}`)
        .px(10)
        .py(6)
        .rounded(RADIUS.card)
        .cursor_pointer()
        .when(i === this.sel, (el) => el.bg(t.selected))
        .hover(lift(t)).active(sink)
        .on_click(() => this.pick(i))
        .child(line(`Start ${HARNESSES[p.harness].label} in ${clip(p.name, 40)} · ${modeWords(p)}${model}`, t.foreground))
        .child(line(`in ${clip(start, 200)}`, t.dim, TEXT.meta));
    });
    // The message comes first, so it is always whole on screen; the project rows scroll.
    return frame(
      line("The new agent is told:", t.foreground),
      div().id("handoff-message").text_size(TEXT.meta).text_color(t.muted).child(message),
      line("Plan file", t.foreground),
      Input.new(this.input).h(30).text_size(TEXT.meta),
      line(plan.error ?? `Path inside ${clip(start, 200)}, for example docs/plans/<file>.md (optional)`, plan.error ? t.blocked : t.dim, TEXT.meta),
      v_flex().id("handoff-rows").flex_1().min_h(0).overflow_y_scroll().gap(2).children(rows),
      line(`${who} keeps running in the same folder, so both agents can change the same files. Close ${who} once the new agent has read its task.`, t.dim, TEXT.meta),
    );
  }

  // ---- the first-open view (a layout block) ----

  // A project by name from this process's own read of the file, never from shared state.
  openNamed(name) {
    const p = this.parsed?.projects.find((x) => x.openable && x.name === name);
    if (!p) return notify({ title: "Projects", body: `Can't open ${clip(name, 64)}: no project of that name in projects.json.`, level: "error" });
    this.open(p);
  }

  // A click on a project: its space, or a new one there (a shell; nothing starts).
  open(p) {
    if (!p.openable) return;
    const homeDir = home();
    const there = (spaces() ?? []).find((s) => belongs(s, p, panes() ?? [], homeDir));
    if (there) run("space.select", { id: there.id });
    else run("space.new", { name: p.name, folder: p.machine === null ? expandHome(p.folder, homeDir) : p.folder, ...(p.machine ? { machine: p.machine } : {}) });
    selectMain();
  }

  // "Other…": pick a folder, add it to the file (edited as written, compare-and-swap), open it.
  async other() {
    if (this.adding) return;
    this.adding = true;
    try {
      const folder = await pickFolder({ prompt: "Add a project folder" });
      if (!folder) return;
      const homeDir = home();
      const data = shared(KEY);
      // The file's path is the app home's, never shared state's: any mod can write that.
      const path = `${appHome().replace(/[\\/]+$/, "")}/${DIR}/${FILE}`;
      const listed = (data?.projects ?? []).find((p) => p.openable && p.machine === null && expandHome(p.folder, homeDir) === expandHome(folder, homeDir));
      if (listed) return this.open(listed);
      for (let attempt = 0; attempt < 2; attempt++) {
        const text = await readTextFile(path);
        const r = append(text, folder, homeDir);
        if (r.error) return notify({ title: "Projects", body: r.error, level: "error" });
        try {
          await writeTextFile(path, r.text, text);
        } catch (e) {
          if (attempt === 0 && /changed/i.test(String(e?.message ?? e))) continue;
          return notify({ title: "Projects", body: attempt ? `projects.json changed while adding ${r.name}. Try again.` : `Can't add ${r.name}: ${String(e?.message ?? e)}`, level: "error" });
        }
        notify({ title: "Projects", body: text == null ? `projects.json was missing; it now lists only ${r.name}.` : `Added ${r.name} to projects.json. Edit it to set harness, model or mode.` });
        run("space.new", { name: r.name, folder: expandHome(folder, homeDir) });
        selectMain();
        return;
      }
    } finally {
      this.adding = false;
    }
  }

  // The last session's Reopen: its space, or a new one in its folder (a shell; nothing starts).
  reopen(shown) {
    // Shared state is any mod's to write: only a record that passes the file's checks opens.
    const last = parseLast(JSON.stringify(shown ?? null));
    if (!last?.folder) return;
    this.open({ openable: true, machine: null, folder: last.folder, name: last.name });
  }

  // Removes at once: Undo, on the toast for 8 s, puts the entry back where it was. The entry is
  // kept here, not in shared state, so what goes back is what was taken out.
  async removeNamed(name) {
    const res = await this.rewrite((text) => remove(text, name, this.order));
    if (res.error) return this.unsaved(`${name} wasn't removed`, res, `remove:${name}`);
    this.removed.set(name, res);
    this.order = res.order;
    notify({ title: `Removed ${name}`, body: "Click to put it back in the list.", level: "success", timeout: UNDO_MS, verb: "Undo", action: { name: `astrolabe-projects.restore:${name}` } });
  }

  async restoreNamed(name) {
    const was = this.removed.get(name);
    if (!was) return;
    const res = await this.rewrite((text) => restore(text, was));
    if (res.error) return this.unsaved(`${name} wasn't put back`, res, `restore:${name}`);
    this.removed.delete(name);
  }

  // Writes what `change(text)` makes of projects.json. writeTextFile replaces an existing file only
  // when given the text it read (compare-and-swap); one retry when the file changed in between.
  // The folder watcher reloads the list. → what `change` gave, or {error}; `again`: a retry can work.
  async rewrite(change) {
    for (let attempt = 0; ; attempt++) {
      let text;
      try { text = await readTextFile(this.path); } catch (e) { return { error: `Can't read projects.json: ${clip(String(e?.message ?? e), 160)}.`, again: true }; }
      const res = change(text);
      if (res.error) return res;
      try {
        await writeTextFile(this.path, res.text, text);
        return res;
      } catch (e) {
        const changed = /changed/i.test(String(e?.message ?? e));
        if (attempt === 0 && changed) continue;
        return { error: changed ? "projects.json keeps changing." : `Can't write projects.json: ${clip(String(e?.message ?? e), 160)}.`, again: true };
      }
    }
  }

  // `again`: false when the same try would fail the same way. A failure stays until it is dismissed or tried again.
  unsaved(title, { error, again }, command) {
    notify({ title, body: again ? `${error} Click to try again.` : error, level: "error", ...(again ? { timeout: STAYS_MS, verb: "Try again", action: { name: `astrolabe-projects.${command}` } } : {}) });
  }

  render(_props, cx) {
    const t = theme();
    if (this.role === "background") return div();
    // The hand-off dialog fills its overlay, so rising would bare a strip: it only fades in.
    if (this.role === "handoff") return fade(this.renderHandoff(t), this.risen);
    if (this.role === "project-menu") return this.renderProjectMenu(t);
    return this.renderHome(t);
  }

  renderProjectMenu(t) {
    const name = String(props()?.name ?? "");
    const row = (id, label, danger, action) => div()
      .id(id)
      .w_full()
      .px(10)
      .py(6)
      .rounded(RADIUS.control)
      .cursor_pointer()
      .text_size(TEXT.body)
      .text_color(danger ? t.blocked : t.foreground)
      .hover(lift(t)).active(sink)
      .on_click(() => {
        closeOverlay(props()?.overlay);
        if (name) action();
      })
      .child(label);
    return v_flex()
      .size_full()
      .p(6)
      .gap(2)
      .bg(t.surface)
      .rounded(RADIUS.card)
      .border_1()
      .border_color(t.border)
      .child(row("proj-menu-open", `Open ${name}`, false, () => run(`astrolabe-projects.open:${name}`, {})))
      .child(row("proj-menu-remove", "Remove from list", true, () => run(`astrolabe-projects.remove:${name}`, {})));
  }

  // ---- the home view (Linear CAM-2799): the day's top line, then one card per project ----

  // FORK(astrolabe-home): homelook.js draws; here is what its clicks do, the same as the cards'.
  renderLook(t, { list, now, ag, stats, pending, usage, last, message }) {
    const view = globalThis.window.viewport_size?.() ?? { width: 1280, height: 820 };
    const side = besideWidth(layout());
    const cardsIn = list.map((c) => {
      const p = c.project;
      return { ...c, project: { ...p, shownName: clip(p.name, 40), reason: clip(p.reason, 160) }, where: p.machine ? clip(p.machine, 64) : clip(p.shownFolder ?? p.folder ?? "", 120), ago: c.last ? `last session ${finishedWords(c.last.at, now)}` : "" };
    });
    const since = new Map(ag.map((a) => [a.address, Number(a.since)]));
    const go = (c) => { if (!c) return; run(c.command, c.args ?? {}); run("astrolabe-projects.main", {}); };
    return homeLook(t, {
      width: view.width - side, height: view.height - 46, list: cardsIn, now, stats, usage, message,
      pending: Number.isFinite(pending) ? Math.floor(pending) : 0,
      runs: runsOf(shared(DAY_KEY), now), steps: shared("astrolabe.steps"), colors: shared("space.colors"),
      waits: (address) => (since.get(address) > 0 ? span(now - since.get(address)) : ""),
      last: last?.name && last.folder && !list.some((c) => c.last) ? { name: clip(last.name, 40), program: clip(last.program, 40), ago: finishedWords(last.at, now), folder: clip(last.folder, 200) } : null,
      hovered: this.hovered, onHover: (position, on, cx) => { if (on) this.hovered = position; else if (this.hovered === position) this.hovered = null; cx.notify(); },
      act: {
        // One project that can start an agent: start it there. More: the palette lists each one.
        start: () => {
          const fresh = list.flatMap((c) => c.actions.filter((a) => a.id === "new" && a.run));
          if (fresh.length === 1) go(fresh[0].run); else run("app.palette");
        },
        go, needs: () => run("astrolabe-asks.show", {}), other: () => void this.other(), reopen: () => this.reopen(last), openProject: (name) => openFromFile(name),
        action: (c, a) => { if (a.id === "resume") return this.reopen(c.last); if (a.run) return go(a.run); openFromFile(c.project.name); },
      },
    });
  }

  renderHome(t) {
    const data = shared(KEY);
    const projects = Array.isArray(data?.projects) ? data.projects : [];
    const last = parseLast(JSON.stringify(shared(LAST) ?? null));
    const now = Date.now();
    const line = (text, color, size = TEXT.meta) => div().text_size(size).text_color(color).truncate().child(text);
    const mono = "JetBrains Mono";
    // First run (no project yet) keeps the full poster; after that the brand is a 96 px band.
    const poster = projects.length === 0;
    const ledger = shared(LEDGER_KEY);
    const ag = agents() ?? [];
    const all = terminals() ?? [];
    const top = stats(ag, spentToday(ledger, now), pace(all, now)?.pct ?? null);
    const pending = shared("astrolabe.state")?.pendingCount;
    const homeDir = home();
    const list = cards({
      projects, spaces: spaces() ?? [], agents: ag, panes: panes() ?? [], chats: shared("astrolabe.sessions"), terminals: all,
      homeDir, now, spendOf: (address) => sessionToday(ledger, address, now), last,
    });
    // FORK(astrolabe-home): a theme that names the look's colors gets the dial and the sky.
    if (look(t)) return this.renderLook(t, { list, now, ag, stats: top, pending, usage: pace(all, now)?.pct ?? null, last, message: data?.message ? clip(data.message, 400) : "" });
    // Gold and filled when it is the row's one action (Review); else a plain text link.
    const button = (id, label, onClick, gold = false) =>
      div().id(id).flex_none().h(26).flex().items_center().rounded(RADIUS.control).text_size(TEXT.meta)
        .when(gold, (el) => el.px(12).bg(t.accent).text_color(t.accent_foreground).font_weight(600).hover(dim).active(dimMore))
        .when(!gold, (el) => el.text_color(t.muted).hover(brighten(t)).active(dimMore))
        .cursor_pointer()
        .on_click((_e, cx) => { cx.stop_propagation(); onClick(); })
        .child(label);
    // A row or button that goes somewhere also lets go of the home view, so the tabs show.
    const go = (c) => { if (!c) return; run(c.command, c.args ?? {}); run("astrolabe-projects.main", {}); };
    // The sidebar's status marks: a spinner while working, a dot when done, a ring when idle, gold when it needs you.
    const mark = (status) => {
      if (status === "working") return svg("mods/workspace-chrome/spinner.svg").id("working").size(12).mx(1).flex_none().text_color(t.working ?? t.dim).spin(900);
      if (status === "idle") return div().size(7).mx(3).flex_none().rounded(RADIUS.pill).border(1.5).border_color(t.idle ?? t.dim);
      return div().size(7).mx(3).flex_none().rounded(RADIUS.pill).bg(status === "blocked" ? t.blocked : t[status] ?? t.dim);
    };
    const row = (cardId, r) =>
      h_flex().id(`${cardId}-${r.key}`).h(30).px(8).gap(9).items_center().rounded(RADIUS.control).min_w(0)
        .when(r.needs, (el) => el.bg(t.raised))
        .when(Boolean(r.click), (el) => el.cursor_pointer().hover(lift(t)).active(sink).on_click(() => go(r.click)))
        .child(mark(r.status))
        .child(div().flex_1().min_w(0).truncate().text_size(TEXT.body).text_color(t.foreground).child(r.why ? `${r.name} · ${r.why}` : r.name))
        .when(r.needs && Boolean(r.click), (el) => el.child(button(`${cardId}-${r.key}-review`, "Review", () => go(r.click), true)))
        .when(!r.needs && Boolean(r.meta), (el) => el.child(div().flex_none().text_size(TEXT.meta).text_color(t.dim).child(r.meta)));
    const card = (c) => {
      const p = c.project;
      const id = `home-card-${p.position}`;
      const where = p.machine ? clip(p.machine, 64) : clip(p.shownFolder ?? p.folder ?? "", 120);
      const problem = !p.openable ? (p.exists === false ? "Folder not found" : clip(p.reason, 160)) : "";
      const act = (a) => () => {
        if (a.id === "resume") return this.reopen(c.last);
        if (a.run) return go(a.run);
        openFromFile(p.name);
      };
      return v_flex().id(id).min_w(0).p(12).gap(2).rounded(RADIUS.card).bg(t.surface).border_1().border_color(t.border)
        .child(
          h_flex().id(`${id}-head`).gap(9).px(8).pb(8).items_center().min_w(0)
            .when(p.openable, (el) => el.cursor_pointer().on_click(() => openFromFile(p.name)))
            .child(div().size(9).rounded(RADIUS.mark).flex_none().bg(t[dotOf(p.position)] ?? t.accent))
            .child(div().flex_none().text_size(TEXT.body).font_weight(600).text_color(t.foreground).child(clip(p.name, 40)))
            .child(div().flex_1())
            .child(div().min_w(0).truncate().text_size(TEXT.meta).text_color(problem ? t.blocked : t.dim).child(problem || where)),
        )
        .children(c.rows.map((r) => row(id, r)))
        .when(c.more > 0, (el) => el.child(line(`+${c.more} more`, t.dim).px(8).py(4)))
        .when(Boolean(c.last), (el) => el.child(line(`Last session ${finishedWords(c.last.at, now)}`, t.dim, TEXT.body).px(8).py(6)))
        .when(c.rows.length === 0 && !c.last && !problem, (el) => el.child(line("Nothing running here.", t.dim, TEXT.body).px(8).py(6)))
        .when(c.actions.length > 0 && p.openable, (el) =>
          el.child(h_flex().id(`${id}-actions`).mt(8).pt(6).px(8).gap(18).border_t_1().border_color(t.border).flex_wrap()
            .children(c.actions.map((a) => button(`${id}-${a.id}`, a.label, act(a))))));
    };
    // A plain link under the cards, not a dashed placeholder card.
    // With no project listed it is the view's one action, so it reads at the body size in the text color.
    const other = div().id("home-other").self_start().px(4).text_size(poster ? TEXT.body : TEXT.meta).text_color(poster ? t.foreground : t.muted).cursor_pointer()
      .hover(brighten(t)).active(dimMore)
      .on_click(() => void this.other())
      .child("Open another folder…");
    const cells = list.map(card);
    const grid = [];
    for (let i = 0; i < cells.length; i += 2) {
      const pair = cells.slice(i, i + 2).map((c) => c.flex_1().flex_basis(0));
      while (pair.length < 2) pair.push(div().flex_1().flex_basis(0));
      grid.push(h_flex().id(`home-row-${i / 2}`).gap(16).items_start().children(pair));
    }
    // The sky: a night sky (a dusk on a light sheet) behind the top of the view, fading into the
    // sheet with no edge, a few faint stars, and the mascot asleep in its helmet at the right.
    const art = (lines, color, bold, h) =>
      v_flex().absolute().top(0).left(0).children(lines.map((l) => div().h(h).whitespace_nowrap().text_color(color).when(bold, (el) => el.font_weight(700)).child(l || " ")));
    const mascot = (rowH, size, width) => div()
      .id("first-open-mascot")
      .relative()
      .flex_none()
      .w(width)
      .h(5 * rowH)
      .opacity(0.75)
      .font_family(mono)
      .text_size(size)
      .line_height(`${rowH}px`)
      .child(art(MASCOT.body, t.accent, true, rowH))
      .child(art(MASCOT.snore, t.muted, false, rowH))
      .child(art(MASCOT.helmet, t.muted, false, rowH));
    const bandH = poster ? 360 : 230;
    const band = div()
      .id("first-open-band")
      .absolute()
      .top(0)
      .left(0)
      .w_full()
      .h(bandH)
      .overflow_hidden()
      // Each step in whole pixels, one over the next, so no seam shows between them.
      // `window` here is herdr's `window()` import; the painter is the global one.
      .children(skySteps(t.canvas).map(([at, h, from, to], i) => div().id(`sky-${i}`).absolute().left(0).top(Math.floor(at * bandH / 100)).w_full().h(Math.ceil(h * bandH / 100) + 1)
        .child(globalThis.window.paint_path(RECT(), Background.linear_gradient(180, from, to)).size_full())))
      .children(STARS.map(([x, y, size, o], i) => div().id(`star-${i}`).absolute().left(`${x}%`).top(`${y * 0.35}%`).size(Math.min(size, 2)).rounded(RADIUS.pill).bg(t.foreground).opacity(o * 0.5)));
    const n = Number.isFinite(pending) && pending > 0 ? Math.min(Math.floor(pending), 999) : 0;
    const stat = (id, text) => div().id(id).flex_none().child(text);
    const sep = () => div().flex_none().child("·");
    // The top: what needs you, the counts under it, and the mascot on the sky at the right.
    const head = h_flex().id("home-top").gap(16).items_start().min_w(0)
      .child(v_flex().flex_1().min_w(0).gap(4)
        .child(div().id("home-needs").min_w(0).truncate().text_size(TEXT.title).font_weight(600).text_color(t.foreground).child(needsWords(n)))
        .child(h_flex().gap(6).min_w(0).text_size(TEXT.meta).text_color(t.dim)
          .child(stat("home-agents", top.agents))
          .when(top.spend !== null, (el) => el.child(sep()).child(stat("home-spend", `${top.spend} today`)))
          .when(top.limit !== null, (el) => el.child(sep()).child(stat("home-limit", `${top.limit} of limit`)))))
      .child(poster ? mascot(26, TEXT.title, 16 * 12.1) : mascot(13, TEXT.meta, 16 * 7.4));
    // The last session row stays at the foot only when no card shows it.
    const lastRow = last?.name && !list.some((c) => c.last)
      ? (() => {
          const m = markOf(last.key, last.program || last.name);
          return h_flex()
            .id("first-open-last")
            .p(16)
            .gap(8)
            .items_center()
            .rounded(RADIUS.card)
            .border_1()
            .border_color(t.border)
            .child(div().size(18).rounded(RADIUS.control).flex_none().flex().items_center().justify_center().bg(m.color ? t[m.color] ?? t.raised : t.raised).text_color(m.color ? t.accent_foreground : t.foreground).text_size(TEXT.meta).font_weight(700).child(m.letter))
            .child(div().flex_none().font_weight(600).text_color(t.foreground).child(clip(last.name, 40)))
            .child(div().min_w(0).truncate().text_color(t.dim).child([clip(last.program, 40), finishedWords(last.at, now)].filter(Boolean).join(" · ")))
            .child(div().flex_1())
            .when(Boolean(last.folder), (el) =>
              el.child(div().id("first-open-reopen").flex_none().cursor_pointer().text_color(t.accent).hover(brighten(t)).active(dimMore).tooltip(`Opens a shell in ${clip(last.folder, 200)}`).on_click(() => this.reopen(last)).child("Reopen")),
            );
        })()
      : null;
    return v_flex()
      .id("first-open")
      .relative()
      .size_full()
      .min_h(0)
      .bg(t.canvas)
      .text_size(TEXT.body)
      .child(band)
      .child(
        v_flex()
          .id("first-open-body")
          .flex_1()
          .min_h(0)
          .px(48)
          .pt(poster ? 120 : 40)
          .pb(24)
          .gap(20)
          .overflow_y_scrollbar()
          .child(head)
          .child(
            v_flex()
              .gap(8)
              .child(div().id("first-open-heading").text_size(TEXT.meta).font_weight(500).text_color(t.dim).child("Projects"))
              .when(Boolean(data?.message), (el) => el.child(div().id("first-open-message").text_size(TEXT.meta).text_color(t.blocked).child(clip(data.message, 400))))
              .child(v_flex().gap(16).children(grid))
              .child(other.mt(10)),
          )
          .child(div().flex_1())
          .when(Boolean(lastRow), (el) => el.child(lastRow)),
      );
  }
}

// FORK(astrolabe-home): how much of the window's width the layout gives to what sits beside the
// home view: the sidebar, the asks panel and the margins, each only while shown.
function besideWidth(node) {
  if (!node || typeof node !== "object" || node.hidden) return 0;
  if (node.id === "sidebar") return Number(node.size?.px) || 268;
  if (node.id === "asks-dock") return Number(node.size?.px) || 360;
  if (node.id === "sheet-left-margin" || node.id === "sheet-right-margin") return Number(node.size?.px) || 0;
  return (Array.isArray(node.children) ? node.children : []).reduce((sum, c) => sum + besideWidth(c), 0);
}

const RECT = () => PathBuilder.fill().move_to("0%", "0%").line_to("100%", "0%").line_to("100%", "100%").line_to("0%", "100%").close().build();

// ---- hand-off helpers ----

const WINDOWS = "Hand-offs need /bin/sh to check folders, so they are off on Windows.";
const TERMINAL_ID = /^[A-Za-z0-9_-]{1,64}$/;
// The dialog ignores Enter this long after it opens.
const ENTER_GUARD_MS = 300;
// Folder probes running at once (as move-pane).
const PROBES_AT_ONCE = 6;
// Projects the dialog considers (the file's own limit).
const MAX_PROJECTS = 50;

// The startable local projects in shared state whose shown fields still match their
// grant digest (the palette's checks): display only, the background copy re-checks
// against its own parse of the file.
function listedProjects(data) {
  const out = [];
  for (const p of (Array.isArray(data?.projects) ? data.projects : []).slice(0, MAX_PROJECTS)) {
    if (p?.startable !== true || p.machine != null || typeof p.name !== "string" || !/^[A-Za-z0-9._ -]{1,40}$/.test(p.name)) continue;
    if (typeof p.harness !== "string" || !Object.hasOwn(HARNESSES, p.harness) || typeof p.folder !== "string") continue;
    if (typeof p.grant !== "string" || grant(p) !== p.grant) continue;
    try { startArgv(p); } catch { continue; }
    out.push(p);
  }
  return out;
}

// A project's mode in words (pi: no permission control).
function modeWords(p) {
  const h = HARNESSES[p.harness];
  return h.fallback ? h.modes[p.mode] : h.unrestricted;
}

// probeFolder for each folder, a few at a time, in order.
async function probeMany(folders) {
  const out = new Array(folders.length);
  let next = 0;
  const worker = async () => { for (let i; (i = next++) < folders.length; ) out[i] = await probeFolder(folders[i]); };
  await Promise.all(Array.from({ length: Math.min(PROBES_AT_ONCE, folders.length) }, worker));
  return out;
}

// An agent as the palette names it: its pane's name, else its tab's name when it is
// alone in the tab, else its title; one line, at most 40 characters.
function agentName(a, sp) {
  const tab = sp.flatMap((s) => s.tabs ?? []).find((t) => t.id === a.tab);
  const alone = (Number(tab?.panes) || 1) === 1;
  return clip(a.pane_name, 40) || (alone && clip(a.tab_name, 40)) || clip(a.title, 40) || a.address;
}

// The folder probe for an absolute folder: {probe} (null when it isn't a readable
// folder), or {timeout: true} when it could not be answered.
async function probeFolder(folder) {
  if (typeof folder !== "string" || !folder.startsWith("/")) return { probe: null };
  try {
    const r = await exec("/bin/sh", ["-c", FOLDER_PROBE, "sh", folder], { timeout: PROBE_MS });
    if (r.code === 3) return { probe: null };
    if (r.code !== 0) return { timeout: true };
    return { probe: probeOf(r.stdout) };
  } catch {
    return { timeout: true };
  }
}

// Whether `plan` (already shaped by planPath) is a regular file, not a link, inside `start`.
async function planFound(start, plan) {
  try {
    const r = await exec("/bin/sh", ["-c", PLAN_PROBE, "sh", start, plan], { timeout: PROBE_MS });
    return r.code === 0 && planInside(r.stdout, start);
  } catch {
    return false;
  }
}

// Opens a project by name through the background copy, which reads it from its own parse of the
// file (as the sidebar's row does): never a folder from shared state.
const openFromFile = (name) => run(`astrolabe-projects.open:${name}`, {}); // the open lets go of home

// Shows `main` in the work-main stack, when the astrolabe layout shows first-open.
function selectMain() {
  run("astrolabe-projects.main", {}); // the background copy lets go of the home view
  const stack = astrolabeStack(layout());
  if (stack && stack.active === "first-open") run("layout.select", { stack: STACK, child: "main" });
}

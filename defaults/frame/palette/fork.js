// FORK(palette): the fork's additions to the frame's command palette (the TUI
// fork's palette, cameronsjo/herdr-app#12). main.js reaches each one from a
// line marked FORK(palette); everything else stays upstream's.
//
// - Mod commands: a mod lists its own `<mod>.<command>`s in its mod.json,
//   `"commands": [{ "command": "open-folder.pick", "title": "Open folder…" }]`,
//   and they show in a "Mods" group. A mod lists only commands it owns.
// - Direction chooser: with nothing typed, "Split pane…", "Focus pane…" and
//   "Swap pane…" are one row each; choosing one opens `pick-direction`, where
//   an arrow key (or a click) picks the way. Typing still finds "Split right".
// - Project starts (FORK(astrolabe-projects)): on the astrolabe layout, one
//   "Start <harness> in <project>" row per startable project in a "Projects" group.
// - Agents (FORK(astrolabe-palette), Linear CAM-2384): on the astrolabe layout, a
//   "Sessions" row per agent while typing; "Hand <agent> to another agent…" (the astrolabe-projects
//   dialog), "Move <agent> to its own tab" (move-pane), "Arrange panes side by side" and
//   "Equalize splits" (tab.arrange). With nothing typed, the focused agent's rows are "This agent".
//   Typing also offers "What happened while I was away" (Home). The field
//   reads "Search or run" (`searchWords`). tidy.js arranges and draws all of it there.

import { home, appHome, readTextFile, openOverlay, commands, exec, shared, window as win, agents, spaces, focused, terminals, panes, layout, run } from "herdr";
import * as fs from "fs/promises";

// Commands the palette names once per direction, gathered into one row.
const FAMILIES = [
  { name: "pane.split", group: "Pane", title: "Split pane…", dirs: ["right", "down"] },
  { name: "pane.go", group: "Pane", title: "Focus pane…", dirs: ["left", "right", "up", "down"] },
  { name: "pane.swap", group: "Pane", title: "Swap pane…", dirs: ["left", "right", "up", "down"] },
];

// FORK(astrolabe-projects): one start row per startable project in `data` (shared
// "astrolabe.projects", which the projects mod publishes for display), on the layout
// named astrolabe only (`layoutName`: shared "layout", as layout.clone reads it; upstream's
// palette test gives this file no layout()). Display only: the start
// re-checks the project against the mod's own parse of the file and refuses when
// the grant digest this row carries (harness, model, mode, folder, machine) differs.
// The mode comes before the model and is never cut.
// The mods' own words for each harness and mode (`astrolabe-projects/projects.js`
// HARNESSES; a frame can't import a mod's file, and a test pins the two equal).
export const PROJECT_WORDS = {
  claude: { label: "Claude Code", modes: { manual: "asks first", plan: "plan only", acceptEdits: "accepts edits" } },
  codex: { label: "Codex", modes: { "read-only": "read-only", "workspace-write": "writes as Codex config allows" } },
  pi: { label: "Pi", modes: {}, unrestricted: "no permission control" },
  acp: { label: "ACP (agy)", modes: {}, unrestricted: "chat only" },
};

// `astrolabe-projects/projects.js` grant(): FNV-1a of the grant's 5 fields (a test pins the two equal).
export function projectGrant(p) {
  const s = JSON.stringify([p?.harness ?? null, p?.model ?? null, p?.mode ?? null, p?.folder ?? null, p?.machine ?? null]);
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}

// `astrolabe-projects/projects.js` shownField(): the harness, mode, model and folder this row
// shows, which the start compares exactly (a test pins the two equal). The grant alone can't
// bind them: any mod can write the published list and aim FNV-1a at a real grant.
export const projectShown = (p) => `=${encodeURIComponent(JSON.stringify([p?.harness ?? null, p?.mode ?? null, p?.model ?? null, p?.folder ?? null]))}`;

// FORK(palette-tidy): what tidy.js draws and joins a record's starts by. `key` holds every field
// that decides what starts, so a terminal start and a chat start join only when they agree.
const projectOf = (p, name, meta) => ({
  key: JSON.stringify([name, p.harness ?? null, p.mode ?? null, p.model ?? null, p.folder ?? null, p.machine ?? null]),
  name, folder: text(p.folder, 80), root: p.folder, here: p.machine == null, meta: meta.filter(Boolean).join(" · "),
});

// FORK(astrolabe-session): harnesses and safe Claude Code permission modes that
// support one-step Chat starts via `session.start` (local machine only; never
// bypassPermissions or dontAsk).
const CHAT_HARNESS = { claude: "claude-code", pi: "pi" };
const SAFE_CHAT_MODES = new Set(["default", "manual", "plan", "acceptEdits"]);

export function projectStarts(data, layoutName) {
  if (layoutName !== "astrolabe") return [];
  const out = [];
  for (const p of (Array.isArray(data?.projects) ? data.projects : []).slice(0, 50)) {
    if (p?.startable !== true || typeof p.grant !== "string" || !/^[0-9a-f]{8}$/.test(p.grant)) continue;
    // ACP projects start exclusively via extraChatStartRows (Chat only, never a terminal start).
    if (p.harness === "acp") continue;
    // The words shown come from the same fields as the digest the start checks.
    // Own keys only: an inherited name ("toString", "__proto__") is not a harness or a mode.
    const words = typeof p.harness === "string" && Object.hasOwn(PROJECT_WORDS, p.harness) ? PROJECT_WORDS[p.harness] : null;
    if (!words || projectGrant(p) !== p.grant) continue;
    const modeWords = p.harness === "pi" ? (p.mode == null ? words.unrestricted : null) : typeof p.mode === "string" && Object.hasOwn(words.modes, p.mode) ? words.modes[p.mode] : null;
    if (!modeWords) continue;
    const name = text(p.name, 40);
    if (!name || name !== p.name || name.includes(":")) continue;
    const harness = words.label;
    const mode = modeWords;
    const cut = (v, n) => (v && v.length > n ? `${v.slice(0, n - 1)}…` : v);
    const model = cut(text(p.model, 80), 24);
    // The folder the digest binds, never the record's display copy.
    const folder = text(p.folder, 80);
    const last = folder?.split("/").filter(Boolean).pop();
    const where = folder && last !== name ? ` (${folder})` : "";
    const command = `astrolabe-projects.start:${name}:${p.grant}:${projectShown(p)}`;
    // What tidy.js draws on the row: the fields the digest binds, harness and mode first.
    const project = projectOf(p, name, [harness, mode, model, last !== name ? folder : null]);
    out.push({
      name: command, args: {}, group: "Projects", project,
      title: `Start ${harness} in ${name}${where} · ${mode}${model ? ` · ${model}` : ""}`,
      words: `start project ${name} ${text(p.harness, 20) ?? ""} ${text(p.mode, 40) ?? ""} ${folder ?? ""}`,
      id: `${command}:{}`,
    });
    // FORK(astrolabe-session): one-step Chat start beside the terminal row for
    // local Claude Code and Pi projects with safe permission modes.
    if (p.machine == null && Object.hasOwn(CHAT_HARNESS, p.harness) && typeof p.folder === "string" && p.folder.trim()) {
      const relayHarness = CHAT_HARNESS[p.harness];
      const safeMode = p.harness === "pi" ? p.mode == null : (typeof p.mode === "string" && SAFE_CHAT_MODES.has(p.mode));
      if (safeMode) {
        const args = { harness: relayHarness, folder: p.folder };
        if (typeof p.model === "string" && p.model.trim()) args.model = p.model;
        if (p.harness === "claude") args.permission_mode = p.mode;
        out.push({
          name: "session.start",
          args,
          group: "Projects",
          project,
          title: `Start ${harness} in ${name}${where} (Chat) · ${mode}${model ? ` · ${model}` : ""}`,
          words: `start project chat session ${name} ${text(p.harness, 20) ?? ""} ${relayHarness} ${text(p.mode, 40) ?? ""} ${folder ?? ""}`,
          id: `session.start:${JSON.stringify(args)}`,
        });
      }
    }
  }
  return out;
}

// FORK(astrolabe-palette): rows for the agents, on the astrolabe layout only (Linear
// CAM-2384). Pure: `s` holds the live reads (agents(), spaces(), terminals(),
// focused(), shared "astrolabe.projects", the platform) and whether anything is typed.
// While typing: a "Sessions" row per agent (agent.focus) and its Hand and Move rows
// in "Agent"; with nothing typed, only the focused agent's Hand and Move rows, in
// "This agent". Hand is offered for a local agent, off Windows, when a project can
// start (the dialog decides which projects cover its folder). Move only when its tab
// has more than one pane (move-pane's own rule for a new tab). Arrange and
// Equalize when the focused tab has two or more panes. While typing, an "Actions" row opens the Asks
// panel's recap.
export const MAX_SESSIONS = 50;
export function agentRows(s) {
  if (s?.layoutName !== "astrolabe") return [];
  const focusAt = s.focused?.terminal ?? null;
  // The cap never drops the focused agent: its rows are the untyped list.
  const list = (Array.isArray(s.agents) ? s.agents : []).filter((a, i) => i < MAX_SESSIONS || a?.address === focusAt);
  const tabs = new Map((Array.isArray(s.spaces) ? s.spaces : []).flatMap((sp) => (sp?.tabs ?? []).map((t) => [t.id, t])));
  const labels = new Map((Array.isArray(s.terminals) ? s.terminals : []).map((t) => [t?.address, t?.labels ?? {}]));
  const canHand = s.platform !== "windows" && projectStarts(s.projects, s.layoutName).length > 0;
  const out = [];
  for (const a of list) {
    if (typeof a?.address !== "string" || typeof a.pane !== "string") continue;
    const tab = tabs.get(a.tab);
    const panes = Number(tab?.panes) || 1;
    const name = text(a.pane_name, 40) ?? (panes === 1 ? text(a.tab_name, 40) : null) ?? text(a.title, 40) ?? a.address;
    const mine = a.address === focusAt;
    if (!s.typed && !mine) continue;
    const l = labels.get(a.address) ?? {};
    if (s.typed) {
      const args = { terminal: a.address };
      out.push({
        name: "agent.focus", args, group: "Sessions", title: name,
        agent: { program: a.program ?? null, status: a.status ?? null, space: a.space ?? null, meta: text(a.space_name, 40) ?? "" },
        words: `${text(a.program?.name, 40) ?? ""} ${text(a.title, 120) ?? ""} ${text(l.task, 200) ?? ""} ${text(l.topic, 200) ?? ""} ${text(a.tab_name, 40) ?? ""} ${a.status ?? ""}`,
        id: `agent.focus:${JSON.stringify(args)}`,
      });
    }
    const group = s.typed ? "Agent" : "This agent";
    // A local agent: an address on another machine is `<machine>/<id>`.
    if (canHand && !a.address.includes("/")) {
      out.push({ name: "fork.handoff", args: {}, group, title: `Hand ${name} to another agent…`, words: "handoff hand off another agent new session", fork: "handoff", terminal: a.address, id: `fork.handoff:${a.address}` });
    }
    if (panes > 1) {
      out.push({ name: "fork.move", args: {}, group, title: `Move ${name} to its own tab`, words: "move own tab new tab", fork: "move", pane: a.pane, terminal: a.address, id: `fork.move:${a.address}` });
    }
  }
  // The recap: Home lists what finished meanwhile.
  if (s.typed) out.push({ name: "astrolabe-asks.show", args: {}, group: "Actions", title: "What happened while I was away", words: "recap since you left away missed summary asks", id: "astrolabe-asks.show:recap" });
  const here = tabs.get(s.focused?.tab);
  if ((Number(here?.panes) || 0) >= 2) {
    for (const [how, title, words] of [
      ["side-by-side", "Arrange panes side by side", "arrange layout columns even equal"],
      ["equal", "Equalize splits", "even equal panes same size balance resize layout"],
    ]) out.push({ name: "tab.arrange", args: { how }, group: "Pane", title, words, id: `tab.arrange:${JSON.stringify({ how })}` });
  }
  return out;
}

// FORK(astrolabe-palette): on the astrolabe layout the field reads "Search or run"; off it
// stays upstream's (null).
export const searchWords = (layoutName) => (layoutName === "astrolabe" ? "Search or run" : null);
export const liveSearchWords = () => searchWords(shared("layout"));

// FORK(astrolabe-session): one-motion palette entry to flip the active pane between
// Chat (`astrolabe-session`) and its backing Terminal when the active pane is an
// `astrolabe-session` pane or a terminal carrying an `astrolabe.session` label. Relay
// `state.json` can't name one: its sessions carry no herdr pane or terminal id (astrolabe
// AGENTS.md, astrolabe/tests/fixtures/state-sessions.json), so the palette doesn't read it.
const SESSION_ID = /^[A-Za-z0-9_-]{1,64}$/;

function validSessionId(v) {
  if (typeof v !== "string") return null;
  const s = v.trim();
  return SESSION_ID.test(s) ? s : null;
}

export function sessionFlipRow(s) {
  const paneId = typeof s?.focused?.pane === "string" && s.focused.pane ? s.focused.pane : null;
  if (!paneId) return null;
  const paneObj = (Array.isArray(s?.panes) ? s.panes : []).find((p) => p?.pane === paneId);
  if (!paneObj) return null;
  const isSession = paneObj.mod === "astrolabe-session";
  if (isSession) {
    const backingTerm = typeof paneObj.props?.terminal === "string" && paneObj.props.terminal.trim()
      ? paneObj.props.terminal.trim()
      : null;
    if (!backingTerm) return null;
    const args = { pane: paneId };
    return {
      name: "session.flip",
      args,
      group: "Pane",
      title: "Flip pane between Chat and Terminal",
      words: "chat terminal session flip astrolabe",
      id: `session.flip:${JSON.stringify(args)}`,
    };
  }
  const termAddr = s?.focused?.terminal ?? paneObj?.terminal ?? null;
  const term = termAddr ? (Array.isArray(s?.terminals) ? s.terminals : []).find((t) => t?.address === termAddr) : null;
  const labelSession = validSessionId(term?.labels?.["astrolabe.session"]);
  if (labelSession) {
    const args = { pane: paneId };
    return {
      name: "session.flip",
      args,
      group: "Pane",
      title: "Flip pane between Chat and Terminal",
      words: "chat terminal session flip astrolabe",
      id: `session.flip:${JSON.stringify(args)}`,
    };
  }
  return null;
}

function liveSessionFlipRow() {
  if (shared("layout") !== "astrolabe") return [];
  const row = sessionFlipRow({
    focused: focused(),
    panes: typeof panes === "function" ? panes() : [],
    terminals: terminals(),
  });
  return row ? [row] : [];
}

// The live reads agentRows needs, made only on the astrolabe layout: upstream's
// palette test runs this file with none of these functions.
function liveAgentRows(typed) {
  const layoutName = shared("layout");
  if (layoutName !== "astrolabe") return [];
  // Labels feed only the typed Sessions rows, so an untyped palette never reads (or redraws on) terminals.
  return agentRows({ layoutName, typed, agents: agents(), spaces: spaces(), terminals: typed ? terminals() : [], focused: focused(), projects: shared("astrolabe.projects"), platform: win()?.platform });
}

// Every mod's listed commands, read on each palette open (`load`). Module state on
// purpose: shared by every open, so a later open starts from the last read.
let listed = [];
// Bumped by each load: only the newest one may set `listed`.
let loads = 0;

// Where pick-direction leaves the direction row it ran ({id, family, at}), for Recent.
export const PICKED = "fork.palette.picked";

// One line, control and format characters dropped, cut to `max` code points.
export const text = (v, max) => {
  if (typeof v !== "string") return null;
  const s = v.replace(/[\p{Cc}\p{Cf}\u2028\u2029]+/gu, " ").trim();
  return s ? Array.from(s).slice(0, max).join("") : null;
};

// Names a mod folder can't take for its commands: the app's own command
// namespaces (`app.`, `pane.`, ...) and the aliases keys.json accepts.
function appSpaces() {
  return new Set(["project", "context", ...commands().map((c) => c.name.split(".")[0])]);
}

// A mod folder whose commands the palette may list.
export const listable = (name, taken) => /^[\w-]+$/.test(name) && !taken.has(name);

// The commands one mod.json lists: only `<that mod>.<command>`, plain names of
// at most 80 characters (a longer one is refused, never cut to another name).
export function commandsOf(mod, manifest) {
  const list = Array.isArray(manifest?.commands) ? manifest.commands : [];
  const out = [];
  for (const c of list.slice(0, 20)) {
    const command = c?.command;
    if (typeof command !== "string" || command.length > 80 || !command.startsWith(`${mod}.`) || !/^[\w-]+$/.test(command.slice(mod.length + 1))) continue;
    if (out.some((o) => o.name === command)) continue;
    out.push({ name: command, args: {}, group: "Mods", title: text(c.title, 60) ?? command, words: `${mod} ${text(c.words, 120) ?? ""}`, id: `${command}:{}` });
  }
  return out;
}

// The folder's entries, and whether `fs` could read the directory directly.
// Mods may read only under the home/app folder, so an app home set elsewhere
// (HERDR_APP_HOME) is listed by `ls`, or `dir` on Windows, and read via `readTextFile`.
async function folders(dir) {
  try {
    return { entries: await fs.readdir(dir), direct: typeof fs.readFile === "function" };
  } catch (e) {
    if (win()?.platform !== "windows") {
      const out = await exec("ls", ["-1A", "--", dir]);
      if (out.code === 0) return { entries: out.stdout.split("\n"), direct: false };
    } else if (!/[&|<>^%!"()]/.test(dir)) {
      // cmd parses its line again: a path with its special characters isn't listed.
      const out = await exec("cmd", ["/d", "/c", "dir", "/b", "/ad", dir.replace(/\//g, "\\")]);
      if (out.code === 0) return { entries: out.stdout.split(/\r?\n/), direct: false };
    }
    throw e;
  }
}

// Reads every mod's mod.json under the app home; `done()` once there. A load
// that an open after it overtook changes nothing.
export async function load(done) {
  const mine = ++loads;
  try {
    const root = `${appHome().replace(/[\\/]+$/, "")}/mods`;
    const taken = appSpaces();
    const { entries, direct } = await folders(root);
    const names = entries.filter((n) => listable(n, taken)).sort().slice(0, 200);
    const found = [];
    for (const mod of names) {
      const path = `${root}/${mod}/mod.json`;
      const raw = direct
        ? await fs.readFile(path, "utf8").catch(() => null)
        : await readTextFile(path).catch(() => null);
      if (!raw || raw.length > 65536) continue;
      try { found.push(...commandsOf(mod, JSON.parse(raw))); } catch {}
    }
    if (mine !== loads) return;
    listed = found;
  } catch {
    if (mine !== loads) return;
    listed = [];
  }
  done();
}

// `recent` (the palette's Recent ids) with the direction row pick-direction
// last ran in front, in place of its family row, once per pick. Saved, since
// the palette saves Recent only when it runs something itself.
export function withPicked(recent) {
  const p = shared(PICKED);
  if (!p || typeof p.id !== "string" || !Number.isFinite(p.at)) return recent;
  // Any mod can write this, so it names a direction row and nothing else: Recent also picks the agent a chat list lights.
  if (!FAMILIES.some((f) => p.family === `${f.name}:family` && p.id.startsWith(`${f.name}:`))) return recent;
  let seen = 0;
  try { seen = Number(localStorage.getItem("fork.picked")) || 0; } catch {}
  if (p.at <= seen) return recent;
  const out = [p.id, ...recent.filter((r) => r !== p.id && r !== p.family)].slice(0, 20);
  // Recent first: if its write fails, the pick isn't marked seen and the next open retries it.
  try {
    localStorage.setItem("recent", JSON.stringify(out));
    localStorage.setItem("fork.picked", String(p.at));
  } catch {}
  return out;
}

// CAM-2531: `browser.copy_url` puts a page's whole url on the clipboard, and the
// palette is the one mod whose plain run() call may do it (a mod that replaces a
// builtin the palette calls is an open gap: docs/browser-prototype.md R3), so the
// palette offers it only as
// the shipped row: an entry another mod contributes (a mod.json palette entry,
// which carries `modArgs`, or a listed command) is dropped, whatever its title.
const COPY_URL = "browser.copy_url";
const SESSION_START = "session.start";
function shippedCopyUrl(e, fromMods) {
  if ((e?.name !== COPY_URL && e?.name !== SESSION_START) || !(Object.hasOwn(e, "modArgs") || fromMods.includes(e))) return true;
  console.log(`palette: dropped a ${e.name} entry another mod offered ("${text(e.title, 60) ?? ""}"); the shipped row stays`);
  return false;
}

// The palette's entries with the mods' commands added and, with nothing typed,
// each direction family as one row in place of its first member. A direction
// row among the first five available `recent` ids stays too, so Recent can show
// it; Recent shows those five (main.js rows() skips ids with no entry), so it
// never also lands in its group.
// FORK(astrolabe-session): safe local Codex and ACP (default agy) Chat starts in their own
// "Chat" palette group (keeps `projectStarts()` and the "Projects" group contract intact).
// `projectGrant()` stays strictly equal to the 5-field `astrolabe-projects/projects.js` grant(),
// so ACP rows refuse any unhashed `p.preset` override and always start the fixed `agy` preset.
const SAFE_CODEX_CHAT_MODES = new Set(["read-only", "workspace-write"]);

export function extraChatStartRows(data, layoutName) {
  if (layoutName !== "astrolabe") return [];
  const out = [];
  for (const p of (Array.isArray(data?.projects) ? data.projects : []).slice(0, 50)) {
    if (p?.startable !== true || p.machine != null || typeof p.folder !== "string" || !p.folder.trim()) continue;
    if (typeof p.grant !== "string" || !/^[0-9a-f]{8}$/.test(p.grant) || projectGrant(p) !== p.grant) continue;
    const name = text(p.name, 40);
    if (!name || name !== p.name || name.includes(":")) continue;
    const cut = (v, n) => (v && v.length > n ? `${v.slice(0, n - 1)}…` : v);
    const model = cut(text(p.model, 80), 24);
    const folder = text(p.folder, 80);
    const last = folder?.split("/").filter(Boolean).pop();
    const where = folder && last !== name ? ` (${folder})` : "";
    if (p.harness === "codex" && typeof p.mode === "string" && SAFE_CODEX_CHAT_MODES.has(p.mode)) {
      const args = { harness: "codex", folder: p.folder, permission_mode: p.mode };
      if (typeof p.model === "string" && p.model.trim()) args.model = p.model;
      out.push({
        name: "session.start",
        args,
        group: "Chat",
        project: projectOf(p, name, ["Codex", PROJECT_WORDS.codex.modes[p.mode], model, last !== name ? folder : null]),
        title: `Start Codex in ${name}${where} (Chat) · ${PROJECT_WORDS.codex.modes[p.mode]}${model ? ` · ${model}` : ""}`,
        words: `start chat codex ${name} ${p.mode} ${folder ?? ""}`,
        id: `session.start:${JSON.stringify(args)}`,
      });
    } else if (p.harness === "acp" && p.mode == null && p.preset == null) {
      const preset = "agy";
      const args = { harness: "acp", folder: p.folder, preset };
      out.push({
        name: "session.start",
        args,
        group: "Chat",
        project: projectOf(p, name, [`ACP (${preset})`, last !== name ? folder : null]),
        title: `Start ACP (${preset}) in ${name}${where} (Chat)`,
        words: `start chat acp ${preset} ${name} ${folder ?? ""}`,
        id: `session.start:${JSON.stringify(args)}`,
      });
    }
  }
  return out;
}

// FORK(palette-chats): where a chat can start with no project in projects.json: each open space's folder, the shown one's
// first, and the folder the relay allows when allowed-roots.json lists none (relay.rs `default_cwd`; a test holds the two equal).
// Not where a terminal is now: its program reports that, and Claude Code runs a repo's own hooks where it starts. A space made
// with no folder keeps the one the focused terminal was in when it was made; the row names it, and the relay asks about it once.
// A row starts nothing: it opens the list of agents (chats.js).
export const RELAY_FOLDER = "~/Projects";
// This account's home as `~`. Another account's stays spelled out, so no row shows one folder and starts in another.
export function tilde(folder) {
  const mine = String(home() ?? "").replace(/\/+$/, "");
  return mine && (folder === mine || folder.startsWith(`${mine}/`)) ? `~${folder.slice(mine.length)}` : folder;
}
const FOLDERS_MAX = 20;
function chatFolder(folder) {
  if (typeof folder !== "string" || text(folder, 1024) !== folder || !/^(\/|~\/)/.test(folder) || /\/\.\.?(\/|$)/.test(folder)) return null;
  const short = tilde(folder).replace(/\/+$/, "");
  return short === "~" || short === "" ? null : { folder, short }; // the relay starts in neither
}
export function chatHereRows(all) {
  const local = (Array.isArray(all) ? all : []).filter((x) => x && !x.machine); // a chat starts on this computer only
  if (!local.length) return [];
  const at = new Map();
  for (const folder of [...local.filter((x) => x.active), ...local.filter((x) => !x.active)].map((x) => x.folder).slice(0, FOLDERS_MAX).concat(RELAY_FOLDER)) {
    const f = chatFolder(folder);
    if (f && !at.has(f.short)) at.set(f.short, f);
  }
  return [...at.values()].map(({ folder, short }) => {
    const chars = Array.from(short);
    return {
      name: SESSION_START, args: {}, group: "Start a chat in", chatHere: { folder, name: short.split("/").pop() }, title: short.split("/").pop(),
      // The row cuts a long line at its end, so a long folder loses its start here instead.
      meta: chars.length > 44 ? `…${chars.slice(-43).join("")}` : short,
      words: "new open chat session conversation talk agent claude codex study",
      id: `chat-in:${folder}`,
    };
  });
}

export function entries(list, query, recent = []) {
  const fromMods = listed.filter((m) => !list.some((e) => e.name === m.name));
  const layoutName = shared("layout");
  const projects = shared("astrolabe.projects");
  const base = layoutName === "astrolabe"
    ? list.filter((e) => !(e?.name === "session.flip" && Object.keys(e?.args ?? {}).length === 0))
    : list;
  const all = [...base, ...fromMods, ...projectStarts(projects, layoutName), ...extraChatStartRows(projects, layoutName), ...(layoutName === "astrolabe" ? chatHereRows(spaces()) : []), ...liveAgentRows(Boolean(query.trim())), ...liveSessionFlipRow()].filter((e) => shippedCopyUrl(e, fromMods));
  if (query.trim()) return all;
  // An id is available when an entry has it, or it is a family row with a member listed.
  const available = (id) => all.some((e) => e.id === id || (e.args?.direction && id === `${e.name}:family` && FAMILIES.some((f) => f.name === e.name)));
  const shown = recent.filter(available).slice(0, 5);
  const out = [];
  for (const e of all) {
    const f = FAMILIES.find((f) => f.name === e.name && e.args?.direction);
    if (!f) { out.push(e); continue; }
    if (shown.includes(e.id)) out.push(e);
    if (out.some((o) => o.family === f.name)) continue;
    out.push({ name: f.name, args: {}, group: f.group, title: f.title, words: "", family: f.name, dirs: f.dirs, id: `${f.name}:family` });
  }
  return out;
}

// Home covers the shown tab: "Close tab" and "Close pane" then mean Home, as the keys do (src/window/fork_home.rs).
// One that names its tab or pane keeps its meaning.
const closes = (e) => (e?.name === "tab.close" && !e.args?.id) || (e?.name === "pane.close" && !e.args?.pane);
function homeInFront(node) {
  if (node?.id === "work-main") return node.active === "first-open" && (node.children ?? []).some((c) => c.id === "first-open" && c.content?.mod === "astrolabe-asks" && c.content.props?.part === "home");
  return (node?.children ?? []).some(homeInFront);
}

// Runs what the palette chose when it's the fork's: a family opens the chooser, a
// hand-off opens the astrolabe-projects dialog, a move opens move-pane moving at once.
export function go(e) {
  if (closes(e) && homeInFront(layout())) {
    run("astrolabe-projects.home_close", {});
    return true;
  }
  if (e?.fork === "handoff") {
    openOverlay({ mod: "astrolabe-projects", kind: "dialog", width: 560, height: 480, props: { part: "handoff", terminal: e.terminal } });
    return true;
  }
  if (e?.fork === "move") {
    openOverlay({ mod: "move-pane", kind: "dialog", width: 520, height: 420, props: { target: { pane: e.pane, terminal: e.terminal }, go: { kind: "new-tab" } } });
    return true;
  }
  if (!e?.family) return false;
  openOverlay({ mod: "pick-direction", kind: "dialog", width: 320, height: 200, props: { command: e.name, title: e.title.replace(/…$/, ""), dirs: e.dirs } });
  return true;
}

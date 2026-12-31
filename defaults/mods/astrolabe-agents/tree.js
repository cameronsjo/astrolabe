// FORK(astrolabe): the sidebar as one tree (Linear CAM-2380): each space is a project, each
// tab a group, each agent a row. Pure: no herdr import, so scripts/fork-mods.test.ts runs every
// function here on plain fixtures. main.js draws what these return and passes clicks to run().
//
// A relay ask is not on its agent's row yet: nothing joins a relay session to a pane until
// CAM-2395 (the follow-up is CAM-2541). A blocked agent's own ask is.

// The space palette and its default, copied from sheet-side/spaces.js (a mod can't import
// another mod's code); scripts/fork-mods.test.ts pins the copies equal.
export const PALETTE = [
  ["ansi6", "Cyan"], ["ansi3", "Yellow"], ["ansi4", "Blue"],
  ["ansi5", "Magenta"], ["ansi2", "Green"], ["ansi1", "Red"],
];
export const DEFAULT_COLOR = PALETTE[0][0];
// One strong color per hue under a letter mark (spaces.js `STRONG`, pinned equal too).
export const STRONG = { ansi6: "#1b8a7e", ansi3: "#c8653a", ansi4: "#3f74d9", ansi5: "#7461e0", ansi2: "#2f8f55", ansi1: "#c24f84" };

const RANK = { blocked: 4, done: 3, working: 2, idle: 1 };

// A folded project still shows the agents that must not hide in a count: a blocked or crashed one, one
// with a blocked helper (the helper's row hangs under it), and a pinned one.
const needsYou = (a, urgent) => a.status === "blocked" || a.status === "crashed" || urgent.has(a.address);
const keptWhenFolded = (a, urgent) => needsYou(a, urgent) || a.pinned === true;

// The tree: `spaces` in their order (astrolabe-projects keeps them in the projects file's
// order), each space's tabs in tab order, each tab's agents pinned first, then in `agents` order.
// `opts.folded`: ids of spaces folded by hand; each project folds on its own. Without it, only
// the shown space is open. `opts.sinceOf(agent)`: when its status last changed (ms); with it, a
// project's tabs sort by their most urgent agent (sortGroups), not tab order.
// `agents`: what the list shows (sub-agents nested under a parent already dropped).
// `urgent`: addresses of agents with a blocked helper; each counts as blocked here.
// `away`: ids of tabs holding an agent that draws under its parent elsewhere (CAM-2577).
// → [{ space, open, shown, top, needs, kept, groups: [{ tab, shown, members, away, top, needing }] }]
//   open: unfolded; shown: the shown space; kept: a folded project's blocked and pinned agents;
//   top: its most urgent status; needs: how many of its agents are blocked. A group's top and
//   needing (its members that need you) are what a folded tab still shows.
export function buildTree(spaces, agents, urgent = new Set(), away = new Set(), { folded = null, sinceOf = null, kidsOf } = {}) {
  const list = Array.isArray(agents) ? agents : [];
  const statusOf = (a) => (needsYou(a, urgent) ? "blocked" : a.status);
  const listed = Array.isArray(spaces) ? spaces : [];
  // An agent whose space isn't listed yet (a machine still loading) still gets a place: a
  // folded project of its own, after the listed ones.
  const known = new Set(listed.map((s) => s.id));
  const unknown = [...new Set(list.filter((a) => !known.has(a.space)).map((a) => a.space))].map((id) => ({ id, name: "", tabs: [], unlisted: true }));
  // Each space's agents and each tab's, in `agents` order, gathered in one pass: a filter per space
  // and per tab walked every agent once for each of them.
  const bySpace = new Map();
  const byTab = new Map(); // space id -> tab id -> agents
  for (const a of list) {
    let mine = bySpace.get(a.space);
    if (!mine) bySpace.set(a.space, (mine = []));
    mine.push(a);
    let tabs = byTab.get(a.space);
    if (!tabs) byTab.set(a.space, (tabs = new Map()));
    let here = tabs.get(a.tab);
    if (!here) tabs.set(a.tab, (here = []));
    here.push(a);
  }
  return [...listed, ...unknown].map((space) => {
    const mine = bySpace.get(space.id) ?? [];
    const groups = (space.tabs ?? []).map((tab) => {
      const here = byTab.get(space.id)?.get(tab.id) ?? [];
      const members = [];
      for (const a of here) if (a.pinned) members.push(a);
      for (const a of here) if (!a.pinned) members.push(a);
      return { tab, shown: space.active === true && tab.active === true, members, away: away.has(tab.id) };
    });
    // Agents whose tab the space doesn't list yet still get a place: one group per such tab.
    const tabbed = new Set(groups.map((g) => g.tab.id));
    for (const a of mine) {
      if (tabbed.has(a.tab)) continue;
      const group = groups.find((g) => g.tab.id === a.tab);
      if (group) group.members.push(a);
      else groups.push({ tab: { id: a.tab, name: a.tab_name ?? "" }, shown: false, members: [a] });
    }
    if (typeof sinceOf === "function") sortGroups(groups, statusOf, sinceOf, kidsOf);
    const topOf = (list) => {
      let top = null;
      for (const a of list) {
        const s = statusOf(a);
        if ((RANK[s] ?? 0) > (RANK[top] ?? 0)) top = s;
      }
      return top;
    };
    for (const g of groups) {
      g.top = topOf(g.members);
      g.needing = g.members.filter((a) => needsYou(a, urgent));
    }
    const members = groups.flatMap((g) => g.members);
    const top = topOf(members);
    return {
      space,
      open: space.unlisted !== true && (folded instanceof Set ? !folded.has(space.id) : space.active === true),
      shown: space.active === true,
      top,
      needs: members.filter((a) => needsYou(a, urgent)).length,
      kept: members.filter((a) => keptWhenFolded(a, urgent)),
      groups,
    };
  });
}

// A tab's place in its project, as the Agents view sorts its sections: Needs you, Done, Working,
// Idle (a crashed agent sorts with Needs you), each by the newest status change among its agents of
// that state; a tab with no agent goes last. Ties keep tab order. Sorts `groups` in place.
const SORT_RANK = { ...RANK, crashed: RANK.blocked };
// A tab's rank (its most urgent agent's) and the newest status change among its agents of that rank.
// `kidsOf(agent)`: the sub-agents drawn under it (they left `agents`), whose states count for its tab.
// One walk over the tab's agents and their sub-agents, in that order, with no list made of them.
function groupKey(g, statusOf, sinceOf, kidsOf = () => []) {
  let rank = 0;
  let at = 0;
  const take = (a) => {
    const r = SORT_RANK[statusOf(a)] ?? 0;
    if (r < rank) return;
    if (r > rank) {
      rank = r;
      at = 0;
    }
    at = Math.max(at, Number(sinceOf(a)) || 0);
  };
  for (const a of g.members) {
    take(a);
    for (const k of kidsOf(a) ?? []) take(k);
  }
  return { rank, at };
}
// A tab with a pinned agent goes first, whatever its state (Cameron, 2026-12-09: a pin keeps a chat
// on top of its project, not only of its tab).
export function sortGroups(groups, statusOf, sinceOf, kidsOf) {
  const pinnedIn = (g) => (g.members.some((a) => a.pinned === true) ? 1 : 0);
  const key = new Map(groups.map((g, i) => {
    const { rank, at } = groupKey(g, statusOf, sinceOf, kidsOf);
    return [g, { rank, at, pin: pinnedIn(g), i }];
  }));
  return groups.sort((x, y) => {
    const a = key.get(x);
    const b = key.get(y);
    return b.pin - a.pin || b.rank - a.rank || b.at - a.at || a.i - b.i;
  });
}

// The "By state" view: runs of tabs, each drawn under a heading, with its tabs grouped by project
// (Cameron, 2026-12-21, from a mock; 2026-12-11's one flat list had neither). Each tab with an agent goes in one run: Pinned, then Needs you (blocked, a crash, or a
// blocked helper), Working, Idle (done and idle together, done first: done is a finish nobody has
// looked at), then two for tabs whose agents are all idle: Frozen (each has a cold prompt cache;
// Cameron, 2026-12-21) and Stale (last changed over `staleMs` ago, cold or not).
// The shown tab and a finish nobody has looked at go in neither.
// A tab takes its most urgent agent's run (a sub-agent drawn under its parent counts for the
// parent's tab; a status the sidebar doesn't know counts as idle). In a run, projects go in tree
// order; in a project the more urgent tab goes first, then the newest status change, then tree order.
// Pinned agents leave their tab for the
// Pinned run, in tree order; the tab's other agents stay where their state puts them. Empty runs
// are left out.
// → [{ status, items: [{ project, group }] }]
export const STALE_MS = 8 * 3600000;
export const RUNS = ["pinned", "blocked", "working", "idle", "frozen", "stale"];
const LIST_RANK = { blocked: 4, crashed: 4, working: 3, done: 2, idle: 1 };
const RUN_OF = { 4: "blocked", 3: "working", 2: "idle", 1: "idle" };
export function urgencyList(tree, urgent = new Set(), sinceOf = () => 0, kidsOf = () => [], { now = Date.now(), staleMs = STALE_MS, isCold = () => false, folded = null } = {}) {
  const statusOf = (a) => (needsYou(a, urgent) ? "blocked" : a.status);
  // A split group's own top and needing, so a folded tab describes only the agents it holds here.
  const part = (whole, members) => ({
    ...whole,
    members,
    top: members.map(statusOf).reduce((m, s) => ((RANK[s] ?? 0) > (RANK[m] ?? 0) ? s : m), null),
    needing: members.filter((a) => needsYou(a, urgent)),
  });
  const rankOf = (a) => LIST_RANK[statusOf(a)] ?? LIST_RANK.idle;
  const runs = Object.fromEntries(RUNS.map((r) => [r, []]));
  const items = [];
  for (const [p, project] of (Array.isArray(tree) ? tree : []).entries()) {
    for (const whole of project.groups) {
      const pins = whole.members.filter((a) => a.pinned === true);
      if (pins.length) runs.pinned.push({ project, group: part(whole, pins) });
      const group = pins.length ? part(whole, whole.members.filter((a) => a.pinned !== true)) : whole;
      if (!group.members.length) continue;
      const all = group.members.flatMap((a) => [a, ...(kidsOf(a) ?? [])]);
      const rank = all.reduce((m, a) => Math.max(m, rankOf(a)), 0);
      const at = all.filter((a) => rankOf(a) === rank).reduce((m, a) => Math.max(m, Number(sinceOf(a)) || 0), 0);
      items.push({ project, group, rank, at, p, all, i: items.length });
    }
  }
  items.sort((a, b) => a.p - b.p || b.rank - a.rank || b.at - a.at || a.i - b.i);
  for (const x of items) {
    const old = x.at > 0 && now - x.at > staleMs;
    const rests = x.rank !== LIST_RANK.idle ? null : old ? "stale" : x.all.every(isCold) ? "frozen" : null;
    // The shown tab waits in Idle while the run it belongs in is folded (`folded`), where it would hide.
    // In an open run it stays put: a click on an old row must not move that row (Cameron, 2026-12-27).
    const hides = x.group.shown === true && (folded === null || folded.has(rests));
    const run = rests && !hides ? rests : RUN_OF[x.rank] ?? "idle";
    runs[run].push({ project: x.project, group: x.group });
  }
  return RUNS.map((status) => ({ status, items: runs[status] })).filter((r) => r.items.length > 0);
}

// What a run's heading counts. A run holds whole tabs, so Needs you counts only its agents that need
// you (a crashed one too) and Working only those working (a sub-agent drawn under its parent too);
// the others count every agent they hold.
// → { count, needs }: needs, for Pinned: its agents that need you, which never enter Needs you.
export function runCounts(run, kidsOf = () => []) {
  const groups = run.items.map((x) => x.group);
  const members = groups.flatMap((g) => g.members);
  const needs = groups.reduce((n, g) => n + g.needing.length, 0);
  if (run.status === "blocked") return { count: needs, needs: 0 };
  if (run.status === "working") return { count: members.flatMap((a) => [a, ...(kidsOf(a) ?? [])]).filter((a) => a.status === "working").length, needs: 0 };
  return { count: members.length, needs: run.status === "pinned" ? needs : 0 };
}

// The rows a project draws under its own row: [{ kind: "group", group } | { kind: "agent", agent } | { kind: "empty" }].
// Open: a group row per tab with two or more agents (its agents under it), the lone agent's row
// for a one-agent tab, the group row alone for a tab with none, and nothing for a tab whose
// agents all draw under a parent elsewhere (`away`). An open project with no agent in any tab
// draws one "No sessions yet." line instead (CAM-2610, as the design draws a project just
// opened; its shell tabs stay on the tab row). Folded: its kept agents only.
// `tabsFolded`: ids of tabs folded by hand. A folded tab of two or more agents is its row (folded:
// true) and only the members that need you.
export function projectRows(project, tabsFolded = new Set()) {
  if (!project.open) return project.kept.map((agent) => ({ kind: "agent", agent }));
  if (project.groups.every((g) => g.members.length === 0 && !g.away)) return [{ kind: "empty" }];
  return project.groups.flatMap((group) => {
    if (group.members.length === 0 && group.away) return [];
    if (group.members.length === 1) return [{ kind: "agent", agent: group.members[0], group }];
    const folded = group.members.length > 1 && tabsFolded.has(group.tab.id);
    const shown = folded ? group.needing ?? [] : group.members;
    return [{ kind: "group", group, folded }, ...shown.map((agent) => ({ kind: "agent", agent, group }))];
  });
}

// Who a terminal draws under. The core sets `parent` once, at launch, so a session that outlives its
// parent, or one opened by hand, can only be moved here: `hc label <t> under=<t2>` draws it under
// t2, and `under=` puts it back. Drawing only: messages, notes and kills still follow the core.
// The label names a terminal on its own machine, without the machine's prefix, as `herdr.space`
// does. One with a machine prefix, or naming no live terminal or the terminal itself, is ignored.
// → the list itself when no label is set; else the terminals, those with a label that counts as
// copies with that `parent`.
export const UNDER = "under";
export function withUnder(terminals) {
  const list = Array.isArray(terminals) ? terminals : [];
  const labelOf = (t) => {
    const label = t?.labels?.[UNDER];
    return typeof label === "string" && !label.includes("/") ? label.trim() : "";
  };
  if (!list.some(labelOf)) return list;
  const live = new Set(list.filter((x) => x?.state === "live").map((x) => x.address));
  return list.map((t) => {
    const label = labelOf(t);
    if (!label) return t;
    const own = String(t.address);
    const parent = own.slice(0, own.lastIndexOf("/") + 1) + label;
    return parent === own || !live.has(parent) ? t : { ...t, parent };
  });
}

// The terminals whose `parent` chain comes back to themselves (one listed as its own parent, or
// a loop of two or more). None of them is anyone's sub-agent, so each draws as a top-level row and
// the sub-agent walk ends. One that only leads into a loop is not in it, and nests as usual.
// Each terminal is walked once, so a long chain costs its length, not its length squared: a walk
// stops at a terminal an earlier walk passed, and a loop is a walk that comes back to itself.
export function looped(terminals) {
  const parent = new Map((Array.isArray(terminals) ? terminals : []).map((t) => [t?.address, t?.parent]));
  const out = new Set();
  const walked = new Map(); // address -> the walk that passed it
  let walk = 0;
  for (const start of parent.keys()) {
    if (!start) {
      // No address to follow: as before, it counts as its own loop (but NaN, which equals nothing).
      if (start === start) out.add(start);
      continue;
    }
    if (walked.has(start)) continue;
    walk += 1;
    const path = [];
    let at = start;
    while (at && !walked.has(at)) {
      walked.set(at, walk);
      path.push(at);
      at = parent.get(at);
    }
    // Back on this walk's own path: from there on is the loop. An earlier walk's terminal is no
    // loop of this one's, and that walk already found any loop it is in.
    if (at && walked.get(at) === walk) for (let i = path.indexOf(at); i < path.length; i++) out.add(path[i]);
  }
  return out;
}

// Helpers no row reaches (CAM-2593): live terminals with a parent, not listed by agents() (no
// pane), that no listed agent's walk reached, because their parent chain loops or breaks (the
// parent ended, or has no row either). `reached`: addresses drawn under a listed agent.
// → the ones to draw at the top of their own little tree: each whose parent is not one of them,
// and each in a loop (whose walk ends there). The rest draw under these.
export function strayRoots(terminals, listed, reached, loops = new Set()) {
  const stray = (Array.isArray(terminals) ? terminals : []).filter((t) => t?.state === "live" && typeof t.parent === "string" && t.parent !== "" && !listed.has(t.address) && !reached.has(t.address));
  const ids = new Set(stray.map((t) => t.address));
  return stray.filter((t) => loops.has(t.address) || !ids.has(t.parent));
}

// agent.next / agent.prev walk the tree: every agent, folded projects' included, in tree order.
// `after(address)`: the listed agents that draw under that one (kept sub-agents, CAM-2577); each
// comes right after its parent, not at the end of the walk (CAM-2593).
export function treeOrder(tree, after = () => []) {
  const out = [];
  const seen = new Set();
  const add = (address) => {
    if (seen.has(address)) return;
    seen.add(address);
    out.push(address);
    for (const k of after(address) ?? []) add(k);
  };
  for (const p of tree) for (const g of p.groups) for (const a of g.members) add(a.address);
  return out;
}

// The status an agent's mark shows where its helpers don't draw (the narrow rail): blocked while
// any helper is blocked, so a pane-less blocked helper still shows somewhere (CAM-2592).
export function markStatus(a, urgent) {
  return urgent?.has(a.address) ? "blocked" : a.status;
}

// Names two or more projects share (two spaces both called "Projects"): a row with one of
// these names adds its folder's last part, so the rows can be told apart (CAM-2593).
export function sharedNames(spaces) {
  const seen = new Map();
  for (const s of Array.isArray(spaces) ? spaces : []) {
    const name = s?.name ?? "";
    if (name) seen.set(name, (seen.get(name) ?? 0) + 1);
  }
  return new Set([...seen].filter(([, n]) => n > 1).map(([name]) => name));
}

// The folder's last part ("/home/me/code/app" → "app"; "~" or none → "").
export function folderTail(folder) {
  const parts = String(folder ?? "").split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : "";
}

// What a click on a row runs: { command, args }, or null for a row that opens nothing.
// The Needs you chip focuses the agent's pane like the row does; it opens no review (CAM-2541).
export function clickFor(node) {
  switch (node?.kind) {
    case "project": return node.id ? { command: "space.select", args: { id: node.id } } : null;
    case "group": return node.id ? { command: "tab.select", args: { id: node.id } } : null;
    case "agent":
    case "chip": return node.pane ? { command: "pane.focus", args: { pane: node.pane } } : null;
    default: return null;
  }
}

// FORK(astrolabe-session): one-motion Chat action for a relay-backed agent row.
// Returns `{ label, command, args }` when the agent's terminal carries a valid
// `astrolabe.session` label, or null otherwise.
const SESSION_ID = /^[A-Za-z0-9_-]{1,64}$/;
export function chatActionFor(agent, terminals) {
  if (!agent || typeof agent.address !== "string") return null;
  const term = terminals instanceof Map
    ? terminals.get(agent.address)
    : (Array.isArray(terminals) ? terminals.find((t) => t?.address === agent.address) : null);
  const raw = term?.labels?.["astrolabe.session"];
  const session = typeof raw === "string" && SESSION_ID.test(raw.trim()) ? raw.trim() : null;
  if (!session) return null;
  if (typeof agent.pane === "string" && agent.pane) {
    return { label: "Flip to Chat", command: "session.flip", args: { pane: agent.pane, session } };
  }
  return { label: "Open in Chat", command: "tab.new", args: { mod: "astrolabe-session", props: { session } } };
}

// spaces.js rows()' upkeep of `space.colors`: a new space gets the least-used palette color
// (home, "~", gets none); a gone space's entry is dropped only once `ready` (every machine's
// layout has loaded), since an absent space may be on a machine still loading.
// → { colors, changed }
export function assignColors(spaces, colors, ready) {
  const sp = Array.isArray(spaces) ? spaces : [];
  const out = { ...(colors && typeof colors === "object" ? colors : {}) };
  let changed = false;
  if (sp.length && ready) {
    const ids = new Set(sp.map((p) => p.id));
    for (const id of Object.keys(out)) {
      if (ids.has(id)) continue;
      delete out[id];
      changed = true;
    }
  }
  const counts = new Map(PALETTE.map(([token]) => [token, 0]));
  for (const color of Object.values(out)) if (counts.has(color)) counts.set(color, counts.get(color) + 1);
  for (const p of sp) {
    if (out[p.id] || p.name === "~") continue;
    let color = DEFAULT_COLOR;
    for (const [token, count] of counts) if (count < counts.get(color)) color = token;
    out[p.id] = color;
    counts.set(color, counts.get(color) + 1);
    changed = true;
  }
  return { colors: out, changed };
}

// A project's mark: its color (a theme token or a #rrggbb someone picked) and, with
// `letters` (the layout's `space_marks: "letter"`), the first letter of its name.
// → { color, letter, strong } — strong: the hex to draw under a letter, else null.
export function projectMark(space, letters, colors) {
  const color = (colors && colors[space?.id]) || DEFAULT_COLOR;
  const first = [...String(space?.name ?? "")][0];
  return {
    color,
    letter: letters ? (first ? first.toUpperCase() : "?") : null,
    strong: letters ? STRONG[color] ?? null : null,
  };
}

// Projects in the projects file (shared "astrolabe.projects", any mod's to write: display only)
// that have no space yet, in file order: the design lists them under the others (CAM-2610). The
// match is astrolabe-projects' `belongs()`, copied (a mod can't import another's code): a space on
// the project's machine made in its folder, or whose first terminal with a folder is there now
// (`panes`: panes(), with tab and cwd). `~` expands with `homeDir` for a local project only. Names
// the projects file could not hold are left out, so a row never sends a command the projects mod
// would refuse. → [{ name }]
const PROJECT_NAME = /^[A-Za-z0-9._ -]{1,64}$/;
export function spacelessProjects(shown, spaces, panes, homeDir) {
  const list = Array.isArray(shown?.projects) ? shown.projects : [];
  const sp = Array.isArray(spaces) ? spaces : [];
  const ps = Array.isArray(panes) ? panes : [];
  const home = String(homeDir ?? "").replace(/\/+$/, "");
  const norm = (f, local) => {
    const s = String(f);
    const full = local && (s === "~" || s.startsWith("~/")) ? `${home}${s.slice(1)}` : s;
    return full.replace(/\/+$/, "") || "/";
  };
  // Single O(S + P) pass: record each space's first pane cwd (in panes() order) and occupied folders.
  const tabToSpace = new Map();
  for (let i = 0; i < sp.length; i++) {
    for (const t of sp[i]?.tabs ?? []) if (t?.id !== undefined && !tabToSpace.has(t.id)) tabToSpace.set(t.id, i);
  }
  const spaceFirstCwd = new Map();
  for (const x of ps) {
    if (!x?.cwd) continue;
    const idx = tabToSpace.get(x.tab);
    if (idx !== undefined && !spaceFirstCwd.has(idx)) spaceFirstCwd.set(idx, x.cwd);
  }
  const occupied = new Map(); // machine (string | null) -> Set<normalizedFolder>
  const addOccupied = (machine, folder) => {
    let set = occupied.get(machine);
    if (!set) { set = new Set(); occupied.set(machine, set); }
    set.add(folder);
  };
  for (let i = 0; i < sp.length; i++) {
    const s = sp[i];
    const machine = s?.machine ?? null;
    const local = machine === null;
    if (typeof s?.folder === "string" && s.folder) {
      addOccupied(machine, norm(s.folder, local));
    }
    const cwd = spaceFirstCwd.get(i);
    if (typeof cwd === "string" && cwd) addOccupied(machine, norm(cwd, local));
  }
  return list
    .filter((p) => p?.openable === true && typeof p.name === "string" && PROJECT_NAME.test(p.name) && p.name.trim() === p.name)
    .filter((p) => {
      if (typeof p.folder !== "string" || !p.folder) return true;
      const machine = p.machine ?? null;
      return !occupied.get(machine)?.has(norm(p.folder, machine === null));
    })
    .map((p) => ({ name: p.name }));
}

// FORK(astrolabe-sessions): the Chats section: the relay's live sessions, from shared
// "astrolabe.sessions" (the needs-you background copy publishes state.json `sessions` there).
// Any mod can write that key, so every field is checked again here and text is display only.
// A session whose terminal carries its `astrolabe.session` label already has an agent row and is
// left out. A click focuses the session's open Chat pane (`panes()` names its `session`, a
// FORK(astrolabe-sessions) field the window adds), else opens one in a new tab
// (chatActionFor's Open in Chat); a session in a terminal the app doesn't hold opens nothing.
// Order: Needs you, Done, Working, Idle, newest first; at most CHATS_MAX rows.
// → [{ id, title, used, status, harness, where, inTerminal, click }]; used: someone has written in it
export const CHATS_MAX = 12;
const CHAT_STATUS = { starting: "working", working: "working", blocked: "blocked", done: "done", idle: "idle" };
const HARNESS_NAMES = { "claude-code": "Claude Code", pi: "Pi", codex: "Codex", acp: "ACP" };
// One line with no control, format (bidi, zero-width, tag) or filler characters, cut to `max`.
const UNSEEN = /[\p{Cc}\p{Cf}\p{Cs}\u00ad\u034f\u115f\u1160\u180e\u3164\uffa0\u2028\u2029\u{e0000}-\u{e007f}]/gu;
export function chatText(v, max = 80) {
  if (typeof v !== "string") return "";
  const s = v.slice(0, max * 4).replace(UNSEEN, " ").replace(/\s+/g, " ").trim();
  const chars = Array.from(s);
  return chars.length > max ? `${chars.slice(0, max - 1).join("").trimEnd()}…` : s;
}
export function relayChats(sessions, panes, terminals, spaces) {
  const list = Array.isArray(sessions) ? sessions : [];
  const labeled = new Set((Array.isArray(terminals) ? terminals : [])
    .map((t) => t?.labels?.["astrolabe.session"])
    .filter((v) => typeof v === "string")
    .map((v) => v.trim()));
  const ps = Array.isArray(panes) ? panes : [];
  const names = new Map((Array.isArray(spaces) ? spaces : []).map((s) => [s?.id, s?.name]));
  const seen = new Set();
  const rows = [];
  for (const s of list) {
    const id = s?.id;
    if (typeof id !== "string" || !SESSION_ID.test(id) || id === "unattributed" || seen.has(id)) continue;
    seen.add(id);
    if (s.live !== true || labeled.has(id)) continue;
    const open = ps.find((p) => p?.mod === "astrolabe-session" && p?.session === id && typeof p.pane === "string" && p.pane);
    const inTerminal = s.mode === "terminal";
    const click = open
      ? { command: "pane.focus", args: { pane: open.pane } }
      : inTerminal ? null : { command: "tab.new", args: { mod: "astrolabe-session", props: { session: id } } };
    const space = typeof s.space === "string" ? s.space : null;
    rows.push({
      id,
      title: chatText(s.topic) || "New chat",
      used: chatText(s.topic) !== "",
      status: CHAT_STATUS[s.state] ?? "idle",
      harness: HARNESS_NAMES[s.harness] ?? "",
      where: chatText(space !== null && names.has(space) ? names.get(space) : "", 24),
      inTerminal,
      click,
      at: Number.isFinite(s.createdAtMs) ? s.createdAtMs : 0,
    });
  }
  return rows
    .sort((a, b) => (RANK[b.status] ?? 0) - (RANK[a.status] ?? 0) || b.at - a.at)
    .slice(0, CHATS_MAX)
    .map(({ at, ...row }) => row);
}

// FORK(update-line): the version the sidebar's update line announces (update.js draws it), or
// null: only while the layout asks for the line.
export function updatedVersion(value, options) {
  if (options?.update_line !== true) return null;
  const v = value?.version;
  return typeof v === "string" && v.trim() ? v.trim() : null;
}

// FORK(update-line): what the sidebar's update line says, or null (CAM-2829). A newer build waiting
// for the app to quit (shared "fork.update_ready", which the window publishes) wins over the
// "Updated to" note, since it is the one with something to do: { kind: "ready", version } or
// { kind: "updated", version }. Both only while the layout asks for the line.
export function updateState(updated, ready, options) {
  const waiting = updatedVersion(ready, options);
  if (waiting) return { kind: "ready", version: waiting };
  const done = updatedVersion(updated, options);
  return done ? { kind: "updated", version: done } : null;
}

// FORK(tab-batch): rows picked to act on together. A row stands for its tab, so picks are tab ids,
// kept in shared `PICKS_KEY` so the astrolabe-tab-batch menu reads them and clears them after it acts.
export const PICKS_KEY = "astrolabe.picked";

// The machine a tab's space lives on (null: this computer), or undefined for a tab in no space.
export function machineOfTab(spaces, tab) {
  const s = (Array.isArray(spaces) ? spaces : []).find((x) => (x?.tabs ?? []).some((c) => c?.id === tab));
  return s ? s.machine ?? null : undefined;
}

// The picks still worth keeping: tab ids that still exist, on the first live pick's machine, once each.
export function livePicks(value, spaces) {
  const ids = Array.isArray(value) ? value.filter((x) => typeof x === "string") : [];
  const live = ids.filter((id, i) => ids.indexOf(id) === i && machineOfTab(spaces, id) !== undefined);
  if (!live.length) return [];
  const m = machineOfTab(spaces, live[0]);
  return live.filter((id) => machineOfTab(spaces, id) === m);
}

// A ⌘-click (`range` false) adds or drops one tab; a ⇧-click adds the run of `order` (tab ids as drawn)
// from the anchor to it, or just it with no anchor in view. `same(id)`: the tab may join (same machine).
// -> { picks, anchor }.
export function clickPicks(picks, anchor, order, id, { range = false, same = () => true } = {}) {
  const have = Array.isArray(picks) ? picks : [];
  if (!same(id)) return { picks: have, anchor };
  if (!range) {
    return have.includes(id) ? { picks: have.filter((x) => x !== id), anchor: id } : { picks: [...have, id], anchor: id };
  }
  const from = anchor ? order.indexOf(anchor) : -1;
  const to = order.indexOf(id);
  if (from < 0 || to < 0) return { picks: have.includes(id) ? have : [...have, id], anchor: id };
  const run = order.slice(Math.min(from, to), Math.max(from, to) + 1).filter(same);
  return { picks: [...have, ...run.filter((x) => !have.includes(x))], anchor };
}

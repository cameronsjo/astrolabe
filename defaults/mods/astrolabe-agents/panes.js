// FORK(pane-rows): the panes of a tab besides its agents (Cameron, 2026-12-31): shells, web pages, Doc, Diff
// and the rest. Which tab holds which, what a row says of one, and which tabs show theirs. terminals.js
// has a shell's words; main.js draws it all. Pure, no herdr import.

import { chatText as plain } from "./tree.js";

// The icon of each pane the tab row's buttons open (astrolabe-tabs toggles.js; a test holds the two
// alike). Any other mod's pane takes the plain one.
export const PANE_ICON = "mods/workspace-chrome/panel-right.svg";
export const WEB_ICON = "mods/pane/globe.svg";
export const MOD_ICONS = {
  "astrolabe-doc": "mods/astrolabe-doc/doc.svg",
  "astrolabe-diff": "mods/changes/changes.svg",
  files: "mods/files/file.svg",
  "astrolabe-queue": "mods/astrolabe-queue/queue.svg",
  "astrolabe-timeline": "mods/astrolabe-timeline/timeline.svg",
  "astrolabe-studio": "mods/astrolabe-studio/studio.svg",
  "astrolabe-folio": "mods/astrolabe-folio/folio.svg",
};

// The tabs that hold a pane which is no agent's, in the projects' and tabs' own order (the tab row's, so a row
// never jumps): [{ tab, space, shown, items, terminals }]. items: [{ pane, p, t, cwd }], t null for a web page or
// a mod's pane; terminals: those with one. skip(p): a pane that has its row elsewhere.
export function paneTabs(spaces, panes, terminals, skip = () => false) {
  const byAddress = new Map((terminals ?? []).map((t) => [t?.address, t]));
  const byTab = new Map();
  for (const p of panes ?? []) {
    const t = p?.terminal ? byAddress.get(p.terminal) : null;
    if (p?.terminal ? !t || t.state === "exited" || t.program?.agent === true : !p?.browser && !p?.mod) continue;
    if (skip(p)) continue;
    if (!byTab.has(p.tab)) byTab.set(p.tab, []);
    byTab.get(p.tab).push({ pane: p.pane, p, t, cwd: t ? p.cwd || t.foreground?.cwd || t.cwd || "" : "" });
  }
  return (spaces ?? []).flatMap((space) => (space.tabs ?? [])
    .filter((tab) => byTab.has(tab.id))
    .map((tab) => withItems({ tab, space, shown: space.active === true && tab.active === true }, byTab.get(tab.id))));
}

export const withItems = (row, items) => ({ ...row, items, terminals: items.filter((x) => x.t) });

// Which tabs' rows sit under which agent: agent address -> [{ row, beside }]. own: tabs with no agent in
// them, each under the agent that opened a terminal of it. guests: tabs whose every agent draws under a parent
// elsewhere, so their panes go there too (beside: they are panes of an agent's tab, not a tab of their own).
// rows: the agents that have a row; a helper hands its rows up to the nearest one.
export function underAgents(own, guests, { rows, parentOf, agentsIn }) {
  const climb = (address) => {
    for (let i = 0, a = address; a && i < 32; i++, a = parentOf(a)) if (rows.has(a)) return a;
    return null;
  };
  const under = new Map();
  const put = (agent, item) => {
    if (agent) under.set(agent, [...(under.get(agent) ?? []), item]);
  };
  for (const row of own) put(row.terminals.map((x) => climb(parentOf(x.t.address))).find(Boolean) ?? null, { row, beside: false });
  for (const row of guests) put(agentsIn(row.tab.id).map(climb).find(Boolean) ?? null, { row, beside: true });
  return under;
}

// A page's site ("localhost:5173"), from the scheme and host a mod is given; "" for an empty page.
export const site = (url) => plain(String(url ?? "").replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").replace(/\/.*$/, "").replace(/^about:.*$/i, ""));

const pagesOf = (p) => (Array.isArray(p?.pages) ? p.pages : []);
// The page a browser pane has on screen, and what it is called: its title, else its site.
function page(p) {
  const on = pagesOf(p).find((x) => x?.shown) ?? { title: p.title, url: p.url };
  const at = site(on.url ?? p.url);
  const title = plain(on.title);
  // Until a page has a title, its title is its address.
  const named = title && site(title) !== at ? title : "";
  return { on, at, name: named || at || "New page" };
}

// What a row says of a web page or a mod's pane: { title, detail, tip, icon }. others: the panes it is
// listed with; two pages with one title also say their site. A page that loads has no mark of its own: in the
// sidebar only a working agent moves.
export function paneWords({ p }, others = []) {
  const own = plain(p.name);
  if (!p.browser) {
    const title = own || plain(p.title) || plain(p.mod);
    return { title, detail: "", tip: title, icon: Object.hasOwn(MOD_ICONS, p.mod) ? MOD_ICONS[p.mod] : PANE_ICON };
  }
  const { on, at, name } = page(p);
  const title = own || name;
  const count = pagesOf(p).length;
  const twin = others.some((x) => x.p !== p && x.p.browser && (plain(x.p.name) || page(x.p).name) === title);
  const detail = on.failed ? "didn't load" : count > 1 ? `${count} pages` : twin && at !== title ? at : "";
  return {
    title,
    detail,
    tip: [title, own && own !== name ? name : "", at !== name && at !== title ? at : "", plain(on.failed), count > 1 ? `${count} pages` : ""].filter(Boolean).join(" · "),
    icon: WEB_ICON,
  };
}

// What a count stands for: "2 shells, 1 web page, Doc".
export function listed(items) {
  const shells = items.filter((x) => x.t).length, pages = items.filter((x) => x.p.browser).length;
  const many = (n, word) => (n ? [`${n} ${word}${n === 1 ? "" : "s"}`] : []);
  return [...many(shells, "shell"), ...many(pages, "web page"), ...items.filter((x) => !x.t && !x.p.browser).map((x) => paneWords(x).title)].join(", ");
}

// Which tabs show their panes, kept over restarts. Folded to begin with; the foot's button turns `all`, and a tab
// opened or folded by hand is an exception to it. A key is a tab's id, an agent's address (for the tabs an
// agent opened, where its own tab holds others too), or OTHERS.
export const OTHERS = "others";
export class Folds {
  constructor(text) {
    let v = null;
    try { v = JSON.parse(text ?? "null"); } catch { /* as with none kept */ }
    this.all = v?.all === true;
    this.not = new Set((Array.isArray(v?.not) ? v.not : []).filter((x) => typeof x === "string"));
  }
  open(key) {
    return this.all !== this.not.has(key);
  }
  flip(key) {
    if (!this.not.delete(key)) this.not.add(key);
  }
  flipAll() {
    this.all = !this.all;
    this.not.clear();
  }
  // Forgets the keys of tabs and agents that are gone. Whether any was.
  prune(live) {
    const before = this.not.size;
    for (const key of this.not) if (key !== OTHERS && !live(key)) this.not.delete(key);
    return this.not.size !== before;
  }
  get text() {
    return JSON.stringify({ all: this.all, not: [...this.not] });
  }
}

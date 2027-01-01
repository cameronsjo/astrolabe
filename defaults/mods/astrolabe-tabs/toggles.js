// FORK(astrolabe-tabs): the tab row's pane toggles (CAM-2381). Pure: no herdr import, so the
// table and every action it can return are tested in bun without a host.
//
// Only toggles whose pane exists have a row. Factory adds its own with its pane.
// `agent`: the pane reports to an agent, so it opens tied to the tab's agent (CAM-2389).
export const TOGGLES = [
  { key: "web", label: "Web", icon: "mods/workspace-chrome/monitor.svg", kind: "browser", width: 62 },
  { key: "doc", label: "Doc", icon: "mods/astrolabe-doc/doc.svg", kind: "mod", mod: "astrolabe-doc", agent: true, width: 62 },
  { key: "diff", label: "Diff", icon: "mods/changes/changes.svg", kind: "mod", mod: "astrolabe-diff", width: 62 }, // the Diff and PR pane (CAM-2390)
  { key: "files", label: "Files", icon: "mods/files/file.svg", kind: "mod", mod: "files", width: 66 },
  { key: "queue", label: "Queue", icon: "mods/astrolabe-queue/queue.svg", kind: "mod", mod: "astrolabe-queue", width: 70 },
  { key: "timeline", label: "Timeline", icon: "mods/astrolabe-timeline/timeline.svg", kind: "mod", mod: "astrolabe-timeline", agent: true, width: 84 }, // what the agent was asked, live
  { key: "studio", label: "Studio", icon: "mods/astrolabe-studio/studio.svg", kind: "studio", mod: "astrolabe-studio", width: 74 }, // the Cadence Studio page (CAM-2996)
  { key: "folio", label: "Folio", icon: "mods/astrolabe-folio/folio.svg", kind: "mod", mod: "astrolabe-folio", width: 66 }, // Study deliverables shelf (CAM-3631)
];
export const ICON_WIDTH = 30;

// The person can hide any chip in the layout's options (`chip_<key>`, a switch that defaults on).
// Only an explicit false hides one: a layout without the option shows every chip.
export const chipShown = (key, options) => options?.[`chip_${key}`] !== false;

// Every fork macOS build carries the browser; nothing a mod can read says whether this one does.
export const shownToggles = (platform, options) => TOGGLES.filter((t) => (t.kind !== "browser" || platform === "macos") && chipShown(t.key, options));

// A browser the person opened: never an agent-profile page or a chromeless relay session page.
const personBrowser = (browsers, id) => browsers.some((b) => b.browser === id && b.profile === "person" && b.chrome === "full");

// FORK(astrolabe-studio): the Studio page, by its title or as one the chip opened (`known`: ids). A mod reads a
// page's host and title, never its address.
export const studioPage = (b, known = null) => b?.profile === "person" && b.url === "https://claude.ai" && (/^Cadence Studio\b/.test(b.title ?? "") || known?.has(b.browser) === true);
// The pages in a tab that came after a press on the chip, which has no title yet to know them by.
export const opened = (panes, browsers, { tab, before }) => panes.filter((p) => p.tab === tab && p.browser && !before.has(p.browser))
  .filter((p) => browsers.some((b) => b.browser === p.browser && b.profile === "person" && b.url === "https://claude.ai")).map((p) => p.browser);

const shows = (toggle, p, browsers, known) => {
  if (toggle.kind === "mod") return p.mod === toggle.mod;
  const studio = Boolean(p.browser) && studioPage(browsers.find((b) => b.browser === p.browser), known);
  return toggle.kind === "studio" ? studio || p.mod === toggle.mod : Boolean(p.browser) && !studio && personBrowser(browsers, p.browser);
};

// The panes a toggle stands for in one tab. FORK(scenes): `off`: the ones a scene put off screen
// instead, which the button brings back.
export function openPanes(toggle, panes, browsers, tab, off = false, known = null) {
  return panes.filter((p) => p.tab === tab && (p.hidden === true) === off && shows(toggle, p, browsers, known));
}

export const litToggles = (toggles, panes, browsers, tab, known = null) => tab ? toggles.filter((t) => openPanes(t, panes, browsers, tab, false, known).length > 0).map((t) => t.key) : [];

// The tab's only pane: closing it would close the tab, and a space's last tab takes the space.
export const lonePane = (panes, tab) => panes.filter((p) => p.tab === tab && p.hidden !== true).length <= 1;

// One command for one click, or null. Open splits beside the tab's focused pane (else its first
// terminal pane, else its first pane); close takes the focused one of that kind, else the last.
// `lastTerminal`: the tab's terminal pane focused last (lastTerminals), whose folder a new pane
// pins when a non-terminal pane has focus (CAM-2591).
// `studio`: for the Studio chip, { known, page }: `page` is the command that opens it, null when the pane has to ask first.
export function toggleAction(key, panes, browsers, space, tab, lastTerminal = null, studio = null) {
  const toggle = TOGGLES.find((t) => t.key === key);
  if (!toggle || !tab) return null;
  const inTab = panes.filter((p) => p.tab === tab);
  const open = openPanes(toggle, panes, browsers, tab, false, studio?.known);
  if (open.length) {
    if (lonePane(panes, tab)) return null;
    const pane = open.find((p) => p.focused) ?? open[open.length - 1];
    // browser.close takes one page: a browser pane with several closes as a pane.
    return pane.mod || pane.pages?.length > 1 ? { command: "pane.close", args: { pane: pane.pane } } : { command: "browser.close", args: { browser: pane.browser } };
  }
  const away = openPanes(toggle, panes, browsers, tab, true, studio?.known);
  if (away.length) return { command: "pane.focus", args: { pane: away[away.length - 1].pane } };
  const target = inTab.find((p) => p.focused) ?? inTab.find((p) => p.terminal) ?? inTab[0];
  if (!target) return null;
  if (studio?.page) return studio.page(target.pane);
  if (toggle.kind === "browser") return { command: "browser.open", args: { url: "about:blank", place: "right", pane: target.pane } };
  // A new pane takes focus, and a mod or browser pane has no folder: pin the tab's terminal's
  // folder (the focused terminal, else the one focused last, else the first), else the space's.
  // With several terminals in different folders, the one the person last worked in decides.
  const terminal = inTab.find((p) => p.focused && p.terminal) ?? inTab.find((p) => p.terminal && p.pane === lastTerminal) ?? inTab.find((p) => p.terminal);
  const props = { bare: true, folder: terminal?.cwd || space?.folder || null, on: space?.machine ?? null };
  // The tab's agent: the focused agent pane, else the first. A comment from the Doc pane goes there.
  if (toggle.agent) props.agent = (inTab.find((p) => p.focused && p.terminal && p.program?.agent) ?? inTab.find((p) => p.terminal && p.program?.agent))?.terminal ?? null;
  return { command: "pane.split", args: { direction: "right", pane: target.pane, mod: toggle.mod, props } };
}

// The cost chip's one command (CAM-2386): close this tab's Cost pane when one is open (never the
// tab's only pane), else ask the background astrolabe-cost copy to open one. Null: nothing to do.
export const costPane = (panes, tab) => (tab ? panes.find((p) => p.tab === tab && p.mod === "astrolabe-cost") ?? null : null);
export function costAction(panes, tab) {
  const open = costPane(panes, tab);
  if (!open) return { command: "astrolabe-cost.open", args: {} };
  return lonePane(panes, tab) ? null : { command: "pane.close", args: { pane: open.pane } };
}

// Each tab's terminal pane focused last: `last` (tab -> pane id) with this look's focused terminal
// panes put in, and tabs or panes that are gone dropped. → { last, changed }
export function lastTerminals(last, panes) {
  const out = new Map();
  const live = new Set(panes.filter((p) => p.terminal).map((p) => `${p.tab}\n${p.pane}`));
  for (const [tab, pane] of last instanceof Map ? last : []) if (live.has(`${tab}\n${pane}`)) out.set(tab, pane);
  for (const p of panes) if (p.focused && p.terminal) out.set(p.tab, p.pane);
  const changed = !(last instanceof Map) || out.size !== last.size || [...out].some(([tab, pane]) => last.get(tab) !== pane);
  return { last: changed ? out : last, changed };
}

// FORK(palette-tidy): the command palette on the astrolabe layout. fork.js and main.js
// still collect the entries and run them; this file names, arranges and draws them. Off
// that layout nothing here runs and the palette stays upstream's.
//
// - Nothing typed: Recent, This agent, Start an agent in (one row per project), Browse.
//   A Browse row opens a category in place; Backspace in the empty field goes back.
// - Typed: a word matches where a word starts, so "rate" finds "rate limit" and not
//   "Quit". Scattered letters count only when no word does ("Closest matches").
// - A project is one row: Enter starts it in a terminal, Cmd/Ctrl+Enter as a chat. Its
//   right side is the grant's harness and mode first, so a long folder is what gets cut.
// - "Start a chat in": the open spaces' folders. Return lists who to chat with there (chats.js), as
//   Tab does on a project of this computer. The Results pane opens the palette on that list alone.

import { div, svg } from "gpui-kit";
import { h_flex, v_flex, Input } from "gpui-base";
import { props, settings, shared, spaces, theme, window as win } from "herdr";
import { chatsIn, chatsWith } from "./chats.js";
import { tilde } from "./fork.js";

export const on = () => shared("layout") === "astrolabe";

const ROW_H = 32;
const HEAD_H = 28;
// The list's most, and what the field, the footer and the padding take beside it.
const LIST_MAX = 560;
const AROUND = 120;
const RECENT_MAX = 3;
const PROJECTS_MAX = 3;
const CLOSEST_MAX = 8;

const ICONS = {
  tabs: "mods/workspace-chrome/layers.svg", pane: "mods/pane/split-right.svg", folder: "mods/workspace-chrome/folder.svg",
  agents: "frame/welcome/bot.svg", hand: "mods/pane/forward.svg", move: "mods/pane/move.svg", tools: "frame/palette/sliders.svg",
  capture: "mods/workspace-chrome/square-pen.svg", web: "mods/pane/globe.svg", terminal: "mods/workspace-chrome/terminal.svg",
  look: "frame/settings/palette.svg", app: "mods/workspace-chrome/settings.svg", chat: "frame/welcome/messages.svg",
};

// The Browse rows. `projects` shows only when some projects don't fit on the first view.
export const CATEGORIES = [
  { cat: "projects", title: "All projects", icon: ICONS.folder },
  { cat: "tabs", title: "Tabs, panes and spaces", icon: ICONS.tabs },
  { cat: "agents", title: "Agents and tools", icon: ICONS.agents },
  { cat: "web", title: "Browser and terminal", icon: ICONS.web },
  { cat: "look", title: "Layouts and themes", icon: ICONS.look },
  { cat: "app", title: "App", icon: ICONS.app },
];

// Each group's category and icon, in the order a category lists them. A group not named
// here (a mod's own) joins "Agents and tools" under its own heading.
const GROUPS = {
  Tab: ["tabs", ICONS.tabs], Pane: ["tabs", ICONS.pane], Space: ["tabs", ICONS.folder],
  Agent: ["agents", ICONS.agents], "Start a chat in": ["agents", ICONS.chat], Tools: ["agents", ICONS.tools], Mods: ["agents", ICONS.tools],
  Browser: ["web", ICONS.web], Terminal: ["web", ICONS.terminal],
  Layout: ["look", ICONS.look], Theme: ["look", ICONS.look],
  App: ["app", ICONS.app], Window: ["app", ICONS.app],
};

// Plain names, by entry id without its empty arguments: [title, group, more words to find
// it by]. A null title keeps the entry's own.
const NAMES = {
  "pane.rename": ["Rename pane", "Pane"],
  "sheet-pane.focus-address": ["Focus the address bar", "Browser", "url"],
  "browser.copy_url": ["Copy page address", "Browser", "url link"],
  "browser.markdown": ["Copy page as markdown", "Browser"],
  "browser.find": ["Find in page", "Browser", "search"],
  "browser.open_external": ["Open in my browser", "Browser", "external safari chrome default"],
  "browser.print": ["Print page", "Browser"],
  "browser.undo_profile": ["Undo profile switch", "Browser", "account"],
  "browser.extension_action": ["Open the browser extension", "Browser"],
  "browser.agent_browser_setup": ["Set up agent browsing", "Browser", "agent-browser provider"],
  "terminal.search": ["Search terminal", "Terminal", "find"],
  "terminal.paste_image": ["Paste image", "Terminal", "clipboard screenshot"],
  "terminal.select_all": ["Select all", "Terminal"],
  "terminal.select": ["Start a selection", "Terminal"],
  "terminal.clear_selection": ["Clear selection", "Terminal"],
  "app.help": ["Keyboard shortcuts", "App", "keys keybindings help"],
  "app.feedback": ["Send feedback", "App", "bug report"],
  "app.check_updates": ["Check for updates", "App", "version"],
  "app.download_update": ["Download update", "App", "version"],
  "app.update": ["Restart to update", "App", "version install"],
  "app.update_core": ["Update herdr-core", "App", "version"],
  "app.restart": ["Restart", "App", "relaunch"],
  "app.test_notification": ["Send a test notification", "App"],
  "app.quit": ["Quit", "App", "exit herdr astrolabe"],
  "open-folder.pick": ["Open folder…", "Space", "project directory"],
  "held.reopen": ["Reopen a closed space or tab", "Space", "held undo closed space tab"],
  "session.flip": ["Switch this agent between terminal and chat", "Agent", "flip session"],
  "pane.stop": ["Stop what this pane is doing", "Pane", "cancel"],
  "scene.keep": ["Save changes to this pane setup", "Tab", "keep scene arrangement"],
  "scene.new": ["Save as a new pane setup", "Tab", "new scene arrangement"],
  "scene.back": ["Undo the last pane setup change", "Tab", "back scene arrangement"],
  "space-groups.up": [null, "Space"],
  "space-groups.down": [null, "Space"],
  "astrolabe-projects.home": ["Home", "App", "projects start"],
  "astrolabe-projects.main": ["Show tabs", "Tab", "home back"],
  "astrolabe-needs-you.oldest-ask": ["Go to the oldest ask", "Agent", "jump needs you blocked waiting"],
  "astrolabe-agents.view": ["Group agents by project or state", "Tools", "sidebar view switch"],
  "astrolabe-agents.fold": ["Collapse or expand the sidebar", "Tools", "toggle hide show narrow"],
  "astrolabe-asks.show": ["Open Needs you", "Tools", "asks panel approvals"],
  "astrolabe-asks.parked": ["Open Parked", "Tools", "parked terminals ended bring back"],
  "astrolabe-asks.refresh": ["Refresh Needs you", "Tools", "asks panel reload"],
  "astrolabe-needs-you.refresh": ["Rescan for reviews", "Tools", "needs you queue refresh"],
  "astrolabe-cost.open": ["Open cost and limits", "Tools", "rate limit spend usage money tokens"],
  "name-sync.follow": ["Follow the agent's name", "Tools", "sync tab rename"],
  "threads.preview": ["Preview agent labels", "Tools", "threads show"],
  "threads.relabel": ["Relabel agents from the rules", "Tools", "threads"],
  "threads.on": ["Turn agent labels on", "Tools", "threads"],
  "threads.off": ["Turn agent labels off", "Tools", "threads"],
  "auto-sort.preview": ["Preview auto-sort", "Tools", "show move"],
  "auto-sort.on": ["Turn auto-sort on", "Tools"],
  "auto-sort.off": ["Turn auto-sort off", "Tools"],
};

// Commands that do nothing without an argument, as the choices they take.
const CHOICES = {
  "browser.zoom": [["Zoom page in", { step: "in" }, "bigger"], ["Zoom page out", { step: "out" }, "smaller"], ["Reset page zoom", { step: "reset" }, "100%"]],
  "browser.viewport": [["Show page at phone size", { preset: "phone" }, "viewport mobile screen"], ["Show page at tablet size", { preset: "tablet" }, "viewport mobile screen"], ["Fit page to the pane", { preset: "fit" }, "viewport screen size reset"]],
  "terminal.scroll": [["Scroll to the top", { to: "top" }, "history oldest"], ["Scroll to the bottom", { to: "bottom" }, "latest live"]],
};

const CAPTURE = 'mod.open:{"name":"astrolabe-capture"}';
const RECAP = "astrolabe-asks.show:recap";
const capital = (s) => s.replace(/^./u, (c) => c.toUpperCase());

// An entry as this palette shows it: `title`, `sub` (its group), `cat`, `icon`, `words`.
// `id`, `name` and `args` never change, so Recent and what runs stay the same.
function dress(e, title, sub, more = "") {
  const [cat, icon] = Object.hasOwn(GROUPS, sub) ? GROUPS[sub] : ["agents", ICONS.tools];
  const own = e.fork === "handoff" ? ICONS.hand : e.fork === "move" ? ICONS.move : e.id === CAPTURE ? ICONS.capture : icon;
  // The old title stays findable; the app's long descriptions don't, once a name says it.
  return { ...e, title, sub, cat, icon: own, words: `${title === e.title ? "" : e.title} ${more || e.words || ""}` };
}

const OWN_HEADS = new Set(["Mod", "Mods", "This agent", "Go to", "Go to, by task", "Start an agent in", "Start an agent in, by harness, mode or folder", "Start a chat in", "Start a Results chat in", "Do", "Closest matches", "Recent", "Browse", "Chat", "Results chat: can add to Results and open panes"]);

// The group a row not named above belongs to. fork.js's own rows carry `fork`; a mod can
// write any group text, so "Go to" or "This agent" from one is just a mod's row.
function groupOf(e) {
  if (e.id === RECAP || e.id === CAPTURE) return "Tools";
  if (e.fork) return "Agent";
  if (e.chatHere) return "Start a chat in";
  return OWN_HEADS.has(String(e.group).replace(/[\p{Cf}\p{Default_Ignorable_Code_Point}]/gu, "").replace(/\s+/g, " ").trim()) ? "Mods" : e.group;
}

export function arrange(all) {
  const ids = new Set(all.map((e) => e.id));
  const out = [];
  for (const e of all) {
    if (e.project || e.agent) continue; // drawn by projects() and sessions()
    // On this layout it opens the same list as astrolabe-asks.show.
    if (e.id === "astrolabe-needs-you.open:{}" && ids.has("astrolabe-asks.show:{}")) continue;
    // It needs a name; "Pane setups: rename this one" asks for it.
    if (e.id === "scene.name:{}") continue;
    const bare = e.id === `${e.name}:{}`;
    // A mod.json palette entry (`modArgs`) keeps the title its mod gave it.
    const theirs = Object.hasOwn(e, "modArgs");
    if (bare && !theirs && Object.hasOwn(CHOICES, e.name)) {
      for (const [title, args, words] of CHOICES[e.name]) out.push(dress({ ...e, args, words, id: `${e.name}:${JSON.stringify(args)}` }, title, e.group));
    } else if (bare && !theirs && Object.hasOwn(NAMES, e.name)) {
      const [title, sub, more] = NAMES[e.name];
      out.push(dress(e, title ?? e.title, sub, more));
    } else if (e.name === "app.theme" && !theirs) out.push(dress(e, capital(e.title.replace(/^Theme: /, "")), "Theme", "theme colors look"));
    else if (e.name === "layout.switch" && e.args?.name && !theirs) out.push(dress(e, e.title.replace(/^Layout: /, ""), "Layout", `layout ${e.words}`));
    else out.push(dress(e, e.title, groupOf(e)));
  }
  return out;
}

// One row per project: its terminal start, with its chat start on Cmd/Ctrl+Enter. A
// project that only starts as a chat has just that. Two starts join only when every field
// that decides what runs agrees (`project.key`), so the row shows what either key starts.
export function projects(all) {
  const by = new Map();
  for (const e of all) {
    if (!e.project) continue;
    const p = by.get(e.project.key) ?? {};
    if (e.name === "session.start") p.chat ??= e;
    else p.start ??= e;
    by.set(e.project.key, p);
  }
  const list = [...by.values()];
  return list.map(({ start, chat }) => {
    const e = start ?? chat;
    const { name, folder } = e.project;
    // Two records of one name: say which folder, even when it ends in the name.
    const twin = list.filter((x) => (x.start ?? x.chat).project.name === name).length > 1;
    const meta = twin && folder && !e.project.meta.endsWith(folder) ? `${e.project.meta} · ${folder}` : e.project.meta;
    return { ...e, title: name, meta, chat: start ? chat ?? null : null, chatOnly: !start, cat: "projects", words: `${e.words} ${chat?.words ?? ""} ${meta}` };
  });
}

// A session says its project, and its program too when another there has the same name.
function sessions(all) {
  const list = all.filter((e) => e.agent), same = (a, b) => a.title === b.title && a.agent.space === b.agent.space;
  return list.map((e) => ({ ...e, meta: [list.filter((x) => same(x, e)).length > 1 && e.agent.program?.name, e.agent.meta].filter(Boolean).join(" · ") }));
}

// ---- matching

const fold = (s) => s.toLowerCase().replace(/[’‘]/g, "'");
// The words of `s`: [word, where it starts].
const wordsOf = (s) => [...fold(s).matchAll(/[^\s:.,\-_/()·"]+/g)].map((m) => [m[0], m.index]);

// Where each typed word starts a word of `title`: [[start, length]…], or null.
export function hitsIn(typed, title) {
  const left = wordsOf(title);
  const hits = [];
  for (const w of typed) {
    const i = left.findIndex(([word]) => word.startsWith(w));
    if (i < 0) return null;
    hits.push([left[i][1], w.length]);
    left.splice(i, 1);
  }
  return hits.sort((a, b) => a[0] - b[0]);
}

// { tier, hits }: 0 the title starts with it, 1 the title has it, 2 its other words do.
function match(typed, e) {
  const hits = hitsIn(typed, e.title);
  if (hits) return { tier: hits[0]?.[0] === 0 ? 0 : 1, hits };
  const more = wordsOf(`${e.title} ${e.sub ?? ""} ${e.words ?? ""}`);
  return typed.every((w) => more.some(([word]) => word.startsWith(w))) ? { tier: 2, hits: [] } : null;
}

// Consecutive positions as [[start, length]…], for the letters `fuzzy` matched.
const runs = (at) => at.reduce((out, i) => {
  const last = out.at(-1);
  if (last && last[0] + last[1] === i) last[1]++;
  else out.push([i, 1]);
  return out;
}, []);

// ---- the rows: [{ e, head, hits, tag }]

// Where an entry, or any chat started in a project's folder, is in Recent; Infinity when it isn't.
// One spelling for a folder: a space says /Users/me/x where the projects file says ~/x.
const plainFolder = (folder) => (typeof folder === "string" ? tilde(folder).replace(/\/+$/, "") : null);
function chatStartedIn(id) {
  if (!id.startsWith("session.start:")) return null;
  try { return plainFolder(JSON.parse(id.slice("session.start:".length)).folder); } catch { return null; }
}
const chatFolder = (e) => plainFolder(e.chatHere?.folder ?? (e.project?.here ? e.project.root : null));
function recency(view, e) {
  const folder = chatFolder(e);
  const at = [view.recent.indexOf(e.id), folder ? view.recent.findIndex((id) => chatStartedIn(id) === folder) : -1].filter((i) => i >= 0);
  return at.length ? Math.min(...at) : Infinity;
}

function home(view, all) {
  const list = arrange(all);
  const mine = list.filter((e) => e.fork);
  // The ones started last come first; the rest keep the projects file's order.
  const starts = projects(all).map((e, i) => ({ e, i, at: recency(view, e) })).sort((a, b) => (a.at === b.at ? a.i - b.i : a.at - b.at)).map((x) => x.e);
  // FORK(palette-chats): a chat started in a folder with no project is Recent as that folder.
  const chatted = (id) => list.find((e) => e.chatHere && recency({ recent: [id] }, e) === 0 && !starts.some((p) => chatFolder(p) === chatFolder(e)));
  const byId = (id) => list.find((e) => e.id === id && !mine.includes(e)) ?? chatted(id);
  const recent = [...new Set(view.recent.map(byId).filter(Boolean))].slice(0, RECENT_MAX);
  const browse = CATEGORIES.filter((c) => (c.cat === "projects" ? starts.length > PROJECTS_MAX : true)).map((c) => ({ ...c, id: `category:${c.cat}`, browse: true }));
  const under = (head) => (e) => ({ e, head });
  // FORK(palette-chats): with no project to start in, a chat in an open folder.
  const folders = starts.length ? [] : list.filter((e) => e.chatHere && !recent.includes(e));
  const said = (e) => (e.chatHere ? { ...e, title: `Start a chat in ${e.title}` } : e);
  return [...recent.map(said).map(under("Recent")), ...mine.map(under("This agent")), ...starts.slice(0, PROJECTS_MAX).map(under("Start an agent in")), ...folders.slice(0, PROJECTS_MAX).map(under("Start a chat in")), ...browse.map(under("Browse"))];
}

function category(all, cat) {
  if (cat === "projects") return projects(all).map((e) => ({ e, head: "Start an agent in" }));
  // A direction kept for Recent ("Split right") is already in its family's row here.
  const families = new Set(all.filter((e) => e.family).map((e) => e.name));
  const list = arrange(all).filter((e) => e.cat === cat && (e.family || !families.has(e.name)));
  const order = Object.keys(GROUPS);
  const at = (e) => (order.indexOf(e.sub) + 1 || order.length + 1);
  // Groups stay together: the known ones in their order, then each mod's own as it came.
  const subs = [...new Set([...list].sort((a, b) => at(a) - at(b)).map((e) => e.sub))];
  // Layouts by name come before the commands about them.
  const first = (e) => (e.name === "layout.switch" && e.args?.name ? 0 : 1);
  return subs.flatMap((sub) => list.filter((e) => e.sub === sub).sort((a, b) => first(a) - first(b)).map((e) => ({ e, head: sub })));
}

function search(view, all, fuzzy) {
  const typed = wordsOf(view.query).map(([w]) => w);
  const recentAt = (e) => Math.min(recency(view, e), 99);
  const pool = [...sessions(all), ...projects(all), ...arrange(all)].filter((e) => !view.cat || e.cat === view.cat);
  const tagOf = (e) => e.sub ?? "";
  let found = typed.length ? pool.map((e, i) => ({ e, i, ...match(typed, e) })).filter((r) => r.hits) : [];
  // One or two letters start some describing word of nearly everything: names alone, if any match.
  if (typed.join("").length < 3 && found.some((r) => r.tier < 2)) found = found.filter((r) => r.tier < 2);
  if (!found.length) {
    const q = fold(view.query).replace(/\s+/g, "");
    return pool.map((e) => ({ e, m: fuzzy(q, e.title) })).filter((r) => r.m).sort((a, b) => b.m.score - a.m.score).slice(0, CLOSEST_MAX)
      .map(({ e, m }) => ({ e, head: "Closest matches", hits: runs(m.hits), tag: tagOf(e) }));
  }
  // An agent's own Hand and Move rows repeat its name, so they follow the plain commands.
  const rank = (r) => r.tier + (r.e.fork ? 3 : 0);
  found.sort((a, b) => rank(a) - rank(b) || recentAt(a.e) - recentAt(b.e) || a.i - b.i);
  const section = (head, keep) => found.filter(keep).map((r) => ({ e: r.e, head, hits: r.hits, tag: tagOf(r.e) }));
  const session = (r) => Boolean(r.e.agent);
  const project = (r) => Boolean(r.e.project);
  // FORK(palette-chats): "chat" asks for these, so they come first; "harbor" finds that space's agents first.
  // By their other words alone ("new", "open") they come after the commands.
  const folders = (keep) => section("Start a chat in", (r) => Boolean(r.e.chatHere) && keep(r)).map((r) => ({ ...r, tag: "" }));
  const asked = typed.some((w) => w.length > 2 && "chat".startsWith(w));
  return [
    ...(asked ? folders(() => true) : []),
    ...section("Go to", (r) => session(r) && r.tier < 2),
    ...section("Start an agent in", (r) => project(r) && r.tier < 2),
    ...(asked ? [] : folders((r) => r.tier < 2)),
    ...section("Do", (r) => !session(r) && !project(r) && !r.e.chatHere),
    ...(asked ? [] : folders((r) => r.tier === 2)),
    ...section("Go to, by task", (r) => session(r) && r.tier === 2),
    ...section("Start an agent in, by harness, mode or folder", (r) => project(r) && r.tier === 2),
  ];
}

// FORK(palette-chats): the agents to chat with in the project or folder `view.with`, narrowed by name.
const agentsFor = ({ key, folder, study, found }) => (key ? chatsWith(key, found) : chatsIn(folder, found, study));
const lastChat = (view, list) => Math.min(...list.map((e) => view.recent.indexOf(e.id)).filter((i) => i >= 0));
function chats(view) {
  const list = agentsFor(view.with)?.rows ?? [], last = lastChat(view, list), typed = wordsOf(view.query).map(([w]) => w);
  return list.map((e) => ({ e: { ...e, icon: ICONS.chat, beside: true }, head: e.head, hits: typed.length ? hitsIn(typed, e.title) : [], tag: view.recent.indexOf(e.id) === last ? "Last used" : "" })).filter((r) => r.hits);
}

// The folders alone, by name or folder: the Results pane's "Start a Results chat" opens the palette on this.
const STUDY = "study";
export function openFor(view) {
  if (props()?.start !== STUDY) return;
  view.cat = STUDY;
  view.until = Date.now() + HELD; // a Return typed elsewhere as it opens isn't for it
}
function folders(view, all) {
  const typed = wordsOf(view.query).map(([w]) => w);
  return arrange(all).filter((e) => e.chatHere).map((e) => ({ e, head: "Start a Results chat in", ...match(typed, { title: e.title, words: e.meta }) })).filter((r) => r.hits);
}

export function rows(view, all, fuzzy) {
  if (view.cat === CHATS) return chats(view);
  if (view.cat === STUDY) return folders(view, all);
  if (view.query.trim()) return search(view, all, fuzzy);
  return view.cat ? category(all, view.cat) : home(view, all);
}

// ---- moving in and out, and running

function show(view, cat, at, cx) {
  view.cat = cat;
  view.query = "";
  view.input.set_value("");
  view.at = at;
  view.scroll = 0;
  view.input.focus();
  cx.notify();
}

// FORK(palette-chats): Tab, or Return on a folder. A row of a project on another machine has no chats, so it stays put.
const CHATS = "chats";
const canChat = (e) => Boolean(e?.project?.here || e?.chatHere);
function openChats(view, e, cx) {
  if (!canChat(e)) return;
  const back = { cat: view.cat, query: view.query };
  const found = shared("astrolabe.acp_presets");
  // The folder is said when the row said it.
  view.with = e.chatHere ? { id: e.id, name: e.chatHere.name, says: e.meta, folder: e.chatHere.folder, study: view.cat === STUDY, found, back }
    : { id: e.id, key: e.project.key, name: e.project.name, says: e.project.folder && e.meta.endsWith(e.project.folder) ? e.project.folder : null, found, back };
  show(view, CHATS, 0, cx);
  // The agent started here last is one Return away.
  view.at = Math.max(0, chats(view).findIndex((r) => r.tag));
}

// The field has the keyboard, and it lets Tab go on to the window, which would move the keyboard
// to the next input. A binding of the palette's own comes before that one. Bound once per run.
let bound = false;
export function bindTab(cx) {
  if (bound) return;
  bound = true;
  cx.bind_keys([{ keystroke: "tab", action: "palette_chats", context: "ForkPalette" }]);
}

function leave(view, cx) {
  const from = view.cat;
  if (from === STUDY) return; // opened on it: there is nothing behind it
  if (from === CHATS) {
    const { id, key, back } = view.with;
    show(view, back.cat, 0, cx);
    view.query = back.query;
    view.input.set_value(back.query);
    view.at = Math.max(0, view.rows().findIndex((r) => (key ? r.e.project?.key === key : r.e.id === id)));
    return;
  }
  show(view, null, 0, cx);
  view.at = Math.max(0, view.rows().findIndex((r) => r.e.browse && r.e.cat === from));
}

// A held Return or a double-click that opened a list must not run its first row too. The field's submit
// doesn't say that the key is held, so for this long a press there counts as a repeat: X11's first comes
// after 660 ms (src/fork/text_menu.rs). Each dropped press waits as long again, since a slow keyboard
// setting repeats several hundred ms apart.
const HELD = 750, DOUBLE_CLICK = 500;
// Enter or a click on a row: a category opens; `chat` (Cmd/Ctrl) picks a project's chat start.
export function choose(view, row, chat, cx, clicked = false) {
  const e = row?.e;
  if (!e) return;
  const now = Date.now(), wait = clicked ? DOUBLE_CLICK : HELD;
  // Typing or an arrow key since then means the press is for this list.
  if (view.cat && !view.query && now < (view.until ?? 0)) {
    view.until = Math.max(view.until, now + wait);
    return;
  }
  if (e.browse || e.chatHere) view.until = now + wait;
  if (e.browse) return show(view, e.cat, 0, cx);
  if (e.chatHere) return openChats(view, e, cx);
  view.go(chat && e.chat ? e.chat : e);
}

// ---- drawing

function titleEl(t, text, hits, lit) {
  const base = lit ? t.foreground : t.muted;
  if (!hits?.length) return div().truncate().text_color(base).child(text);
  const parts = [];
  let at = 0;
  for (const [start, n] of hits) {
    if (start > at) parts.push([text.slice(at, start), false]);
    parts.push([text.slice(start, start + n), true]);
    at = start + n;
  }
  if (at < text.length) parts.push([text.slice(at), false]);
  return h_flex().min_w(0).overflow_hidden().children(parts.map(([s, hit]) => div().flex_none().text_color(hit ? t.ansi13 ?? t.foreground : base).child(s.replace(/ /g, "\u00a0"))));
}

// The sidebar's marks for an agent's status.
function statusEl(t, status) {
  const slot = div().w(14).flex_none().flex().items_center().justify_center();
  if (status === "working") return slot.child(svg("mods/workspace-chrome/spinner.svg").id("pl-spin").size(12).text_color(t.working ?? t.dim).spin(900));
  if (status === "blocked") return slot.child(div().size(7).rounded(999).bg(t.accent));
  if (status === "done") return slot.child(div().size(7).rounded(999).bg(t.done ?? t.dim));
  if (status === "idle") return slot.child(div().size(7).rounded(999).border(1.5).border_color(t.idle ?? t.dim));
  return slot;
}

function iconEl(t, e, colors) {
  const slot = div().w(16).flex_none().flex().items_center().justify_center();
  if (e.project || e.agent) return slot.child(div().size(9).rounded(999).bg((e.agent ? colors.ids.get(e.agent.space) : colors.names.get(e.project.name)) ?? t.dim));
  return slot.child(svg(e.icon).size(15).text_color(t.dim));
}

// The Astrolabe look's hue for a color a space took by itself: parts.js projectHue, in an app file
// that can't import a mod's (scripts/fork/palette-tidy.test.ts holds the two equal).
const PROJECT_TOKENS = ["ansi6", "ansi3", "ansi4", "ansi5", "ansi2", "ansi1"];
export function hue(t, token) {
  const i = PROJECT_TOKENS.indexOf(token), hues = [t.hue1, t.hue2, t.hue3];
  return i < 0 || !t.needs || !t.needs_fill || !t.needs_ink || !hues.every(Boolean) ? null : hues[i % 3];
}

// A project's color is its space's, as the sidebar draws it (shared "space.colors").
function projectColors(t) {
  const kept = shared("space.colors") ?? {};
  const ids = new Map(), names = new Map(); // a project not open yet is known by its name alone
  for (const s of spaces() ?? []) {
    const c = typeof kept[s.id] === "string" ? kept[s.id] : "ansi6"; // astrolabe-agents tree.js DEFAULT_COLOR
    const color = /^#[0-9a-f]{6}$/i.test(c) ? c : hue(t, c) ?? t[c] ?? t.dim;
    ids.set(s.id, color);
    names.set(s.name, color);
  }
  return { ids, names };
}

// The list's height: what the rows take, up to what fits the popup (85% of the window). render() asks
// for the most, whatever is listed, so the palette never changes size while you type.
export function listHeight(total, height, zoom) {
  return Math.min(total, LIST_MAX, Math.max(ROW_H * 4, Math.floor((height * 0.85) / (zoom || 1)) - AROUND));
}

export function render(view, list, keyLabel) {
  const t = theme();
  view.at = Math.max(0, Math.min(view.at, list.length - 1));
  // Each row and heading at a fixed y, placed from its edges as main.js does, so rounding
  // can't drift the selection off the list.
  const tops = [];
  let y = 0;
  list.forEach((r, i) => {
    const head = i === 0 || r.head !== list[i - 1].head;
    tops.push({ head, title: y, row: y + (head ? HEAD_H : 0) });
    y += (head ? HEAD_H : 0) + ROW_H;
  });
  // FORK(palette-chats): the agents this computer lacks, under the ones it has.
  const missing = view.cat === CHATS && !view.query.trim() ? agentsFor(view.with)?.missing ?? [] : [];
  const note = y;
  if (missing.length) y += HEAD_H;
  const high = listHeight(LIST_MAX, globalThis.window.viewport_size().height, settings().zoom);
  view.maxScroll = Math.max(0, y - high);
  const from = (i) => (tops[i].head ? tops[i].title : tops[i].row);
  const sel = tops[view.at];
  if (sel) {
    if (from(view.at) < view.scroll) view.scroll = from(view.at);
    if (sel.row + ROW_H > view.scroll + high) view.scroll = sel.row + ROW_H - high;
  }
  view.scroll = Math.max(0, Math.min(view.scroll, view.maxScroll));
  const place = (el, start, end) => el.absolute().left(0).right(0).top(start - view.scroll).bottom(high - (end - view.scroll));
  const visible = (start, end) => end > view.scroll && start < view.scroll + high;
  const colors = list.some((r) => r.e.project || r.e.agent) ? projectColors(t) : null;
  // One icon down a whole category says nothing, so only projects keep theirs there.
  const chatting = view.cat === CHATS;
  const icons = !view.cat || Boolean(view.query.trim());

  const drawn = [];
  list.forEach((r, i) => {
    const { head, title, row } = tops[i];
    if (head && visible(title, row)) drawn.push(place(h_flex(), title, row).px(10).pb(4).items_end().text_size(12).text_color(t.dim).child(r.head));
    if (!visible(row, row + ROW_H)) return;
    const { e } = r;
    const lit = i === view.at;
    const key = e.browse ? "" : keyLabel(e);
    const side = (text) => div().flex_none().text_size(12).text_color(t.dim).child(text);
    drawn.push(
      place(h_flex(), row, row + ROW_H).id(`pl-${i}`).px(10).gap(10).items_center().rounded(6).cursor_pointer().text_size(13)
        .when(lit, (el) => el.bg(t.selected))
        .hover((s) => s.bg(lit ? t.selected : t.hover))
        .active((s) => s.bg("#00000033"))
        .on_click((ev, cx) => choose(view, r, Boolean(ev?.modifiers?.platform || ev?.modifiers?.control), cx, true))
        .when(icons || Boolean(e.project) || chatting, (el) => el.child(iconEl(t, e, colors)))
        // A long name is cut before the meta's harness and mode are (240 of the row's 540 px).
        .child(div().when(Boolean(e.meta), (d) => d.flex_none().max_w(240)).when(!e.meta, (d) => d.flex_1()).min_w(0).overflow_hidden().child(titleEl(t, e.title, r.hits, lit)))
        .when(Boolean(e.meta), (el) => el.child(h_flex().flex_1().min_w(0).when(!e.beside, (d) => d.justify_end()).child(div().min_w(0).truncate().text_size(12).text_color(t.dim).child(e.meta))))
        .when(Boolean(r.tag), (el) => el.child(side(r.tag)))
        .when(Boolean(key), (el) => el.child(side(key)))
        .when(Boolean(e.agent), (el) => el.child(statusEl(t, e.agent.status)))
        .when(Boolean(e.browse), (el) => el.child(svg("mods/workspace-chrome/chevron-right.svg").size(12).flex_none().text_color(t.dim))),
    );
  });

  if (missing.length && visible(note, y)) drawn.push(place(h_flex(), note, y).px(10).items_end().text_size(12).text_color(t.dim).child(div().min_w(0).truncate().child(`Not installed: ${missing.join(", ")}`)));

  const here = list[view.at]?.e;
  const mac = win()?.platform === "macos";
  const inside = chatting ? { title: `${view.with.study ? "Results chat" : "Chat"} in ${view.with.name}${view.with.says ? ` (${view.with.says})` : ""}` } : view.cat === STUDY ? { title: "Results chat" } : CATEGORIES.find((c) => c.cat === view.cat);
  const does = !here ? null : chatting ? "start" : here.browse ? "open" : here.chatHere ? "choose an agent" : here.project ? (here.chatOnly ? "start as a chat" : "start in a terminal") : here.agent ? "go to it" : "run";
  const hints = [does && ["↵", does], here?.chat && [mac ? "⌘↵" : "Ctrl ↵", "start as a chat"], canChat(here) && !here.chatHere && ["Tab", "chat with…"], inside && view.cat !== STUDY && !view.query && ["⌫", "back"], ["Esc", "close"]].filter(Boolean);

  return v_flex()
    .id("palette")
    .track_focus(view.handle)
    .key_context("ForkPalette")
    .on_action("palette_chats", (_ev, cx) => openChats(view, list[view.at]?.e, cx))
    .w_full()
    .min_h(0)
    .p(12)
    .gap(4)
    .bg(t.popover)
    .on_key_down((ev, cx) => {
      const k = ev.key;
      const page = Math.max(1, Math.floor(high / ROW_H) - 1);
      if (k === "escape") return view.close();
      // The field passes Backspace on only when it is empty. A held one was deleting text.
      if (k === "backspace" && view.cat && !view.query && !ev.is_held) leave(view, cx);
      else if (k === "down") view.at = Math.max(0, Math.min(view.at + 1, list.length - 1));
      else if (k === "up") view.at = Math.max(view.at - 1, 0);
      else if (k === "pagedown") view.at = Math.max(0, Math.min(view.at + page, list.length - 1));
      else if (k === "pageup") view.at = Math.max(view.at - page, 0);
      else return;
      view.until = 0;
      cx.stop_propagation();
      cx.notify();
    })
    .child(
      h_flex().h(40).flex_none().px(10).gap(10).items_center().rounded(8).bg(t.chrome ?? t.background)
        .when(!inside, (el) => el.child(svg("mods/workspace-chrome/search.svg").size(15).flex_none().text_color(t.dim)))
        .when(Boolean(inside), (el) => el.child(
          div().id("pl-back").flex_none().px(8).h(22).flex().items_center().rounded(6).bg(t.selected).text_size(12).text_color(t.foreground).cursor_pointer()
            .hover((s) => s.bg(t.hover)).active((s) => s.bg("#00000033"))
            .on_click((_ev, cx) => leave(view, cx)).child(div().max_w(320).truncate().child(inside.title))))
        .child(Input.new(view.input).flex_1().h_full().text_size(13).text_color(t.foreground)),
    )
    .child(
      list.length
        ? div().id("palette-rows").relative().h(high).flex_none().overflow_hidden()
            .on_scroll_wheel((ev, cx) => {
              view.scroll = Math.max(0, Math.min(view.scroll - ev.delta.y, view.maxScroll));
              // The selection stays on screen, so the next frame doesn't scroll back to it.
              while (view.at < list.length - 1 && from(view.at) < view.scroll) view.at++;
              while (view.at > 0 && tops[view.at].row + ROW_H > view.scroll + high) view.at--;
              cx.notify();
            })
            .children(drawn)
        : div().h(high).flex_none().px(10).py(16).text_size(13).text_color(t.dim).child(chatting && !view.query ? (view.with.study ? `No agent here can use Results yet. Install one of: ${missing.join(", ")}.` : "This project can't start a chat now.") : view.cat === STUDY && !view.query ? "No folder of this computer is open." : `Nothing matches "${view.query}".`),
    )
    .child(
      h_flex().flex_none().mt(4).pt(10).px(10).gap(16).border_t_1().border_color(t.border).text_size(12).text_color(t.dim)
        .children(hints.map(([key, what]) => h_flex().gap(6).items_center().child(div().text_color(t.muted).child(key)).child(what))),
    );
}

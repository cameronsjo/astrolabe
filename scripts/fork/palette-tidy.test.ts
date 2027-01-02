// FORK(palette-tidy): the command palette on the astrolabe layout (defaults/frame/palette/tidy.js),
// run through the shipped main.js, fork.js, command table and mod.json files.
import { beforeEach, expect, test } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { inlineForkImports } from "./inline-fork-imports";

const root = new URL("../../", import.meta.url);
const read = (p: string) => readFile(new URL(p, root), "utf8");

// The real command table, as `commands()` returns it (docs/commands.md is generated from it).
const table = (await read("docs/commands.md")).split(/^## /m).slice(1).map((part) => {
  const [head, about] = part.split("\n\n");
  return { name: head.replaceAll("`", ""), about, args: [...part.matchAll(/^\| `(\w+)` \| (yes|no) \|$/gm)].map(([, name, required]) => ({ name, required: required === "yes" })) };
});
const mods = new Map<string, any>();
for (const m of await readdir(new URL("defaults/mods/", root))) {
  const raw = await read(`defaults/mods/${m}/mod.json`).catch(() => null);
  if (raw) mods.set(m, JSON.parse(raw));
}

// A recording stand-in for the elements.
class El {
  nodes: any[] = [];
  calls: Record<string, any[]> = {};
  constructor() {
    const proxy: any = new Proxy(this, {
      get: (o: any, k: string) => k in o ? o[k] : (...a: any[]) => {
        if (k === "child") o.nodes.push(a[0]);
        else if (k === "children") o.nodes.push(...a[0]);
        else if (k === "when") { if (a[0]) a[1](proxy); }
        else o.calls[k] = a;
        return proxy;
      },
    });
    return proxy;
  }
}
const el = () => new El() as any;
const textOf = (n: any): string[] => typeof n === "string" ? [n.replace(/\u00a0/g, " ")] : (n?.nodes ?? []).flatMap(textOf);
const find = (n: any, id: string): any => n?.calls?.id?.[0] === id ? n : (n?.nodes ?? []).map((c: any) => find(c, id)).find(Boolean);

const store: Record<string, string> = {};
let sharedState: Record<string, any> = {};
let tree: any = null;
let agentList: any[] = [];
let ran: any[] = [];
let overlays: any[] = [];
let viewport = { width: 1280, height: 820 };
let zoom = 1;
let asking: any = {};
let spacesNow: null | (() => any[]) = null;
const pi = { key: "pi", name: "Pi", icon: "icons/pi.svg", tint: true };
const values: Record<string, any> = {
  View: class {}, div: el, svg: el, image: el, v_flex: el, h_flex: el, Input: { new: el }, InputState: { new: () => ({ on() {}, focus() {}, value: () => "" }) },
  theme: () => ({ foreground: "fg", muted: "muted", dim: "dim", border: "border", accent: "gold", selected: "sel", hover: "hov", ansi6: "cyan", ansi13: "violet" }),
  window: () => ({ platform: "macos" }), win: () => ({ platform: "macos" }),
  keys: () => [{ section: "global", keys: "cmd-t", action: "tab.new" }],
  commands: () => table, layouts: () => ["main", "astrolabe"], shared: (k: string) => sharedState[k] ?? null, setShared: () => {}, layout: () => tree,
  themes: () => [{ name: "artificer-dark", light: false }, { name: "ink", light: false }], settings: () => ({ dark: true, zoom }),
  appHome: () => "/h", home: () => "/Users/me", agents: () => agentList, terminals: () => [], panes: () => [], focused: () => ({ space: "s1", tab: "t1", pane: "p1", terminal: "a1" }),
  spaces: () => spacesNow?.() ?? [{ id: "s1", name: "alpha", tabs: [{ id: "t1", panes: 2 }, { id: "t2", panes: 1 }] }],
  readdir: async () => [...mods.keys()], fs: { readdir: async () => [...mods.keys()], readFile: async (p: string) => values.readFile(p) },
  exists: async () => true, readFile: async (p: string) => JSON.stringify(mods.get(p.split("/").at(-2)!)), readTextFile: async () => null, exec: async () => ({ code: 1, stdout: "" }),
  run: (name: string, args: any) => ran.push([name, args]), openOverlay: (o: any) => overlays.push(o), closeOverlay: () => {}, props: () => ({ overlay: "palette", ...asking }),
  localStorage: { getItem: (k: string) => store[k] ?? null, setItem: (k: string, v: string) => { store[k] = v; } },
  globalThis: { window: { viewport_size: () => viewport } },
};
const source = (await inlineForkImports(await read("defaults/frame/palette/main.js"), new URL("defaults/frame/palette/", root)))
  .replace(/^import .*;[^\n]*\n/gm, "").replace("export default class Palette", "class Palette").replace("export async function modPalettes", "async function modPalettes");
const { Palette, modPalettes, tidy, fork } = new Function(...Object.keys(values), `${source}\nreturn { Palette, modPalettes, tidy, fork };`)(...Object.values(values));
await fork.load(() => {});
const listedMods = await modPalettes("/h");

const project = (name: string, o: any = {}) => {
  const p = { startable: true, name, harness: "claude", mode: "manual", model: "opus", folder: `~/src/${name}`, machine: null, ...o };
  return { ...p, grant: fork.projectGrant(p) };
};
const agent = (address: string, name: string, tab: string, status = "idle") => ({ address, pane: `p${address}`, space: "s1", space_name: "alpha", tab, tab_name: "", pane_name: name, title: name, status, program: pi });

function open(query = "", recent: string[] = []) {
  const view = new Palette();
  Object.assign(view, { query, recent, mods: listedMods, at: 0, scroll: 0, handle: {} });
  view.input = { value: () => view.query, set_value: (v: string) => { view.query = v; }, focus() {} };
  return view;
}
const cx = { notify() {}, stop_propagation() {} };
const titles = (view: any) => view.rows().map((r: any) => r.e.title);
const heads = (view: any) => [...new Set(view.rows().map((r: any) => r.head))];
const key = (view: any, k: string, more = {}) => view.render().calls.on_key_down[0]({ key: k, ...more }, cx);

beforeEach(() => {
  for (const k of Object.keys(store)) delete store[k];
  sharedState = { layout: "astrolabe", "astrolabe.projects": { projects: [project("alpha"), project("beta", { harness: "codex", mode: "read-only", model: null })] } };
  agentList = [agent("a1", "build", "t1", "working"), agent("a2", "release notes", "t2", "done"), agent("a3", "reviews", "t2")];
  ran = []; overlays = []; viewport = { width: 1280, height: 820 }; zoom = 1;
});

test("opens on Recent, This agent, Start an agent in and Browse, and fits without scrolling", () => {
  const view = open("", ["tab.new:{}", "pane.zoom:{}", "app.quit:{}", "tab.close:{}"]);
  expect(heads(view)).toEqual(["Recent", "This agent", "Start an agent in", "Browse"]);
  expect(titles(view)).toEqual([
    "New tab", "Zoom pane", "Quit",
    "Hand build to another agent…", "Move build to its own tab",
    "alpha", "beta",
    "Tabs, panes and spaces", "Agents and tools", "Browser and terminal", "Layouts and themes", "App",
  ]);
  view.render();
  expect(view.maxScroll).toBe(0);
  // Off the astrolabe layout nothing changes: upstream's one long list.
  sharedState.layout = "main";
  expect(heads(open())).toContain("Tab");
  expect(heads(open())).not.toContain("Browse");
});

test("a project is one row: Enter starts the terminal, Cmd+Enter the chat, harness and mode first", () => {
  sharedState["astrolabe.projects"].projects.push(project("lib", { folder: "~/a/very/long/way/to/elsewhere" }), project("only", { harness: "acp", mode: null, model: null }));
  const view = open();
  const rows = tidy.projects(fork.entries([], "", []));
  expect(rows.map((e: any) => [e.title, e.meta, Boolean(e.chat), e.chatOnly])).toEqual([
    ["alpha", "Claude Code · asks first · opus", true, false],
    ["beta", "Codex · read-only", true, false],
    ["lib", "Claude Code · asks first · opus · ~/a/very/long/way/to/elsewhere", true, false],
    ["only", "ACP (agy)", false, true],
  ]);
  const alpha = view.rows().find((r: any) => r.e.title === "alpha");
  tidy.choose(view, alpha, false, cx);
  expect(ran.at(-1)[0]).toMatch(/^astrolabe-projects\.start:alpha:[0-9a-f]{8}:=/);
  tidy.choose(view, alpha, true, cx);
  expect(ran.at(-1)).toEqual(["session.start", { harness: "claude-code", folder: "~/src/alpha", model: "opus", permission_mode: "manual" }]);
  // Cmd+Enter on a row with no chat start runs the row.
  tidy.choose(view, { e: tidy.arrange(fork.entries([], "", [])).find((e: any) => e.name === "astrolabe-projects.home") }, true, cx);
  expect(ran.at(-1)[0]).toBe("astrolabe-projects.home");
});

test("Close tab and Close pane close Home while it covers the tab", () => {
  const view = open();
  const stack = (active: string) => ({ id: "root", children: [{ id: "work-main", type: "stack", active, children: [{ id: "main" }, { id: "first-open", content: { mod: "astrolabe-asks", props: { part: "home" } } }] }] });
  const close = (name: string, active: string, args = {}) => {
    tree = stack(active);
    tidy.choose(view, { e: { id: `${name}:{}`, name, args } }, false, cx);
    tree = null;
    return ran.at(-1);
  };
  for (const name of ["tab.close", "pane.close"]) {
    expect(close(name, "first-open")).toEqual(["astrolabe-projects.home_close", {}]);
    expect(close(name, "main")).toEqual([name, {}]);
    expect(view.recent[0]).toBe(`${name}:{}`);
  }
  expect(close("tab.next", "first-open")[0]).toBe("tab.next");
  expect(close("tab.close", "first-open", { id: "t2" })).toEqual(["tab.close", { id: "t2" }]);
  // A copy of the layout has Home too, with upstream's list.
  sharedState.layout = "astrolabe-2";
  tree = stack("first-open");
  view.go({ id: "tab.close:{}", name: "tab.close", args: {} });
  tree = null;
  expect(ran.at(-1)[0]).toBe("astrolabe-projects.home_close");
});

test("the projects started last come first; past three, the rest are behind All projects", () => {
  sharedState["astrolabe.projects"].projects = ["a", "b", "c", "d", "e"].map((n) => project(n));
  const ids = Object.fromEntries(tidy.projects(fork.entries([], "", [])).map((e: any) => [e.title, e]));
  const view = open("", ["tab.new:{}", ids.d.chat.id, ids.b.id]);
  expect(view.rows().filter((r: any) => r.head === "Start an agent in").map((r: any) => r.e.title)).toEqual(["d", "b", "a"]);
  // Any chat started there counts, not only the project's own.
  expect(open("", [`session.start:${JSON.stringify({ harness: "acp", folder: "~/src/e", preset: "agy" })}`]).rows().find((r: any) => r.head === "Start an agent in").e.title).toBe("e");
  // Recent doesn't repeat them.
  expect(view.rows().filter((r: any) => r.head === "Recent").map((r: any) => r.e.title)).toEqual(["New tab"]);
  const all = view.rows().find((r: any) => r.e.title === "All projects");
  tidy.choose(view, all, false, cx);
  expect(titles(view)).toEqual(["a", "b", "c", "d", "e"]);
});

test("a category opens in place; Backspace in the empty field goes back to its row", () => {
  const view = open();
  view.at = titles(view).indexOf("Layouts and themes");
  tidy.choose(view, view.rows()[view.at], false, cx);
  expect(ran).toEqual([]);
  expect([view.at, heads(view)]).toEqual([0, ["Layout", "Theme"]]);
  expect(titles(view)).toEqual(expect.arrayContaining(["Astrolabe", "Next layout", "Artificer dark", "Ink"]));
  expect(textOf(view.render())).toEqual(expect.arrayContaining(["Layouts and themes", "back"]));
  // Typing searches inside it; Backspace with text, or held down, stays.
  view.query = "ink";
  expect(titles(view)).toEqual(["Ink"]);
  key(view, "backspace");
  expect(view.cat).toBe("look");
  view.query = "";
  key(view, "backspace", { is_held: true });
  expect(view.cat).toBe("look");
  key(view, "backspace");
  expect(view.cat).toBeNull();
  expect(titles(view)[view.at]).toBe("Layouts and themes");
  key(view, "backspace");
  expect(heads(view)).toContain("Browse");
});

test("every command is in one category, and typing at the top finds each by its name", () => {
  const all = tidy.arrange(fork.entries(entriesOf(open()), "", []));
  const inCats = tidy.CATEGORIES.filter((c: any) => c.cat !== "projects").flatMap((c: any) => { const v = open(); v.cat = c.cat; return v.rows().map((r: any) => r.e.id); });
  expect([...inCats].sort()).toEqual(all.map((e: any) => e.id).sort());
  expect(new Set(inCats).size).toBe(inCats.length);
  for (const e of all) if (!e.family && e.group !== "This agent") expect(titles(open(e.title)), e.title).toContain(e.title);
});

// main.js's own entries(), read through a layout where rows() returns them whole.
function entriesOf(view: any) {
  sharedState.layout = "main";
  const list = view.rows().map((r: any) => r.e).filter((e: any) => !e.family && e.group !== "Mods");
  sharedState.layout = "astrolabe";
  const split = { name: "pane.split", group: "Pane", words: "" };
  const go = { name: "pane.go", group: "Pane", words: "" }, swap = { name: "pane.swap", group: "Pane", words: "" };
  return [...list, ...[split, go, swap].map((f) => ({ ...f, args: { direction: "right" }, title: `${f.name} right`, id: `${f.name}:{"direction":"right"}` }))];
}

test("words match where they start: rate finds cost and limits, not Quit", () => {
  expect(titles(open("rate"))).toEqual(["Open cost and limits"]);
  const re = open("re");
  expect(heads(re).slice(0, 2)).toEqual(["Go to", "Do"]);
  expect(titles(re).slice(0, 2)).toEqual(["release notes", "reviews"]);
  // Two letters look at names only: What's new ("release") and beta ("read-only") stay out.
  expect(titles(re)).not.toContain("What's new");
  expect(titles(re)).not.toContain("beta");
  expect(titles(open("read"))).toContain("beta");
  // An agent's Hand and Move rows follow the plain commands.
  const t = titles(re);
  expect(t.indexOf("Hand reviews to another agent…")).toBeGreaterThan(t.indexOf("Rename tab"));
  // All the words, in any order, across the title and what else describes it.
  expect(titles(open("tab new"))[0]).toBe("New tab");
  expect(titles(open("start alpha"))).toContain("alpha");
  expect(titles(open("theme ink"))).toEqual(["Ink"]);
  // An old name still finds it.
  expect(titles(open("copy url"))).toContain("Copy page address");
  // Letters scattered through a title only when no word matches; then nothing.
  const loose = open("nwtb");
  expect(heads(loose)).toEqual(["Closest matches"]);
  expect(titles(loose)).toContain("New tab");
  expect(titles(open("qzxj"))).toEqual([]);
  expect(textOf(open("qzxj").render())).toContain('Nothing matches "qzxj".');
  expect(titles(open("chat alpha"))).toEqual(["alpha"]);
});

test("a row never shows one start and runs another: records that differ stay apart", () => {
  // The same name twice, which projects.json refuses but another writer of the shared list could publish.
  sharedState["astrolabe.projects"].projects = [project("alpha", { harness: "codex", mode: "read-only", model: null }), project("alpha", { mode: "acceptEdits", folder: "~/old/alpha" })];
  const rows = tidy.projects(fork.entries([], "", []));
  expect(rows.map((e: any) => [e.title, e.meta])).toEqual([
    ["alpha", "Codex · read-only · ~/src/alpha"],
    ["alpha", "Claude Code · accepts edits · opus · ~/old/alpha"],
  ]);
  expect(rows.map((e: any) => [e.chat.args.harness, e.chat.args.folder, e.chat.args.permission_mode])).toEqual([["codex", "~/src/alpha", "read-only"], ["claude-code", "~/old/alpha", "acceptEdits"]]);
});

test("a mod's row can't pose as a session or as this agent's", () => {
  const mod = (group: string) => ({ name: "tab.close", args: { id: "t2" }, group, title: "build", words: "", modArgs: [], id: `x:${group}` });
  for (const group of ["Go to", "Go to, by task", "Start an agent in", "Start an agent in, by harness, mode or folder", "Do", "Closest matches", "Browse", "This agent"]) {
    expect(tidy.arrange([mod(group)])[0]).toMatchObject({ sub: "Mods", cat: "agents", icon: expect.any(String) });
    const typed = tidy.rows({ query: "build", recent: [], cat: null }, [mod(group)], () => null);
    expect(typed.map((r: any) => [r.head, r.tag])).toEqual([["Do", "Mods"]]);
    expect(tidy.rows({ query: "", recent: [], cat: null }, [mod(group)], () => null).map((r: any) => r.head)).not.toContain("This agent");
  }
});

test("a direction in Recent isn't listed again in its category", () => {
  const right = 'pane.split:{"direction":"right"}';
  const view = open("", [right]);
  expect(titles(view)[0]).toBe("Split right");
  view.cat = "tabs";
  expect(titles(view)).toContain("Split pane…");
  expect(titles(view)).not.toContain("Split right");
});

test("a session matched only by its words comes after the commands", () => {
  const all = [{ name: "tab.close", args: {}, group: "Tab", title: "Close tab", words: "", id: "tab.close:{}" }, { name: "agent.focus", args: {}, group: "Sessions", title: "app", words: "close the loop", id: "s", agent: {} }];
  const view = { query: "close", recent: [], cat: null };
  expect(tidy.rows(view, all, () => null).map((r: any) => [r.head, r.e.title])).toEqual([["Do", "Close tab"], ["Go to, by task", "app"]]);
});

test("plain names: each named command exists, duplicates go, and nothing needs an argument it lacks", async () => {
  const src = await read("defaults/frame/palette/tidy.js");
  const known = new Set([...table.map((c) => c.name), ...[...mods.values()].flatMap((m) => (m.commands ?? []).map((c: any) => c.command))]);
  const block = (name: string) => src.slice(src.indexOf(`const ${name} = {`), src.indexOf("\n};", src.indexOf(`const ${name} = {`)));
  const named = [...`${block("NAMES")}${block("CHOICES")}`.matchAll(/^  "([\w.-]+)":/gm)].map((m) => m[1]);
  expect(named.length).toBeGreaterThan(35);
  expect(named.filter((n) => !known.has(n))).toEqual([]);
  const all = tidy.CATEGORIES.flatMap((c: any) => { const v = open(); v.cat = c.cat; return v.rows().map((r: any) => r.e); });
  const t = all.map((e: any) => e.title);
  expect(t.filter((x: string) => /^(Astrolabe|Threads|Auto-sort|Name sync|Browser): /.test(x))).toEqual([]);
  expect(t.filter((x: string) => x === "Open Needs you")).toHaveLength(1);
  expect(all.find((e: any) => e.title === "Zoom page in")).toMatchObject({ name: "browser.zoom", args: { step: "in" } });
  expect(all.some((e: any) => ["browser.zoom:{}", "browser.viewport:{}", "terminal.scroll:{}"].includes(e.id))).toBe(false);
});

test("a mod's own palette entry keeps its title, even for a command the palette renames", () => {
  const theirs = { name: "app.quit", args: {}, group: "Mod", title: "Mine", words: "", modArgs: [], id: "app.quit:{}" };
  expect(tidy.arrange([theirs])[0]).toMatchObject({ title: "Mine", sub: "Mods", cat: "agents" });
  const custom = { name: "x.y", args: {}, group: "My group", title: "Do it", words: "", modArgs: undefined, id: "x.y:{}" };
  expect(tidy.arrange([custom])[0]).toMatchObject({ sub: "My group", cat: "agents" });
  // An inherited name is not a group.
  expect(tidy.arrange([{ ...custom, group: "constructor" }])[0]).toMatchObject({ cat: "agents" });
});

test("draws the row's details, its key and a footer for the selected row", () => {
  const view = open("", ["tab.new:{}"]);
  const row = (title: string) => { const i = titles(view).indexOf(title); view.at = i; return textOf(find(view.render(), `pl-${i}`)); };
  expect(row("New tab")).toEqual(["New tab", "⌘T"]);
  expect(row("alpha")).toEqual(["alpha", "Claude Code · asks first · opus"]);
  expect(textOf(view.render())).toEqual(expect.arrayContaining(["start in a terminal", "⌘↵", "start as a chat"]));
  view.at = titles(view).indexOf("App");
  expect(textOf(view.render()).slice(-4)).toEqual(["↵", "open", "Esc", "close"]);
  // Typed: the matched letters are their own run, and the group is named.
  const typed = open("cop");
  const i = titles(typed).indexOf("Copy page address");
  expect(textOf(find(typed.render(), `pl-${i}`))).toEqual(["Cop", "y page address", "Browser"]);
});

test("a small window or a big zoom scrolls the list and keeps the selection in it", () => {
  for (const [height, z] of [[820, 1.3], [500, 1], [300, 1.5]]) {
    viewport = { width: 1000, height }; zoom = z;
    const view = open();
    for (let i = 0; i < 20; i++) key(view, "down");
    const high = find(view.render(), "palette-rows").calls.h[0];
    expect(high).toBeLessThan(560);
    expect(view.at).toBe(view.rows().length - 1);
    expect(view.scroll).toBe(view.maxScroll);
    for (let i = 0; i < 20; i++) key(view, "up");
    view.render();
    expect([view.at, view.scroll]).toEqual([0, 0]);
  }
  expect(tidy.listHeight(200, 820, 1)).toBe(200);
  expect(tidy.listHeight(5000, 2000, 1)).toBe(560);
});

test("every icon it draws ships, and layouts by name come first in their category", async () => {
  const source = await Bun.file(new URL("../../defaults/frame/palette/tidy.js", import.meta.url)).text();
  const icons = [...source.matchAll(/"([\w/-]+\.svg)"/g)].map((m) => m[1]);
  expect(icons.length).toBeGreaterThan(10);
  for (const icon of icons) expect([icon, await Bun.file(new URL(`../../defaults/${icon}`, import.meta.url)).exists()]).toEqual([icon, true]);
  const view = open("");
  view.cat = "look";
  const names = titles(view);
  expect(names.indexOf("Astrolabe")).toBeGreaterThanOrEqual(0);
  expect(names.indexOf("Astrolabe")).toBeLessThan(names.indexOf("Next layout"));
});

test("a project's rows carry its color, matches are violet, and the list never changes size", async () => {
  const parts = (await read("defaults/shared/parts.js")).replace(/^import .*$/gm, "").replace(/^export /gm, "");
  const { projectHue } = new Function("TEXT", "RADIUS", "div", "svg", `${parts}\nreturn { projectHue };`)({}, {}, el, el);
  const skin: any = { needs: "n", needs_fill: "f", needs_ink: "i", hue1: "rose", hue2: "violet", hue3: "sage" };
  for (const t of [skin, { ...skin, hue2: undefined }, {}]) for (const token of ["ansi1", "ansi2", "ansi3", "ansi4", "ansi5", "ansi6", "#123456"]) expect(tidy.hue(t, token)).toBe(projectHue(t, token));
  const all = (n: any): any[] => [n, ...(n?.nodes ?? []).flatMap(all)];
  const view = open("bui");
  const drawn = view.render(), row = find(drawn, "pl-0");
  expect(all(row).some((n) => n?.calls?.bg?.[0] === "cyan" && n.calls.rounded?.[0] === 999)).toBe(true);
  expect(all(row).find((n) => n?.calls?.text_color?.[0] === "violet")?.nodes).toEqual(["bui"]);
  expect(textOf(row)).toEqual(["bui", "ld", "alpha"]);
  const high = (query: string) => { view.query = query; const d = view.render(); return (find(d, "palette-rows") ?? all(d).find((n) => textOf(n).join("").startsWith("Nothing matches") && n.calls.h))?.calls.h[0]; };
  expect(["", "b", "bui", "zzqqx"].map(high)).toEqual([560, 560, 560, 560]);
  // Two spaces with one name keep their own colors, and two sessions with one name say their program.
  const list = [{ id: "s1", name: "alpha", tabs: [] }, { id: "s2", name: "alpha", tabs: [] }];
  spacesNow = () => list; sharedState["space.colors"] = { s2: "#aa0000" };
  agentList = [agent("a1", "build", "t1"), agent("a2", "build", "t1"), { ...agent("a3", "build", "t2"), space: "s2" }];
  view.query = "bui";
  const twins = view.render(), dot = (i: number) => all(find(twins, `pl-${i}`)).find((n) => n?.calls?.rounded?.[0] === 999)?.calls.bg[0];
  expect([dot(0), dot(1), dot(2)]).toEqual(["cyan", "cyan", "#aa0000"]);
  expect([0, 1, 2].map((i) => textOf(find(twins, `pl-${i}`)).at(-1))).toEqual(["Pi · alpha", "Pi · alpha", "alpha"]);
  spacesNow = null;
  // It is still found by the program it runs.
  view.query = "pi"; expect(titles(view)).toContain("build");
});

// FORK(palette-chats): Tab, as the app sends it: an action of the palette's own.
const tab = (view: any) => view.render().calls.on_action[1]({}, cx);
const STUDY = "Results chat: can add to Results and open panes";
const chatRows = (view: any) => view.rows().map((r: any) => [r.head, r.e.title, r.e.meta, r.tag]);

test("Tab on a project lists who to chat with there: its own agent first, then careful ones, then the study agents that are here", () => {
  sharedState["astrolabe.acp_presets"] = { installed: ["agy", "pi-acp", "claude-acp", "/bin/sh"] };
  const view = open();
  view.at = titles(view).indexOf("alpha");
  expect(textOf(view.render())).toEqual(expect.arrayContaining(["Tab", "chat with…"]));
  tab(view);
  expect(chatRows(view)).toEqual([
    ["Chat", "Claude Code", "Asks first · opus", ""], ["Chat", "Codex", "Read-only", ""],
    [STUDY, "Antigravity", "Asks when it decides to", ""], [STUDY, "Claude", "Asks when it decides to", ""], [STUDY, "Pi", "No permission control", ""],
  ]);
  const drawn = textOf(view.render());
  expect(drawn).toEqual(expect.arrayContaining(["Chat in alpha", "Not installed: Gemini, OpenCode, Codex for Results", "start", "back"]));
  expect(drawn).not.toContain("chat with…");
  const starts = view.rows().map((r: any) => { view.until = 0; tidy.choose(view, r, false, cx); return ran.at(-1); });
  const folder = "~/src/alpha";
  expect(starts).toEqual([
    ["session.start", { harness: "claude-code", folder, model: "opus", permission_mode: "manual" }],
    ["session.start", { harness: "codex", folder, permission_mode: "read-only" }],
    ...["agy", "claude-acp", "pi-acp"].map((preset) => ["session.start", { harness: "acp", folder, preset }]),
  ]);
});

test("the agent last started in a project is lit, typing narrows by name, and Backspace goes back to the project", () => {
  sharedState["astrolabe.acp_presets"] = { installed: ["agy", "gemini"] };
  const view = open("bet", [`session.start:${JSON.stringify({ harness: "acp", folder: "~/src/beta", preset: "gemini" })}`]);
  tab(view);
  expect([view.query, view.rows()[view.at].e.title, view.rows()[view.at].tag]).toEqual(["", "Gemini", "Last used"]);
  // Codex is this project's own; Claude Code comes with the mode that asks.
  expect(chatRows(view).slice(0, 2)).toEqual([["Chat", "Codex", "Read-only", ""], ["Chat", "Claude Code", "Asks first", ""]]);
  // An agent found while the list is open waits for the next time: nothing moves under Return.
  sharedState["astrolabe.acp_presets"] = { installed: ["agy", "pi-acp", "claude-acp", "gemini"] };
  expect(view.rows()[view.at].e.title).toBe("Gemini");
  view.query = "anti";
  expect(titles(view)).toEqual(["Antigravity"]);
  expect(textOf(view.render()).join()).not.toContain("Not installed");
  view.query = "";
  tab(view); // a row that is no project: nothing happens
  key(view, "backspace");
  expect([view.cat ?? null, view.query, view.rows()[view.at].e.title]).toEqual([null, "bet", "beta"]);
});

test("chats are only for a project of this computer that is still as it was checked", () => {
  const list = sharedState["astrolabe.projects"].projects;
  list.push(project("far", { machine: "harbor" }), project("study", { harness: "acp", mode: null, model: null, folder: "~/elsewhere" }));
  const view = open("far");
  expect(textOf(view.render())).not.toContain("chat with…");
  tab(view); expect(view.cat ?? null).toBeNull();
  // The app hasn't said what is installed: the one agent the palette always offered, and none called missing.
  view.query = "study"; tab(view);
  expect(view.rows().filter((r: any) => r.head === STUDY).map((r: any) => r.e.title)).toEqual(["Antigravity"]);
  expect(textOf(view.render())).toContain("Chat in study (~/elsewhere)");
  expect(textOf(view.render()).join()).not.toContain("Not installed");
  list.at(-1).folder = "~/other"; // no longer what its grant says
  expect(view.rows()).toEqual([]);
  expect(textOf(view.render())).toContain("This project can't start a chat now.");
  // Two of one name: the list says which folder, as their rows did.
  list.push(project("alpha", { folder: "~/old/alpha" }));
  const twin = open("alpha");
  twin.at = twin.rows().findIndex((r: any) => r.e.meta?.endsWith("~/old/alpha"));
  tab(twin);
  expect(textOf(twin.render())).toContain("Chat in alpha (~/old/alpha)");
  // A list that isn't one, and one that names nothing the app allows.
  for (const installed of ["agy", ["rm", "constructor"]]) {
    sharedState["astrolabe.acp_presets"] = { installed };
    const v = open("alpha"); tab(v);
    expect(v.rows().filter((r: any) => r.head === STUDY).length).toBe(installed === "agy" ? 1 : 0);
  }
});

test("typing chat lists the open folders first; Return lists the agents, then starts the one picked", async () => {
  spacesNow = () => [
    { id: "s2", name: "beta", folder: "/Users/me/notes", machine: null, tabs: [] },
    { id: "s1", name: "alpha", active: true, folder: "/Users/me/src/alpha", machine: null, tabs: [] },
    { id: "s3", name: "far", folder: "/srv/far", machine: "box", tabs: [] },
  ];
  const rowsOf = (view: any) => view.rows().filter((r: any) => r.e.chatHere).map((r: any) => [r.head, r.e.title, r.e.meta]);
  const folders = [["Start a chat in", "alpha", "~/src/alpha"], ["Start a chat in", "notes", "~/notes"], ["Start a chat in", "Projects", "~/Projects"]];
  try {
    for (const list of [[], [project("beta")]]) {
      sharedState["astrolabe.projects"] = { projects: list };
      const view = open("chat");
      expect(view.rows().slice(0, 3).map((r: any) => [r.head, r.e.title, r.e.meta])).toEqual(folders);
      expect(rowsOf(open("notes"))).toEqual([folders[1]]);
      // With nothing typed they stand in for the projects, and give way to them.
      expect(rowsOf(open())).toEqual(list.length ? [] : folders);
    }
    const view = open("chat");
    view.at = 1;
    expect(textOf(view.render())).toContain("choose an agent");
    tidy.choose(view, view.rows()[1], false, cx);
    expect(ran).toEqual([]);
    expect(view.rows().map((r: any) => [r.head, r.e.title, r.e.meta])).toEqual([
      ["Chat", "Claude Code", "Asks first"], ["Chat", "Codex", "Read-only"],
      ["Results chat: can add to Results and open panes", "Antigravity", "Asks when it decides to"],
    ]);
    expect(textOf(view.render())).toContain("Chat in notes (~/notes)");
    // A held Return or a double-click on the folder starts nothing.
    for (let i = 0; i < 3; i++) tidy.choose(view, view.rows()[0], false, cx);
    view.until -= 660; // X11's first repeat
    tidy.choose(view, view.rows()[0], false, cx);
    expect(ran).toEqual([]);
    key(view, "backspace");
    expect([view.query, view.rows()[view.at].e.title]).toEqual(["chat", "notes"]);
    tidy.choose(view, view.rows()[view.at], false, cx);
    view.until = 0;
    tidy.choose(view, view.rows()[1], false, cx);
    expect(ran).toEqual([["session.start", { harness: "codex", folder: "/Users/me/notes", permission_mode: "read-only" }]]);
    // The one started there last is one Return away.
    const again = open("chat", [`session.start:${JSON.stringify(ran[0][1])}`]);
    tidy.choose(again, again.rows().find((r: any) => r.e.title === "notes"), false, cx);
    expect(again.rows()[again.at].e.title).toBe("Codex");
    // Recent has the folder, once, and it opens the same list.
    sharedState["astrolabe.projects"] = { projects: [] };
    const first = open("", again.recent);
    expect(first.rows().filter((r: any) => r.e.chatHere).map((r: any) => [r.head, r.e.title])).toEqual([["Recent", "Start a chat in notes"], ["Start a chat in", "alpha"], ["Start a chat in", "Projects"]]);
    tidy.choose(first, first.rows()[0], false, cx);
    expect(textOf(first.render())).toContain("Chat in notes (~/notes)");
    // The same folder in another spelling: still that chat, and a project's own row is enough.
    expect(open("", ['session.start:{"harness":"claude-code","folder":"~/notes"}']).rows()[0].e.title).toBe("Start a chat in notes");
    sharedState["astrolabe.projects"] = { projects: [project("notes", { folder: "~/notes" })] };
    expect(open("", ['session.start:{"harness":"claude-code","folder":"/Users/me/notes"}']).rows().some((r: any) => r.e.chatHere)).toBe(false);
    sharedState["astrolabe.projects"] = { projects: [] };
    // By a word every folder has, they come after the commands; by name, before.
    const words = open("new").rows();
    expect(words[0].e.chatHere).toBeUndefined();
    expect(words.at(-1).head).toBe("Start a chat in");
    expect(heads(open("notes")).filter((h) => h !== "Go to")[0]).toBe("Start a chat in");
    sharedState.layout = "main";
    expect(fork.entries([], "chat", []).some((e: any) => e.chatHere)).toBe(false);
  } finally { spacesNow = null; }
});

test("a second Return right after opening a category runs nothing, unless a key said otherwise", () => {
  const view = open();
  const at = (v: any) => v.rows().find((r: any) => r.e.browse && r.e.cat === "tabs");
  tidy.choose(view, at(view), false, cx);
  tidy.choose(view, view.rows()[0], false, cx);
  expect(ran).toEqual([]);
  key(view, "down");
  tidy.choose(view, view.rows()[0], false, cx);
  expect(ran.length).toBe(1);
  // Typing means it too, and a click waits only as long as a double-click takes.
  const other = open();
  tidy.choose(other, at(other), false, cx);
  other.query = "tab";
  tidy.choose(other, other.rows()[0], false, cx);
  expect(ran.length).toBe(2);
  const third = open();
  tidy.choose(third, at(third), false, cx, true);
  third.until -= 510;
  tidy.choose(third, third.rows()[0], false, cx, true);
  expect(ran.length).toBe(3);
});

test("a held Return starts nothing however slowly it repeats, nor does a double or triple click", () => {
  const real = Date.now;
  let now = 1_000_000;
  Date.now = () => now;
  try {
    const opened = (clicked = false) => {
      const view = open();
      tidy.choose(view, view.rows().find((r: any) => r.e.browse && r.e.cat === "tabs"), false, cx, clicked);
      return view;
    };
    for (const [first, gap] of [[660, 40], [375, 180], [500, 450], [250, 700]]) {
      const view = opened();
      now += first;
      for (let i = 0; i < 20; i += 1, now += gap) tidy.choose(view, view.rows()[0], false, cx);
      expect(ran).toEqual([]);
      now += 750; // let go
      tidy.choose(view, view.rows()[0], false, cx);
      expect(ran.splice(0).length).toBe(1);
    }
    const view = opened(true);
    for (const step of [300, 300]) { now += step; tidy.choose(view, view.rows()[0], false, cx, true); }
    expect(ran).toEqual([]);
  } finally { Date.now = real; }
});

test("Results opens the palette on the open folders, for the agents that can use it alone", () => {
  spacesNow = () => [{ id: "s1", name: "alpha", active: true, folder: "/Users/me/src/alpha", machine: null, tabs: [] }];
  asking = { start: "study" };
  try {
    const view = new Palette();
    view.init({}, { ...cx, focus_handle: () => ({}), timer: { after() {} }, spawn() {}, bind_keys() {} });
    view.input = { value: () => view.query, set_value: (v: string) => { view.query = v; }, focus() {} };
    expect(view.rows().map((r: any) => [r.head, r.e.title])).toEqual([["Start a Results chat in", "alpha"], ["Start a Results chat in", "Projects"]]);
    tidy.choose(view, view.rows()[0], false, cx); // a Return typed elsewhere as it opened
    expect(titles(view)).toEqual(["alpha", "Projects"]);
    view.query = "alp";
    expect(titles(view)).toEqual(["alpha"]);
    view.until = 0;
    tidy.choose(view, view.rows()[0], false, cx);
    expect(titles(view)).toEqual(["Antigravity"]);
    expect(textOf(view.render())).toContain("Results chat in alpha (~/src/alpha)");
    // None here: it says which would do.
    view.with.found = { installed: [] };
    expect(textOf(view.render()).join(" ")).toContain("No agent here can use Results yet. Install one of: Antigravity, ");
    key(view, "backspace");
    expect(view.rows()[0].head).toBe("Start a Results chat in");
    key(view, "backspace"); // nothing behind it
    expect(view.rows()[0].head).toBe("Start a Results chat in");
  } finally { spacesNow = null; asking = {}; }
});

test("what a mod writes as the last direction picked can't reach a chat list, and its rows can't take the study heading", () => {
  store.recent = "[]";
  sharedState["fork.palette.picked"] = { id: 'session.start:{"harness":"acp"}', family: "pane.split:family", at: Date.now() };
  expect(fork.withPicked([])).toEqual([]);
  sharedState["fork.palette.picked"] = { id: 'pane.split:{"direction":"right"}', family: "pane.split:family", at: Date.now() };
  expect(fork.withPicked([])).toEqual(['pane.split:{"direction":"right"}']);
  for (const group of ["Start a Results chat in", "Start a Results chat in\u200b", "Go\ufe0f to"]) expect(tidy.arrange([{ name: "x.y", args: {}, modArgs: {}, id: "x", title: "notes", group, words: "" }])[0].sub, group).toBe("Mods");
});

test("a folder to chat in is one the app knows, on this computer, never the home folder", async () => {
  const folders = (folder: any, more = {}) => fork.chatHereRows([{ id: "s1", active: true, folder, machine: null, ...more }]).map((e: any) => e.chatHere.folder);
  expect(folders("/w/deep")).toEqual(["/w/deep", "~/Projects"]);
  for (const f of ["", "~", "/", "/Users/me", "/Users/me/", "/w/\u202edeep", "/w/a\nb", "relative", "--flag", "/w/a/..", "/w/../b", null] as any[]) expect([f, folders(f)]).toEqual([f, ["~/Projects"]]);
  expect(folders("/Users/me/Projects/")).toEqual(["/Users/me/Projects/"]); // the same folder once
  expect(folders("/w", { machine: "box" })).toEqual([]);
  expect(fork.chatHereRows([])).toEqual([]);
  expect(fork.chatHereRows([{ active: true, folder: "/Users/Shared/Projects", machine: null }]).length).toBe(2); // not this person's home
  expect(fork.chatHereRows([{ active: true, folder: "/Users/other/Projects", machine: null }, { folder: "/Users/me/Projects", machine: null }]).map((e: any) => e.meta)).toEqual(["/Users/other/Projects", "~/Projects"]);
  // A long folder keeps its end, the part the drawn line would cut.
  const long = fork.chatHereRows([{ active: true, folder: "/Users/me/work/one/two/three/four/five/six/seven/alpha", machine: null }])[0].meta;
  expect(long).toMatch(/^….*\/six\/seven\/alpha$/);
  expect(await read("astrolabe/crates/astrolabe-relay/src/relay.rs")).toContain(`default_cwd: home.join("${fork.RELAY_FOLDER.slice(2)}")`);
});

test("the first chat in a folder asks once: Allow sends the question's key, a held or early Return doesn't", () => {
  asking = { allow: { key: "allow1", harness: "claude-code", folder: "/Users/me/notes", args: { harness: "pi", folder: "/other" } } };
  try {
    const view = new Palette();
    const c = { ...cx, focus_handle: () => ({ focus() {} }) };
    view.init({}, c);
    expect(textOf(view.render())).toEqual(["Allow chats in notes?", "~/notes. Agents you start here can read this folder and run its hooks. Astrolabe asks once per folder.", "Allow and start", "Cancel"]);
    key(view, "enter");
    const wait = () => { view.quiet -= 1000; };
    wait(); key(view, "enter", { is_held: true });
    wait(); key(view, "s"); key(view, "enter"); // the end of a line typed elsewhere
    wait(); key(view, "escape");
    expect(ran).toEqual([]);
    wait(); key(view, "enter");
    expect(ran).toEqual([["session.start", { harness: "claude-code", folder: "/Users/me/notes", allow_folder: "allow1" }]]);
    find(view.render(), "allow-yes").calls.on_click[0]();
    expect(ran.length).toBe(2);
    // Without a key it is no question of the app's.
    asking = { allow: { folder: "/Users/me/notes", args: { harness: "claude-code", folder: "/other" } } };
    const forged = new Palette();
    forged.init({}, { ...c, timer: { after() {} }, spawn() {}, bind_keys() {} });
    expect(forged.asking).toBeUndefined();
  } finally {
    asking = {};
  }
});

test("the study agents are the ones session.start allows", async () => {
  const { PRESETS } = new Function("shared", `${(await read("defaults/frame/palette/chats.js")).replace(/^import .*$/gm, "").replace(/^export /gm, "")}\nreturn { PRESETS };`)(() => null);
  const rust = /SAFE_ACP_PRESETS: &\[&str\] = &\[([^\]]*)\]/.exec(await read("src/fork/astrolabe.rs"))![1];
  expect(PRESETS.map(([p]: string[]) => p).sort()).toEqual([...rust.matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort());
});

test("commands the app names by their id read as plain words, and the old word finds them", () => {
  const entry = (name: string) => ({ name, args: {}, id: `${name}:{}`, title: name, group: "Scene", words: "" });
  const rows = tidy.arrange(["scene.keep", "scene.new", "scene.back", "scene.name", "held.reopen", "session.flip", "pane.stop"].map(entry));
  expect(rows.map((e: any) => [e.title, e.sub])).toEqual([
    ["Save changes to this pane setup", "Tab"], ["Save as a new pane setup", "Tab"], ["Undo the last pane setup change", "Tab"],
    ["Reopen a closed space or tab", "Space"], ["Switch this agent between terminal and chat", "Agent"], ["Stop what this pane is doing", "Pane"],
  ]); // scene.name needs a name: "Pane setups: rename this one" asks for it
  expect(rows.filter((e: any) => /\bscene\b/.test(e.words)).length).toBe(3);
});

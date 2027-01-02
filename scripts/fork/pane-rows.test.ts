// FORK(pane-rows): which panes the sidebar lists, where, and what a row says of a web page or a mod's pane
// (defaults/mods/astrolabe-agents/panes.js). main.js draws it; scripts/fork-mods.test.ts checks what it draws.
import { expect, test } from "bun:test";
import { readFile } from "node:fs/promises";
// @ts-ignore: a plain JS mod file
import { Folds, listed, MOD_ICONS, OTHERS, paneTabs, paneWords, site, underAgents, withItems } from "../../defaults/mods/astrolabe-agents/panes.js";
// @ts-ignore: a plain JS mod file
import { TOGGLES } from "../../defaults/mods/astrolabe-tabs/toggles.js";

const shell = (address: string, over: any = {}) => ({ address, state: "live", program: { shell: true, agent: false }, cwd: "/h/me", ...over });
const term = (tab: string, terminal: string, over: any = {}) => ({ pane: `p-${terminal}`, tab, terminal, cwd: "/h/me/api", ...over });
const mod = (tab: string, name: string, title: string, over: any = {}) => ({ pane: `p-${tab}-${name}`, tab, terminal: null, mod: name, title, name: null, ...over });
const web = (tab: string, id: string, pages: any[], over: any = {}) => ({ pane: `p-${id}`, tab, terminal: null, browser: id, title: pages[0]?.title, url: pages[0]?.url, name: null, pages: pages.map((p, i) => ({ browser: `${id}-${i}`, loading: false, failed: null, shown: i === 0, ...p })), ...over });

test("pane rows: every pane that is no agent's is listed once, in the tab row's order", () => {
  const spaces = [
    { id: "s1", name: "beta", active: true, tabs: [{ id: "a", active: true }, { id: "b" }, { id: "none" }] },
    { id: "s2", name: "relay", active: false, tabs: [{ id: "c", active: true }] },
  ];
  const terms = [shell("t1"), shell("t2"), shell("agent", { program: { agent: true } }), shell("over", { state: "exited" })];
  const panes = [term("c", "t2"), term("a", "agent"), term("a", "t1"), web("a", "b1", [{ title: "Docs", url: "https://x.test" }]), mod("b", "files", "Files"), mod("b", "astrolabe-session", "Chat", { session: "s" }), term("none", "over"), term("none", "unknown"), { pane: "odd", tab: "none", terminal: null }];
  const rows = paneTabs(spaces, panes, terms, (p: any) => p.session === "s");
  expect(rows.map((r: any) => [r.tab.id, r.space.id, r.shown, r.items.map((x: any) => x.pane), r.terminals.length])).toEqual([
    ["a", "s1", true, ["p-t1", "p-b1"], 1],
    ["b", "s1", false, ["p-b-files"], 0],
    ["c", "s2", false, ["p-t2"], 1],
  ]);
  expect(rows[0].items[0].cwd).toBe("/h/me/api");
  expect(paneTabs(null, null, null)).toEqual([]);
});

test("pane rows: a tab an agent opened stands under it, and one whose agents draw elsewhere hands its panes over", () => {
  const tab = (id: string, ...on: string[]) => withItems({ tab: { id } }, on.map((x) => ({ t: shell(x), p: {}, pane: x })));
  const parents: Record<string, string> = { mine: "a", viaHelper: "help", help: "a", orphan: "gone", loop: "loop2", loop2: "loop" };
  const say = (own: any[], guests: any[], rows = ["a", "b"]) => Object.fromEntries([...underAgents(own, guests, { rows: new Set(rows), parentOf: (x: string) => parents[x] ?? null, agentsIn: (id: string) => (id === "kid" ? ["help"] : []) })]
    .map(([k, v]: any) => [k, v.map((i: any) => [i.row.tab.id, i.beside])]));
  // Opened by it, or by a helper of its. None opened it, its agent is gone, a loop, or no terminal at all: under none.
  expect(say([tab("t1", "mine"), tab("t2", "viaHelper"), tab("t3", "orphan"), tab("t4", "loop"), tab("t5")], [])).toEqual({ a: [["t1", false], ["t2", false]] });
  expect(say([], [tab("kid", "beside")])).toEqual({ a: [["kid", true]] });
  expect(say([], [tab("kid", "beside")], ["b"])).toEqual({});
});

test("pane rows: a web page reads as its title, else its site, with its scheme and path left out", () => {
  const say = (p: any, others: any[] = []) => { const { title, detail, tip } = paneWords({ p }, others.map((x) => ({ p: x }))); return [title, detail, tip]; };
  const one = (page: any, over: any = {}) => web("a", "b1", [page], over);
  expect(say(one({ title: "Checkout | Shop", url: "https://shop.test" }))).toEqual(["Checkout | Shop", "", "Checkout | Shop · shop.test"]);
  // No title yet: a page's title is its address until it has one.
  for (const title of ["http://localhost:5173", "localhost:5173", "", undefined]) expect(say(one({ title, url: "http://localhost:5173", loading: true }))).toEqual(["localhost:5173", "", "localhost:5173"]);
  expect(say(one({ title: "", url: "" }))[0]).toBe("New page");
  expect(say(one({ title: "\u3164", url: "https://x.test" }))[0]).toBe("x.test"); // a letter that draws nothing
  expect(say(one({ title: "about:blank", url: "about:blank" }))[0]).toBe("New page");
  // Two pages with one title say their site; a name someone gave the pane leads.
  const shop = one({ title: "Shop", url: "http://localhost:3000" }), live = web("a", "b2", [{ title: "Shop", url: "https://shop.test" }]);
  expect([say(shop, [shop, live])[1], say(live, [shop, live])[1], say(shop, [shop])[1]]).toEqual(["localhost:3000", "shop.test", ""]);
  expect(say(one({ title: "Shop", url: "https://shop.test" }, { name: "staging" }))).toEqual(["staging", "", "staging · Shop · shop.test"]);
  // Several pages in one pane: the one on screen, and how many. One that failed says so first.
  expect(say(web("a", "b1", [{ title: "One", url: "https://a.test", shown: false }, { title: "Two", url: "https://b.test", shown: true }]))).toEqual(["Two", "2 pages", "Two · b.test · 2 pages"]);
  expect(say(one({ title: "localhost:4000", url: "http://localhost:4000", failed: "Nothing answers there" }))).toEqual(["localhost:4000", "didn't load", "localhost:4000 · Nothing answers there"]);
  expect(say(one({ title: `a\u202eb\nc ${"x".repeat(200)}`, url: "https://x.test" }))[0]).toMatch(/^a b c x+…$/);
  // Without the list of pages, the pane's own title.
  expect(say({ browser: "b", title: "Docs", url: "https://d.test" })[0]).toBe("Docs");
  expect(["https://a.test/x?token=1", "http://localhost:3000", "about:blank", null].map(site)).toEqual(["a.test", "localhost:3000", "", ""]);
});

test("pane rows: a mod's pane reads as its title, with the icon its button has", async () => {
  expect(paneWords({ p: mod("a", "astrolabe-diff", "Diff") })).toEqual({ title: "Diff", detail: "", tip: "Diff", icon: MOD_ICONS["astrolabe-diff"] });
  expect(paneWords({ p: mod("a", "mine", "", { name: "Board" }) }).title).toBe("Board");
  expect(paneWords({ p: mod("a", "mine", "") }).title).toBe("mine");
  expect(paneWords({ p: mod("a", "constructor", "Odd") }).icon).toBe("mods/workspace-chrome/panel-right.svg");
  expect(MOD_ICONS).toEqual(Object.fromEntries(TOGGLES.filter((x: any) => x.kind === "mod").map((x: any) => [x.mod, x.icon])));
  for (const icon of [...Object.values(MOD_ICONS), paneWords({ p: mod("a", "mine", "") }).icon, paneWords({ p: web("a", "b", []) }).icon] as string[]) expect(await readFile(new URL(`../../defaults/${icon}`, import.meta.url), "utf8")).toContain("<svg");
  const items = [{ t: shell("a"), p: {} }, { t: shell("b"), p: {} }, { t: null, p: web("a", "b", []) }, { t: null, p: mod("a", "files", "Files") }];
  expect(listed(items)).toBe("2 shells, 1 web page, Files");
});

test("pane rows: panes start folded, the button turns every tab, and a tab turned by hand is kept", () => {
  const f = new Folds(null);
  expect([f.open("a"), f.open(OTHERS)]).toEqual([false, false]);
  f.flip("a");
  expect([f.open("a"), f.open("b")]).toEqual([true, false]);
  expect(new Folds(f.text).open("a")).toBe(true);
  // Every tab, also one made later; then one folded by hand stays folded.
  f.flipAll();
  expect([f.open("a"), f.open("b"), f.open(OTHERS)]).toEqual([true, true, true]);
  f.flip("b");
  expect([f.open("a"), f.open("b")]).toEqual([true, false]);
  f.flipAll();
  expect([f.open("a"), f.open("b")]).toEqual([false, false]);
  f.flip("gone");
  f.flip(OTHERS);
  expect([f.prune(() => false), f.prune(() => false), [...f.not]]).toEqual([true, false, [OTHERS]]);
  for (const bad of ["x", "[]", "3", '{"not":3}', '{"all":1}']) expect(new Folds(bad).open("a")).toBe(false);
});

// FORK(astrolabe-studio): Studio is one web page (CAM-2996): which page is the person's, the boards saved here before,
// the pane that asks, and the tab row's chip (its rules in toggles.js; the press itself in fork-mods.test.ts).
import { test, expect } from "bun:test";
import { readFile, readdir } from "node:fs/promises";
import { inlineForkImports } from "./inline-fork-imports.ts";

const dir = new URL("../../defaults/mods/astrolabe-studio/", import.meta.url);
const S = await import(new URL("../../defaults/shared/studio.js", import.meta.url).href);
const T = await import(new URL("../../defaults/mods/astrolabe-tabs/toggles.js", import.meta.url).href);

const PAGE = "https://claude.ai/artifact/AbCdEf_123-xyz", OTHER = "https://claude.ai/artifact/ZzYyXx987654";
const board = (title: string, nodes: unknown[] = [{ id: "a", kind: "step", label: "A", x: 0, y: 0 }]) => JSON.stringify({ schema: 1, board: { id: "b", title }, nodes, links: [] });
const AT = "/h/astrolabe/studio";

// A pretend disk, and the host's calls over it.
function host(files: Record<string, string>, platform = "macos") {
  const d = { files: { ...files }, ran: [] as any[], fail: false };
  const calls = {
    home: () => "/u", appHome: () => "/h", window: () => ({ platform }),
    readTextFile: async (p: string) => d.files[p] ?? null,
    writeTextFile: async (p: string, text: string, was: string | null) => { if (d.fail || (d.files[p] ?? null) !== was) throw new Error("no"); d.files[p] = text; },
    exec: async (cmd: string, args: string[]) => {
      d.ran.push([cmd, args]);
      const windows = cmd === "cmd", folder = (windows ? args.at(-1)!.replace(/\\/g, "/") : args[0]) + "/", folders = windows ? args.includes("/ad-l") : args[args.indexOf("-type") + 1] === "d";
      const names = [...new Set(Object.keys(d.files).filter((p) => p.startsWith(folder)).map((p) => p.slice(folder.length)).filter((p) => p.includes("/") === folders).map((p) => p.split("/")[0]))];
      return names.length ? { code: 0, stdout: names.map((n) => (windows ? `${n}\r\n` : `${folder}${n}\n`)).join(""), stderr: "" } : { code: 1, stdout: "", stderr: "not there" };
    },
  };
  return { d, calls, io: S.hostIo(calls) };
}

test("studio: only a claude.ai page's link counts, in its plain form", () => {
  for (const ok of [PAGE, ` ${PAGE}/ `, PAGE.replace("/artifact", "/code/artifact"), `${PAGE}?x=1#y`]) expect(S.pageLink(ok)).toBe(PAGE);
  for (const no of ["", null, 7, "claude.ai/artifact/AbCdEf_123", PAGE.replace("https", "http"), "https://claude.ai.evil.example/artifact/AbCdEf123", "https://evil.example/https://claude.ai/artifact/AbCdEf123", "https://claude.ai/chat/AbCdEf123456", "javascript:alert(1)", `${PAGE}/../../x`, "https://claude.ai/artifact/a b"]) expect(S.pageLink(no)).toBeNull();
});

test("studio: the page chosen here wins, else the one Claude Code's skill opened; a broken file is no page", async () => {
  const at = (files: Record<string, string>) => S.studio(host(files).io);
  expect(await at({})).toEqual({ url: null, old: [] });
  const skill = { "/u/.claude/cadence/studio.json": JSON.stringify({ url: PAGE }) };
  expect((await at(skill)).url).toBe(PAGE);
  expect((await at({ ...skill, [`${AT}/page.json`]: JSON.stringify({ url: OTHER }) })).url).toBe(OTHER);
  expect((await at({ ...skill, [`${AT}/page.json`]: JSON.stringify({ url: "https://evil.example/" }) })).url).toBe(PAGE);
  for (const text of ["{", "[]", "null", '{"url":"file:///etc/passwd"}']) expect((await at({ "/u/.claude/cadence/studio.json": text })).url).toBeNull();
});

test("studio: each Claude profile's page once, on every system", async () => {
  const files = { "/u/.claude/cadence/studio.json": JSON.stringify({ url: PAGE }), "/u/.claude-work/cadence/studio.json": JSON.stringify({ url: OTHER }), "/u/.claude-copy/cadence/studio.json": JSON.stringify({ url: PAGE }), "/u/.claude-none/x/y": "", "/u/notes/x": "" };
  for (const platform of ["macos", "windows"]) expect(await S.pages(host(files, platform).io)).toEqual([{ name: "default", url: PAGE }, { name: "work", url: OTHER }]);
});

test("studio: old boards are listed by title with no empty or broken one, and their files never change", async () => {
  const files = { [`${AT}/boards/b.json`]: board("Zebra"), [`${AT}/boards/a.json`]: board("apple\n"), [`${AT}/boards/none.json`]: board("Empty", []), [`${AT}/boards/bad.json`]: "{", [`${AT}/boards/b.suggest.json`]: '{"suggestions":[]}', [`${AT}/boards/no title.json`]: board("x") };
  for (const platform of ["macos", "windows"]) {
    const { d, io } = host(files, platform);
    expect((await S.studio(io)).old).toEqual([{ file: "a", title: "apple" }, { file: "b", title: "Zebra" }]);
    expect(await S.boardText(io, "b")).toBe(files[`${AT}/boards/b.json`]);
    expect(await S.boardText(io, "../../secret")).toBeNull();
    await S.keep(io, { moved: true });
    expect((await S.studio(io)).old).toEqual([]);
    const { [`${AT}/page.json`]: kept, ...rest } = d.files;
    expect([JSON.parse(kept!), rest]).toEqual([{ moved: true }, files]);
    await S.keep(io, { url: PAGE });
    expect(JSON.parse(d.files[`${AT}/page.json`]!)).toEqual({ url: PAGE, moved: true });
  }
});

test("studio: a browser pane on macOS, the person's own browser elsewhere", () => {
  expect(S.opens(PAGE, "macos", "p1")).toEqual({ command: "browser.open", args: { url: PAGE, place: "right", pane: "p1" } });
  expect(S.opens(PAGE, "macos")).toEqual({ command: "browser.open", args: { url: PAGE, place: "right" } });
  for (const p of ["linux", "windows", undefined]) expect(S.opens(PAGE, p, "p1")).toEqual({ command: "browser.open_link", args: { url: PAGE } });
});

// ---- the chip ----

const tp = (pane: string, more: Record<string, unknown> = {}) => ({ pane, tab: "t1", terminal: null, focused: false, cwd: null, ...more });
const page = (browser: string, title: string, more = {}) => ({ browser, title, url: "https://claude.ai", profile: "person", chrome: "full", ...more });

test("chip: the Studio page lights Studio, not Web, by its title or as one the chip opened", () => {
  const panes = [tp("p1", { terminal: "1" }), tp("p2", { browser: "b1" })], lit = (b: any, known?: Set<string>) => T.litToggles(T.TOGGLES, panes, [b], "t1", known);
  expect(lit(page("b1", "Cadence Studio"))).toEqual(["studio"]);
  expect(lit(page("b1", ""))).toEqual(["web"]);
  expect(lit(page("b1", ""), new Set(["b1"]))).toEqual(["studio"]);
  // Another site with the same title, a page that moved on, and an agent's page are not Studio.
  expect(lit(page("b1", "Cadence Studio", { url: "https://evil.example" }), new Set(["b1"]))).toEqual(["web"]);
  expect(lit(page("b1", "Cadence Studio", { profile: "agent" }), new Set(["b1"]))).toEqual([]);
  expect(T.litToggles(T.TOGGLES, [tp("p1", { terminal: "1" }), tp("p3", { mod: "astrolabe-studio" })], [], "t1")).toEqual(["studio"]);
});

test("chip: it opens the page, or the pane that asks, and closes either; Web leaves Studio's page alone", () => {
  const one = [tp("p1", { terminal: "1", cwd: "/a", focused: true })], act = (key: string, panes: any[], browsers: any[] = [], studio: any = null) => T.toggleAction(key, panes, browsers, null, "t1", null, studio);
  expect(act("studio", one, [], { known: new Set(), page: (pane: string) => S.opens(PAGE, "macos", pane) })).toEqual(S.opens(PAGE, "macos", "p1"));
  expect(act("studio", one)).toEqual({ command: "pane.split", args: { direction: "right", pane: "p1", mod: "astrolabe-studio", props: { bare: true, folder: "/a", on: null } } });
  const open = [...one, tp("p2", { browser: "b1" })], b = [page("b1", "Cadence Studio")];
  expect(act("studio", open, b)).toEqual({ command: "browser.close", args: { browser: "b1" } });
  expect(act("web", open, b)?.command).toBe("browser.open");
  expect(act("studio", [...one, tp("p3", { mod: "astrolabe-studio" })])).toEqual({ command: "pane.close", args: { pane: "p3" } });
});

test("chip: the page it opened is known once it is there, and another new pane is not taken for it", () => {
  const at = { tab: "t1", before: new Set(["b1"]) }, panes = [tp("p1", { browser: "b1" }), tp("p2", { browser: "b2" }), tp("p3", { browser: "b3" }), { ...tp("p4", { browser: "b4" }), tab: "t2" }];
  expect(T.opened(panes, [page("b1", ""), page("b2", ""), page("b3", "", { url: "https://example.com" }), page("b4", "")], at)).toEqual(["b2"]);
  expect(T.opened(panes, [], at)).toEqual([]);
});

// ---- the pane that asks ----

async function pane(files: Record<string, string>, platform = "macos") {
  const source = (await inlineForkImports(await readFile(new URL("main.js", dir), "utf8"), dir)).replace(/^import \{[^}]*\} from "[^"]+";/gm, "").replace("export default class", "class");
  const { d, calls } = host(files, platform), words: string[] = [], on = new Map<string, any>(), ran: any[] = [];
  const el = (): any => {
    let id = "";
    const self: any = new Proxy(() => {}, { get: (_t, k) => {
      if (k === "then" || typeof k !== "string") return undefined;
      if (k === "when") return (c: unknown, f: (e: any) => any) => { if (c) f(self); return self; };
      if (k === "id") return (x: string) => { id = x; return self; };
      if (k === "child") return (x: unknown) => { if (typeof x === "string") words.push(x); return self; };
      if (k.startsWith("on_")) return (...a: any[]) => { on.set(`${id} ${k}`, a.at(-1)); return self; };
      return () => self;
    } });
    return self;
  };
  const cx: any = { clip: null, write_to_clipboard: (text: string) => { cx.clip = text; }, notify() {}, spawn: (f: any) => { void f(cx); }, timer: { after() {}, every() {} }, focus_handle: () => ({ focus() {}, is_focused: () => false }) };
  const box: any = { text: "", on: {} as Record<string, any> };
  const env: Record<string, unknown> = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, Input: { new: el }, InputState: { new: () => ({ on: (k: string, f: any) => { box.on[k] = f; }, value: () => box.text }) },
    ...calls, checking: () => false, copyId: () => 1, settings: () => ({ zoom: 1 }), shared: () => null, execStoppable: () => { throw new Error("no"); }, nextCommand: () => new Promise(() => {}),
    focused: () => ({ pane: "p9" }), panes: () => [{ pane: "p9", mod: "astrolabe-studio" }], run: (...a: any[]) => { ran.push(a); return null; },
    theme: () => new Proxy({}, { get: () => "#202020" }),
  };
  const Studio = new Function(...Object.keys(env), `${source}; return Studio;`)(...Object.values(env));
  const view = new Studio(), settle = () => new Promise((done) => setTimeout(done, 5));
  view.init({}, cx);
  await settle();
  const draw = () => { words.length = 0; on.clear(); view.render(cx); return words; };
  const press = async (id: string) => { draw(); on.get(`${id} on_click`)({}, cx); await settle(); };
  return { d, cx, ran, box, draw, press, settle };
}

test("pane: with no page it takes a pasted link, or another Claude profile's page, and opens it in its own place", async () => {
  const p = await pane({ "/u/.claude-work/cadence/studio.json": JSON.stringify({ url: OTHER }) });
  expect(p.draw()).toEqual(expect.arrayContaining(["Which page is your Studio?", "Use this page", "Use the one from your “work” Claude profile"]));
  p.box.text = "https://example.com/"; await p.press("studio-use");
  expect(p.ran).toEqual([]);
  expect(p.draw().join(" ")).toContain("isn't a Studio page's link");
  p.box.on.change({}, p.cx); p.box.text = `${PAGE}?x=1`; await p.press("studio-use");
  expect(JSON.parse(p.d.files[`${AT}/page.json`]!)).toEqual({ url: PAGE });
  expect(p.ran).toEqual([["browser.open", { url: PAGE, place: "right", pane: "p9" }], ["pane.close", { pane: "p9" }]]);
  const q = await pane({ "/u/.claude-work/cadence/studio.json": JSON.stringify({ url: OTHER }) });
  await q.press("studio-found-0");
  expect(q.ran[0]).toEqual(["browser.open", { url: OTHER, place: "right", pane: "p9" }]);
});

test("pane: a choice that can't be saved says so, and nothing opens", async () => {
  const p = await pane({});
  p.d.fail = true; p.box.text = PAGE; await p.press("studio-use");
  expect(p.ran).toEqual([]);
  expect(p.draw()).toContain("Your choice couldn't be saved. Try again.");
});

test("pane: old boards are copied whole, one at a time, until the person has them all", async () => {
  const text = board("Build loop"), files = { "/u/.claude/cadence/studio.json": JSON.stringify({ url: PAGE }), [`${AT}/boards/b.json`]: text };
  const p = await pane(files);
  expect(p.draw()).toEqual(expect.arrayContaining(["1 board is still in the old Studio", "Build loop", "Copy", "Open Studio", "I have them all"]));
  await p.press("studio-open");
  expect(p.ran).toEqual([["browser.open", { url: PAGE, place: "right", pane: "p9" }]]);
  await p.press("studio-copy-0");
  expect(p.cx.clip).toBe(text);
  expect(p.draw()).toContain("Copied");
  await p.press("studio-moved");
  expect(p.ran.at(-1)).toEqual(["pane.close", { pane: "p9" }]);
  expect(p.d.files[`${AT}/boards/b.json`]).toBe(text);
  expect(JSON.parse(p.d.files[`${AT}/page.json`]!)).toEqual({ moved: true });
});

test("pane: an old tab's Studio pane says where Studio went, and off macOS opens the person's own browser", async () => {
  const p = await pane({ "/u/.claude/cadence/studio.json": JSON.stringify({ url: PAGE }) }, "linux");
  expect(p.draw()).toContain("Studio is a web page now");
  await p.press("studio-open");
  expect(p.ran[0]).toEqual(["browser.open_link", { url: PAGE }]);
});

// Astrolabe is public: the page's address and the page's own code stay out of it.
test("studio: no page's address ships, and the mod holds only its pane", async () => {
  expect((await readdir(dir)).sort()).toEqual(["main.js", "mod.json", "studio.svg"]);
  for (const f of [new URL("main.js", dir), new URL("../../shared/studio.js", dir)]) expect((await readFile(f, "utf8")).match(/claude\.ai\/artifact\/[A-Za-z0-9_-]{8,}/)).toBeNull();
});

// FORK(scenes): the pictures and words of a project's scenes, and what the strip's buttons run.
import { test, expect } from "bun:test";
import { readFile } from "node:fs/promises";
import { boxes, offLine, over, read, STAY } from "../../defaults/mods/astrolabe-scenes/scenes.js";
import { inlineTokens } from "./astrolabe-tokens-inline.ts";

const root = new URL("../../", import.meta.url);
const text = (path: string) => readFile(new URL(path, root), "utf8");
const row = (...row: any[]) => ({ weight: 1, what: { row } });
const column = (...column: any[]) => ({ weight: 1, what: { column } });
const one = (what: any, weight = 1) => ({ weight, what });
const doc = { mod: { name: "astrolabe-doc", props: {} } };

test("boxes: a picture's panes fill it exactly, with the gap between them", () => {
  const got = boxes(row(one("agent"), column(one(doc), one({ web: { url: "about:blank" } }))), 96, 60, 2);
  expect(got).toEqual([
    { kind: "agent", mod: null, x: 0, y: 0, w: 47, h: 60 },
    { kind: "mod", mod: "astrolabe-doc", x: 49, y: 0, w: 47, h: 29 },
    { kind: "web", mod: null, x: 49, y: 31, w: 47, h: 29 },
  ]);
  // Uneven shares never leave a gap at the end or run over it.
  for (const n of [2, 3, 4, 5]) {
    const all = boxes(row(...Array.from({ length: n }, (_, i) => one("terminal", i + 0.7))), 96, 60, 2);
    expect(all.at(-1)!.x + all.at(-1)!.w).toBe(96);
    for (let i = 1; i < n; i++) expect(all[i].x).toBe(all[i - 1].x + all[i - 1].w + 2);
  }
  expect(boxes(one("agent"), 10, 10)).toEqual([{ kind: "agent", mod: null, x: 0, y: 0, w: 10, h: 10 }]);
  expect(boxes(null as any)).toEqual([]);
});

test("offLine: what is off screen, and that a terminal there still runs", () => {
  const term = { kind: "terminal" }, web = { kind: "web" }, mod = (word: string) => ({ kind: "mod", word });
  expect(offLine([term])).toBe("The terminal is off screen and still running.");
  expect(offLine([term, term])).toBe("2 terminals are off screen and still running.");
  expect(offLine([term, mod("Diff")])).toBe("The terminal and diff are off screen and still running.");
  expect(offLine([mod("Doc")])).toBe("The doc is off screen, as you left it.");
  expect(offLine([mod("Results")])).toBe("The results are off screen, as you left them.");
  expect(offLine([mod("Decisions")])).toBe("The decisions are off screen, as you left them.");
  expect(offLine([web, mod("Doc")])).toBe("The web page and doc are off screen, as you left them.");
  expect(offLine([term, web, mod("Doc"), mod("Diff"), mod("Files")])).toBe("The terminal, web page and 3 more are off screen and still running.");
  expect(offLine([])).toBeNull();
  expect(offLine(undefined as any)).toBeNull();
});

test("the strip goes by itself, stays under the pointer, and stops asking once the change is dealt with", () => {
  const changed = read({ scenes: [{ name: "Build", view: one("agent") }], at: "Build", changed: true });
  expect(over("flash", changed, 100, 99, false)).toBe(false);
  expect(over("flash", changed, 100, 100, false)).toBe(true);
  expect(over("flash", changed, 100, 500, true)).toBe(false);
  expect(over("review", read({ ...changed, changed: false }), 100, 0, true)).toBe(true);
  expect(over("choose", changed, STAY.choose, 1e15, false)).toBe(false);
  expect(read(null)).toEqual({ tab: null, scenes: [], at: -1, changed: false, off: [] });
});

// A stand-in element: records its calls, and runs `when` branches that apply.
function el(): any {
  const node: any = { calls: [] as any[] };
  const self: any = new Proxy(node, { get: (_t, name) => {
    if (name === "node") return node;
    return (...args: any[]) => {
      if (name === "when") { if (args[0]) args[1](self); } else node.calls.push([name, ...args.map((a) => (Array.isArray(a) ? a.map((x) => x?.node ?? x) : a?.node ?? a))]);
      return self;
    };
  } });
  return self;
}
const flat = (node: any): any[] => [node, ...node.calls.filter((c: any[]) => c[0] === "child" || c[0] === "children").flatMap((c: any[]) => (Array.isArray(c[1]) ? c[1] : [c[1]]).flatMap((n: any) => (n?.calls ? flat(n) : [n])))];
const find = (view: any, id: string) => flat(view.node).find((n: any) => n?.calls?.some((c: any[]) => c[0] === "id" && c[1] === id));
const press = (view: any, id: string) => find(view, id).calls.find((c: any[]) => c[0] === "on_click")[1]({}, { stop_propagation() {} });

async function strip(now: any, props: any = null) {
  const src = inlineTokens(`${(await text("defaults/mods/astrolabe-scenes/scenes.js")).replace(/^export /gm, "")}\n${(await text("defaults/mods/astrolabe-scenes/main.js")).replace(/^import [^;]*"\.\/scenes\.js";\n/m, "")}`)
    .replace(/^import [^;]*;\n/gm, "").replace("export default class", "return class");
  const did: any[] = [];
  const env = {
    View: class {}, div: el, svg: el, v_flex: el, h_flex: el, checking: () => false, closeOverlay: (id: string) => did.push(["close", id]), nextCommand: () => new Promise(() => {}),
    notify: (n: any) => did.push(["notify", n]), openOverlay: (s: any) => { did.push(["open", s]); return `o${did.length}`; }, props: () => props, run: (...a: any[]) => did.push(["run", ...a]),
    shared: (k: string) => (k === "astrolabe.scenes.now" ? now : undefined), theme: () => ({}), window: () => ({ platform: "macos" }),
  };
  const View = new Function(...Object.keys(env), src)(...Object.values(env));
  const view = new View();
  view.init({}, { spawn() {}, timer: { after() {}, every() {} } });
  return { view, did };
}
const project = { tab: "t1", scenes: [{ name: "Build", view: row(one("agent"), one("terminal")) }, { name: "Write", view: row(one("agent"), one(doc)) }], at: "Write", changed: false, off: [{ kind: "terminal" }] };

test("a scene shown flashes the pictures; a change asks, and asks again when its scene comes back", async () => {
  const { view, did } = await strip(project);
  view.command("shown");
  expect(did.at(-1)[1]).toMatchObject({ mod: "astrolabe-scenes", kind: "window", at: "top", props: { part: "flash" } });
  view.command("changed");
  expect(did.slice(-2).map((d) => d[0])).toEqual(["close", "open"]);
  expect(did.at(-1)[1].props.part).toBe("review");
  const again = await strip({ ...project, changed: true });
  again.view.command("shown");
  expect(again.did.at(-1)[1].props.part).toBe("review");
});

test("the pictures switch by click, name their key, and say what still runs", async () => {
  const { view, did } = await strip(project, { part: "flash", overlay: "o1" });
  const drawn = view.render();
  expect(flat(drawn.node).filter((x) => typeof x === "string")).toEqual(["Build", "⌥⌘1", "Write", "⌥⌘2", "The terminal is off screen and still running."]);
  press(drawn, "scene-0");
  expect(did).toEqual([["run", "scene.show", { index: 1, tab: "t1" }]]);
});

test("Review changed has three answers, each one command", async () => {
  for (const [id, command] of [["scene-keep", "scene.keep"], ["scene-new", "scene.new"], ["scene-back", "scene.back"]]) {
    const { view, did } = await strip({ ...project, changed: true }, { part: "review", overlay: "o1" });
    const drawn = view.render();
    expect(flat(drawn.node)).toContain("Write changed");
    press(drawn, id);
    expect(did).toEqual([["close", "o1"], ["run", command, { tab: "t1" }]]);
  }
});

test("removing a scene can be undone, and the only one stays", async () => {
  const { view, did } = await strip(project);
  view.command("remove");
  expect(did[0]).toEqual(["run", "scene.remove", { index: 2, tab: "t1" }]);
  expect(did[1][1]).toMatchObject({ title: "Removed Write", verb: "Undo", action: { name: "scene.back" } });
  const last = await strip({ ...project, scenes: project.scenes.slice(1) });
  last.view.command("remove");
  expect(last.did.map((d) => d[0])).toEqual(["notify"]);
});

test("the window and the mod agree on names, and the mac keys show scenes 1 to 9", async () => {
  const rust = await text("src/window/fork_scenes.rs");
  expect(rust).toContain('const NOW: &str = "astrolabe.scenes.now";');
  expect(rust).toContain('const MOD: &str = "astrolabe-scenes";');
  expect(await text("src/window/fork_mods.rs")).toMatch(/BACKGROUND: &\[&str\] = &\[[^\]]*"astrolabe-scenes"/);
  const { TOGGLES } = await import("../../defaults/mods/astrolabe-tabs/toggles.js");
  const tied = TOGGLES.filter((t: any) => t.agent).map((t: any) => t.mod).sort();
  expect([...rust.match(/const FOR_AGENT[^=]*= \[([^\]]*)\]/)![1].matchAll(/"([^"]+)"/g)].map((m) => m[1]).sort()).toEqual(tied);
  const keys = JSON.parse(await text("defaults/keys.macos.json")).global;
  for (let i = 1; i <= 9; i++) expect(keys[`cmd-alt-${i}`]).toBe(`scene.show:${i}`);
});

test("a pane button brings back a pane a scene put off screen", async () => {
  const { TOGGLES, litToggles, lonePane, toggleAction } = await import("../../defaults/mods/astrolabe-tabs/toggles.js");
  const panes = [{ pane: "a", tab: "t1", terminal: "1", focused: true }, { pane: "d", tab: "t1", terminal: null, mod: "astrolabe-diff", hidden: true }];
  expect(litToggles(TOGGLES, panes, [], "t1")).toEqual([]);
  expect(lonePane(panes, "t1")).toBe(true);
  expect(toggleAction("diff", panes, [], null, "t1")).toEqual({ command: "pane.focus", args: { pane: "d" } });
});
